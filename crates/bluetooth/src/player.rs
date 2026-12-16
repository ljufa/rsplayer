//! Track metadata and play status from the phone (AVRCP), via `BlueZ`'s
//! `org.bluez.MediaPlayer1` objects (`/org/bluez/hciN/dev_…/playerN`).
//!
//! `BlueZ` creates a player object when a phone connects with AVRCP and updates
//! its `Track`, `Status` and `Position` properties from the phone's
//! notifications. This module follows those objects (also ones that appear
//! later) and turns them into [`BluetoothEvent`]s:
//!
//! - [`BluetoothEvent::TrackChanged`] with a [`TrackInfo`], once the phone
//!   has sent all parts of a change
//! - [`BluetoothEvent::PlaybackStatus`] with a [`PlayStatus`] and position.
//!   "Playing" is sent at once, other statuses only if they last (see
//!   [`StatusFilter`])
//! - [`BluetoothEvent::Progress`] once a second while playing. Phones send
//!   the position only now and then (on play/pause/seek), so it is
//!   interpolated in between.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use tokio::sync::broadcast;
use tokio::task::JoinHandle;
use zbus::Connection;
use zbus::fdo::ObjectManagerProxy;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

use crate::bluez::{DeviceProxy, MediaPlayerProxy};
use crate::event::BluetoothEvent;

const PLAYER_INTERFACE: &str = "org.bluez.MediaPlayer1";
const PROGRESS_INTERVAL: Duration = Duration::from_secs(1);
/// Phones send a track change in parts (Pixel 10 Pro: title first, album about
/// a second later). A change is reported once nothing new came for this long.
const TRACK_SETTLE: Duration = Duration::from_millis(1500);
/// On a skip a Pixel 10 Pro reports "paused" and "playing" again within a second.
/// A status other than playing is reported once it lasted this long.
const STATUS_SETTLE: Duration = Duration::from_secs(1);

/// Metadata of the track playing on the phone. Fields the phone does not
/// send (or sends empty) are `None`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrackInfo {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub track_number: Option<u32>,
    pub number_of_tracks: Option<u32>,
    pub duration: Option<Duration>,
}

impl TrackInfo {
    /// From `BlueZ`'s `Track` dictionary (keys as in `org.bluez.MediaPlayer1`).
    pub fn from_bluez(track: &HashMap<String, OwnedValue>) -> Self {
        let text = |key: &str| {
            track
                .get(key)
                .and_then(|v| <&str>::try_from(v).ok())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        // AVRCP uses 0 / 0xFFFFFFFF for "unknown".
        let number = |key: &str| {
            track
                .get(key)
                .and_then(|v| u32::try_from(v).ok())
                .filter(|&n| n != 0 && n != u32::MAX)
        };
        Self {
            title: text("Title"),
            artist: text("Artist"),
            album: text("Album"),
            genre: text("Genre"),
            track_number: number("TrackNumber"),
            number_of_tracks: number("NumberOfTracks"),
            duration: number("Duration").map(|ms| Duration::from_millis(u64::from(ms))),
        }
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// Play status reported by the phone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlayStatus {
    Playing,
    Paused,
    Stopped,
    ForwardSeek,
    ReverseSeek,
    Error(String),
}

impl PlayStatus {
    /// `None` for an empty status: `BlueZ` reports "" until the phone has
    /// sent its first status.
    pub fn from_bluez(status: &str) -> Option<Self> {
        Some(match status {
            "" => return None,
            "playing" => Self::Playing,
            "paused" => Self::Paused,
            "stopped" => Self::Stopped,
            "forward-seek" => Self::ForwardSeek,
            "reverse-seek" => Self::ReverseSeek,
            other => Self::Error(other.to_owned()),
        })
    }

    /// Whether the position advances.
    const fn is_running(status: Option<&Self>) -> bool {
        matches!(status, Some(Self::Playing))
    }
}

/// Remote control of the phone's player (AVRCP), see
/// [`BluetoothService::control`](crate::BluetoothService::control).
///
/// There is no "seek to": AVRCP only has fast forward and rewind,
/// which run until another command (usually `Play`) is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteCommand {
    Play,
    Pause,
    /// Pause if playing, else play.
    TogglePlay,
    Stop,
    Next,
    Previous,
    FastForward,
    Rewind,
}

/// Players of all connected phones on this adapter.
async fn players(conn: &Connection, adapter_path: &str) -> zbus::Result<Vec<OwnedObjectPath>> {
    let manager = ObjectManagerProxy::builder(conn)
        .destination("org.bluez")?
        .path("/")?
        .build()
        .await?;
    let prefix = format!("{adapter_path}/");
    Ok(manager
        .get_managed_objects()
        .await?
        .into_iter()
        .filter(|(path, interfaces)| path.as_str().starts_with(&prefix) && interfaces.keys().any(|i| i.as_str() == PLAYER_INTERFACE))
        .map(|(path, _)| path)
        .collect())
}

/// Send `command` to every connected phone's player and return how many there were.
pub async fn control(conn: &Connection, adapter_path: &str, command: RemoteCommand) -> zbus::Result<usize> {
    let paths = players(conn, adapter_path).await?;
    for path in &paths {
        let player = MediaPlayerProxy::builder(conn).path(path.as_str())?.build().await?;
        log::debug!("{command:?} → {}", path.as_str());
        match command {
            RemoteCommand::Play => player.play().await?,
            RemoteCommand::Pause => player.pause().await?,
            RemoteCommand::TogglePlay => {
                if player.status().await.unwrap_or_default() == "playing" {
                    player.pause().await?;
                } else {
                    player.play().await?;
                }
            }
            RemoteCommand::Stop => player.stop().await?,
            RemoteCommand::Next => player.next().await?,
            RemoteCommand::Previous => player.previous().await?,
            RemoteCommand::FastForward => player.fast_forward().await?,
            RemoteCommand::Rewind => player.rewind().await?,
        }
    }
    Ok(paths.len())
}

/// Decides which status changes to report: [`PlayStatus::Playing`] at once,
/// anything else only once it lasted [`STATUS_SETTLE`], so the short pause
/// phones report on every skip is not shown.
#[derive(Debug, Default)]
struct StatusFilter {
    reported: Option<PlayStatus>,
    pending: Option<(PlayStatus, Instant)>,
}

impl StatusFilter {
    /// Take a status from the phone and return what to report now, if anything.
    fn update(&mut self, status: PlayStatus, now: Instant) -> Option<PlayStatus> {
        if status == PlayStatus::Playing || self.reported.as_ref() == Some(&status) {
            self.pending = None;
            if self.reported.as_ref() == Some(&status) {
                return None;
            }
            self.reported = Some(status.clone());
            return Some(status);
        }
        self.pending = Some((status, now + STATUS_SETTLE));
        None
    }

    /// When the pending status becomes due.
    fn deadline(&self) -> Option<Instant> {
        self.pending.as_ref().map(|(_, at)| *at)
    }

    /// The pending status, if it is due.
    fn due(&mut self, now: Instant) -> Option<PlayStatus> {
        if self.deadline().is_some_and(|at| at <= now) {
            let (status, _) = self.pending.take()?;
            self.reported = Some(status.clone());
            return Some(status);
        }
        None
    }
}

/// Position from the last update, advanced with wall time while playing.
#[derive(Debug, Clone, Copy)]
struct PositionClock {
    position: Duration,
    at: Instant,
    running: bool,
}

impl PositionClock {
    fn now(&self, now: Instant, duration: Option<Duration>) -> Duration {
        let position = if self.running {
            self.position + now.duration_since(self.at)
        } else {
            self.position
        };
        duration.map_or(position, |d| position.min(d))
    }

    const fn set(&mut self, position: Duration, now: Instant) {
        self.position = position;
        self.at = now;
    }

    /// Freeze or start the clock without losing the elapsed time.
    fn set_running(&mut self, running: bool, now: Instant) {
        self.position = self.now(now, None);
        self.at = now;
        self.running = running;
    }
}

/// Follow all `MediaPlayer1` objects below `adapter_path` until aborted.
pub async fn watch(conn: Connection, adapter_path: String, events: broadcast::Sender<BluetoothEvent>) {
    if let Err(e) = watch_players(&conn, &adapter_path, &events).await {
        log::warn!("track metadata unavailable: {e}");
    }
}

async fn watch_players(conn: &Connection, adapter_path: &str, events: &broadcast::Sender<BluetoothEvent>) -> zbus::Result<()> {
    let manager = ObjectManagerProxy::builder(conn)
        .destination("org.bluez")?
        .path("/")?
        .build()
        .await?;
    // Subscribe first, then list, so no player is missed in between.
    let mut added = manager.receive_interfaces_added().await?;
    let mut removed = manager.receive_interfaces_removed().await?;
    let prefix = format!("{adapter_path}/");
    let mut players: HashMap<OwnedObjectPath, PlayerTask> = HashMap::new();

    for (path, interfaces) in manager.get_managed_objects().await? {
        if path.as_str().starts_with(&prefix) && interfaces.keys().any(|i| i.as_str() == PLAYER_INTERFACE) {
            players.insert(path.clone(), PlayerTask(spawn_player(conn.clone(), path, events.clone())));
        }
    }

    loop {
        tokio::select! {
            Some(signal) = added.next() => {
                let Ok(args) = signal.args() else { continue };
                let path = OwnedObjectPath::from(args.object_path().clone());
                if path.as_str().starts_with(&prefix)
                    && args.interfaces_and_properties().keys().any(|i| i.as_str() == PLAYER_INTERFACE)
                    && !players.contains_key(&path)
                {
                    players.insert(path.clone(), PlayerTask(spawn_player(conn.clone(), path, events.clone())));
                }
            }
            Some(signal) = removed.next() => {
                let Ok(args) = signal.args() else { continue };
                if args.interfaces().iter().any(|i| i.as_str() == PLAYER_INTERFACE)
                    && players.remove(&OwnedObjectPath::from(args.object_path().clone())).is_some()
                {
                    log::debug!("player {} gone", args.object_path());
                }
            }
            else => break,
        }
    }
    Ok(())
}

/// A player's task, aborted when dropped. Shutdown aborts [`watch_players`],
/// which drops the map, and a plain [`JoinHandle`] would only detach the
/// tasks: they would keep their connection and run on.
struct PlayerTask(JoinHandle<()>);

impl Drop for PlayerTask {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn spawn_player(conn: Connection, path: OwnedObjectPath, events: broadcast::Sender<BluetoothEvent>) -> JoinHandle<()> {
    tokio::spawn(async move {
        log::debug!("following player {}", path.as_str());
        if let Err(e) = follow_player(&conn, &path, &events).await {
            log::debug!("player {}: {e}", path.as_str());
        }
    })
}

async fn follow_player(conn: &Connection, path: &OwnedObjectPath, events: &broadcast::Sender<BluetoothEvent>) -> zbus::Result<()> {
    let player = MediaPlayerProxy::builder(conn).path(path.as_str())?.build().await?;
    let device_path = player.device().await?;
    let device = async { DeviceProxy::builder(conn).path(device_path.as_str())?.build().await?.alias().await }
        .await
        .unwrap_or_else(|_| device_path.to_string());

    let mut track_changes = player.receive_track_changed().await;
    let mut status_changes = player.receive_status_changed().await;
    let mut position_changes = player.receive_position_changed().await;

    let now = Instant::now();
    let mut track = TrackInfo::from_bluez(&player.track().await.unwrap_or_default());
    let mut status = PlayStatus::from_bluez(&player.status().await.unwrap_or_default());
    let position = Duration::from_millis(u64::from(player.position().await.unwrap_or(0)));
    let mut clock = PositionClock {
        position,
        at: now,
        running: PlayStatus::is_running(status.as_ref()),
    };
    if !track.is_empty() {
        let _ = events.send(BluetoothEvent::TrackChanged {
            device: device.clone(),
            track: track.clone(),
        });
    }
    // Last reported track, and when to report `track` if it differs.
    let mut reported = track.clone();
    let settle = tokio::time::sleep(TRACK_SETTLE);
    tokio::pin!(settle);
    let mut settling = false;
    let mut filter = StatusFilter::default();
    let status_settle = tokio::time::sleep(STATUS_SETTLE);
    tokio::pin!(status_settle);
    if let Some(status) = &status
        && let Some(report) = filter.update(status.clone(), now)
    {
        let _ = events.send(BluetoothEvent::PlaybackStatus {
            device: device.clone(),
            status: report,
            position,
        });
    }
    if let Some(at) = filter.deadline() {
        status_settle.as_mut().reset(tokio::time::Instant::from_std(at));
    }

    let mut tick = tokio::time::interval(PROGRESS_INTERVAL);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            Some(change) = track_changes.next() => {
                let Ok(value) = change.get().await else { continue };
                let new = TrackInfo::from_bluez(&value);
                if new != track {
                    track = new;
                    settle.as_mut().reset(tokio::time::Instant::now() + TRACK_SETTLE);
                    settling = true;
                }
            }
            () = &mut settle, if settling => {
                settling = false;
                if track != reported {
                    reported = track.clone();
                    let _ = events.send(BluetoothEvent::TrackChanged { device: device.clone(), track: track.clone() });
                }
            }
            Some(change) = status_changes.next() => {
                let Ok(value) = change.get().await else { continue };
                let Some(new) = PlayStatus::from_bluez(&value) else { continue };
                if status.as_ref() != Some(&new) {
                    let now = Instant::now();
                    clock.set_running(PlayStatus::is_running(Some(&new)), now);
                    status = Some(new.clone());
                    if let Some(report) = filter.update(new, now) {
                        let position = clock.now(now, track.duration);
                        let _ = events.send(BluetoothEvent::PlaybackStatus { device: device.clone(), status: report, position });
                    }
                    if let Some(at) = filter.deadline() {
                        status_settle.as_mut().reset(tokio::time::Instant::from_std(at));
                    }
                }
            }
            () = &mut status_settle, if filter.deadline().is_some() => {
                let now = Instant::now();
                if let Some(report) = filter.due(now) {
                    let position = clock.now(now, track.duration);
                    let _ = events.send(BluetoothEvent::PlaybackStatus { device: device.clone(), status: report, position });
                }
            }
            Some(change) = position_changes.next() => {
                let Ok(ms) = change.get().await else { continue };
                clock.set(Duration::from_millis(u64::from(ms)), Instant::now());
            }
            _ = tick.tick(), if PlayStatus::is_running(status.as_ref()) => {
                let position = clock.now(Instant::now(), track.duration);
                let _ = events.send(BluetoothEvent::Progress { device: device.clone(), position, duration: track.duration });
            }
            else => break,
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::Value;

    fn dict(entries: &[(&str, Value<'static>)]) -> HashMap<String, OwnedValue> {
        entries
            .iter()
            .map(|(k, v)| ((*k).to_owned(), OwnedValue::try_from(v).unwrap()))
            .collect()
    }

    /// What a Pixel 10 Pro sent (busctl get-property … Track).
    #[test]
    fn parses_android_track() {
        let track = TrackInfo::from_bluez(&dict(&[
            ("Title", Value::from("Trendsetter")),
            ("TrackNumber", Value::from(1u32)),
            ("NumberOfTracks", Value::from(1u32)),
            ("Duration", Value::from(142_918u32)),
            ("Album", Value::from("Trendsetter")),
            ("Artist", Value::from("Connor Price und Haviah Mighty")),
        ]));
        assert_eq!(
            track,
            TrackInfo {
                title: Some("Trendsetter".into()),
                artist: Some("Connor Price und Haviah Mighty".into()),
                album: Some("Trendsetter".into()),
                genre: None,
                track_number: Some(1),
                number_of_tracks: Some(1),
                duration: Some(Duration::from_millis(142_918)),
            }
        );
    }

    #[test]
    fn empty_and_unknown_values_are_none() {
        let track = TrackInfo::from_bluez(&dict(&[
            ("Title", Value::from("  ")),
            ("Duration", Value::from(u32::MAX)),
            ("TrackNumber", Value::from(0u32)),
            ("Artist", Value::from(7u32)), // wrong type
        ]));
        assert!(track.is_empty());
    }

    #[test]
    fn status_strings() {
        assert_eq!(PlayStatus::from_bluez("playing"), Some(PlayStatus::Playing));
        assert_eq!(PlayStatus::from_bluez("paused"), Some(PlayStatus::Paused));
        assert_eq!(PlayStatus::from_bluez("forward-seek"), Some(PlayStatus::ForwardSeek));
        assert_eq!(PlayStatus::from_bluez("error"), Some(PlayStatus::Error("error".into())));
        // Seen right after the player object appears.
        assert_eq!(PlayStatus::from_bluez(""), None);
    }

    #[test]
    fn short_pause_on_skip_is_not_reported() {
        let t0 = Instant::now();
        let mut filter = StatusFilter::default();
        assert_eq!(filter.update(PlayStatus::Playing, t0), Some(PlayStatus::Playing));
        // Skip: paused, then playing again 0.5 s later.
        assert_eq!(filter.update(PlayStatus::Paused, t0), None);
        assert_eq!(filter.deadline(), Some(t0 + STATUS_SETTLE));
        assert_eq!(filter.update(PlayStatus::Playing, t0 + Duration::from_millis(500)), None);
        assert_eq!(filter.deadline(), None);
        assert_eq!(filter.due(t0 + Duration::from_secs(2)), None);
    }

    #[test]
    fn real_pause_is_reported_after_settling_and_resume_at_once() {
        let t0 = Instant::now();
        let mut filter = StatusFilter::default();
        filter.update(PlayStatus::Playing, t0);
        assert_eq!(filter.update(PlayStatus::Paused, t0), None);
        assert_eq!(filter.due(t0 + Duration::from_millis(999)), None);
        assert_eq!(filter.due(t0 + STATUS_SETTLE), Some(PlayStatus::Paused));
        // Repeating the reported status is not reported again.
        assert_eq!(filter.update(PlayStatus::Paused, t0 + Duration::from_secs(3)), None);
        assert_eq!(filter.deadline(), None);
        assert_eq!(
            filter.update(PlayStatus::Playing, t0 + Duration::from_secs(4)),
            Some(PlayStatus::Playing)
        );
    }

    #[test]
    fn status_at_connect_waits_like_any_other() {
        // A Pixel 10 Pro reports "paused", then "playing" right after connecting.
        let t0 = Instant::now();
        let mut filter = StatusFilter::default();
        assert_eq!(filter.update(PlayStatus::Paused, t0), None);
        assert_eq!(filter.update(PlayStatus::Playing, t0), Some(PlayStatus::Playing));
        assert_eq!(filter.due(t0 + Duration::from_secs(2)), None);
    }

    #[test]
    fn position_runs_only_while_playing_and_stops_at_duration() {
        let t0 = Instant::now();
        let mut clock = PositionClock {
            position: Duration::from_secs(10),
            at: t0,
            running: true,
        };
        let t1 = t0 + Duration::from_secs(5);
        assert_eq!(clock.now(t1, None), Duration::from_secs(15));
        assert_eq!(clock.now(t1, Some(Duration::from_secs(12))), Duration::from_secs(12));

        clock.set_running(false, t1);
        assert_eq!(clock.now(t1 + Duration::from_secs(30), None), Duration::from_secs(15));
        clock.set_running(true, t1 + Duration::from_secs(30));
        assert_eq!(clock.now(t1 + Duration::from_secs(32), None), Duration::from_secs(17));

        clock.set(Duration::from_secs(60), t1 + Duration::from_secs(40)); // seek
        assert_eq!(clock.now(t1 + Duration::from_secs(41), None), Duration::from_secs(61));
    }
}
