//! The Bluetooth input service (Linux with the `bluetooth` feature).
//!
//! Wires [`bluetooth::BluetoothService`] to the rest of the server. A phone
//! that plays becomes the external input in charge ([`ExternalInputs`]):
//! local playback pauses, the phone's audio plays through a realtime
//! [`LiveSink`] on the player's output (resampling, EQ, VU, software
//! volume), and the web UI shows "Playing from" the phone with its track,
//! status and position (reported over AVRCP). Play, pause, next and
//! previous go to the phone. The phone's codec is shown as the player's
//! format.
//!
//! Volume is shared both ways while the phone is in charge
//! ([`VolumeSync`]). With AVRCP absolute volume the phone sends full-level
//! audio and leaves the volume to the receiver. Its volume changes set
//! `RSPlayer`'s volume (whatever the volume control: software, ALSA mixer,
//! ...), and `RSPlayer`'s volume changes (web UI, IR remote) move the
//! phone's slider. When the phone takes over, it gets `RSPlayer`'s volume.
//! A phone that only connects does not change it.
//!
//! When local playback starts, the phone yields: it is paused and its audio
//! is dropped until it plays again (a Pixel 10 Pro keeps streaming silence
//! for a while after a pause, which would otherwise keep the device busy).
//! A phone that ignores the pause and still plays takes over again once
//! local playback has stopped.
//!
//! A phone also streams when its player does not play: a Pixel 10 Pro sends
//! system sounds this way, and streams for a moment when Bluetooth connects
//! or is switched off. Such a stream does not stop local playback. It takes
//! over only once the phone's player reports playing.
//!
//! While this room plays as a multiroom follower, the leader owns the
//! output: a phone that streams is paused, its audio is dropped and the UI
//! gets a notification. A room that joins a group makes the phone yield.
//! Once it leaves the group, a phone that still plays takes over again.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use api_models::player::Song;
use api_models::settings::BluetoothSettings;
use api_models::state::{BluetoothState, PlayerInfo, PlayerState, SongProgress, StateChangeEvent};
use bluetooth::presence::{Bluez, BluezState, BluezWatch, Change};
use bluetooth::{
    BluetoothConfig, BluetoothEvent, BluetoothService, CHANNELS, CodecInfo, CodecKind, PcmSink, PcmSinkFactory, PlayStatus,
    RemoteCommand, SinkStatus, StreamFormat, TrackInfo,
};
use log::{debug, info, warn};
use playback::rsp::external_input::{self, ExternalInputs, InputControl, InputController, InputError};
use playback::rsp::live_sink::{ClockMode, JITTER_MS, LiveSink};
use playback::rsp::player_service::PlayerService;
use tokio::sync::{broadcast, mpsc};

use super::ServerParts;
use crate::volume_sync::VolumeSync;

/// The phone's id as an external input.
const INPUT_ID: &str = "bluetooth";

/// Shown when seeking while a phone plays: AVRCP has no "seek to".
const SEEK_ERROR: &str = "Seeking is not available while a phone plays over Bluetooth.";

/// Shown when a phone streams to a room that plays as a multiroom follower.
const GROUPED_NOTICE: &str = "This room plays in a multiroom group. Leave the group to play from the phone.";

enum Command {
    Control(RemoteCommand),
    /// Set the phone's volume (AVRCP, 0 to 127).
    SetVolume(u8),
    /// Send the Bluetooth state to the UI.
    SendState,
    /// Accept new phones for this many seconds.
    OpenPairing(u32),
    ClosePairing,
}

/// Shared between the handle, the event loop, the controller and the
/// sinks.
struct State {
    /// A phone's stream is running (`StreamStarted` until `StreamStopped`).
    streaming: AtomicBool,
    /// The phone yielded (to local playback or a multiroom group) or was
    /// refused: it takes over again only once it plays again, or once
    /// local playback has stopped while it still plays.
    suspended: AtomicBool,
    /// What the UI shows about Bluetooth.
    view: Mutex<View>,
    changes_tx: broadcast::Sender<StateChangeEvent>,
    inputs: Arc<ExternalInputs>,
    player: Arc<PlayerService>,
    /// This room plays as a multiroom follower.
    multiroom_follower: Arc<AtomicBool>,
    commands: mpsc::Sender<Command>,
}

/// The phone's connection, track and status, as last reported.
#[derive(Default)]
struct View {
    ready: bool,
    /// The adapter's Bluetooth name.
    name: Option<String>,
    device: Option<String>,
    codec: Option<CodecInfo>,
    pairing_until: Option<std::time::Instant>,
    /// Why the service does not run.
    problem: Option<String>,
    /// The phone's player status. `None` until it reports one.
    status: Option<PlayerState>,
    /// Length of the phone's current track.
    duration: Option<Duration>,
    dropouts: DropoutWatch,
}

impl State {
    /// This room plays what a multiroom leader streams.
    fn grouped(&self) -> bool {
        self.multiroom_follower.load(Ordering::SeqCst)
    }

    /// The phone is the input in charge. Also while it is paused and no
    /// longer streams.
    fn in_charge(&self) -> bool {
        self.inputs.in_charge().is_some_and(|input| input.id == INPUT_ID)
    }

    fn send(&self, event: StateChangeEvent) {
        let _ = self.changes_tx.send(event);
    }

    /// Something else plays: local playback, or another external input
    /// (a receiver plugin) in charge and playing.
    fn other_plays(&self) -> bool {
        match self.inputs.in_charge() {
            Some(input) if input.id == INPUT_ID => false,
            Some(input) => input.state == PlayerState::PLAYING,
            None => self.player.get_player_state() == PlayerState::PLAYING,
        }
    }

    fn command(&self, command: Command) {
        if self.commands.try_send(command).is_err() {
            warn!("Bluetooth: command dropped (service busy or stopped)");
        }
    }

    fn bluetooth_state(&self, view: &View) -> BluetoothState {
        let now = std::time::Instant::now();
        BluetoothState {
            ready: view.ready,
            device: view.device.clone(),
            codec: view.codec.as_ref().map(|c| c.description.clone()),
            active: self.streaming.load(Ordering::SeqCst) && self.in_charge(),
            pairing_secs: view
                .pairing_until
                .filter(|until| *until > now)
                .map(|until| u32::try_from(until.duration_since(now).as_secs()).unwrap_or(u32::MAX)),
            name: view.name.clone(),
            problem: view.problem.clone(),
        }
    }

    fn send_state(&self, view: &View) {
        self.send(StateChangeEvent::BluetoothStateEvent(self.bluetooth_state(view)));
    }

    /// The phone takes charge of the output. Returns whether it did: a
    /// multiroom follower refuses it, and the phone is paused then.
    fn take_over(&self, view: &View, controller: &Arc<dyn InputController>) -> bool {
        let name = view.device.clone().unwrap_or_else(|| "Bluetooth".to_string());
        match self.inputs.activate(INPUT_ID, &name, controller.clone()) {
            Ok(()) => {
                self.suspended.store(false, Ordering::SeqCst);
                if let Some(codec) = &view.codec {
                    self.send(StateChangeEvent::PlayerInfoEvent(player_info(codec)));
                }
                true
            }
            Err(e) => {
                self.suspended.store(true, Ordering::SeqCst);
                self.command(Command::Control(RemoteCommand::Pause));
                if e == InputError::FollowerActive {
                    info!("Bluetooth: {name} streams, but this room plays in a multiroom group");
                    self.send(StateChangeEvent::NotificationError(GROUPED_NOTICE.to_string()));
                } else {
                    warn!("Bluetooth: {name} cannot take the output: {e}");
                }
                false
            }
        }
    }
}

fn player_info(codec: &CodecInfo) -> PlayerInfo {
    PlayerInfo {
        audio_format_rate: Some(codec.format.sample_rate),
        audio_format_bit: Some(if codec.kind == CodecKind::AptxHd { 24 } else { 16 }),
        audio_format_channels: Some(usize::from(CHANNELS)),
        codec: Some(format!("{} (Bluetooth)", codec.kind.name())),
        ..PlayerInfo::default()
    }
}

/// The phone's track as an `RSPlayer` song, an external input's. Not
/// scrobbled, liked or counted.
fn song(device: &str, track: &TrackInfo) -> Song {
    Song {
        title: track.title.clone(),
        artist: track.artist.clone(),
        album: track.album.clone(),
        genre: track.genre.clone(),
        track: track.track_number.map(|n| n.to_string()),
        time: track.duration,
        file: Song::external_file(INPUT_ID, &track_key(device, track)),
        ..Song::default()
    }
}

/// A name for the phone's track, different for each track: the sleep
/// timer's "end of track" waits for the file name to change. Only artist
/// and title, because a phone may send the album or the duration of the
/// same track a moment later, which must not count as a new track.
fn track_key(device: &str, track: &TrackInfo) -> String {
    if track.artist.is_none() && track.title.is_none() {
        return device.to_string();
    }
    format!(
        "{device}/{}/{}",
        track.artist.as_deref().unwrap_or_default(),
        track.title.as_deref().unwrap_or_default()
    )
}

fn player_state(status: &PlayStatus) -> PlayerState {
    match status {
        PlayStatus::Playing | PlayStatus::ForwardSeek | PlayStatus::ReverseSeek => PlayerState::PLAYING,
        PlayStatus::Paused => PlayerState::PAUSED,
        PlayStatus::Stopped => PlayerState::STOPPED,
        PlayStatus::Error(e) => PlayerState::ERROR(e.clone()),
    }
}

/// AVRCP volume (0 to 127) to percent of the player's range, and back.
fn to_percent(volume: u8) -> u8 {
    bluetooth::volume::to_range(volume, 0, 100)
}

fn from_percent(percent: u8) -> u8 {
    bluetooth::volume::from_range(percent, 0, 100)
}

/// The phone as the input in charge. Does not block: commands go to the
/// event loop.
struct PhoneController {
    state: Arc<State>,
}

impl InputController for PhoneController {
    fn control(&self, control: InputControl) {
        let state = &self.state;
        match control {
            InputControl::Play => state.command(Command::Control(RemoteCommand::Play)),
            InputControl::Pause => state.command(Command::Control(RemoteCommand::Pause)),
            InputControl::Next => state.command(Command::Control(RemoteCommand::Next)),
            InputControl::Prev => state.command(Command::Control(RemoteCommand::Previous)),
            InputControl::Seek(_) => state.send(StateChangeEvent::NotificationError(SEEK_ERROR.to_string())),
            InputControl::Volume(percent) => state.command(Command::SetVolume(from_percent(percent))),
            // Something else took the output, which is closed already:
            // pause the phone, so it shows that it does not play here, and
            // drop its audio. Called with the arbiter's lock held, so the
            // state goes out from the event loop.
            InputControl::Yield => {
                info!("Bluetooth: the phone yields the output, pausing it");
                state.suspended.store(true, Ordering::SeqCst);
                state.command(Command::Control(RemoteCommand::Pause));
                state.command(Command::SendState);
            }
        }
    }
}

/// Handle for the command handlers. Cheap to clone.
#[derive(Clone)]
pub struct Handle {
    state: Arc<State>,
}

impl Handle {
    /// The Bluetooth state for the UI.
    pub fn state(&self) -> BluetoothState {
        self.state.bluetooth_state(&self.state.view.lock().expect("lock poisoned"))
    }

    /// The phone's audio format, while it is in charge.
    pub fn player_info(&self) -> Option<PlayerInfo> {
        if !self.state.in_charge() {
            return None;
        }
        self.state.view.lock().expect("lock poisoned").codec.as_ref().map(player_info)
    }

    /// Accept new phones for `seconds`, or stop accepting them (`None`).
    pub fn set_pairing(&self, seconds: Option<u32>) {
        self.state.command(seconds.map_or(Command::ClosePairing, Command::OpenPairing));
    }
}

/// Starts the service and handles its events. Spawn it as a task.
pub struct Runner {
    settings: BluetoothSettings,
    state: Arc<State>,
    commands_rx: mpsc::Receiver<Command>,
}

pub fn prepare(settings: BluetoothSettings, server: ServerParts) -> (Handle, Runner) {
    let (commands_tx, commands_rx) = mpsc::channel(16);
    let state = Arc::new(State {
        streaming: AtomicBool::new(false),
        suspended: AtomicBool::new(false),
        view: Mutex::new(View::default()),
        changes_tx: server.changes_tx,
        inputs: server.external_inputs,
        player: server.player_service,
        multiroom_follower: server.multiroom_follower_active,
        commands: commands_tx,
    });
    (Handle { state: state.clone() }, Runner {
        settings,
        state,
        commands_rx,
    })
}

impl Runner {
    /// Runs until `stop` fires. Waits for `BlueZ` and the adapter, starts the
    /// service, and starts it again after `BlueZ` restarted or the adapter
    /// came back. A problem (no `BlueZ`, no adapter, a failed start) is
    /// logged and shown once, and never stops the server or local playback.
    /// On `stop` the service unregisters from `BlueZ` and restores the
    /// adapter's settings.
    pub async fn run(self, volume: Option<Arc<VolumeSync>>, mut stop: tokio::sync::oneshot::Receiver<()>) {
        let Self {
            settings,
            state,
            commands_rx,
        } = self;
        let state_changes_rx = state.changes_tx.subscribe();
        let controller: Arc<dyn InputController> = Arc::new(PhoneController { state: state.clone() });
        let factory = Arc::new(SinkFactory {
            inputs: state.inputs.clone(),
            output_delay: Duration::from_millis(u64::from(settings.output_delay_ms)),
        });
        let bluez = match Bluez::connect().await {
            Ok(bluez) => bluez,
            Err(e) => {
                report_problem(&state, &format!("{e:#}"));
                return;
            }
        };
        let mut ctx = Context {
            settings,
            state,
            controller,
            volume,
            commands_rx,
            state_changes_rx,
            bluez,
            problem: None,
        };
        // Since when BlueZ runs without the adapter.
        let mut no_adapter_since: Option<tokio::time::Instant> = None;
        loop {
            let watch = match ctx.bluez.watch().await {
                Ok(watch) => watch,
                Err(e) => {
                    ctx.report(format!("{e:#}"));
                    return;
                }
            };
            let bluez_state = ctx.bluez.state(&ctx.settings.adapter).await;
            no_adapter_since = (bluez_state == BluezState::NoAdapter)
                .then(|| no_adapter_since.unwrap_or_else(tokio::time::Instant::now));
            let started = match bluez_state {
                BluezState::Ready => {
                    let (events_tx, events_rx) = broadcast::channel(64);
                    BluetoothService::start(service_config(&ctx.settings), factory.clone(), events_tx)
                        .await
                        .map(|service| (service, events_rx))
                        .map_err(|e| format!("{e:#}"))
                }
                not_ready => Err(not_ready_message(not_ready, &ctx.settings.adapter)),
            };
            let outcome = match started {
                Ok((service, events_rx)) => {
                    ctx.problem = None;
                    // The `Ready` event sends the state without it.
                    ctx.state.view.lock().expect("lock poisoned").problem = None;
                    let outcome = serve(&mut ctx, &service, events_rx, watch, &mut stop).await;
                    service.shutdown().await;
                    forget_phone(&ctx.state);
                    outcome
                }
                Err(problem) => {
                    let now = tokio::time::Instant::now();
                    let grace = no_adapter_since.and_then(|since| adapter_grace_left(now - since));
                    if grace.is_none() {
                        ctx.report(problem);
                    }
                    // Waiting for the adapter: any new object may be it. With
                    // the adapter there, the cause is elsewhere, and objects
                    // come and go with every phone a scan finds.
                    let on_objects = bluez_state != BluezState::Ready;
                    let until = now + grace.unwrap_or(RETRY_INTERVAL);
                    ctx.wait_for_bluez(watch, on_objects, until, &mut stop).await
                }
            };
            if outcome == Outcome::Stop {
                return;
            }
        }
    }
}

/// The system D-Bus connection closed (the D-Bus daemon restarted). The
/// runner does not connect again.
const BUS_CLOSED: &str = "the connection to the system D-Bus closed, restart RSPlayer to use Bluetooth input again";

/// How often a start that failed while `BlueZ` had the adapter is tried
/// again. Some causes come and go without a signal (an adapter blocked by
/// rfkill, another A2DP sink).
const RETRY_INTERVAL: Duration = Duration::from_secs(60);

/// How long `BlueZ` may run without the adapter before that is reported.
/// A starting `bluetoothd` is on D-Bus about a second before its adapter.
const ADAPTER_GRACE: Duration = Duration::from_secs(5);

/// What is left of [`ADAPTER_GRACE`] after `BlueZ` ran `missing_for`
/// without the adapter.
fn adapter_grace_left(missing_for: Duration) -> Option<Duration> {
    ADAPTER_GRACE.checked_sub(missing_for).filter(|left| !left.is_zero())
}

/// How long [`serve`] waits for a signal before it waits again.
const QUIET_WATCH: Duration = Duration::from_secs(3600);

/// How a running or waiting service ended.
#[derive(PartialEq, Eq)]
enum Outcome {
    /// The server stops, or the system D-Bus is gone.
    Stop,
    /// `BlueZ` or the adapter changed: start again.
    Restart,
}

/// What the runner keeps across service starts.
struct Context {
    settings: BluetoothSettings,
    state: Arc<State>,
    controller: Arc<dyn InputController>,
    volume: Option<Arc<VolumeSync>>,
    commands_rx: mpsc::Receiver<Command>,
    state_changes_rx: broadcast::Receiver<StateChangeEvent>,
    bluez: Bluez,
    /// Why Bluetooth input does not run, as last reported.
    problem: Option<String>,
}

impl Context {
    /// Log and show `problem`, unless it is the one shown last.
    fn report(&mut self, problem: String) {
        if self.problem.as_ref() == Some(&problem) {
            debug!("Bluetooth input still not running: {problem}");
            return;
        }
        report_problem(&self.state, &problem);
        self.problem = Some(problem);
    }

    /// Wait until `BlueZ` restarts, its objects change (if `on_objects`), or
    /// until `retry`. Commands meanwhile are answered with the problem.
    async fn wait_for_bluez(
        &mut self,
        mut watch: BluezWatch,
        on_objects: bool,
        retry: tokio::time::Instant,
        stop: &mut tokio::sync::oneshot::Receiver<()>,
    ) -> Outcome {
        loop {
            tokio::select! {
                _ = &mut *stop => return Outcome::Stop,
                change = watch.changed(retry.saturating_duration_since(tokio::time::Instant::now())) => match change {
                    Change::Closed => {
                        self.report(BUS_CLOSED.to_string());
                        return Outcome::Stop;
                    }
                    Change::Objects if !on_objects => {}
                    Change::Restarted | Change::Objects | Change::Timeout => return Outcome::Restart,
                    // Switched on again, for example after an rfkill block:
                    // no need to wait for the retry.
                    Change::Adapter => if self.bluez.powered(&self.settings.adapter).await == Some(true) {
                        return Outcome::Restart;
                    },
                },
                Some(command) = self.commands_rx.recv() => {
                    if matches!(command, Command::OpenPairing(_)) {
                        let problem = self.problem.as_deref().unwrap_or("not running");
                        self.state.send(StateChangeEvent::NotificationError(format!("Bluetooth pairing: {problem}")));
                    }
                }
            }
        }
    }

    /// After an event or a check that may have put the phone in charge: if
    /// it just took over, it gets `RSPlayer`'s volume.
    fn volume_after(&self, was_in_charge: bool) {
        if let Some(volume) = &self.volume {
            volume.activated(&self.state.inputs, INPUT_ID, was_in_charge);
        }
    }
}

/// Log the problem, show it as a notification, and in the settings until
/// the service runs.
fn report_problem(state: &State, problem: &str) {
    warn!("Bluetooth input not running: {problem}");
    state.send(StateChangeEvent::NotificationError(format!("Bluetooth input: {problem}")));
    let mut view = state.view.lock().expect("lock poisoned");
    view.problem = Some(problem.to_string());
    state.send_state(&view);
}

fn not_ready_message(state: BluezState, adapter: &str) -> String {
    match state {
        BluezState::NotRunning { installed: false } => "BlueZ is not installed (package bluez)".to_string(),
        BluezState::NotRunning { installed: true } => "BlueZ (bluetoothd) does not run, start the bluetooth service".to_string(),
        BluezState::NoAdapter => format!("no Bluetooth adapter {adapter}, waiting for it"),
        BluezState::Ready => String::new(),
    }
}

/// Handle the service's events and the server's changes until `stop`
/// fires or `BlueZ` changes.
#[allow(clippy::too_many_lines)]
async fn serve(
    ctx: &mut Context,
    service: &BluetoothService,
    mut events_rx: broadcast::Receiver<BluetoothEvent>,
    mut watch: BluezWatch,
    stop: &mut tokio::sync::oneshot::Receiver<()>,
) -> Outcome {
    // When to check whether a phone that ignored the pause should take
    // over again, after local playback stopped.
    let mut take_over_check: Option<tokio::time::Instant> = None;
    // When to show local playback again after the phone's transport
    // closed, unless the phone connects again first (codec switch).
    let mut release_check: Option<tokio::time::Instant> = None;
    // When the pairing window ends, to update the UI.
    let mut pairing_end: Option<tokio::time::Instant> = None;
    open_first_pairing(service, &ctx.settings).await;
    loop {
        tokio::select! {
            _ = &mut *stop => break Outcome::Stop,
            event = events_rx.recv() => match event {
                Ok(event) => {
                    match event {
                        BluetoothEvent::TransportClosed { .. } => release_check = Some(tokio::time::Instant::now() + RELEASE_DELAY),
                        BluetoothEvent::Connected { .. } => release_check = None,
                        BluetoothEvent::PairingWindow { seconds } => {
                            pairing_end = (seconds > 0).then(|| tokio::time::Instant::now() + Duration::from_secs(u64::from(seconds)));
                        }
                        _ => {}
                    }
                    // A phone paired or connected: the pairing window has
                    // served its purpose. A phone that paired before and
                    // pairs again only shows up as connecting, because
                    // BlueZ still trusts it.
                    let phone_arrived = matches!(event, BluetoothEvent::DeviceTrusted { .. } | BluetoothEvent::Connected { .. });
                    let was_in_charge = ctx.state.in_charge();
                    on_event(event, &ctx.state, &ctx.controller, ctx.volume.as_deref());
                    if phone_arrived {
                        on_command(Command::ClosePairing, service, &ctx.state).await;
                    }
                    // The phone takes over at RSPlayer's volume.
                    ctx.volume_after(was_in_charge);
                }
                Err(broadcast::error::RecvError::Lagged(n)) => warn!("Bluetooth: {n} events dropped"),
                Err(broadcast::error::RecvError::Closed) => break Outcome::Restart,
            },
            change = ctx.state_changes_rx.recv() => match change {
                // Local playback may have stopped, or the room left its
                // group: a phone that still plays may take over. Check a
                // little later: between two songs local playback stops
                // for a moment too.
                Ok(StateChangeEvent::MultiroomGroupEvent(_) | StateChangeEvent::PlaybackStateEvent(_))
                    if ctx.state.suspended.load(Ordering::SeqCst) =>
                {
                    take_over_check = Some(tokio::time::Instant::now() + TAKE_OVER_DELAY);
                }
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => break Outcome::Stop,
            },
            () = tokio::time::sleep_until(release_check.unwrap_or_else(tokio::time::Instant::now)), if release_check.is_some() => {
                release_check = None;
                release(&ctx.state);
            }
            () = tokio::time::sleep_until(pairing_end.unwrap_or_else(tokio::time::Instant::now)), if pairing_end.is_some() => {
                pairing_end = None;
                ctx.state.send_state(&ctx.state.view.lock().expect("lock poisoned"));
            }
            () = tokio::time::sleep_until(take_over_check.unwrap_or_else(tokio::time::Instant::now)), if take_over_check.is_some() => {
                take_over_check = None;
                let was_in_charge = ctx.state.in_charge();
                take_over_if_still_playing(&ctx.state, &ctx.controller);
                ctx.volume_after(was_in_charge);
            }
            Some(command) = ctx.commands_rx.recv() => on_command(command, service, &ctx.state).await,
            change = watch.changed(QUIET_WATCH) => match change {
                Change::Restarted => {
                    info!("Bluetooth: BlueZ restarted, registering again");
                    break Outcome::Restart;
                }
                Change::Objects if ctx.bluez.state(&ctx.settings.adapter).await != BluezState::Ready => {
                    info!("Bluetooth: adapter {} is gone", ctx.settings.adapter);
                    break Outcome::Restart;
                }
                // Switched off (blocked by rfkill, or by another program),
                // the registration stays. BlueZ switches the adapter on
                // again once it may, and phones can connect again.
                Change::Adapter => match ctx.bluez.powered(&ctx.settings.adapter).await {
                    Some(false) => {
                        // Not ready: the settings show the problem then.
                        ctx.state.view.lock().expect("lock poisoned").ready = false;
                        ctx.report(format!("adapter {} is off (switched off, or blocked: see rfkill list)", ctx.settings.adapter));
                    }
                    Some(true) if ctx.problem.is_some() => {
                        info!("Bluetooth: adapter {} is on again", ctx.settings.adapter);
                        ctx.problem = None;
                        let mut view = ctx.state.view.lock().expect("lock poisoned");
                        view.problem = None;
                        view.ready = true;
                        ctx.state.send_state(&view);
                    }
                    _ => {}
                },
                Change::Objects | Change::Timeout => {}
                Change::Closed => {
                    ctx.report(BUS_CLOSED.to_string());
                    break Outcome::Stop;
                }
            },
        }
    }
}

/// The service stopped (`BlueZ` restarted, the adapter is gone, or the
/// server stops), and with it the phone: local playback is shown again,
/// and "not ready" until the service runs again.
fn forget_phone(state: &State) {
    state.streaming.store(false, Ordering::SeqCst);
    {
        let mut view = state.view.lock().expect("lock poisoned");
        view.ready = false;
        view.device = None;
        view.codec = None;
        view.pairing_until = None;
    }
    release(state);
    state.send_state(&state.view.lock().expect("lock poisoned"));
}

/// A command for the phone, or for pairing.
async fn on_command(command: Command, service: &BluetoothService, state: &State) {
    match command {
        Command::Control(command) => {
            if let Err(e) = service.control(command).await {
                warn!("Bluetooth: {command:?} failed: {e:#}");
            }
        }
        Command::SetVolume(volume) => {
            if let Err(e) = service.set_volume(volume).await {
                debug!("Bluetooth: setting the phone's volume to {volume} failed: {e:#}");
            }
        }
        Command::SendState => state.send_state(&state.view.lock().expect("lock poisoned")),
        Command::OpenPairing(seconds) => {
            if let Err(e) = service.open_pairing(seconds).await {
                warn!("Bluetooth: opening the pairing window failed: {e:#}");
                state.send(StateChangeEvent::NotificationError(format!("Bluetooth pairing: {e}")));
            }
        }
        Command::ClosePairing => {
            if let Err(e) = service.close_pairing().await {
                warn!("Bluetooth: closing the pairing window failed: {e:#}");
            }
        }
    }
}

/// Without any paired device, accept new phones right away, so the first
/// phone can pair without a visit to the settings. Otherwise make sure the
/// adapter takes no new pairings, whatever it was set to before. Then a
/// window opens only from the settings page.
async fn open_first_pairing(service: &BluetoothService, settings: &BluetoothSettings) {
    let result = match service.paired_devices().await {
        Ok(0) => service.open_pairing(settings.pairing_window()).await,
        Ok(_) => service.close_pairing().await,
        Err(e) => {
            warn!("Bluetooth: could not list paired devices: {e:#}");
            service.close_pairing().await
        }
    };
    if let Err(e) = result {
        warn!("Bluetooth: setting up pairing failed: {e:#}");
    }
}

/// How long the phone stays in charge after its transport closed. A codec
/// switch connects again within this time, and the UI keeps showing the
/// phone's track.
const RELEASE_DELAY: Duration = Duration::from_secs(1);

/// The phone's transport closed and it did not connect again: local
/// playback is shown again, stopped.
fn release(state: &State) {
    // The phone is gone. Its last status must not count when it connects
    // again: a stream at connect would take over as if the phone still
    // played.
    state.view.lock().expect("lock poisoned").status = None;
    state.suspended.store(false, Ordering::SeqCst);
    state.inputs.release(INPUT_ID);
}

/// How long local playback must stay stopped before a phone that kept
/// playing takes over again.
const TAKE_OVER_DELAY: Duration = Duration::from_secs(2);

/// The phone yielded, but it ignored the pause and still streams as
/// playing. Once local playback (or the input that took over) has stopped
/// and the room is not in a group, the phone takes over again.
fn take_over_if_still_playing(state: &State, controller: &Arc<dyn InputController>) {
    let view = state.view.lock().expect("lock poisoned");
    let phone_playing = state.streaming.load(Ordering::SeqCst) && view.status == Some(PlayerState::PLAYING);
    if !state.suspended.load(Ordering::SeqCst)
        || !phone_playing
        || state.grouped()
        || state.other_plays()
    {
        return;
    }
    info!("Bluetooth: local playback stopped and the phone still plays, taking over the output");
    if state.take_over(&view, controller) {
        state.send_state(&view);
    }
}

// One match over the event kinds. The view stays locked throughout, so the
// UI gets each change's events in order.
#[allow(clippy::too_many_lines, clippy::significant_drop_tightening)]
fn on_event(event: BluetoothEvent, state: &State, controller: &Arc<dyn InputController>, volume: Option<&VolumeSync>) {
    let mut view = state.view.lock().expect("lock poisoned");
    match event {
        BluetoothEvent::Ready { adapter, name, codecs, .. } => {
            let names: Vec<_> = codecs.iter().map(|c| c.name()).collect();
            info!("Bluetooth input ready on {adapter}, codecs: {}", names.join(", "));
            view.ready = true;
            view.name = Some(name).filter(|n| !n.is_empty());
            state.send_state(&view);
        }
        BluetoothEvent::PairingWindow { seconds } => {
            if seconds > 0 {
                info!("Bluetooth: accepting new phones for {seconds} s");
            } else {
                info!("Bluetooth: no longer accepting new phones");
            }
            view.pairing_until = Some(std::time::Instant::now() + Duration::from_secs(u64::from(seconds)));
            state.send_state(&view);
        }
        BluetoothEvent::DeviceTrusted { device } => info!("Bluetooth: paired with {device}"),
        BluetoothEvent::Connected { device, codec } => {
            info!("Bluetooth: {device} connected, {}", codec.description);
            if state.in_charge() {
                state.send(StateChangeEvent::PlayerInfoEvent(player_info(&codec)));
            }
            view.device = Some(device);
            view.codec = Some(codec);
            // A new connection or codec: warn again if the phone leaves out
            // audio.
            view.dropouts = DropoutWatch::default();
            state.send_state(&view);
        }
        BluetoothEvent::StreamStarted { device } => {
            state.streaming.store(true, Ordering::SeqCst);
            view.dropouts.stream_started(std::time::Instant::now());
            view.device = Some(device.clone());
            // A stream while the phone's player does not play (a system
            // sound, or around connecting and disconnecting) leaves what
            // else plays alone. The phone takes over once its player plays.
            if view.status == Some(PlayerState::PLAYING) || !state.other_plays() {
                info!("Bluetooth: {device} started streaming");
                state.take_over(&view, controller);
            } else {
                info!("Bluetooth: {device} streams while its player does not play, local playback keeps the output");
                state.suspended.store(true, Ordering::SeqCst);
            }
            state.send_state(&view);
        }
        BluetoothEvent::StreamStopped { device } => {
            info!("Bluetooth: {device} stopped streaming");
            state.streaming.store(false, Ordering::SeqCst);
            state.send_state(&view);
        }
        BluetoothEvent::TransportClosed { device } => {
            // Disconnected, or switching codec (a `Connected` follows). The
            // event loop shows local playback again after `RELEASE_DELAY`
            // if no `Connected` came.
            debug!("Bluetooth: transport of {device} closed");
            state.streaming.store(false, Ordering::SeqCst);
            view.device = None;
            view.codec = None;
            // The track and status stay: they belong to the phone's player,
            // which outlives a codec switch. After a reconnect the player
            // reports them again.
            state.send_state(&view);
        }
        BluetoothEvent::TrackChanged { device, track } => {
            view.duration = track.duration;
            // Kept by the arbiter while the phone is not in charge, and
            // shown when it takes over.
            state.inputs.now_playing(INPUT_ID, song(&device, &track));
        }
        BluetoothEvent::PlaybackStatus { status, position, .. } => {
            let status = player_state(&status);
            view.status = Some(status.clone());
            let progress = SongProgress {
                total_time: view.duration.unwrap_or_default(),
                current_time: position,
            };
            // The UI takes a position as "playing" (and shows a spinner
            // after PLAYING until one comes), so it goes after PLAYING and
            // before any other status.
            let playing = status == PlayerState::PLAYING;
            if playing {
                state.inputs.set_state(INPUT_ID, status);
                state.inputs.set_progress(INPUT_ID, progress);
            } else {
                state.inputs.set_progress(INPUT_ID, progress);
                state.inputs.set_state(INPUT_ID, status);
            }
            if playing && state.suspended.load(Ordering::SeqCst) && !state.grouped() {
                info!("Bluetooth: the phone plays again, taking over the output");
                state.take_over(&view, controller);
                state.send_state(&view);
            }
        }
        BluetoothEvent::Progress { position, duration, .. } => {
            // Positions are sent while playing only: the UI takes one as
            // "playing".
            if view.status.as_ref().is_none_or(|s| *s == PlayerState::PLAYING) {
                state.inputs.set_progress(
                    INPUT_ID,
                    SongProgress {
                        total_time: duration.unwrap_or_default(),
                        current_time: position,
                    },
                );
            }
        }
        // The phone's volume becomes RSPlayer's while the phone is in
        // charge. A phone that only connects leaves it alone.
        BluetoothEvent::VolumeChanged { volume: phone_volume, .. } => match volume {
            Some(volume) if state.in_charge() => {
                debug!("Bluetooth: phone volume {phone_volume} ({} %)", to_percent(phone_volume));
                volume.reported(to_percent(phone_volume));
            }
            _ => {}
        },
        BluetoothEvent::Stats { device, stats } => {
            debug!("Bluetooth stats: {stats:?}");
            if let Some(percent) = view.dropouts.update(stats.sender_skipped_ms, std::time::Instant::now()) {
                let message = dropout_message(&device, percent, view.codec.as_ref().map(|c| c.kind));
                warn!("Bluetooth: {message}");
                state.send(StateChangeEvent::NotificationError(format!("Bluetooth: {message}")));
            }
        }
        BluetoothEvent::Error { message } => {
            warn!("Bluetooth: {message}");
            state.send(StateChangeEvent::NotificationError(format!("Bluetooth: {message}")));
        }
    }
}

/// Warn when the phone leaves out this share of the audio, in percent...
const DROPOUT_WARN_PERCENT: u64 = 3;
/// ...over at least this long.
const DROPOUT_MIN_SPAN: Duration = Duration::from_secs(5);

/// Audio the phone leaves out, for one warning per connection.
///
/// When the radio link cannot carry the codec's bit rate (aptX HD at a
/// distance, for example), the phone drops audio before it sends it. No
/// packet is missing then, but the timestamps jump
/// (`StreamStats::sender_skipped_ms`), and it sounds like dropouts.
#[derive(Default)]
struct DropoutWatch {
    /// `sender_skipped_ms` of the running stream at the last check, and when.
    last: Option<(u64, std::time::Instant)>,
    warned: bool,
}

impl DropoutWatch {
    /// A stream starts: its counters start at 0.
    const fn stream_started(&mut self, now: std::time::Instant) {
        self.last = Some((0, now));
    }

    /// `skipped_ms`: what the running stream left out so far. Returns the
    /// share left out since the last check, in percent, the first time on
    /// this connection that it reaches [`DROPOUT_WARN_PERCENT`].
    fn update(&mut self, skipped_ms: u64, now: std::time::Instant) -> Option<u64> {
        let (before, since) = self.last?;
        let span = now.saturating_duration_since(since);
        if span < DROPOUT_MIN_SPAN {
            return None;
        }
        self.last = Some((skipped_ms, now));
        let span_ms = u64::try_from(span.as_millis()).unwrap_or(u64::MAX);
        let percent = skipped_ms.saturating_sub(before) * 100 / span_ms;
        if self.warned || percent < DROPOUT_WARN_PERCENT {
            return None;
        }
        self.warned = true;
        Some(percent)
    }
}

/// SBC is the codec of last resort, so turning it off is no advice.
fn dropout_message(device: &str, percent: u64, codec: Option<CodecKind>) -> String {
    let text = format!("{device} leaves out audio (about {percent} %), the Bluetooth link is too weak");
    match codec {
        Some(kind) if kind != CodecKind::Sbc => {
            let name = kind.name();
            format!("{text} for {name}. Move the phone closer, or turn off {name} under Codecs in the Bluetooth settings.")
        }
        _ => format!("{text}. Move the phone closer."),
    }
}

/// Codecs that are unknown (settings from another version) or not
/// available here are left out with a warning. Without any codec left, the
/// service does not start.
fn service_config(settings: &BluetoothSettings) -> BluetoothConfig {
    let wanted = if settings.codecs.is_empty() {
        CodecKind::DEFAULT.to_vec()
    } else {
        let mut wanted = Vec::new();
        for name in &settings.codecs {
            match CodecKind::from_name(name) {
                Some(kind) => wanted.push(kind),
                None => warn!("Bluetooth: unknown codec {name:?} not offered"),
            }
        }
        wanted
    };
    // Also for the defaults: without libfreeaptx aptX is left out, and the
    // log says why.
    let codecs = wanted
        .into_iter()
        .filter(|kind| match kind.available() {
            Ok(()) => true,
            Err(e) => {
                warn!("Bluetooth: {} not offered: {e}", kind.name());
                false
            }
        })
        .collect();
    BluetoothConfig {
        adapter: settings.adapter.clone(),
        alias: Some(bluetooth_name(&settings.name)).filter(|n| !n.is_empty()),
        // Opened by the runner if nothing is paired yet, and from the UI.
        pairing: None,
        codecs,
        metadata: true,
        // Reported at connect until the measured latency replaces it: the
        // live sink's jitter buffer plus a typical device period and ring.
        output_delay: Some(Duration::from_millis(JITTER_MS + 60 + u64::from(settings.output_delay_ms))),
        // The stream thread keeps the process's scheduling: between it and
        // the device sit the socket buffer and the live sink's buffer.
        on_stream_thread_start: None,
    }
}

/// The name for the adapter. `BlueZ` keeps at most 247 bytes and rejects a
/// name it would have to cut inside a character, and the settings limit
/// characters, so a long non-ASCII name is cut at a character border here.
fn bluetooth_name(name: &str) -> String {
    let mut name = name.trim().to_string();
    while name.len() > 247 {
        name.pop();
    }
    name
}

/// Opens a sink per stream format. Its audio plays only while the phone is
/// the input in charge.
struct SinkFactory {
    inputs: Arc<ExternalInputs>,
    output_delay: Duration,
}

impl PcmSinkFactory for SinkFactory {
    fn open(&self, format: StreamFormat) -> Result<Box<dyn PcmSink>> {
        Ok(Box::new(Sink {
            inputs: self.inputs.clone(),
            format: external_input::StreamFormat {
                rate: format.sample_rate,
                channels: CHANNELS,
                mode: ClockMode::Realtime,
            },
            live: None,
            output_delay: self.output_delay,
        }))
    }
}

/// The phone's audio, played through the live sink the input in charge
/// gets from [`ExternalInputs::open_stream`]. While the phone is not in
/// charge (before it took over, or after it yielded), its audio is dropped.
struct Sink {
    inputs: Arc<ExternalInputs>,
    format: external_input::StreamFormat,
    /// The open stream. Closed when the phone yields.
    live: Option<Arc<LiveSink>>,
    output_delay: Duration,
}

impl PcmSink for Sink {
    fn format(&self) -> StreamFormat {
        StreamFormat {
            sample_rate: self.format.rate,
        }
    }

    fn push(&mut self, samples: &[f32]) {
        if self.live.as_ref().is_none_or(|live| live.is_closed()) {
            self.live = self.inputs.open_stream(INPUT_ID, self.format).ok();
        }
        if let Some(live) = &self.live {
            live.push(samples);
        }
    }

    fn reset(&mut self) {
        if let Some(live) = &self.live {
            live.reset();
        }
    }

    fn status(&self) -> SinkStatus {
        let status = self.live.as_ref().map(|live| live.status()).unwrap_or_default();
        SinkStatus {
            buffer_ms: u32::try_from(status.buffered_ms).unwrap_or(u32::MAX),
            underruns: status.underruns,
            dropped_ms: status.dropped_ms,
            correction_ppm: status.correction_ppm,
        }
    }

    fn latency(&self) -> Option<Duration> {
        self.live.as_ref()?.latency().map(|latency| latency + self.output_delay)
    }
}

#[cfg(test)]
mod tests {
    use api_models::settings::BluetoothSettings;
    use bluetooth::CodecKind;

    #[test]
    fn warns_once_per_connection_when_the_phone_leaves_out_audio() {
        use super::DropoutWatch;
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let mut watch = DropoutWatch::default();
        assert_eq!(watch.update(500, t0 + s(10)), None, "no stream started");
        watch.stream_started(t0);
        // 2 % over 10 s: no warning.
        assert_eq!(watch.update(200, t0 + s(10)), None);
        // Too short to judge, checked again later.
        assert_eq!(watch.update(400, t0 + s(12)), None);
        // 900 ms more over 10 s: 9 %.
        assert_eq!(watch.update(1100, t0 + s(20)), Some(9));
        assert_eq!(watch.update(2100, t0 + s(30)), None, "once per connection");
        // The next stream starts from 0 and does not warn again.
        watch.stream_started(t0 + s(40));
        assert_eq!(watch.update(1000, t0 + s(50)), None);
        // A new connection warns again.
        let mut watch = DropoutWatch::default();
        watch.stream_started(t0);
        assert_eq!(watch.update(300, t0 + s(10)), Some(3));
    }

    #[test]
    fn dropout_advice_depends_on_the_codec() {
        let aptx_hd = super::dropout_message("Phone", 9, Some(CodecKind::AptxHd));
        assert!(
            aptx_hd.ends_with("too weak for aptX HD. Move the phone closer, or turn off aptX HD under Codecs in the Bluetooth settings."),
            "{aptx_hd}"
        );
        let sbc = super::dropout_message("Phone", 9, Some(CodecKind::Sbc));
        assert!(sbc.ends_with("too weak. Move the phone closer."), "{sbc}");
    }

    /// The phone's volume reaches the player in percent and comes back
    /// unchanged, so a value the phone was told is not taken as a change.
    #[test]
    fn phone_volume_maps_to_percent_and_back() {
        assert_eq!(super::to_percent(0), 0);
        assert_eq!(super::to_percent(127), 100);
        assert_eq!(super::to_percent(64), 50);
        for percent in 0..=100 {
            assert_eq!(super::to_percent(super::from_percent(percent)), percent);
        }
    }

    /// The phone's track is an external input's song: not scrobbled, liked
    /// or counted.
    #[test]
    fn phone_tracks_are_external_songs() {
        let track = bluetooth::TrackInfo {
            title: Some("Song".to_string()),
            duration: Some(std::time::Duration::from_secs(200)),
            ..bluetooth::TrackInfo::default()
        };
        let song = super::song("Pixel", &track);
        assert!(song.is_external());
        assert_eq!(song.title.as_deref(), Some("Song"));
        assert_eq!(song.time, Some(std::time::Duration::from_secs(200)));
    }

    /// Each track has its own file name, so the sleep timer sees a new
    /// track. Details the phone adds later keep the name.
    #[test]
    fn a_missing_adapter_is_reported_after_the_grace() {
        use super::{adapter_grace_left, ADAPTER_GRACE};
        use std::time::Duration;
        assert_eq!(adapter_grace_left(Duration::ZERO), Some(ADAPTER_GRACE));
        assert_eq!(adapter_grace_left(Duration::from_secs(2)), Some(Duration::from_secs(3)));
        assert_eq!(adapter_grace_left(ADAPTER_GRACE), None);
        assert_eq!(adapter_grace_left(Duration::from_secs(60)), None);
    }

    #[test]
    fn each_phone_track_has_its_own_file_name() {
        let track = |title: &str| bluetooth::TrackInfo {
            title: Some(title.to_string()),
            artist: Some("Band".to_string()),
            ..bluetooth::TrackInfo::default()
        };
        let first = super::song("Pixel", &track("One")).file;
        assert_ne!(first, super::song("Pixel", &track("Two")).file);
        let mut more = track("One");
        more.album = Some("Album".to_string());
        more.duration = Some(std::time::Duration::from_secs(200));
        assert_eq!(first, super::song("Pixel", &more).file);
        let unknown = super::song("Pixel", &bluetooth::TrackInfo::default()).file;
        assert_eq!(unknown, api_models::player::Song::external_file("bluetooth", "Pixel"));
    }

    /// The settings count characters, `BlueZ` keeps at most 247 bytes.
    #[test]
    fn long_names_are_cut_at_a_character_border() {
        assert_eq!(super::bluetooth_name("  Living room  "), "Living room");
        let name = super::bluetooth_name(&"ä".repeat(200));
        assert_eq!(name.len(), 246);
        assert_eq!(name, "ä".repeat(123));
        assert_eq!(super::bluetooth_name(&"a".repeat(300)).len(), 247);
    }

    /// The settings' codec list (shared with the web UI) matches the crate's.
    #[test]
    fn settings_codecs_match_the_crate() {
        let ids: Vec<&str> = BluetoothSettings::CODECS.iter().map(|c| c.id).collect();
        let slugs: Vec<&str> = CodecKind::ALL.iter().map(|k| k.slug()).collect();
        assert_eq!(ids, slugs, "same codecs, same order");
        for codec in BluetoothSettings::CODECS {
            let kind = CodecKind::from_name(codec.id).unwrap();
            assert_eq!(codec.name, kind.name());
            assert_eq!(codec.default, CodecKind::DEFAULT.contains(&kind), "{}", codec.id);
        }
    }
}
