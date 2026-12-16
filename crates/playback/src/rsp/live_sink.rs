//! Playback of live PCM: audio that arrives while it plays, from a source
//! the player does not control (receiver plugins such as Spotify Connect).
//!
//! [`LiveSink::push`] hands interleaved f32 samples to a dedicated thread,
//! which plays them through an [`AudioOutput`] (device rate conversion, EQ,
//! VU, software volume, like every other stream). The thread keeps only
//! what the device needs in the output's ring buffer (a little more than one
//! device period, see [`Worker::ring_target_ms`]) and holds the rest in its
//! own queue, so pausing or skipping on the sender is heard quickly.
//!
//! Two kinds of sources, chosen per stream with [`ClockMode`]:
//!
//! - **Paced**: the source produces audio as fast as it is taken (a decoder
//!   such as librespot). `push` blocks while [`PACED_BUFFER_MS`] are queued,
//!   which paces the source. No clock drift, no resampling: samples reach
//!   the output untouched.
//! - **Realtime**: the source sends at the rate of its own clock (a network
//!   sender), which drifts against the DAC's. `push` never blocks. The
//!   buffered audio is kept at the ring target plus [`JITTER_MS`] by
//!   playing slightly faster or slower: a rubato
//!   asynchronous resampler whose ratio a damped PI controller
//!   ([`DriftController`]) drives from the queue level, in both directions,
//!   by at most [`MAX_ADJUST`] and gliding from one ratio to the next.
//!
//! Playback starts once the realtime target or [`PACED_PRIME_MS`] (paced)
//! are buffered. When the queue runs dry it starts over the same way.
//! The output is opened at the first audio of a stream (the `before_open`
//! hook runs first, e.g. to stop local playback) and closed on
//! [`LiveSink::reset`], so the device is free while the source is paused.
//! A realtime stream lets the output play silence while it primes: the
//! target depends on the device period, and the level on the device's own
//! buffer, and both are only known once the device runs. Priming then
//! counts the device's buffer too, and what is beyond the target is
//! dropped before anything is written, where nobody hears it missing.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use api_models::settings::RsPlayerSettings;
use api_models::state::StateChangeEvent;
use dsp::DspHandle;
use log::{debug, info, warn};
use rubato::audioadapter_buffers::direct::SequentialSliceOfVecs;
use rubato::{Adjustable, Async, FixedAsync, PolynomialDegree, Resampler};
use symphonia::core::audio::{AudioBuffer, AudioMut, AudioSpec, Channels, GenericAudioBufferRef};
use thread_priority::{ThreadBuilder, ThreadPriority};
use tokio::sync::broadcast::Sender;

use crate::rsp::audio_output::AudioOutput;
use crate::rsp::vumeter::VUMeter;

/// Audio a realtime stream keeps queued beyond the ring buffer, to ride out
/// late packets.
pub const JITTER_MS: u64 = 150;
/// Queued audio at which a paced source's `push` waits.
pub const PACED_BUFFER_MS: u64 = 150;
/// Queued audio a paced stream starts with.
pub const PACED_PRIME_MS: u64 = 60;
/// Least audio kept in the output's ring buffer.
pub const RING_MS: u64 = 40;
/// Device period assumed until the first output callback measured it.
const DEFAULT_PERIOD_MS: u64 = 100;
/// Largest speed change for drift correction (0.3 %, about 5 cents).
pub const MAX_ADJUST: f64 = 0.003;
/// Buffered realtime audio this far above the target is cut back to the
/// target (a sender's start burst), not resampled away.
const HARD_HIGH_MS: u64 = 300;
/// How long a realtime stream primes without the device's delay, for a
/// driver that reports none. Audio queued meanwhile beyond the target is
/// never played, so this is short: a driver that reports a delay does so
/// at its first callback, one period after the output opened.
const MEASURE_TIMEOUT: Duration = Duration::from_millis(200);
/// A realtime source's audio beyond this is dropped in `push`.
const MAX_QUEUE_MS: u64 = 2_000;
/// Frames per write, and per drift resampler chunk. Every write into the
/// output has exactly this length: `AudioOutput` resamples to the device
/// rate in fixed chunks of the length it was opened with and pads shorter
/// writes with silence.
const CHUNK_FRAMES: usize = 512;
/// The ring this low and nothing queued: the stream ran dry.
const STARVED_MS: u64 = 5;
/// After the output failed (device busy, unplugged), drop audio this long
/// before opening it again.
const RETRY_AFTER: Duration = Duration::from_secs(2);

/// How the source's audio is clocked, see the module docs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockMode {
    Paced,
    Realtime,
}

pub struct LiveSinkConfig {
    pub rate: u32,
    pub channels: u16,
    pub mode: ClockMode,
    pub audio_device: String,
    pub rsp_settings: RsPlayerSettings,
    /// Thread name, also used in log messages.
    pub name: String,
    /// Runs on the sink thread right before the output opens (at the start
    /// of each stream), e.g. to stop local playback so the device is free.
    /// May block.
    pub before_open: Option<Arc<dyn Fn() + Send + Sync>>,
}

/// Counters and levels, for logs and stats.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LiveSinkStatus {
    /// Queued audio plus the output's ring buffer.
    pub buffered_ms: u64,
    /// Current drift correction in parts per million: positive plays
    /// faster than the source's nominal rate.
    pub correction_ppm: i64,
    /// Times the stream ran dry and had to start over.
    pub underruns: u64,
    /// Audio dropped: overflow in `push` and start bursts cut back.
    pub dropped_ms: u64,
    pub output_open: bool,
}

#[derive(Default)]
struct Shared {
    queue: Mutex<VecDeque<f32>>,
    /// Signalled when audio is queued, taken, or dropped by a reset.
    changed: Condvar,
    stop: AtomicBool,
    reset: AtomicBool,
    /// Bumped by every reset, so a paced `push` waiting for room gives up.
    generation: AtomicU64,
    buffered_ms: AtomicU64,
    /// Average of `buffered_ms` over the last one-second window while
    /// playing (realtime streams), 0 while unknown.
    average_ms: AtomicU64,
    correction_ppm: AtomicI64,
    underruns: AtomicU64,
    dropped_samples: AtomicU64,
    output_open: AtomicBool,
}

impl Shared {
    fn queue(&self) -> MutexGuard<'_, VecDeque<f32>> {
        self.queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Handle to the sink thread. Dropping it (or [`Self::close`]) stops
/// playback at once.
pub struct LiveSink {
    shared: Arc<Shared>,
    handle: Mutex<Option<JoinHandle<()>>>,
    rate: u32,
    channels: u16,
    mode: ClockMode,
}

impl LiveSink {
    pub fn start(
        cfg: LiveSinkConfig,
        dsp_handle: Option<DspHandle>,
        software_gain: Option<Arc<AtomicU8>>,
        vu_meter_enabled: bool,
        changes_tx: Sender<StateChangeEvent>,
    ) -> Result<Self> {
        anyhow::ensure!(cfg.rate > 0 && cfg.channels > 0, "invalid live stream format");
        let shared = Arc::new(Shared::default());
        let (rate, channels, mode) = (cfg.rate, cfg.channels, cfg.mode);
        // Same priority as the playback thread: on a single-core Pi Zero the
        // sink must outrank web-UI serving or the ring underruns.
        let priority = ThreadPriority::Crossplatform(
            cfg.rsp_settings
                .player_threads_priority
                .try_into()
                .map_err(|e| anyhow::anyhow!("invalid thread priority value: {e}"))?,
        );
        let thread_shared = shared.clone();
        let handle = ThreadBuilder::default()
            .name(cfg.name.clone())
            .priority(priority)
            .spawn(move |prio_result| {
                if prio_result.is_err() {
                    warn!("{}: failed to set thread priority", cfg.name);
                }
                Worker::new(cfg, dsp_handle, software_gain, vu_meter_enabled, changes_tx, thread_shared).run();
            })
            .context("failed to spawn live sink thread")?;
        Ok(Self {
            shared,
            handle: Mutex::new(Some(handle)),
            rate,
            channels,
            mode,
        })
    }

    pub const fn rate(&self) -> u32 {
        self.rate
    }

    pub const fn channels(&self) -> u16 {
        self.channels
    }

    pub const fn mode(&self) -> ClockMode {
        self.mode
    }

    /// Queue interleaved samples. A paced stream waits while the queue is
    /// full and returns `false` if a reset or stop came first (the samples
    /// are dropped). A realtime stream never waits and drops the samples
    /// (`false`) if far too much is queued already. After [`Self::close`]
    /// every push returns `false`.
    pub fn push(&self, samples: &[f32]) -> bool {
        if samples.is_empty() {
            return true;
        }
        if self.shared.stop.load(Ordering::Acquire) {
            return false;
        }
        let generation = self.shared.generation.load(Ordering::Acquire);
        let mut queue = self.shared.queue();
        match self.mode {
            ClockMode::Realtime => {
                if queue.len() + samples.len() > self.samples_for_ms(MAX_QUEUE_MS) {
                    drop(queue);
                    self.shared.dropped_samples.fetch_add(samples.len() as u64, Ordering::Relaxed);
                    return false;
                }
            }
            ClockMode::Paced => {
                let full = self.samples_for_ms(PACED_BUFFER_MS);
                while queue.len() >= full {
                    if self.shared.stop.load(Ordering::Acquire) || self.shared.generation.load(Ordering::Acquire) != generation {
                        return false;
                    }
                    queue = self
                        .shared
                        .changed
                        .wait_timeout(queue, Duration::from_millis(50))
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .0;
                }
                if self.shared.generation.load(Ordering::Acquire) != generation {
                    return false;
                }
            }
        }
        queue.extend(samples);
        drop(queue);
        self.shared.changed.notify_all();
        true
    }

    /// Drop everything queued and close the output, e.g. when the source
    /// pauses or another source takes over. The next samples start a new
    /// stream. Does not wait for the output to close.
    pub fn reset(&self) {
        self.shared.queue().clear();
        self.shared.generation.fetch_add(1, Ordering::AcqRel);
        self.shared.reset.store(true, Ordering::Release);
        self.shared.changed.notify_all();
    }

    pub fn status(&self) -> LiveSinkStatus {
        let s = &self.shared;
        LiveSinkStatus {
            buffered_ms: s.buffered_ms.load(Ordering::Relaxed),
            correction_ppm: s.correction_ppm.load(Ordering::Relaxed),
            underruns: s.underruns.load(Ordering::Relaxed),
            dropped_ms: s.dropped_samples.load(Ordering::Relaxed) * 1000
                / (u64::from(self.rate) * u64::from(self.channels)).max(1),
            output_open: s.output_open.load(Ordering::Relaxed),
        }
    }

    /// How long audio pushed now takes until it is heard: queue, ring and
    /// device buffer, averaged over a second of playback. Realtime streams
    /// only, `None` for paced ones and until a stream has played for a
    /// second. For senders that delay their video to match (Bluetooth delay
    /// reporting).
    pub fn latency(&self) -> Option<Duration> {
        let ms = self.shared.average_ms.load(Ordering::Relaxed);
        (self.mode == ClockMode::Realtime && ms > 0).then(|| Duration::from_millis(ms))
    }

    fn samples_for_ms(&self, ms: u64) -> usize {
        samples_for_ms(ms, self.rate, self.channels)
    }
}

impl LiveSink {
    /// Stops the sink and waits until its output is closed. Later pushes
    /// return `false`. For a sink shared with a feeding thread, which may
    /// still hold it.
    pub fn close(&self) {
        self.shared.stop.store(true, Ordering::Release);
        self.shared.changed.notify_all();
        let handle = self.handle.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
        if let Some(handle) = handle {
            let _ = handle.join();
        }
    }

    pub fn is_closed(&self) -> bool {
        self.shared.stop.load(Ordering::Acquire)
    }
}

impl Drop for LiveSink {
    fn drop(&mut self) {
        self.close();
    }
}

fn samples_for_ms(ms: u64, rate: u32, channels: u16) -> usize {
    usize::try_from(ms * u64::from(rate) / 1000).unwrap_or(usize::MAX) * usize::from(channels)
}

/// The sink thread's state.
struct Worker {
    cfg: LiveSinkConfig,
    dsp_handle: Option<DspHandle>,
    software_gain: Option<Arc<AtomicU8>>,
    vu_meter_enabled: bool,
    changes_tx: Sender<StateChangeEvent>,
    shared: Arc<Shared>,
    output: Option<AudioOutput>,
    buf: AudioBuffer<f32>,
    /// Realtime streams only.
    drift: Option<Drift>,
    primed: bool,
    /// Ran dry; counts as an underrun if audio comes again without a reset.
    starved: bool,
    retry_at: Option<Instant>,
    /// When the output was opened.
    opened_at: Option<Instant>,
    scratch: Vec<f32>,
    /// Audio for the output not yet making up a whole chunk (the drift
    /// resampler's output length varies by a few frames).
    pending: Vec<f32>,
}

/// Drift correction state of a realtime stream.
struct Drift {
    resampler: Async<f32>,
    controller: DriftController,
    window: LevelWindow,
    channel_in: Vec<Vec<f32>>,
    channel_out: Vec<Vec<f32>>,
    interleaved: Vec<f32>,
}

impl Drift {
    fn new(channels: usize) -> Result<Self> {
        // Septic polynomial interpolation: at ratios this close to 1 it is
        // transparent, and far cheaper than sinc on a Pi Zero.
        let resampler = Async::<f32>::new_poly(
            1.0,
            2.0f64.mul_add(MAX_ADJUST, 1.0),
            PolynomialDegree::Septic,
            CHUNK_FRAMES,
            channels,
            FixedAsync::Input,
        )
        .map_err(|e| anyhow::anyhow!("drift resampler: {e}"))?;
        let out_max = resampler.output_frames_max();
        Ok(Self {
            resampler,
            controller: DriftController::new(0.0),
            window: LevelWindow::new(Instant::now()),
            channel_in: vec![Vec::with_capacity(CHUNK_FRAMES); channels],
            channel_out: vec![vec![0.0; out_max]; channels],
            interleaved: Vec::with_capacity(out_max * channels),
        })
    }

    fn reset(&mut self) {
        self.resampler.reset();
        self.controller.reset();
        self.window = LevelWindow::new(Instant::now());
    }

    /// Resample one chunk of interleaved input into `self.interleaved`.
    fn process(&mut self, input: &[f32], channels: usize) -> Result<()> {
        for ch in &mut self.channel_in {
            ch.clear();
        }
        for frame in input.chunks_exact(channels) {
            for (ch, &s) in self.channel_in.iter_mut().zip(frame) {
                ch.push(s);
            }
        }
        let frames = self.channel_in[0].len();
        let input = SequentialSliceOfVecs::new(&self.channel_in, channels, frames)
            .map_err(|e| anyhow::anyhow!("resampler input: {e}"))?;
        let out_max = self.resampler.output_frames_max();
        let mut output = SequentialSliceOfVecs::new_mut(&mut self.channel_out, channels, out_max)
            .map_err(|e| anyhow::anyhow!("resampler output: {e}"))?;
        let (_, out_frames) = self
            .resampler
            .process_into_buffer(&input, &mut output, None)
            .map_err(|e| anyhow::anyhow!("resample: {e}"))?;
        self.interleaved.clear();
        for frame in 0..out_frames {
            for ch in &self.channel_out {
                self.interleaved.push(ch[frame]);
            }
        }
        Ok(())
    }

    /// Record the queue level; once a second, update the speed.
    fn observe(&mut self, now: Instant, level_ms: u64, shared: &Shared) {
        #[allow(clippy::cast_precision_loss)]
        let Some((average, seconds)) = self.window.add(now, level_ms as f64) else {
            return;
        };
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        shared.average_ms.store(average.round().max(1.0) as u64, Ordering::Relaxed);
        let ratio = self.controller.update(average, seconds);
        log::trace!(
            "drift: level {average:.1} ms (filtered {:.1}, target {:.0}), ratio {ratio:.6}",
            self.controller.filtered_ms.unwrap_or(average),
            self.controller.target_ms
        );
        if let Err(e) = self.resampler.set_resample_ratio_relative(ratio, true) {
            warn!("drift correction: {e}");
        }
        #[allow(clippy::cast_possible_truncation)]
        let ppm = ((1.0 / ratio - 1.0) * 1e6).round() as i64;
        shared.correction_ppm.store(ppm, Ordering::Relaxed);
    }
}

impl Worker {
    fn new(
        cfg: LiveSinkConfig,
        dsp_handle: Option<DspHandle>,
        software_gain: Option<Arc<AtomicU8>>,
        vu_meter_enabled: bool,
        changes_tx: Sender<StateChangeEvent>,
        shared: Arc<Shared>,
    ) -> Self {
        let spec = AudioSpec::new(cfg.rate, Channels::Discrete(cfg.channels));
        Self {
            buf: AudioBuffer::new(spec, CHUNK_FRAMES),
            cfg,
            dsp_handle,
            software_gain,
            vu_meter_enabled,
            changes_tx,
            shared,
            output: None,
            drift: None,
            primed: false,
            starved: false,
            retry_at: None,
            opened_at: None,
            scratch: Vec::new(),
            pending: Vec::new(),
        }
    }

    const fn channels(&self) -> usize {
        self.cfg.channels as usize
    }

    fn ms(&self, samples: usize) -> u64 {
        samples as u64 * 1000 / (u64::from(self.cfg.rate) * u64::from(self.cfg.channels))
    }

    fn run(&mut self) {
        if self.cfg.mode == ClockMode::Realtime {
            match Drift::new(self.channels()) {
                Ok(drift) => self.drift = Some(drift),
                Err(e) => {
                    warn!("{}: {e:#}", self.cfg.name);
                    return;
                }
            }
        }
        while !self.shared.stop.load(Ordering::Acquire) {
            if self.shared.reset.swap(false, Ordering::AcqRel) {
                self.reset();
            }
            if let Err(e) = self.step() {
                warn!("{}: output failed, retrying in {} s: {e:#}", self.cfg.name, RETRY_AFTER.as_secs());
                if self.retry_at.is_none() {
                    let _ = self
                        .changes_tx
                        .send(StateChangeEvent::NotificationError(format!("Playback failed: {e}")));
                }
                self.reset();
                self.retry_at = Some(Instant::now() + RETRY_AFTER);
            }
        }
        self.close_output();
    }

    /// One round: prime, top up the output's ring buffer, or wait.
    fn step(&mut self) -> Result<()> {
        let queued = self.shared.queue().len();
        let ring_ms = self.output.as_ref().map_or(0, |o| o.buffered_micros() / 1000);
        // Everything not yet heard: the queue, the ring and the device's
        // buffer (driver-reported, aged since the last callback). Unlike
        // queue + ring it does not drop by a whole period at each callback.
        let level = self.ms(queued) + self.output.as_ref().map_or(0, |o| o.playback_lag_micros() / 1000);
        self.shared.buffered_ms.store(level, Ordering::Relaxed);

        if !self.primed {
            if self.retry_at.is_some_and(|at| Instant::now() < at) {
                // The output just failed: what arrives meanwhile is stale.
                self.shared.queue().clear();
                self.shared.changed.notify_all();
                self.wait(Duration::from_millis(50));
                return Ok(());
            }
            let ready = match self.cfg.mode {
                ClockMode::Realtime => {
                    if queued > 0 && self.output.is_none() {
                        // Play silence while priming, see the module docs.
                        self.open_output()?;
                    }
                    // At least a chunk queued: a device that reports a delay
                    // as large as the target would start empty and run dry
                    // at once, again and again.
                    self.output_measured() && level >= self.target_ms() && queued >= CHUNK_FRAMES * self.channels()
                }
                ClockMode::Paced => self.ms(queued) >= PACED_PRIME_MS,
            };
            if !ready {
                self.wait(Duration::from_millis(10));
                return Ok(());
            }
            self.start_playing()?;
            return Ok(());
        }

        // Sampled every round (every few ms), not only when writing: the
        // writes follow the device callbacks, and sampling only then would
        // see the level at its lows.
        let target = self.target_ms();
        if let Some(drift) = &mut self.drift {
            drift.controller.set_target(target);
            drift.observe(Instant::now(), level, &self.shared);
            if level > target + HARD_HIGH_MS {
                self.drop_to(self.ms(queued).saturating_sub(level - target));
                return Ok(());
            }
        }
        if ring_ms >= self.ring_target_ms() {
            std::thread::sleep(Duration::from_millis(2));
            return Ok(());
        }
        let channels = self.channels();
        let wanted = self
            .drift
            .as_ref()
            .map_or(CHUNK_FRAMES, |drift| drift.resampler.input_frames_next())
            * channels;
        if queued < wanted {
            if ring_ms <= STARVED_MS {
                // Ran dry: start over once enough is queued again.
                debug!("{}: ran dry, priming again", self.cfg.name);
                self.primed = false;
                self.shared.average_ms.store(0, Ordering::Relaxed);
                self.starved = true;
            } else {
                self.wait(Duration::from_millis(2));
            }
            return Ok(());
        }
        let mut chunk = std::mem::take(&mut self.scratch);
        chunk.clear();
        chunk.extend(self.shared.queue().drain(..wanted));
        self.shared.changed.notify_all();
        let result = self.write(&chunk);
        self.scratch = chunk;
        result
    }

    /// Enough is queued: open the output and start writing.
    fn start_playing(&mut self) -> Result<()> {
        if self.output.is_none() {
            self.open_output()?;
        }
        if let Some(drift) = &mut self.drift {
            // Begin at the target, counting what the device still has to
            // play: nothing is written yet, so nothing heard goes missing.
            // This also cuts a sender's start burst.
            drift.window = LevelWindow::new(Instant::now());
            let lag_ms = self.output.as_ref().map_or(0, |o| o.playback_lag_micros() / 1000);
            let chunk_ms = self.ms(CHUNK_FRAMES * self.channels());
            self.drop_to(queue_to_keep_ms(self.target_ms(), lag_ms, chunk_ms));
        }
        if std::mem::take(&mut self.starved) {
            self.shared.underruns.fetch_add(1, Ordering::Relaxed);
        }
        self.primed = true;
        Ok(())
    }

    fn open_output(&mut self) -> Result<()> {
        self.output = Some(self.open()?);
        self.opened_at = Some(Instant::now());
        self.shared.output_open.store(true, Ordering::Relaxed);
        Ok(())
    }

    /// The device period and the device's delay are known, or the driver
    /// did not report a delay in time.
    fn output_measured(&self) -> bool {
        let Some(output) = &self.output else {
            return false;
        };
        output.device_period_micros().is_some() && output.has_latency_measurement()
            || self.opened_at.is_some_and(|at| at.elapsed() >= MEASURE_TIMEOUT)
    }

    /// Drop the oldest queued audio down to `ms`.
    fn drop_to(&self, ms: u64) {
        let keep = samples_for_ms(ms, self.cfg.rate, self.cfg.channels);
        let mut queue = self.shared.queue();
        if queue.len() > keep {
            let excess = (queue.len() - keep) / self.channels() * self.channels();
            queue.drain(..excess);
            drop(queue);
            self.shared.dropped_samples.fetch_add(excess as u64, Ordering::Relaxed);
            debug!("{}: {} ms beyond the target dropped", self.cfg.name, self.ms(excess));
            self.shared.changed.notify_all();
        }
    }

    /// Write audio taken from the queue, in whole chunks; the rest waits
    /// for the next call.
    fn write(&mut self, samples: &[f32]) -> Result<()> {
        let channels = self.channels();
        match &mut self.drift {
            Some(drift) => {
                drift.process(samples, channels)?;
                self.pending.extend_from_slice(&drift.interleaved);
            }
            None => self.pending.extend_from_slice(samples),
        }
        let Some(output) = self.output.as_mut() else {
            return Ok(());
        };
        let chunk_len = CHUNK_FRAMES * channels;
        let whole = self.pending.len() / chunk_len * chunk_len;
        for chunk in self.pending[..whole].chunks_exact(chunk_len) {
            self.buf.resize_uninit(CHUNK_FRAMES);
            self.buf.copy_from_slice_interleaved(&chunk);
            output.write(GenericAudioBufferRef::F32(&self.buf))?;
        }
        self.pending.drain(..whole);
        Ok(())
    }

    /// Audio to keep in the output's ring buffer: one and a half device
    /// periods and a chunk, so every callback finds a whole period.
    fn ring_target_ms(&self) -> u64 {
        let period_ms = self.period_ms();
        let chunk_ms = self.ms(CHUNK_FRAMES * self.channels());
        (period_ms * 3 / 2 + chunk_ms).max(RING_MS)
    }

    /// Total buffered audio (queue, ring and device buffer) a realtime
    /// stream is kept at, so that about [`JITTER_MS`] stay queued.
    fn target_ms(&self) -> u64 {
        self.ring_target_ms() + self.period_ms() + JITTER_MS
    }

    fn period_ms(&self) -> u64 {
        self.output
            .as_ref()
            .and_then(AudioOutput::device_period_micros)
            .map_or(DEFAULT_PERIOD_MS, |us| us.div_ceil(1000))
    }

    fn open(&self) -> Result<AudioOutput> {
        if let Some(before_open) = &self.cfg.before_open {
            before_open();
        }
        let spec = AudioSpec::new(self.cfg.rate, Channels::Discrete(self.cfg.channels));
        let (device, is_asio) = crate::rsp::audio_host::find_device(&self.cfg.audio_device)?;
        let vu_meter = self
            .vu_meter_enabled
            .then(|| VUMeter::new(self.software_gain.clone(), self.changes_tx.clone()));
        let output = AudioOutput::new(
            spec,
            CHUNK_FRAMES as u64,
            &device,
            &self.cfg.rsp_settings,
            false,
            is_asio,
            self.dsp_handle.as_ref(),
            vu_meter,
            self.software_gain.as_ref(),
        )
        .context("failed to open audio output")?;
        info!(
            "{}: output opened, {} Hz {} ch on '{}' ({:?})",
            self.cfg.name, self.cfg.rate, self.cfg.channels, self.cfg.audio_device, self.cfg.mode
        );
        Ok(output)
    }

    fn close_output(&mut self) {
        self.opened_at = None;
        if let Some(output) = self.output.take() {
            output.flush();
            drop(output);
            self.shared.output_open.store(false, Ordering::Relaxed);
            debug!("{}: output closed", self.cfg.name);
        }
    }

    fn reset(&mut self) {
        self.close_output();
        self.primed = false;
        self.starved = false;
        self.retry_at = None;
        self.pending.clear();
        if let Some(drift) = &mut self.drift {
            drift.reset();
        }
        self.shared.correction_ppm.store(0, Ordering::Relaxed);
        self.shared.buffered_ms.store(0, Ordering::Relaxed);
        self.shared.average_ms.store(0, Ordering::Relaxed);
    }

    /// Wait for audio (or a reset or stop), at most `timeout`.
    fn wait(&self, timeout: Duration) {
        let queue = self.shared.queue();
        let _ = self.shared.changed.wait_timeout(queue, timeout);
    }
}

/// Audio to keep queued at a start, so that the queue and what the device
/// still has to play make up the target, and at least `min_ms` to write.
const fn queue_to_keep_ms(target_ms: u64, device_lag_ms: u64, min_ms: u64) -> u64 {
    let keep = target_ms.saturating_sub(device_lag_ms);
    if keep > min_ms { keep } else { min_ms }
}

/// Averages the queue level over one-second windows.
struct LevelWindow {
    start: Instant,
    sum: f64,
    count: u32,
}

impl LevelWindow {
    const fn new(now: Instant) -> Self {
        Self {
            start: now,
            sum: 0.0,
            count: 0,
        }
    }

    /// Add a level. At the end of a window: its average and length.
    fn add(&mut self, now: Instant, level_ms: f64) -> Option<(f64, f64)> {
        self.sum += level_ms;
        self.count += 1;
        let elapsed = now.duration_since(self.start);
        if elapsed < Duration::from_secs(1) {
            return None;
        }
        let average = self.sum / f64::from(self.count);
        *self = Self::new(now);
        Some((average, elapsed.as_secs_f64()))
    }
}

/// Keeps the queue of a realtime stream at its target by changing the
/// playback speed: a PI controller on the low-passed queue level.
///
/// The queue grows by `1000 · (drift − correction)` ms per second, so the
/// loop is second order with natural period [`Self::PERIOD_S`] and damping
/// [`Self::DAMPING`], slow on purpose: the level is noisy by a few ms and
/// a fast loop turns that into speed wobble. On a real device (`PipeWire`,
/// 85 ms period, sender 300 ppm fast) it settles within ±11 ms of the
/// target after about 2.5 minutes, with the correction at the drift on
/// average and about 130 ppm (0.2 cents) of wobble; a start 80 ms off
/// target overshoots by about 35 ms. The integral stops while the
/// correction is at [`MAX_ADJUST`] (anti-windup).
pub struct DriftController {
    target_ms: f64,
    filtered_ms: Option<f64>,
    integral: f64,
}

impl DriftController {
    /// Natural period of the control loop.
    pub const PERIOD_S: f64 = 240.0;
    pub const DAMPING: f64 = 0.7;
    /// Time constant of the level's low-pass filter.
    pub const FILTER_S: f64 = 10.0;

    #[must_use]
    pub const fn new(target_ms: f64) -> Self {
        Self {
            target_ms,
            filtered_ms: None,
            integral: 0.0,
        }
    }

    pub const fn reset(&mut self) {
        self.filtered_ms = None;
        self.integral = 0.0;
    }

    /// The level to keep, in ms (it follows the measured device period).
    #[allow(clippy::cast_precision_loss)]
    pub const fn set_target(&mut self, target_ms: u64) {
        self.target_ms = target_ms as f64;
    }

    fn gains() -> (f64, f64) {
        let omega = std::f64::consts::TAU / Self::PERIOD_S;
        (2.0 * Self::DAMPING * omega / 1000.0, omega * omega / 1000.0)
    }

    /// Feed the average level over the last `seconds`. Returns the
    /// resampling ratio relative to nominal: below 1 plays faster (the
    /// queue is too full), above 1 slower.
    pub fn update(&mut self, level_ms: f64, seconds: f64) -> f64 {
        let alpha = 1.0 - (-seconds / Self::FILTER_S).exp();
        let filtered = self.filtered_ms.map_or(level_ms, |f| alpha.mul_add(level_ms - f, f));
        self.filtered_ms = Some(filtered);
        let (kp, ki) = Self::gains();
        let error = filtered - self.target_ms;
        let integral = ki.mul_add(error * seconds, self.integral);
        if kp.mul_add(error, integral).abs() <= MAX_ADJUST {
            self.integral = integral;
        }
        let correction = kp.mul_add(error, self.integral).clamp(-MAX_ADJUST, MAX_ADJUST);
        1.0 - correction
    }
}

#[cfg(test)]
#[allow(clippy::cast_precision_loss)]
mod tests {
    use super::*;

    /// The queue level under a sender whose clock is `drift` off, for
    /// `seconds`, starting `start_off_ms` from the target, with ±5 ms of
    /// measurement noise. Returns the levels (relative to the target) and
    /// the corrections applied.
    fn simulate(drift: f64, start_off_ms: f64, seconds: usize) -> (Vec<f64>, Vec<f64>) {
        let target = 300.0;
        let mut controller = DriftController::new(target);
        let mut level = target + start_off_ms;
        let mut noise_state: u64 = 1;
        let (mut errors, mut corrections) = (Vec::new(), Vec::new());
        for _ in 0..seconds {
            noise_state = noise_state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let noise = ((noise_state >> 33) as f64 / f64::from(u32::MAX >> 1)).mul_add(10.0, -5.0);
            let ratio = controller.update(level + noise, 1.0);
            assert!((1.0 - MAX_ADJUST..=1.0 + MAX_ADJUST).contains(&ratio), "ratio {ratio}");
            let correction = 1.0 - ratio;
            level = 1000.0f64.mul_add(drift - correction, level);
            errors.push(level - target);
            corrections.push(correction);
        }
        (errors, corrections)
    }

    #[test]
    fn drift_is_corrected_in_both_directions() {
        for drift in [300e-6, -300e-6, 50e-6, 0.0] {
            for start in [0.0, 80.0, -80.0] {
                let (errors, corrections) = simulate(drift, start, 3000);
                let settled = &errors[1500..];
                let worst = settled.iter().fold(0.0f64, |m, e| m.max(e.abs()));
                assert!(worst < 4.0, "drift {drift} start {start}: settled error {worst} ms");
                let overshoot = errors.iter().fold(0.0f64, |m, &e| if start >= 0.0 { m.min(e) } else { m.max(e) });
                assert!(overshoot.abs() < 45.0, "drift {drift} start {start}: overshoot {overshoot} ms");
                let tail = &corrections[1500..];
                let mean = tail.iter().sum::<f64>() / tail.len() as f64;
                assert!((mean - drift).abs() < 20e-6, "drift {drift}: mean correction {mean}");
            }
        }
    }

    #[test]
    fn large_offsets_saturate_without_winding_up() {
        // Far above the target: full speed-up, and no long overshoot after.
        let (errors, corrections) = simulate(0.0, 2_000.0, 5000);
        assert!((corrections[0] - MAX_ADJUST).abs() < 1e-12);
        let undershoot = errors.iter().fold(0.0f64, |m, &e| m.min(e));
        assert!(undershoot > -120.0, "undershoot {undershoot} ms");
        assert!(errors[4000..].iter().all(|e| e.abs() < 4.0));
    }

    #[test]
    fn a_start_counts_what_the_device_still_plays() {
        assert_eq!(queue_to_keep_ms(375, 0, 11), 375);
        assert_eq!(queue_to_keep_ms(375, 120, 11), 255);
        assert_eq!(queue_to_keep_ms(375, 370, 11), 11);
        assert_eq!(queue_to_keep_ms(375, 400, 11), 11);
    }

    #[test]
    fn level_window_averages_once_a_second() {
        let t0 = Instant::now();
        let mut window = LevelWindow::new(t0);
        assert_eq!(window.add(t0, 100.0), None);
        assert_eq!(window.add(t0 + Duration::from_millis(500), 200.0), None);
        let (average, seconds) = window.add(t0 + Duration::from_millis(1000), 300.0).unwrap();
        assert!((average - 200.0).abs() < 1e-9);
        assert!((seconds - 1.0).abs() < 1e-9);
        assert_eq!(window.add(t0 + Duration::from_millis(1100), 50.0), None);
    }

    #[test]
    fn sample_counts_follow_the_format() {
        assert_eq!(samples_for_ms(1000, 44_100, 2), 88_200);
        assert_eq!(samples_for_ms(10, 48_000, 1), 480);
    }
}
