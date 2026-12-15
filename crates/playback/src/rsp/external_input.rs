//! Audio from outside the player, such as a Spotify Connect receiver plugin,
//! and who is in charge of the audio output.
//!
//! At most one input is *in charge* at a time. While it is:
//!
//! - the web UI shows its track, state and position (it reports them with
//!   [`ExternalInputs::now_playing`], [`ExternalInputs::set_state`] and
//!   [`ExternalInputs::set_progress`]), with
//!   [`PlaybackSource::External`] as the source;
//! - transport commands (play, pause, next, seek, ...) go to it as
//!   [`InputControl`]s;
//! - the queue and the player's own source stay as they were, paused at
//!   their position.
//!
//! [`ExternalInputs::activate`] stops local playback (like Pause). The input
//! yields ([`InputControl::Yield`]) when local playback starts by any path
//! (play, next, a radio station, Return to queue, ...), when this player
//! joins a multiroom group as a follower, or when another input takes
//! charge. A grouped follower refuses inputs.
//!
//! Being in charge and holding the audio device are separate: the input
//! opens a stream ([`ExternalInputs::open_stream`], a [`LiveSink`]) while it
//! plays and closes it when paused, so the device is free in between.
//!
//! Reports from an input that is not in charge (its track, sent before the
//! audio starts, or its state after it yielded) are kept and shown when it
//! takes charge.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use api_models::playback_source::PlaybackSource;
use api_models::player::Song;
use api_models::state::{PlayerState, SongProgress, StateChangeEvent};
use log::{info, warn};
use tokio::sync::broadcast::Sender;

use crate::rsp::live_sink::{ClockMode, LiveSink};
use crate::rsp::player_service::PlayerService;

/// A transport command for the input in charge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputControl {
    Play,
    Pause,
    Next,
    Prev,
    /// Absolute position.
    Seek(Duration),
    /// The player's volume, in percent of its range (for the remote side to
    /// show; the player applies it itself).
    Volume(u8),
    /// Something else took the output: stop playing (the input is no longer
    /// in charge when this arrives).
    Yield,
}

/// Delivers [`InputControl`]s to an input (for a plugin: as messages to its
/// process). Must not block.
pub trait InputController: Send + Sync {
    fn control(&self, control: InputControl);
}

/// The local player, as the arbiter needs it. Implemented by
/// [`PlayerService`]; tests use a fake.
pub trait LocalPlayer: Send + Sync {
    /// Stops local playback like Pause and stops persisting player state.
    fn pause_for_external(&self);
    /// Player state is the local player's again.
    fn end_external(&self);
    /// The local player's source and the song it would play.
    fn local_source(&self) -> (PlaybackSource, Option<Song>);
    fn start_live_sink(&self, format: StreamFormat, name: &str) -> anyhow::Result<LiveSink>;
}

impl LocalPlayer for PlayerService {
    fn pause_for_external(&self) {
        Self::pause_for_external(self);
    }

    fn end_external(&self) {
        Self::end_external(self);
    }

    fn local_source(&self) -> (PlaybackSource, Option<Song>) {
        (self.playback_source(), self.current_source_song())
    }

    fn start_live_sink(&self, format: StreamFormat, name: &str) -> anyhow::Result<LiveSink> {
        Self::start_live_sink(self, format.rate, format.channels, format.mode, name)
    }
}

/// Format of an input's audio stream: interleaved f32 samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamFormat {
    pub rate: u32,
    pub channels: u16,
    pub mode: ClockMode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputError {
    /// This player plays as a grouped multiroom follower.
    FollowerActive,
    /// The input is not (or no longer) in charge.
    NotInCharge,
    /// The output could not be started.
    Output(String),
}

impl std::fmt::Display for InputError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::FollowerActive => f.write_str("this player is a multiroom group follower"),
            Self::NotInCharge => f.write_str("the input is not in charge of the output"),
            Self::Output(e) => write!(f, "audio output failed: {e}"),
        }
    }
}

impl std::error::Error for InputError {}

/// What the input in charge plays, for clients that (re)connect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InChargeInfo {
    pub id: String,
    pub name: String,
    pub song: Option<Song>,
    pub state: PlayerState,
    pub progress: Option<SongProgress>,
}

impl InChargeInfo {
    #[must_use]
    pub fn source(&self) -> PlaybackSource {
        PlaybackSource::External {
            id: self.id.clone(),
            name: self.name.clone(),
        }
    }
}

struct Active {
    info: InChargeInfo,
    controller: Arc<dyn InputController>,
    stream: Option<(StreamFormat, Arc<LiveSink>)>,
}

impl Active {
    fn close_stream(&mut self) {
        if let Some((_, sink)) = self.stream.take() {
            sink.close();
        }
    }
}

/// The latest reports of an input that is not in charge.
#[derive(Default)]
struct Pending {
    song: Option<Song>,
    state: Option<PlayerState>,
    progress: Option<SongProgress>,
}

/// The arbiter, see the module docs.
pub struct ExternalInputs {
    local: Arc<dyn LocalPlayer>,
    follower_active: Arc<AtomicBool>,
    changes_tx: Sender<StateChangeEvent>,
    active: Mutex<Option<Active>>,
    pending: Mutex<HashMap<String, Pending>>,
}

impl ExternalInputs {
    /// Creates the arbiter for `player` and hooks it into local playback, so
    /// a receiver yields whenever local playback (or a multiroom follower)
    /// takes the output.
    pub fn new(player: &Arc<PlayerService>, follower_active: Arc<AtomicBool>, changes_tx: Sender<StateChangeEvent>) -> Arc<Self> {
        let local: Arc<dyn LocalPlayer> = player.clone();
        let inputs = Self::with_local(local, follower_active, changes_tx);
        let weak: Weak<Self> = Arc::downgrade(&inputs);
        player.set_output_claimed_hook(Arc::new(move || {
            if let Some(inputs) = weak.upgrade() {
                inputs.yield_active();
            }
        }));
        inputs
    }

    pub fn with_local(local: Arc<dyn LocalPlayer>, follower_active: Arc<AtomicBool>, changes_tx: Sender<StateChangeEvent>) -> Arc<Self> {
        Arc::new(Self {
            local,
            follower_active,
            changes_tx,
            active: Mutex::new(None),
            pending: Mutex::new(HashMap::new()),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Option<Active>> {
        self.active.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn pending(&self) -> MutexGuard<'_, HashMap<String, Pending>> {
        self.pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn send(&self, event: StateChangeEvent) {
        let _ = self.changes_tx.send(event);
    }

    /// Puts input `id` in charge: local playback pauses and another input
    /// in charge yields. Already in charge: nothing happens.
    pub fn activate(&self, id: &str, name: &str, controller: Arc<dyn InputController>) -> Result<(), InputError> {
        if self.follower_active.load(Ordering::SeqCst) {
            return Err(InputError::FollowerActive);
        }
        let mut active = self.lock();
        if active.as_ref().is_some_and(|a| a.info.id == id) {
            return Ok(());
        }
        if let Some(mut previous) = active.take() {
            info!("{} takes over from {}", name, previous.info.name);
            previous.close_stream();
            previous.controller.control(InputControl::Yield);
            self.keep_reports(previous.info);
        } else {
            self.local.pause_for_external();
        }
        info!("{name} is in charge of the audio output");
        let pending = self.pending().remove(id).unwrap_or_default();
        let info = InChargeInfo {
            id: id.to_string(),
            name: name.to_string(),
            song: pending.song,
            state: pending.state.unwrap_or(PlayerState::STOPPED),
            progress: pending.progress,
        };
        self.send(StateChangeEvent::PlaybackSourceEvent(info.source()));
        if let Some(song) = &info.song {
            self.send(StateChangeEvent::CurrentSongEvent(song.clone()));
        }
        if let Some(progress) = &info.progress {
            self.send(StateChangeEvent::SongTimeEvent(progress.clone()));
        }
        self.send(StateChangeEvent::PlaybackStateEvent(info.state.clone()));
        *active = Some(Active {
            info,
            controller,
            stream: None,
        });
        Ok(())
    }

    /// Input `id` stops being in charge on its own (its session ended):
    /// clients show the local player again, which stays paused.
    pub fn release(&self, id: &str) {
        self.pending().remove(id);
        let mut active = self.lock();
        if active.as_ref().is_none_or(|a| a.info.id != id) {
            return;
        }
        let mut previous = active.take().expect("checked above");
        previous.close_stream();
        info!("{} released the audio output", previous.info.name);
        self.restore_local();
    }

    /// Makes the input in charge yield, because local playback or a
    /// multiroom follower takes the output. Returns once its output is
    /// closed.
    pub fn yield_active(&self) {
        let mut active = self.lock();
        let Some(mut previous) = active.take() else {
            return;
        };
        previous.close_stream();
        previous.controller.control(InputControl::Yield);
        info!("{} yields the audio output", previous.info.name);
        self.keep_reports(previous.info);
        self.restore_local();
    }

    /// Keeps the reports of an input that yields, for when it takes charge
    /// again: an input resuming the same track does not announce it again.
    /// It pauses on a yield. (Called with the `active` lock held, which is
    /// always taken before `pending`.)
    fn keep_reports(&self, info: InChargeInfo) {
        self.pending().insert(
            info.id,
            Pending {
                song: info.song,
                state: Some(PlayerState::PAUSED),
                progress: info.progress,
            },
        );
    }

    fn restore_local(&self) {
        self.local.end_external();
        let (source, song) = self.local.local_source();
        self.send(StateChangeEvent::PlaybackStateEvent(PlayerState::STOPPED));
        self.send(StateChangeEvent::PlaybackSourceEvent(source));
        if let Some(song) = song {
            self.send(StateChangeEvent::CurrentSongEvent(song));
        }
    }

    /// Opens the audio output for input `id` (in charge) in `format`, or
    /// returns the stream it already has in that format. A stream in
    /// another format is closed first.
    pub fn open_stream(&self, id: &str, format: StreamFormat) -> Result<Arc<LiveSink>, InputError> {
        let mut guard = self.lock();
        let active = guard.as_mut().filter(|a| a.info.id == id).ok_or(InputError::NotInCharge)?;
        if let Some((current, sink)) = &active.stream
            && *current == format
            && !sink.is_closed()
        {
            return Ok(sink.clone());
        }
        active.close_stream();
        let sink = self
            .local
            .start_live_sink(format, &format!("input-{id}"))
            .map_err(|e| InputError::Output(format!("{e:#}")))?;
        let sink = Arc::new(sink);
        active.stream = Some((format, sink.clone()));
        Ok(sink)
    }

    /// Closes input `id`'s audio output (paused, or between tracks of
    /// another format). It stays in charge.
    pub fn close_stream(&self, id: &str) {
        if let Some(active) = self.lock().as_mut().filter(|a| a.info.id == id) {
            active.close_stream();
        }
    }

    /// Closes `sink` if it is still input `id`'s stream (a stream that
    /// ended after another one replaced it leaves the new one alone).
    pub fn close_stream_if(&self, id: &str, sink: &Arc<LiveSink>) {
        if let Some(active) = self.lock().as_mut().filter(|a| a.info.id == id)
            && active.stream.as_ref().is_some_and(|(_, current)| Arc::ptr_eq(current, sink))
        {
            active.close_stream();
        }
        sink.close();
    }

    /// The track input `id` plays. Its `file` should come from
    /// [`Song::external_file`].
    pub fn now_playing(&self, id: &str, mut song: Song) {
        if !song.is_external() {
            warn!("{id}: track file {:?} is not an external one, marking it", song.file);
            song.file = Song::external_file(id, &song.file);
        }
        let mut guard = self.lock();
        let Some(active) = guard.as_mut().filter(|a| a.info.id == id) else {
            let mut pending = self.pending();
            let entry = pending.entry(id.to_string()).or_default();
            entry.song = Some(song);
            entry.progress = None;
            return;
        };
        active.info.song = Some(song.clone());
        active.info.progress = None;
        self.send(StateChangeEvent::CurrentSongEvent(song));
    }

    pub fn set_state(&self, id: &str, state: PlayerState) {
        let mut guard = self.lock();
        let Some(active) = guard.as_mut().filter(|a| a.info.id == id) else {
            self.pending().entry(id.to_string()).or_default().state = Some(state);
            return;
        };
        if active.info.state == state {
            return;
        }
        active.info.state = state.clone();
        self.send(StateChangeEvent::PlaybackStateEvent(state));
    }

    pub fn set_progress(&self, id: &str, progress: SongProgress) {
        let mut guard = self.lock();
        let Some(active) = guard.as_mut().filter(|a| a.info.id == id) else {
            self.pending().entry(id.to_string()).or_default().progress = Some(progress);
            return;
        };
        active.info.progress = Some(progress.clone());
        self.send(StateChangeEvent::SongTimeEvent(progress));
    }

    /// The input in charge, if any.
    #[must_use]
    pub fn in_charge(&self) -> Option<InChargeInfo> {
        self.lock().as_ref().map(|a| a.info.clone())
    }

    /// Sends `control` to the input in charge. `false` when there is none.
    pub fn control(&self, control: InputControl) -> bool {
        let controller = self.lock().as_ref().map(|a| a.controller.clone());
        controller.is_some_and(|c| {
            c.control(control);
            true
        })
    }

    /// Seeks the input in charge by `offset_secs` from its last reported
    /// position. `false` when there is none or its position is unknown.
    pub fn seek_relative(&self, offset_secs: i64) -> bool {
        let Some(progress) = self.in_charge().and_then(|i| i.progress) else {
            return false;
        };
        let current = i64::try_from(progress.current_time.as_secs()).unwrap_or(i64::MAX);
        let mut target = Duration::from_secs(u64::try_from(current.saturating_add(offset_secs).max(0)).unwrap_or(0));
        if !progress.total_time.is_zero() {
            target = target.min(progress.total_time);
        }
        self.control(InputControl::Seek(target))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[derive(Default)]
    struct FakeLocal {
        paused: AtomicUsize,
        ended: AtomicUsize,
    }

    impl LocalPlayer for FakeLocal {
        fn pause_for_external(&self) {
            self.paused.fetch_add(1, Ordering::SeqCst);
        }
        fn end_external(&self) {
            self.ended.fetch_add(1, Ordering::SeqCst);
        }
        fn local_source(&self) -> (PlaybackSource, Option<Song>) {
            (
                PlaybackSource::Queue,
                Some(Song {
                    file: "queue.flac".into(),
                    ..Song::default()
                }),
            )
        }
        fn start_live_sink(&self, _: StreamFormat, _: &str) -> anyhow::Result<LiveSink> {
            anyhow::bail!("no audio in tests")
        }
    }

    #[derive(Default)]
    struct Recorder(Mutex<Vec<InputControl>>);

    impl InputController for Recorder {
        fn control(&self, control: InputControl) {
            self.0.lock().unwrap().push(control);
        }
    }

    impl Recorder {
        fn take(&self) -> Vec<InputControl> {
            std::mem::take(&mut *self.0.lock().unwrap())
        }
    }

    struct Setup {
        local: Arc<FakeLocal>,
        follower: Arc<AtomicBool>,
        inputs: Arc<ExternalInputs>,
        events: tokio::sync::broadcast::Receiver<StateChangeEvent>,
    }

    fn setup() -> Setup {
        let local = Arc::new(FakeLocal::default());
        let follower = Arc::new(AtomicBool::new(false));
        let (tx, events) = tokio::sync::broadcast::channel(64);
        let inputs = ExternalInputs::with_local(local.clone(), follower.clone(), tx);
        Setup {
            local,
            follower,
            inputs,
            events,
        }
    }

    fn drain(rx: &mut tokio::sync::broadcast::Receiver<StateChangeEvent>) -> Vec<StateChangeEvent> {
        std::iter::from_fn(|| rx.try_recv().ok()).collect()
    }

    fn song(file: &str) -> Song {
        Song {
            title: Some("t".into()),
            file: file.into(),
            ..Song::default()
        }
    }

    #[test]
    fn activate_pauses_local_and_announces_the_source() {
        let mut s = setup();
        let spotify = Arc::new(Recorder::default());
        s.inputs.activate("spotify", "Spotify", spotify.clone()).unwrap();
        assert_eq!(s.local.paused.load(Ordering::SeqCst), 1);
        let events = drain(&mut s.events);
        assert!(events.contains(&StateChangeEvent::PlaybackSourceEvent(PlaybackSource::External {
            id: "spotify".into(),
            name: "Spotify".into()
        })));
        // Again: no second pause, no events.
        s.inputs.activate("spotify", "Spotify", spotify).unwrap();
        assert_eq!(s.local.paused.load(Ordering::SeqCst), 1);
        assert_eq!(drain(&mut s.events), vec![]);
    }

    #[test]
    fn follower_refuses_inputs() {
        let s = setup();
        s.follower.store(true, Ordering::SeqCst);
        let err = s.inputs.activate("spotify", "Spotify", Arc::new(Recorder::default())).unwrap_err();
        assert_eq!(err, InputError::FollowerActive);
        assert!(s.inputs.in_charge().is_none());
        assert_eq!(s.local.paused.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn local_playback_makes_the_input_yield() {
        let mut s = setup();
        let spotify = Arc::new(Recorder::default());
        s.inputs.activate("spotify", "Spotify", spotify.clone()).unwrap();
        drain(&mut s.events);
        s.inputs.yield_active();
        assert_eq!(spotify.take(), vec![InputControl::Yield]);
        assert!(s.inputs.in_charge().is_none());
        assert_eq!(s.local.ended.load(Ordering::SeqCst), 1);
        let events = drain(&mut s.events);
        assert!(events.contains(&StateChangeEvent::PlaybackSourceEvent(PlaybackSource::Queue)));
        assert!(events.contains(&StateChangeEvent::CurrentSongEvent(song_file("queue.flac"))));
        // Nothing in charge: yielding again does nothing.
        s.inputs.yield_active();
        assert_eq!(s.local.ended.load(Ordering::SeqCst), 1);
    }

    fn song_file(file: &str) -> Song {
        Song {
            file: file.into(),
            ..Song::default()
        }
    }

    #[test]
    fn another_input_takes_over_without_resuming_local() {
        let s = setup();
        let spotify = Arc::new(Recorder::default());
        s.inputs.activate("spotify", "Spotify", spotify.clone()).unwrap();
        s.inputs.activate("airplay", "AirPlay", Arc::new(Recorder::default())).unwrap();
        assert_eq!(spotify.take(), vec![InputControl::Yield]);
        assert_eq!(s.inputs.in_charge().unwrap().id, "airplay");
        assert_eq!(s.local.paused.load(Ordering::SeqCst), 1);
        assert_eq!(s.local.ended.load(Ordering::SeqCst), 0);
        // The old input's late updates and release do not touch the new one.
        s.inputs.now_playing("spotify", song("external:spotify:x"));
        s.inputs.release("spotify");
        assert_eq!(s.inputs.in_charge().unwrap().id, "airplay");
        assert!(s.inputs.in_charge().unwrap().song.is_none());
    }

    #[test]
    fn reports_before_taking_charge_are_shown_on_activation() {
        let mut s = setup();
        s.inputs.now_playing("spotify", song("spotify:track:1"));
        s.inputs.set_state("spotify", PlayerState::PLAYING);
        assert!(drain(&mut s.events).is_empty(), "nothing shown while not in charge");
        s.inputs.activate("spotify", "Spotify", Arc::new(Recorder::default())).unwrap();
        let info = s.inputs.in_charge().unwrap();
        assert_eq!(info.state, PlayerState::PLAYING);
        assert_eq!(info.song.as_ref().map(|s| s.file.as_str()), Some("external:spotify:spotify:track:1"));
        let events = drain(&mut s.events);
        assert!(events.contains(&StateChangeEvent::CurrentSongEvent(info.song.unwrap())));
        assert_eq!(events.last(), Some(&StateChangeEvent::PlaybackStateEvent(PlayerState::PLAYING)));
        // Released: forgotten.
        s.inputs.release("spotify");
        s.inputs.activate("spotify", "Spotify", Arc::new(Recorder::default())).unwrap();
        assert!(s.inputs.in_charge().unwrap().song.is_none());
    }

    #[test]
    fn resuming_after_a_yield_shows_the_track_again() {
        let mut s = setup();
        s.inputs.activate("spotify", "Spotify", Arc::new(Recorder::default())).unwrap();
        s.inputs.now_playing("spotify", song("spotify:track:1"));
        s.inputs.set_state("spotify", PlayerState::PLAYING);
        // Back to queue: local playback takes the output.
        s.inputs.yield_active();
        drain(&mut s.events);
        // Play in the app: the same track resumes, not announced again.
        s.inputs.activate("spotify", "Spotify", Arc::new(Recorder::default())).unwrap();
        let info = s.inputs.in_charge().unwrap();
        let shown = info.song.expect("the track from before the yield");
        assert_eq!(shown.file, "external:spotify:spotify:track:1");
        assert_eq!(info.state, PlayerState::PAUSED);
        assert!(drain(&mut s.events).contains(&StateChangeEvent::CurrentSongEvent(shown)));
        s.inputs.set_state("spotify", PlayerState::PLAYING);
        assert_eq!(s.inputs.in_charge().unwrap().state, PlayerState::PLAYING);
    }

    #[test]
    fn release_restores_local_without_yield() {
        let s = setup();
        let spotify = Arc::new(Recorder::default());
        s.inputs.activate("spotify", "Spotify", spotify.clone()).unwrap();
        s.inputs.release("spotify");
        assert_eq!(spotify.take(), vec![]);
        assert!(s.inputs.in_charge().is_none());
        assert_eq!(s.local.ended.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn controls_and_reports_reach_the_right_place() {
        let mut s = setup();
        assert!(!s.inputs.control(InputControl::Pause));
        let spotify = Arc::new(Recorder::default());
        s.inputs.activate("spotify", "Spotify", spotify.clone()).unwrap();
        drain(&mut s.events);

        s.inputs.now_playing("spotify", song("spotify:track:1"));
        s.inputs.set_state("spotify", PlayerState::PLAYING);
        s.inputs.set_state("spotify", PlayerState::PLAYING);
        let progress = SongProgress {
            total_time: Duration::from_secs(200),
            current_time: Duration::from_secs(195),
        };
        s.inputs.set_progress("spotify", progress.clone());
        let events = drain(&mut s.events);
        let expected = song(&Song::external_file("spotify", "spotify:track:1"));
        assert_eq!(
            events,
            vec![
                StateChangeEvent::CurrentSongEvent(expected.clone()),
                StateChangeEvent::PlaybackStateEvent(PlayerState::PLAYING),
                StateChangeEvent::SongTimeEvent(progress),
            ]
        );
        assert_eq!(s.inputs.in_charge().unwrap().song, Some(expected));

        assert!(s.inputs.control(InputControl::Next));
        assert!(s.inputs.seek_relative(10));
        assert!(s.inputs.seek_relative(-300));
        assert_eq!(
            spotify.take(),
            vec![
                InputControl::Next,
                InputControl::Seek(Duration::from_secs(200)),
                InputControl::Seek(Duration::ZERO)
            ]
        );
    }

    #[test]
    fn streams_need_charge_and_report_output_errors() {
        let s = setup();
        let format = StreamFormat {
            rate: 44_100,
            channels: 2,
            mode: ClockMode::Paced,
        };
        assert_eq!(s.inputs.open_stream("spotify", format).err(), Some(InputError::NotInCharge));
        s.inputs.activate("spotify", "Spotify", Arc::new(Recorder::default())).unwrap();
        assert!(matches!(s.inputs.open_stream("spotify", format), Err(InputError::Output(_))));
        assert_eq!(s.inputs.open_stream("other", format).err(), Some(InputError::NotInCharge));
    }
}
