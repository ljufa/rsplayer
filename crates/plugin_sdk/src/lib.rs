//! Write `RSPlayer` plugins in Rust.
//!
//! Implement [`Plugin`] and call [`run`] from `main`. The SDK speaks the
//! protocol ([`rsplayer_plugin_api`]) on stdin and stdout, so a plugin must
//! not print to stdout itself: write logs to stderr (`eprintln!`), where
//! `RSPlayer` picks them up.
//!
//! ```no_run
//! use rsplayer_plugin_sdk::{Host, InitializeParams, Plugin, PlayerEvent};
//!
//! struct Hello;
//!
//! impl Plugin for Hello {
//!     fn initialize(&mut self, _init: &InitializeParams, host: &Host) -> Result<(), String> {
//!         host.info("Hello plugin ready");
//!         Ok(())
//!     }
//!
//!     fn on_event(&mut self, event: PlayerEvent, _host: &Host) {
//!         eprintln!("{event:?}");
//!     }
//! }
//!
//! fn main() -> std::io::Result<()> {
//!     rsplayer_plugin_sdk::run(Hello)
//! }
//! ```
//!
//! A receiver (the `receiver` capability) plays audio chosen elsewhere.
//! From its own threads it reports what plays ([`Host::now_playing`],
//! [`Host::playback_state`], [`Host::position`], [`Host::volume`]) and
//! sends audio through an
//! [`AudioWriter`] from [`Host::open_audio`]: open one when playback starts,
//! drop it when playback pauses or stops. `RSPlayer`'s transport buttons
//! arrive in [`Plugin::on_control`]; on [`ControlAction::Yield`] the player
//! took the output back, and the writer fails from then on. The player
//! applies its own volume: show [`ControlAction::Volume`] on the remote
//! side, report remote volume changes with [`Host::volume`], and do not
//! scale the audio.

use std::io::{self, BufRead, BufReader, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
#[cfg(test)]
use std::time::Duration;

pub use rsplayer_plugin_api as api;
pub use rsplayer_plugin_api::receiver::{Clock, ControlAction, ControlParams, NowPlaying, SampleFormat};
pub use rsplayer_plugin_api::{InitializeParams, NotifyLevel, PlaybackState, PlayerEvent, Track};

use rsplayer_plugin_api::rpc::code;
use rsplayer_plugin_api::receiver::{self, AudioEndpoint, PositionParams, StateParams, StreamHeader, VolumeParams, paced_window_bytes};
use rsplayer_plugin_api::{API_VERSION, InitializeResult, Message, NotifyParams, method};

/// A plugin. Every method has a default that does nothing.
pub trait Plugin {
    /// Called once, before any event. `Err` reaches the host as a failed
    /// start; the host then restarts the plugin with a growing delay.
    fn initialize(&mut self, init: &InitializeParams, host: &Host) -> Result<(), String> {
        let _ = (init, host);
        Ok(())
    }

    /// A player event (plugins with the `event_listener` capability).
    fn on_event(&mut self, event: PlayerEvent, host: &Host) {
        let _ = (event, host);
    }

    /// A command for a receiver (play, pause, next, seek, volume, yield).
    /// Called on the thread that runs [`run`]: hand it to the playback
    /// thread, do not block here.
    fn on_control(&mut self, control: ControlParams, host: &Host) {
        let _ = (control, host);
    }

    /// The host stops the plugin, or closed its stdin. Return quickly: the
    /// host kills the process two seconds later.
    fn shutdown(&mut self) {}
}

/// Talks to `RSPlayer`. Cheap to clone and usable from any thread.
#[derive(Clone)]
pub struct Host {
    out: Arc<Mutex<Box<dyn Write + Send>>>,
    audio: Arc<Mutex<Option<AudioEndpoint>>>,
}

impl Host {
    fn new(out: impl Write + Send + 'static) -> Self {
        Self {
            out: Arc::new(Mutex::new(Box::new(out))),
            audio: Arc::new(Mutex::new(None)),
        }
    }

    fn set_audio(&self, audio: Option<AudioEndpoint>) {
        *self.audio.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = audio;
    }

    fn notification(&self, method: &str, params: &impl serde::Serialize) -> io::Result<()> {
        self.send(&Message::notification(method, params))
    }

    /// Receivers: take charge of the player's output before there is audio
    /// (a session started). Optional, [`Self::open_audio`] does it too. If
    /// the player refuses, [`Plugin::on_control`] gets
    /// [`ControlAction::Yield`].
    pub fn activate(&self) -> io::Result<()> {
        self.notification(receiver::method::ACTIVATE, &serde_json::Value::Null)
    }

    /// Receivers: the session ended. The player shows local playback again.
    pub fn release(&self) -> io::Result<()> {
        self.notification(receiver::method::RELEASE, &serde_json::Value::Null)
    }

    /// Receivers: the track that plays, with optional cover art (https).
    pub fn now_playing(&self, track: Track, image_url: Option<String>) -> io::Result<()> {
        self.notification(receiver::method::NOW_PLAYING, &NowPlaying { track, image_url })
    }

    /// Receivers: playing, paused or stopped.
    pub fn playback_state(&self, state: PlaybackState) -> io::Result<()> {
        self.notification(receiver::method::STATE, &StateParams { state })
    }

    /// Receivers: the position in the track. Send it about once a second
    /// while playing, and after a seek.
    pub fn position(&self, position_ms: u64, duration_ms: Option<u64>) -> io::Result<()> {
        self.notification(receiver::method::POSITION, &PositionParams { position_ms, duration_ms })
    }

    /// Receivers: the remote side changed the volume, in percent (0 to
    /// 100). The player applies it while the plugin is in charge.
    pub fn volume(&self, percent: u8) -> io::Result<()> {
        self.notification(receiver::method::VOLUME, &VolumeParams { percent: percent.min(100) })
    }

    /// Receivers: opens an audio stream (and takes charge of the output).
    /// Fails when the plugin is not a receiver, or the player refuses
    /// (a multiroom follower).
    pub fn open_audio(&self, rate: u32, channels: u16, format: SampleFormat, clock: Clock) -> io::Result<AudioWriter> {
        let endpoint = self
            .audio
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
            .ok_or_else(|| io::Error::other("no audio endpoint: is the plugin a receiver?"))?;
        AudioWriter::connect(
            &endpoint,
            &StreamHeader {
                token: endpoint.token.clone(),
                rate,
                channels,
                format,
                clock,
            },
        )
    }

    fn send(&self, message: &Message) -> io::Result<()> {
        let mut out = self.out.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        writeln!(out, "{}", message.to_line())?;
        out.flush()
    }

    /// Show a notification in the web UI.
    pub fn notify(&self, level: NotifyLevel, message: impl Into<String>) -> io::Result<()> {
        self.send(&Message::notification(
            method::NOTIFY,
            &NotifyParams {
                level,
                message: message.into(),
            },
        ))
    }

    /// Show an info notification. Errors (the host went away) are ignored.
    pub fn info(&self, message: impl Into<String>) {
        let _ = self.notify(NotifyLevel::Info, message);
    }

    /// Show an error notification. Errors (the host went away) are ignored.
    pub fn error(&self, message: impl Into<String>) {
        let _ = self.notify(NotifyLevel::Error, message);
    }
}

/// Run `plugin` on stdin and stdout until the host stops it.
pub fn run(plugin: impl Plugin) -> io::Result<()> {
    run_with(io::stdin().lock(), io::stdout(), plugin)
}

/// Run `plugin` on the given streams (for tests).
pub fn run_with(input: impl BufRead, output: impl Write + Send + 'static, mut plugin: impl Plugin) -> io::Result<()> {
    let host = Host::new(output);
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let message = match Message::parse(&line) {
            Ok(message) => message,
            Err(e) => {
                eprintln!("rsplayer plugin: unreadable message from the host: {e}");
                continue;
            }
        };
        match (message.method.as_deref(), message.id.clone()) {
            (Some(method::INITIALIZE), Some(id)) => {
                let answer = match message.params_as::<InitializeParams>() {
                    Err(e) => Message::error(id, code::INVALID_PARAMS, e.to_string()),
                    Ok(init) if init.api_version != API_VERSION => Message::error(
                        id,
                        code::INITIALIZE_FAILED,
                        format!("plugin speaks API version {API_VERSION}, host {}", init.api_version),
                    ),
                    Ok(init) => {
                        host.set_audio(init.audio.clone());
                        match plugin.initialize(&init, &host) {
                            Ok(()) => Message::result(id, &InitializeResult { api_version: API_VERSION }),
                            Err(e) => Message::error(id, code::INITIALIZE_FAILED, e),
                        }
                    }
                };
                host.send(&answer)?;
            }
            (Some(method::EVENT), None) => {
                // An event type newer than this SDK does not parse: skipped.
                if let Ok(event) = message.params_as::<PlayerEvent>() {
                    plugin.on_event(event, &host);
                }
            }
            (Some(receiver::method::CONTROL), None) => {
                if let Ok(control) = message.params_as::<ControlParams>() {
                    plugin.on_control(control, &host);
                }
            }
            (Some(method::SHUTDOWN), None) => break,
            (Some(other), Some(id)) => {
                host.send(&Message::error(id, code::METHOD_NOT_FOUND, format!("unknown method {other}")))?;
            }
            // Unknown notifications and answers: nothing to do.
            _ => {}
        }
    }
    plugin.shutdown();
    Ok(())
}

/// An audio stream to the player, see [`Host::open_audio`]. Dropping it
/// ends the stream.
pub struct AudioWriter {
    stream: TcpStream,
    format: SampleFormat,
    bytes: Vec<u8>,
    /// Paced streams: the player's acknowledgements, and how far ahead of
    /// them the writer may be.
    acks: Option<TcpStream>,
    window: u64,
    written: u64,
    acked: u64,
}

impl AudioWriter {
    fn connect(endpoint: &AudioEndpoint, header: &StreamHeader) -> io::Result<Self> {
        let mut stream = TcpStream::connect(&endpoint.address)?;
        stream.set_nodelay(true)?;
        let line = serde_json::to_string(header).map_err(io::Error::other)?;
        writeln!(stream, "{line}")?;
        stream.flush()?;
        let mut answer = String::new();
        BufReader::new(stream.try_clone()?).read_line(&mut answer)?;
        let answer = answer.trim();
        if answer != receiver::STREAM_OK {
            let reason = answer.strip_prefix(receiver::STREAM_ERROR_PREFIX).unwrap_or(answer);
            return Err(io::Error::new(io::ErrorKind::ConnectionRefused, reason.to_string()));
        }
        let acks = match header.clock {
            Clock::Paced => Some(stream.try_clone()?),
            Clock::Realtime => None,
        };
        Ok(Self {
            stream,
            format: header.format,
            bytes: Vec::new(),
            acks,
            window: paced_window_bytes(header),
            written: 0,
            acked: 0,
        })
    }

    /// Sends `self.bytes`, at most a window ahead of the player.
    fn send_bytes(&mut self) -> io::Result<()> {
        use std::io::Read;
        let Some(acks) = &mut self.acks else {
            return self.stream.write_all(&self.bytes);
        };
        let frame = (self.bytes.len().max(1)).min(usize::try_from(self.window).unwrap_or(usize::MAX));
        for chunk in self.bytes.chunks(frame) {
            let len = chunk.len() as u64;
            while self.written + len - self.acked > self.window {
                let mut ack = [0u8; 8];
                acks.read_exact(&mut ack)?;
                self.acked = self.acked.max(u64::from_le_bytes(ack));
            }
            self.stream.write_all(chunk)?;
            self.written += len;
        }
        Ok(())
    }

    /// Writes interleaved samples (`f32le` streams). A paced stream blocks
    /// while the player's buffer is full. Fails once the player closed the
    /// stream (it took the output back).
    pub fn write_f32(&mut self, samples: &[f32]) -> io::Result<()> {
        if self.format != SampleFormat::F32le {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "the stream is not f32le"));
        }
        self.bytes.clear();
        self.bytes.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
        self.send_bytes()
    }

    /// Writes interleaved samples (`s16le` streams), see [`Self::write_f32`].
    pub fn write_s16(&mut self, samples: &[i16]) -> io::Result<()> {
        if self.format != SampleFormat::S16le {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "the stream is not s16le"));
        }
        self.bytes.clear();
        self.bytes.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
        self.send_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Collects what the plugin writes.
    #[derive(Clone, Default)]
    struct Out(Arc<Mutex<Vec<u8>>>);

    impl Write for Out {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Out {
        fn messages(&self) -> Vec<Message> {
            String::from_utf8(self.0.lock().unwrap().clone())
                .unwrap()
                .lines()
                .map(|l| Message::parse(l).unwrap())
                .collect()
        }
    }

    #[derive(Default)]
    struct Recorder {
        events: Arc<Mutex<Vec<PlayerEvent>>>,
        shut_down: Arc<Mutex<bool>>,
        fail_with: Option<String>,
    }

    impl Plugin for Recorder {
        fn initialize(&mut self, init: &InitializeParams, host: &Host) -> Result<(), String> {
            if let Some(e) = &self.fail_with {
                return Err(e.clone());
            }
            host.info(format!("ready as {}", init.plugin_id));
            Ok(())
        }
        fn on_event(&mut self, event: PlayerEvent, _host: &Host) {
            self.events.lock().unwrap().push(event);
        }
        fn shutdown(&mut self) {
            *self.shut_down.lock().unwrap() = true;
        }
    }

    fn init_line(api_version: u32) -> String {
        Message::request(
            1,
            method::INITIALIZE,
            &InitializeParams {
                api_version,
                plugin_id: "rec".into(),
                host_version: "0".into(),
                data_dir: ".".into(),
                settings: serde_json::Map::new(),
                audio: None,
            },
        )
        .to_line()
    }

    #[test]
    fn initializes_receives_events_and_shuts_down() {
        let input = [
            init_line(API_VERSION),
            Message::notification(method::EVENT, &json!({"type": "volume", "volume": 5, "min": 0, "max": 10})).to_line(),
            // Newer than this SDK: skipped.
            Message::notification(method::EVENT, &json!({"type": "lyrics", "text": "la"})).to_line(),
            Message::request(2, "browse", &json!({})).to_line(),
            Message::notification(method::SHUTDOWN, &json!(null)).to_line(),
            // Never read.
            Message::notification(method::EVENT, &json!({"type": "volume", "volume": 6, "min": 0, "max": 10})).to_line(),
        ]
        .join("\n");
        let recorder = Recorder::default();
        let (events, shut_down) = (recorder.events.clone(), recorder.shut_down.clone());
        let out = Out::default();
        run_with(input.as_bytes(), out.clone(), recorder).unwrap();

        assert_eq!(*events.lock().unwrap(), vec![PlayerEvent::Volume { volume: 5, min: 0, max: 10 }]);
        assert!(*shut_down.lock().unwrap());
        let messages = out.messages();
        assert_eq!(messages[0].method.as_deref(), Some(method::NOTIFY), "notify sent during initialize");
        assert_eq!(messages[1].result_as::<InitializeResult>().unwrap().api_version, API_VERSION);
        assert_eq!(messages[2].error.as_ref().unwrap().code, code::METHOD_NOT_FOUND);
        assert_eq!(messages.len(), 3);
    }

    #[test]
    fn failed_initialize_and_version_mismatch_are_errors() {
        let out = Out::default();
        let recorder = Recorder {
            fail_with: Some("no token".into()),
            ..Recorder::default()
        };
        run_with(init_line(API_VERSION).as_bytes(), out.clone(), recorder).unwrap();
        assert_eq!(out.messages()[0].result_as::<InitializeResult>().unwrap_err().message, "no token");

        let out = Out::default();
        run_with(init_line(API_VERSION + 1).as_bytes(), out.clone(), Recorder::default()).unwrap();
        assert_eq!(out.messages()[0].error.as_ref().unwrap().code, code::INITIALIZE_FAILED);
    }

    /// A fake host audio server: answers `reply` and returns the header
    /// line and the bytes that followed.
    fn fake_audio(reply: &'static str) -> (String, std::thread::JoinHandle<(String, Vec<u8>)>) {
        use std::io::Read;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let handle = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut writer = stream.try_clone().unwrap();
            let mut reader = BufReader::new(stream);
            let mut header = String::new();
            reader.read_line(&mut header).unwrap();
            writeln!(writer, "{reply}").unwrap();
            let mut rest = Vec::new();
            reader.read_to_end(&mut rest).unwrap();
            (header, rest)
        });
        (address, handle)
    }

    #[derive(Default)]
    struct Tone {
        controls: Arc<Mutex<Vec<ControlParams>>>,
        opened: Arc<Mutex<Option<io::Result<()>>>>,
    }

    impl Plugin for Tone {
        fn initialize(&mut self, _init: &InitializeParams, host: &Host) -> Result<(), String> {
            host.now_playing(
                Track {
                    uri: "tone:440".into(),
                    ..Track::default()
                },
                None,
            )
            .unwrap();
            host.volume(250).unwrap();
            let opened = host
                .open_audio(48_000, 2, SampleFormat::F32le, Clock::Paced)
                .and_then(|mut w| w.write_f32(&[0.5, -0.5]));
            *self.opened.lock().unwrap() = Some(opened);
            Ok(())
        }
        fn on_control(&mut self, control: ControlParams, _host: &Host) {
            self.controls.lock().unwrap().push(control);
        }
    }

    fn receiver_init(address: String) -> String {
        Message::request(
            1,
            method::INITIALIZE,
            &InitializeParams {
                api_version: API_VERSION,
                plugin_id: "tone".into(),
                host_version: "0".into(),
                data_dir: ".".into(),
                settings: serde_json::Map::new(),
                audio: Some(AudioEndpoint {
                    address,
                    token: "secret".into(),
                }),
            },
        )
        .to_line()
    }

    #[test]
    fn receiver_reports_streams_audio_and_gets_controls() {
        let (address, server) = fake_audio(receiver::STREAM_OK);
        let input = [
            receiver_init(address),
            Message::notification(receiver::method::CONTROL, &json!({"action": "seek", "position_ms": 7})).to_line(),
            Message::notification(receiver::method::CONTROL, &json!({"action": "volume", "volume_percent": 30})).to_line(),
            Message::notification(receiver::method::CONTROL, &json!({"action": "shuffle"})).to_line(),
        ]
        .join("\n");
        let tone = Tone::default();
        let (controls, opened) = (tone.controls.clone(), tone.opened.clone());
        let out = Out::default();
        run_with(input.as_bytes(), out.clone(), tone).unwrap();

        assert!(opened.lock().unwrap().as_ref().unwrap().is_ok());
        let (header, bytes) = server.join().unwrap();
        let header: StreamHeader = serde_json::from_str(&header).unwrap();
        assert_eq!((header.token.as_str(), header.rate, header.clock), ("secret", 48_000, Clock::Paced));
        assert_eq!(bytes, [0.5f32.to_le_bytes(), (-0.5f32).to_le_bytes()].concat());
        let controls = controls.lock().unwrap();
        assert_eq!(controls[0].action, ControlAction::Seek);
        assert_eq!(controls[0].position_ms, Some(7));
        assert_eq!((controls[1].action, controls[1].volume_percent), (ControlAction::Volume, Some(30)));
        assert_eq!(controls[2].action, ControlAction::Unknown);
        let messages = out.messages();
        assert_eq!(messages[0].method.as_deref(), Some(receiver::method::NOW_PLAYING));
        assert_eq!(messages[1].method.as_deref(), Some(receiver::method::VOLUME));
        assert_eq!(messages[1].params_as::<VolumeParams>().unwrap().percent, 100);
    }

    #[test]
    fn refused_stream_is_an_error_with_the_reason() {
        let (address, server) = fake_audio("error: this player is a multiroom group follower");
        let tone = Tone::default();
        let opened = tone.opened.clone();
        run_with(receiver_init(address).as_bytes(), Out::default(), tone).unwrap();
        let err = opened.lock().unwrap().take().unwrap().unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::ConnectionRefused);
        assert_eq!(err.to_string(), "this player is a multiroom group follower");
        server.join().unwrap();
    }

    #[test]
    fn paced_writer_stays_within_the_window() {
        use std::io::Read;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        // Takes 1 KiB at a time, acknowledging each, and records the most
        // that was ever written ahead of its acknowledgements.
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut writer = stream.try_clone().unwrap();
            let mut reader = BufReader::new(stream);
            let mut header = String::new();
            reader.read_line(&mut header).unwrap();
            writeln!(writer, "ok").unwrap();
            let mut taken = 0u64;
            let mut buf = [0u8; 1024];
            loop {
                std::thread::sleep(Duration::from_millis(1));
                let n = reader.read(&mut buf).unwrap();
                if n == 0 {
                    return taken;
                }
                taken += n as u64;
                // The writer may have closed already.
                let _ = writer.write_all(&taken.to_le_bytes());
            }
        });
        let endpoint = AudioEndpoint {
            address,
            token: "t".into(),
        };
        let header = StreamHeader {
            token: "t".into(),
            rate: 8_000,
            channels: 1,
            format: SampleFormat::S16le,
            clock: Clock::Paced,
        };
        let mut writer = AudioWriter::connect(&endpoint, &header).unwrap();
        // 100 ms at 8 kHz mono s16 = 1600 bytes.
        assert_eq!(writer.window, 1600);
        for _ in 0..10 {
            writer.write_s16(&[1i16; 800]).unwrap();
            assert!(writer.written - writer.acked <= writer.window);
        }
        drop(writer);
        assert_eq!(server.join().unwrap(), 16_000);
    }
}
