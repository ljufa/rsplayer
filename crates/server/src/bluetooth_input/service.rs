//! The Bluetooth input service (Linux with the `bluetooth` feature).
//!
//! Wires [`bluetooth::BluetoothService`] to the rest of the server. A phone
//! that starts streaming becomes the external input in charge
//! ([`ExternalInputs`]): local playback pauses, the phone's audio plays
//! through a realtime [`LiveSink`] on the player's output (resampling, EQ,
//! VU, software volume), and play, pause, next and previous go to the
//! phone. When local playback starts, the phone yields: it is paused, and
//! its audio is dropped until it streams again.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use api_models::settings::BluetoothSettings;
use api_models::state::StateChangeEvent;
use bluetooth::{
    BluetoothConfig, BluetoothEvent, BluetoothService, CHANNELS, CodecKind, PairingConfig, PcmSink, PcmSinkFactory, RemoteCommand,
    SinkStatus, StreamFormat,
};
use log::{debug, info, warn};
use playback::rsp::external_input::{self, ExternalInputs, InputControl, InputController};
use playback::rsp::live_sink::{ClockMode, JITTER_MS, LiveSink};
use tokio::sync::{broadcast, mpsc};

use super::ServerParts;

/// The phone's id as an external input.
const INPUT_ID: &str = "bluetooth";

/// Shown when seeking while a phone plays: AVRCP has no "seek to".
const SEEK_ERROR: &str = "Seeking is not available while a phone plays over Bluetooth.";

enum Command {
    Control(RemoteCommand),
}

/// The phone as the input in charge: transport commands go to it over
/// AVRCP. Does not block.
struct PhoneController {
    commands: mpsc::Sender<Command>,
    changes_tx: broadcast::Sender<StateChangeEvent>,
}

impl PhoneController {
    fn send(&self, command: RemoteCommand) {
        if self.commands.try_send(Command::Control(command)).is_err() {
            warn!("Bluetooth: command {command:?} dropped (service busy or stopped)");
        }
    }
}

impl InputController for PhoneController {
    fn control(&self, control: InputControl) {
        match control {
            InputControl::Play => self.send(RemoteCommand::Play),
            InputControl::Pause => self.send(RemoteCommand::Pause),
            InputControl::Next => self.send(RemoteCommand::Next),
            InputControl::Prev => self.send(RemoteCommand::Previous),
            InputControl::Seek(_) => {
                let _ = self.changes_tx.send(StateChangeEvent::NotificationError(SEEK_ERROR.to_string()));
            }
            InputControl::Volume(_) => {}
            // Local playback took the output, which is closed already:
            // pause the phone, so it shows that it does not play here.
            InputControl::Yield => {
                info!("Bluetooth: local playback takes over, pausing the phone");
                self.send(RemoteCommand::Pause);
            }
        }
    }
}

/// Starts the service and handles its events. Spawn it as a task.
pub struct Runner {
    settings: BluetoothSettings,
    server: ServerParts,
}

pub const fn prepare(settings: BluetoothSettings, server: ServerParts) -> Runner {
    Runner { settings, server }
}

impl Runner {
    /// Runs until `stop` fires, then unregisters from `BlueZ` and restores
    /// the adapter's pairing settings.
    pub async fn run(self, mut stop: tokio::sync::oneshot::Receiver<()>) {
        let Self { settings, server } = self;
        let (commands_tx, mut commands_rx) = mpsc::channel(16);
        let controller: Arc<dyn InputController> = Arc::new(PhoneController {
            commands: commands_tx,
            changes_tx: server.changes_tx.clone(),
        });
        let factory = Arc::new(SinkFactory {
            inputs: server.external_inputs.clone(),
            output_delay: Duration::from_millis(u64::from(settings.output_delay_ms)),
        });
        let (events_tx, mut events_rx) = broadcast::channel(64);
        let service = match BluetoothService::start(service_config(&settings), factory, events_tx).await {
            Ok(service) => service,
            Err(e) => {
                warn!("Bluetooth input could not start: {e:#}");
                let _ = server.changes_tx.send(StateChangeEvent::NotificationError(format!("Bluetooth input: {e}")));
                return;
            }
        };
        loop {
            tokio::select! {
                _ = &mut stop => break,
                event = events_rx.recv() => match event {
                    Ok(event) => on_event(event, &server, &controller),
                    Err(broadcast::error::RecvError::Lagged(n)) => warn!("Bluetooth: {n} events dropped"),
                    Err(broadcast::error::RecvError::Closed) => break,
                },
                Some(command) = commands_rx.recv() => match command {
                    Command::Control(command) => {
                        if let Err(e) = service.control(command).await {
                            warn!("Bluetooth: {command:?} failed: {e:#}");
                        }
                    }
                },
            }
        }
        server.external_inputs.release(INPUT_ID);
        service.shutdown().await;
    }
}

fn on_event(event: BluetoothEvent, server: &ServerParts, controller: &Arc<dyn InputController>) {
    match event {
        BluetoothEvent::Ready { adapter, codecs, .. } => {
            let names: Vec<_> = codecs.iter().map(|c| c.name()).collect();
            info!("Bluetooth input ready on {adapter}, codecs: {}", names.join(", "));
        }
        BluetoothEvent::PairingWindow { seconds } => info!("Bluetooth: accepting new phones for {seconds} s"),
        BluetoothEvent::DeviceTrusted { device } => info!("Bluetooth: paired with {device}"),
        BluetoothEvent::Connected { device, codec } => info!("Bluetooth: {device} connected, {}", codec.description),
        BluetoothEvent::StreamStarted { device } => {
            info!("Bluetooth: {device} started streaming");
            if let Err(e) = server.external_inputs.activate(INPUT_ID, &device, controller.clone()) {
                // A multiroom follower plays what the leader streams.
                info!("Bluetooth: {device} streams, but it cannot take the output: {e}");
                controller.control(InputControl::Pause);
                let _ = server.changes_tx.send(StateChangeEvent::NotificationError(format!("Bluetooth: {e}")));
            }
        }
        BluetoothEvent::StreamStopped { device } => info!("Bluetooth: {device} stopped streaming"),
        BluetoothEvent::TransportClosed { device } => {
            debug!("Bluetooth: transport of {device} closed");
            server.external_inputs.release(INPUT_ID);
        }
        BluetoothEvent::Stats { stats, .. } => debug!("Bluetooth stats: {stats:?}"),
        BluetoothEvent::Error { message } => {
            warn!("Bluetooth: {message}");
            let _ = server.changes_tx.send(StateChangeEvent::NotificationError(format!("Bluetooth: {message}")));
        }
        other => debug!("Bluetooth event: {other:?}"),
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
        pairing: (settings.pairing_window_secs > 0).then_some(PairingConfig {
            discoverable_secs: settings.pairing_window_secs,
        }),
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
