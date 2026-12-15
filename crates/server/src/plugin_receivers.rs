//! Receiver plugins play through the [`ExternalInputs`] arbiter: this maps
//! the plugin API's types (`Track`, `PlaybackState`, controls) onto the
//! player's (`Song`, `PlayerState`, `InputControl`).
//!
//! Volume goes both ways while a plugin is in charge ([`VolumeSync`]): the
//! plugin's reports set the player's volume (as `SetVol` system commands,
//! so they are saved and shown like any other change), and the player's
//! volume changes reach the plugin as [`InputControl::Volume`], also once
//! when it takes charge. Both sides speak percent of the player's range.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use api_models::common::{SystemCommand, Volume};
use api_models::player::Song;
use api_models::state::{PlayerState, SongProgress, StateChangeEvent};
use log::debug;
use tokio::sync::{broadcast, mpsc, watch};
use playback::rsp::external_input::{ExternalInputs, InputControl, InputController, StreamFormat};
use playback::rsp::live_sink::{ClockMode, LiveSink};
use plugin_host::receiver::{AudioOut, Controller, Receivers};
use rsplayer_plugin_api::PlaybackState;
use rsplayer_plugin_api::receiver::{Clock, ControlAction, ControlParams, NowPlaying, PositionParams};

pub struct PluginReceivers {
    pub inputs: Arc<ExternalInputs>,
    /// None when the player has no volume control.
    pub volume: Option<Arc<VolumeSync>>,
}

/// After a plugin's volume report, the player's own volume events are not
/// sent back to it for this long: they are the echoes of its report (or of
/// an earlier one, while the listener drags a slider).
const ECHO_WINDOW: Duration = Duration::from_secs(1);

/// The volume shared by the player and the input in charge.
pub struct VolumeSync {
    state: Mutex<VolumeState>,
    /// The player volume a plugin asked for; only the latest matters.
    requested: watch::Sender<Option<u8>>,
    system_tx: mpsc::Sender<SystemCommand>,
}

struct VolumeState {
    device: Volume,
    /// What the input in charge was last told, or reported.
    shown: Option<u8>,
    reported_at: Option<Instant>,
}

impl VolumeSync {
    pub fn new(device: Volume, system_tx: mpsc::Sender<SystemCommand>) -> (Arc<Self>, watch::Receiver<Option<u8>>) {
        let (requested, rx) = watch::channel(None);
        let sync = Self {
            state: Mutex::new(VolumeState {
                device,
                shown: None,
                reported_at: None,
            }),
            requested,
            system_tx,
        };
        (Arc::new(sync), rx)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, VolumeState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The plugin in charge reported `percent`. The value it was told
    /// changes nothing (a plugin may echo it; setting it again could move
    /// the player by a rounding step).
    fn reported(&self, percent: u8) {
        let mut state = self.lock();
        if state.shown == Some(percent) {
            return;
        }
        state.shown = Some(percent);
        state.reported_at = Some(Instant::now());
        self.requested.send_replace(Some(to_device(state.device, percent)));
    }

    /// A plugin took charge. The volume may have changed outside the
    /// player (`PipeWire`'s is the desktop's), so it asks the player for
    /// the current one, which reaches the plugin as a volume event. What to
    /// tell it now, only when asking failed.
    fn taken_charge(&self) -> Option<u8> {
        let mut state = self.lock();
        state.reported_at = None;
        if self.system_tx.try_send(SystemCommand::QueryCurrentVolume).is_ok() {
            state.shown = None;
            return None;
        }
        let percent = to_percent(state.device);
        state.shown = Some(percent);
        Some(percent)
    }

    /// The player's volume changed: what to tell the input in charge, if
    /// anything.
    fn device_changed(&self, device: Volume) -> Option<u8> {
        let mut state = self.lock();
        state.device = device;
        if state.reported_at.is_some_and(|at| at.elapsed() < ECHO_WINDOW) {
            return None;
        }
        let percent = to_percent(device);
        (state.shown != Some(percent)).then(|| {
            state.shown = Some(percent);
            percent
        })
    }
}

fn span(v: Volume) -> u32 {
    u32::from(v.max.saturating_sub(v.min))
}

fn to_percent(v: Volume) -> u8 {
    let span = span(v);
    if span == 0 {
        return 0;
    }
    let above = u32::from(v.current.clamp(v.min, v.max) - v.min);
    u8::try_from((above * 100 + span / 2) / span).unwrap_or(100)
}

fn to_device(v: Volume, percent: u8) -> u8 {
    let above = (u32::from(percent.min(100)) * span(v) + 50) / 100;
    u8::try_from(u32::from(v.min) + above).unwrap_or(v.max)
}

/// Carries volume changes between the player and the input in charge
/// until the channels close.
pub async fn run_volume_sync(
    sync: Arc<VolumeSync>,
    inputs: Arc<ExternalInputs>,
    mut changes_rx: broadcast::Receiver<StateChangeEvent>,
    mut requested: watch::Receiver<Option<u8>>,
) {
    loop {
        tokio::select! {
            event = changes_rx.recv() => match event {
                Ok(StateChangeEvent::VolumeChangeEvent(volume)) => {
                    if let Some(percent) = sync.device_changed(volume) {
                        inputs.control(InputControl::Volume(percent));
                    }
                }
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => break,
            },
            changed = requested.changed() => {
                if changed.is_err() {
                    break;
                }
                let value = *requested.borrow_and_update();
                if let Some(value) = value {
                    if sync.system_tx.send(SystemCommand::SetVol(value)).await.is_err() {
                        break;
                    }
                }
            }
        }
    }
    debug!("Receiver volume sync ended");
}

impl PluginReceivers {
    fn in_charge(&self, id: &str) -> bool {
        self.inputs.in_charge().is_some_and(|i| i.id == id)
    }

    /// After a successful activation: a plugin that just took charge gets
    /// the player's volume.
    fn activated(&self, id: &str, was_in_charge: bool) {
        if let Some(volume) = &self.volume {
            if !was_in_charge && self.in_charge(id) {
                if let Some(percent) = volume.taken_charge() {
                    self.inputs.control(InputControl::Volume(percent));
                }
            }
        }
    }
}

struct PluginController(Controller);

impl InputController for PluginController {
    fn control(&self, control: InputControl) {
        let (action, position) = match control {
            InputControl::Play => (ControlAction::Play, None),
            InputControl::Pause => (ControlAction::Pause, None),
            InputControl::Next => (ControlAction::Next, None),
            InputControl::Prev => (ControlAction::Prev, None),
            InputControl::Seek(to) => (ControlAction::Seek, Some(u64::try_from(to.as_millis()).unwrap_or(u64::MAX))),
            InputControl::Volume(percent) => {
                (self.0)(ControlParams {
                    volume_percent: Some(percent),
                    ..ControlParams::new(ControlAction::Volume)
                });
                return;
            }
            InputControl::Yield => (ControlAction::Yield, None),
        };
        (self.0)(ControlParams {
            position_ms: position,
            ..ControlParams::new(action)
        });
    }
}

struct SinkOut {
    inputs: Arc<ExternalInputs>,
    id: String,
    sink: Arc<LiveSink>,
}

impl AudioOut for SinkOut {
    fn push(&self, samples: &[f32]) -> bool {
        self.sink.push(samples)
    }

    fn is_closed(&self) -> bool {
        self.sink.is_closed()
    }

    fn finish(&self) {
        self.inputs.close_stream_if(&self.id, &self.sink);
    }
}

fn song(id: &str, now: NowPlaying) -> Song {
    let track = now.track;
    Song {
        file: Song::external_file(id, &track.uri),
        title: track.title,
        artist: track.artist,
        album: track.album,
        album_artist: track.album_artist,
        genre: track.genre,
        date: track.date,
        track: track.track_number,
        disc: track.disc_number,
        time: track.duration_ms.map(Duration::from_millis),
        image_url: now.image_url,
        ..Song::default()
    }
}

impl Receivers for PluginReceivers {
    fn activate(&self, id: &str, name: &str, controller: Controller) -> Result<(), String> {
        let was_in_charge = self.in_charge(id);
        self.inputs
            .activate(id, name, Arc::new(PluginController(controller)))
            .map_err(|e| e.to_string())?;
        self.activated(id, was_in_charge);
        Ok(())
    }

    fn release(&self, id: &str) {
        self.inputs.release(id);
    }

    fn now_playing(&self, id: &str, now: NowPlaying) {
        self.inputs.now_playing(id, song(id, now));
    }

    fn set_state(&self, id: &str, state: PlaybackState) {
        let state = match state {
            PlaybackState::Playing => PlayerState::PLAYING,
            PlaybackState::Paused => PlayerState::PAUSED,
            PlaybackState::Stopped => PlayerState::STOPPED,
        };
        self.inputs.set_state(id, state);
    }

    fn set_position(&self, id: &str, position: PositionParams) {
        self.inputs.set_progress(
            id,
            SongProgress {
                total_time: Duration::from_millis(position.duration_ms.unwrap_or(0)),
                current_time: Duration::from_millis(position.position_ms),
            },
        );
    }

    fn set_volume(&self, id: &str, percent: u8) {
        match &self.volume {
            Some(volume) if self.in_charge(id) => volume.reported(percent),
            _ => debug!("Plugin {id}: volume {percent}% ignored (not in charge, or no volume control)"),
        }
    }

    fn open_stream(&self, id: &str, format: plugin_host::receiver::StreamFormat) -> Result<Arc<dyn AudioOut>, String> {
        // A new connection is a new stream: the old one (if any) ends.
        let was_in_charge = self.in_charge(id);
        self.inputs.close_stream(id);
        let mode = match format.clock {
            Clock::Paced => ClockMode::Paced,
            Clock::Realtime => ClockMode::Realtime,
        };
        let sink = self
            .inputs
            .open_stream(
                id,
                StreamFormat {
                    rate: format.rate,
                    channels: format.channels,
                    mode,
                },
            )
            .map_err(|e| e.to_string())?;
        self.activated(id, was_in_charge);
        Ok(Arc::new(SinkOut {
            inputs: self.inputs.clone(),
            id: id.to_string(),
            sink,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rsplayer_plugin_api::Track;

    #[test]
    fn tracks_become_external_songs() {
        let s = song(
            "spotify",
            NowPlaying {
                track: Track {
                    uri: "spotify:track:1".into(),
                    title: Some("T".into()),
                    duration_ms: Some(2500),
                    ..Track::default()
                },
                image_url: Some("https://i.scdn.co/x".into()),
            },
        );
        assert_eq!(s.file, "external:spotify:spotify:track:1");
        assert!(s.is_external());
        assert_eq!(s.time, Some(Duration::from_millis(2500)));
        assert_eq!(s.image_url.as_deref(), Some("https://i.scdn.co/x"));
    }

    #[test]
    fn controls_map_to_plugin_actions() {
        let sent = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = sent.clone();
        let c = PluginController(Arc::new(move |p: ControlParams| sink.lock().unwrap().push(p)));
        c.control(InputControl::Seek(Duration::from_secs(3)));
        c.control(InputControl::Yield);
        let sent = sent.lock().unwrap();
        assert_eq!(sent[0].action, ControlAction::Seek);
        assert_eq!(sent[0].position_ms, Some(3000));
        assert_eq!(sent[1].action, ControlAction::Yield);
    }

    fn volume(min: u8, max: u8, current: u8) -> Volume {
        Volume { step: 1, min, max, current }
    }

    #[test]
    fn percent_covers_the_player_range() {
        assert_eq!(to_percent(volume(0, 255, 255)), 100);
        assert_eq!(to_percent(volume(0, 255, 102)), 40);
        assert_eq!(to_percent(volume(20, 120, 70)), 50);
        assert_eq!(to_percent(volume(20, 120, 5)), 0);
        assert_eq!(to_percent(volume(0, 0, 0)), 0);
        assert_eq!(to_device(volume(0, 255, 0), 40), 102);
        assert_eq!(to_device(volume(20, 120, 0), 100), 120);
        assert_eq!(to_device(volume(20, 120, 0), 0), 20);
        for p in 0..=100 {
            assert_eq!(to_percent(volume(0, 255, to_device(volume(0, 255, 0), p))), p);
        }
    }

    #[test]
    fn volume_goes_both_ways_without_echoes() {
        let (system_tx, mut system_rx) = mpsc::channel(1);
        let (sync, mut requested) = VolumeSync::new(volume(0, 100, 30), system_tx);
        // Taking charge asks the player for its volume, and the answer
        // reaches the plugin.
        assert_eq!(sync.taken_charge(), None);
        assert_eq!(system_rx.try_recv().ok(), Some(SystemCommand::QueryCurrentVolume));
        assert_eq!(sync.device_changed(volume(0, 100, 30)), Some(30));
        // The player's own change reaches the plugin once.
        assert_eq!(sync.device_changed(volume(0, 100, 35)), Some(35));
        assert_eq!(sync.device_changed(volume(0, 100, 35)), None);
        // A plugin echoing what it was told changes nothing.
        sync.reported(35);
        assert!(!requested.has_changed().unwrap());
        // The plugin's change is requested, and its echo is not sent back.
        sync.reported(60);
        assert!(requested.has_changed().unwrap());
        assert_eq!(*requested.borrow_and_update(), Some(60));
        assert_eq!(sync.device_changed(volume(0, 100, 60)), None);
        // Neither is an earlier value arriving late while a slider moves.
        assert_eq!(sync.device_changed(volume(0, 100, 55)), None);
        // When the player cannot be asked, the plugin gets the last known.
        drop(system_rx);
        assert_eq!(sync.taken_charge(), Some(55));
    }

    #[test]
    fn volume_control_reaches_the_plugin() {
        let sent = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = sent.clone();
        let c = PluginController(Arc::new(move |p: ControlParams| sink.lock().unwrap().push(p)));
        c.control(InputControl::Volume(42));
        let sent = sent.lock().unwrap();
        assert_eq!(sent[0].action, ControlAction::Volume);
        assert_eq!(sent[0].volume_percent, Some(42));
        assert_eq!(sent[0].position_ms, None);
    }
}
