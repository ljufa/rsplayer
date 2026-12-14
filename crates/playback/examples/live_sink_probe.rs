//! Drives a `LiveSink` on a real audio device, the way a receiver plugin
//! would, and prints its status every 5 s.
//!
//! ```text
//! cargo run -p playback --example live_sink_probe -- <paced|realtime> [seconds] [drift_ppm] [amplitude] [device]
//! ```
//!
//! - `paced`: a source that produces as fast as `push` lets it (librespot).
//!   The produced rate must settle at the nominal rate.
//! - `realtime`: a sender that sends 10 ms packets on its own clock, which
//!   runs `drift_ppm` fast (negative: slow) against the system clock. The
//!   correction must settle near `drift_ppm` plus the sound card's own
//!   offset from the system clock, with the buffer back at the target.
//!
//! Plays a 440 Hz sine at `amplitude` (default 0: silence).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use api_models::settings::RsPlayerSettings;
use playback::rsp::live_sink::{ClockMode, LiveSink, LiveSinkConfig};

const RATE: u32 = 44_100;
const CHANNELS: u16 = 2;

fn main() -> anyhow::Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = match args.first().map(String::as_str) {
        Some("paced") => ClockMode::Paced,
        Some("realtime") => ClockMode::Realtime,
        _ => anyhow::bail!("usage: live_sink_probe <paced|realtime> [seconds] [drift_ppm] [amplitude] [device]"),
    };
    let seconds: u64 = args.get(1).map_or(Ok(60), |s| s.parse())?;
    let drift_ppm: f64 = args.get(2).map_or(Ok(300.0), |s| s.parse())?;
    let amplitude: f32 = args.get(3).map_or(Ok(0.0), |s| s.parse())?;
    let device = args.get(4).cloned().unwrap_or_else(|| "default".to_string());

    let (changes_tx, _) = tokio::sync::broadcast::channel(64);
    let sink = Arc::new(LiveSink::start(
        LiveSinkConfig {
            rate: RATE,
            channels: CHANNELS,
            mode,
            audio_device: device,
            rsp_settings: RsPlayerSettings::default(),
            name: "live-sink-probe".to_string(),
            before_open: None,
        },
        None,
        None,
        false,
        changes_tx,
    )?);

    let stop = Arc::new(AtomicBool::new(false));
    let produced = Arc::new(AtomicU64::new(0));
    let producer = {
        let (sink, stop, produced) = (sink.clone(), stop.clone(), produced.clone());
        std::thread::spawn(move || {
            let mut phase = 0.0f32;
            #[allow(clippy::cast_precision_loss)]
            let step = std::f32::consts::TAU * 440.0 / RATE as f32;
            let mut packet = |frames: usize| -> Vec<f32> {
                let mut out = Vec::with_capacity(frames * usize::from(CHANNELS));
                for _ in 0..frames {
                    let s = amplitude * phase.sin();
                    phase = (phase + step) % std::f32::consts::TAU;
                    out.extend(std::iter::repeat_n(s, usize::from(CHANNELS)));
                }
                out
            };
            let start = Instant::now();
            let frames_per_packet = 441; // 10 ms
            let mut sent: u64 = 0;
            while !stop.load(Ordering::Relaxed) {
                if mode == ClockMode::Realtime {
                    // The sender's clock runs drift_ppm fast: packet n is
                    // due at n * 10 ms / (1 + drift).
                    #[allow(clippy::cast_precision_loss)]
                    let due = Duration::from_secs_f64(sent as f64 * 0.01 / drift_ppm.mul_add(1e-6, 1.0));
                    if let Some(wait) = due.checked_sub(start.elapsed()) {
                        std::thread::sleep(wait);
                    }
                }
                sink.push(&packet(frames_per_packet));
                sent += 1;
                produced.fetch_add(frames_per_packet as u64, Ordering::Relaxed);
            }
        })
    };

    let start = Instant::now();
    let mut last = (Instant::now(), 0u64);
    while start.elapsed() < Duration::from_secs(seconds) {
        std::thread::sleep(Duration::from_secs(5));
        let now = Instant::now();
        let total = produced.load(Ordering::Relaxed);
        #[allow(clippy::cast_precision_loss)]
        let rate = (total - last.1) as f64 / now.duration_since(last.0).as_secs_f64();
        last = (now, total);
        let s = sink.status();
        println!(
            "t={:>4}s buffered={:>4} ms correction={:>+5} ppm underruns={} dropped={} ms produced={rate:.0} Hz output_open={}",
            start.elapsed().as_secs(),
            s.buffered_ms,
            s.correction_ppm,
            s.underruns,
            s.dropped_ms,
            s.output_open
        );
    }
    stop.store(true, Ordering::Relaxed);
    sink.reset();
    producer.join().ok();
    Ok(())
}
