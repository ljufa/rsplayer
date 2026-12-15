//! Host side of the receiver capability (see
//! [`rsplayer_plugin_api::receiver`]).
//!
//! [`Receivers`] is what the player offers: the server implements it on top
//! of its `ExternalInputs` arbiter, tests with a fake. [`AudioServer`]
//! accepts the plugins' audio connections on the loopback interface, finds
//! the plugin by the token in the stream header ([`Registry`]) and feeds the
//! samples into the stream the player opened for it, one thread per
//! connection. Paced streams are acknowledged after the samples went into
//! the player's buffer, which waits while it is full: that is what paces the
//! plugin.

use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher};
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use log::{debug, info, warn};
use rsplayer_plugin_api::receiver::{
    Clock, ControlParams, NowPlaying, PositionParams, STREAM_ERROR_PREFIX, STREAM_OK, SampleFormat, StreamHeader,
};
use rsplayer_plugin_api::PlaybackState;

/// Sends a control to the plugin. Never blocks.
pub type Controller = Arc<dyn Fn(ControlParams) + Send + Sync>;

/// Format of a stream the player opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamFormat {
    pub rate: u32,
    pub channels: u16,
    pub clock: Clock,
}

/// A stream the player opened for a plugin.
pub trait AudioOut: Send + Sync {
    /// Interleaved samples. `false`: dropped (see [`Self::is_closed`]).
    fn push(&self, samples: &[f32]) -> bool;
    /// The player closed the stream (the plugin yielded).
    fn is_closed(&self) -> bool;
    /// The plugin ended the stream: free the output, unless another stream
    /// replaced this one already.
    fn finish(&self);
}

/// What the player offers receiver plugins. Errors are messages for the
/// plugin and the log.
pub trait Receivers: Send + Sync {
    fn activate(&self, id: &str, name: &str, controller: Controller) -> Result<(), String>;
    fn release(&self, id: &str);
    fn now_playing(&self, id: &str, now: NowPlaying);
    fn set_state(&self, id: &str, state: PlaybackState);
    fn set_position(&self, id: &str, position: PositionParams);
    /// The remote side changed the volume, `percent` 0 to 100.
    fn set_volume(&self, id: &str, percent: u8);
    /// Opens a new stream for `id` (in charge), replacing its current one.
    fn open_stream(&self, id: &str, format: StreamFormat) -> Result<Arc<dyn AudioOut>, String>;
}

/// A running receiver plugin, by audio token.
#[derive(Clone)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub controller: Controller,
}

/// Tokens of the running receiver plugins. A new token per run, removed
/// when the run ends.
#[derive(Clone, Default)]
pub struct Registry(Arc<Mutex<HashMap<String, Entry>>>);

impl Registry {
    pub fn insert(&self, token: String, entry: Entry) {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(token, entry);
    }

    pub fn remove(&self, token: &str) {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(token);
    }

    fn get(&self, token: &str) -> Option<Entry> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(token).cloned()
    }
}

/// A token no other local process can guess: 128 bits from the standard
/// library's randomly keyed hasher (no extra dependency).
#[must_use]
pub fn new_token() -> String {
    let random = || {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u128(SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_nanos());
        hasher.write_u32(std::process::id());
        hasher.finish()
    };
    format!("{:016x}{:016x}", random(), random())
}

/// Longest header line accepted.
const MAX_HEADER: u64 = 4096;
/// How long a plugin may take to send the header.
const HEADER_TIMEOUT: Duration = Duration::from_secs(5);
/// Reads wake up this often to notice a stream the player closed.
const POLL: Duration = Duration::from_millis(200);
/// Bytes read at a time.
const READ_BYTES: usize = 16 * 1024;

/// Accepts audio connections until dropped.
pub struct AudioServer {
    address: SocketAddr,
    stop: Arc<AtomicBool>,
}

impl AudioServer {
    pub fn start(receivers: Arc<dyn Receivers>, registry: Registry) -> std::io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let address = listener.local_addr()?;
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        std::thread::Builder::new().name("plugin-audio".into()).spawn(move || {
            for stream in listener.incoming() {
                if thread_stop.load(Ordering::Acquire) {
                    break;
                }
                match stream {
                    Ok(stream) => {
                        let receivers = receivers.clone();
                        let registry = registry.clone();
                        let spawned = std::thread::Builder::new()
                            .name("plugin-stream".into())
                            .spawn(move || serve(stream, receivers.as_ref(), &registry));
                        if let Err(e) = spawned {
                            warn!("Plugin audio: cannot start a stream thread: {e}");
                        }
                    }
                    Err(e) => debug!("Plugin audio: accept failed: {e}"),
                }
            }
        })?;
        info!("Plugin audio listening on {address}");
        Ok(Self { address, stop })
    }

    #[must_use]
    pub fn address(&self) -> String {
        self.address.to_string()
    }
}

impl Drop for AudioServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Wake the accept loop.
        let _ = TcpStream::connect_timeout(&self.address, Duration::from_millis(200));
    }
}

fn serve(stream: TcpStream, receivers: &dyn Receivers, registry: &Registry) {
    let mut writer = match stream.try_clone() {
        Ok(writer) => writer,
        Err(e) => return debug!("Plugin audio: {e}"),
    };
    let _ = stream.set_read_timeout(Some(HEADER_TIMEOUT));
    let mut reader = BufReader::new(stream);
    let (entry, header, out) = match open(&mut reader, receivers, registry) {
        Ok(opened) => opened,
        Err(reason) => {
            debug!("Plugin audio: stream refused: {reason}");
            let _ = writeln!(writer, "{STREAM_ERROR_PREFIX}{reason}");
            return;
        }
    };
    if writeln!(writer, "{STREAM_OK}").and_then(|()| writer.flush()).is_err() {
        out.finish();
        return;
    }
    info!(
        "Plugin {}: stream {} Hz, {} ch, {:?}, {:?}",
        entry.id, header.rate, header.channels, header.format, header.clock
    );
    let _ = reader.get_ref().set_read_timeout(Some(POLL));
    let acks = (header.clock == Clock::Paced).then_some(&mut writer);
    let ended = pump(&mut reader, header.format, out.as_ref(), acks);
    out.finish();
    info!("Plugin {}: stream ended ({ended})", entry.id);
}

fn open(
    reader: &mut BufReader<TcpStream>,
    receivers: &dyn Receivers,
    registry: &Registry,
) -> Result<(Entry, StreamHeader, Arc<dyn AudioOut>), String> {
    let mut line = String::new();
    reader
        .by_ref()
        .take(MAX_HEADER)
        .read_line(&mut line)
        .map_err(|e| format!("no stream header: {e}"))?;
    let header: StreamHeader = serde_json::from_str(line.trim()).map_err(|e| format!("bad stream header: {e}"))?;
    let entry = registry.get(&header.token).ok_or("unknown token")?;
    if !(8_000..=768_000).contains(&header.rate) || !(1..=8).contains(&header.channels) {
        return Err(format!("unsupported format {} Hz, {} channels", header.rate, header.channels));
    }
    receivers.activate(&entry.id, &entry.name, entry.controller.clone())?;
    let format = StreamFormat {
        rate: header.rate,
        channels: header.channels,
        clock: header.clock,
    };
    let out = receivers.open_stream(&entry.id, format)?;
    Ok((entry, header, out))
}

/// Feeds samples until the plugin closes the connection or the player
/// closes the stream, acknowledging them on `acks` (paced streams). Returns
/// why it ended.
fn pump(
    reader: &mut BufReader<TcpStream>,
    format: SampleFormat,
    out: &dyn AudioOut,
    mut acks: Option<&mut TcpStream>,
) -> &'static str {
    let width = format.bytes_per_sample();
    let mut bytes = vec![0u8; READ_BYTES];
    let mut filled = 0;
    let mut taken: u64 = 0;
    let mut samples = Vec::with_capacity(READ_BYTES / 2);
    loop {
        if out.is_closed() {
            return "closed by the player";
        }
        match reader.read(&mut bytes[filled..]) {
            Ok(0) => return "closed by the plugin",
            Ok(n) => filled += n,
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => continue,
            Err(_) => return "connection lost",
        }
        let whole = filled / width * width;
        samples.clear();
        decode(&bytes[..whole], format, &mut samples);
        bytes.copy_within(whole..filled, 0);
        filled -= whole;
        if !out.push(&samples) && out.is_closed() {
            return "closed by the player";
        }
        taken += whole as u64;
        if let Some(acks) = acks.as_deref_mut()
            && whole > 0
            && acks.write_all(&taken.to_le_bytes()).is_err()
        {
            // The plugin hung up right after its last samples.
            return "closed by the plugin";
        }
    }
}

fn decode(bytes: &[u8], format: SampleFormat, into: &mut Vec<f32>) {
    match format {
        SampleFormat::F32le => into.extend(bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b))),
        SampleFormat::S16le => into.extend(
            bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| f32::from(i16::from_le_bytes(*b)) / 32_768.0),
        ),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Records what the player was asked to do.
    #[derive(Default)]
    pub struct FakeReceivers {
        pub calls: Mutex<Vec<String>>,
        pub samples: Arc<Mutex<Vec<f32>>>,
        pub refuse: AtomicBool,
        pub controller: Mutex<Option<Controller>>,
        pub streams: Mutex<Vec<Arc<FakeOut>>>,
    }

    #[derive(Default)]
    pub struct FakeOut {
        pub samples: Arc<Mutex<Vec<f32>>>,
        pub closed: AtomicBool,
        pub finished: AtomicBool,
    }

    impl AudioOut for FakeOut {
        fn push(&self, samples: &[f32]) -> bool {
            if self.closed.load(Ordering::SeqCst) {
                return false;
            }
            self.samples.lock().unwrap().extend_from_slice(samples);
            true
        }
        fn is_closed(&self) -> bool {
            self.closed.load(Ordering::SeqCst)
        }
        fn finish(&self) {
            self.finished.store(true, Ordering::SeqCst);
        }
    }

    impl FakeReceivers {
        pub fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }
        fn call(&self, c: String) {
            self.calls.lock().unwrap().push(c);
        }
    }

    impl Receivers for FakeReceivers {
        fn activate(&self, id: &str, name: &str, controller: Controller) -> Result<(), String> {
            self.call(format!("activate {id} {name}"));
            if self.refuse.load(Ordering::SeqCst) {
                return Err("follower".into());
            }
            *self.controller.lock().unwrap() = Some(controller);
            Ok(())
        }
        fn release(&self, id: &str) {
            self.call(format!("release {id}"));
        }
        fn now_playing(&self, id: &str, now: NowPlaying) {
            self.call(format!("now_playing {id} {}", now.track.uri));
        }
        fn set_state(&self, id: &str, state: PlaybackState) {
            self.call(format!("state {id} {state:?}"));
        }
        fn set_position(&self, id: &str, position: PositionParams) {
            self.call(format!("position {id} {}", position.position_ms));
        }
        fn set_volume(&self, id: &str, percent: u8) {
            self.call(format!("volume {id} {percent}"));
        }
        fn open_stream(&self, id: &str, format: StreamFormat) -> Result<Arc<dyn AudioOut>, String> {
            self.call(format!("open {id} {} {}", format.rate, format.channels));
            let out = Arc::new(FakeOut {
                samples: self.samples.clone(),
                ..FakeOut::default()
            });
            self.streams.lock().unwrap().push(out.clone());
            Ok(out)
        }
    }

    fn entry(id: &str) -> Entry {
        Entry {
            id: id.into(),
            name: "Tone".into(),
            controller: Arc::new(|_| {}),
        }
    }

    fn connect(address: &str, header: &serde_json::Value) -> (TcpStream, String) {
        let mut stream = TcpStream::connect(address).unwrap();
        writeln!(stream, "{header}").unwrap();
        let mut answer = String::new();
        BufReader::new(stream.try_clone().unwrap()).read_line(&mut answer).unwrap();
        (stream, answer.trim().to_string())
    }

    fn wait(cond: impl Fn() -> bool) {
        for _ in 0..300 {
            if cond() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("condition not reached");
    }

    #[test]
    fn streams_samples_from_a_registered_plugin() {
        let receivers = Arc::new(FakeReceivers::default());
        let registry = Registry::default();
        registry.insert("secret".into(), entry("tone"));
        let server = AudioServer::start(receivers.clone(), registry).unwrap();
        let header = serde_json::json!({"token": "secret", "rate": 48000, "channels": 2, "format": "s16le", "clock": "paced"});
        let (mut stream, answer) = connect(&server.address(), &header);
        assert_eq!(answer, STREAM_OK);
        // Split across writes, including half a sample.
        let bytes: Vec<u8> = [16_384i16, -32_768, 0, 32_767].iter().flat_map(|s| s.to_le_bytes()).collect();
        stream.write_all(&bytes[..3]).unwrap();
        stream.flush().unwrap();
        std::thread::sleep(Duration::from_millis(50));
        stream.write_all(&bytes[3..]).unwrap();
        // Paced: every byte taken is acknowledged, cumulatively.
        let mut taken = 0;
        while taken < 8 {
            let mut ack = [0u8; 8];
            stream.read_exact(&mut ack).unwrap();
            taken = u64::from_le_bytes(ack);
        }
        assert_eq!(taken, 8);
        drop(stream);
        let out = receivers.streams.lock().unwrap()[0].clone();
        wait(|| out.finished.load(Ordering::SeqCst));
        assert_eq!(*receivers.samples.lock().unwrap(), vec![0.5, -1.0, 0.0, 32_767.0 / 32_768.0]);
        assert_eq!(receivers.calls(), vec!["activate tone Tone", "open tone 48000 2"]);
    }

    #[test]
    fn refuses_unknown_tokens_bad_formats_and_followers() {
        let receivers = Arc::new(FakeReceivers::default());
        let registry = Registry::default();
        registry.insert("secret".into(), entry("tone"));
        let server = AudioServer::start(receivers.clone(), registry).unwrap();
        let header = |token: &str, rate: u32| {
            serde_json::json!({"token": token, "rate": rate, "channels": 2, "format": "f32le", "clock": "realtime"})
        };
        let (_, answer) = connect(&server.address(), &header("guess", 44_100));
        assert_eq!(answer, "error: unknown token");
        let (_, answer) = connect(&server.address(), &header("secret", 1));
        assert!(answer.starts_with("error: unsupported format"), "{answer}");
        receivers.refuse.store(true, Ordering::SeqCst);
        let (_, answer) = connect(&server.address(), &header("secret", 44_100));
        assert_eq!(answer, "error: follower");
        assert!(receivers.streams.lock().unwrap().is_empty());
    }

    #[test]
    fn a_stream_the_player_closed_drops_the_connection() {
        let receivers = Arc::new(FakeReceivers::default());
        let registry = Registry::default();
        registry.insert("secret".into(), entry("tone"));
        let server = AudioServer::start(receivers.clone(), registry).unwrap();
        let header = serde_json::json!({"token": "secret", "rate": 44100, "channels": 1, "format": "f32le", "clock": "paced"});
        let (mut stream, answer) = connect(&server.address(), &header);
        assert_eq!(answer, STREAM_OK);
        let out = receivers.streams.lock().unwrap()[0].clone();
        out.closed.store(true, Ordering::SeqCst);
        wait(|| out.finished.load(Ordering::SeqCst));
        // The host hung up: writes fail soon.
        let failed = (0..50).any(|_| {
            std::thread::sleep(Duration::from_millis(10));
            stream.write_all(&[0u8; 4096]).is_err()
        });
        assert!(failed, "the plugin should notice the closed stream");
    }

    #[test]
    fn tokens_differ() {
        assert_ne!(new_token(), new_token());
        assert_eq!(new_token().len(), 32);
    }
}
