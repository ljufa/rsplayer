//! One streaming session: read RTP packets from the acquired transport
//! socket, decode, push to the sink. Runs on its own thread until the
//! socket closes or `stop` is set. Codec- and sink-agnostic.

use std::fs::File;
use std::io::{ErrorKind, Read};
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use rustix::net::sockopt::{Timeout, set_socket_timeout};
use tokio::sync::broadcast;

use crate::codec::{A2dpCodec, DecodeError};
use crate::event::{BluetoothEvent, StreamStats};
use crate::rtp;
use crate::sink::{PcmSink, PcmSinkFactory};

const STATS_INTERVAL: Duration = Duration::from_secs(10);
/// How often the sink's latency is checked, and how much it must change
/// before the phone is told again (each report makes it re-adjust A/V sync).
const LATENCY_INTERVAL: Duration = Duration::from_secs(1);
const LATENCY_STEP: Duration = Duration::from_millis(10);
/// Weight of a new latency measurement in the smoothed value, once per
/// [`LATENCY_INTERVAL`]. 0.25 is a time constant of about 3.5 s.
const LATENCY_SMOOTHING: f64 = 0.25;

pub struct Session {
    pub fd: OwnedFd,
    pub read_mtu: u16,
    pub codec: Arc<dyn A2dpCodec>,
    pub config: Vec<u8>,
    pub device: String,
    pub stop: Arc<AtomicBool>,
    pub events: broadcast::Sender<BluetoothEvent>,
    /// Where to send the sink's latency for delay reports. `None` when
    /// delay reporting is off.
    pub latency: Option<tokio::sync::watch::Sender<Duration>>,
}

/// Run one session. `sink` is the one kept from the previous session and is
/// reused if the format matches. It is handed back for the next one.
pub fn run(session: Session, sink: Option<Box<dyn PcmSink>>, factory: &dyn PcmSinkFactory) -> (Result<()>, Option<Box<dyn PcmSink>>) {
    let Some(format) = session.codec.stream_format(&session.config) else {
        return (
            Err(anyhow!("bad {} configuration {:02x?}", session.codec.kind().name(), session.config)),
            sink,
        );
    };
    let mut sink = match sink {
        Some(sink) if sink.format() == format => {
            log::debug!("reusing open sink at {} Hz", format.sample_rate);
            sink
        }
        _ => match factory.open(format) {
            Ok(sink) => sink,
            Err(e) => return (Err(e), None),
        },
    };
    let result = stream(session, sink.as_mut());
    // Stop at once on pause instead of playing out the buffer.
    sink.reset();
    (result, Some(sink))
}

/// Packets missing before the one with `sequence`, given the newest
/// sequence number so far, which it updates. A late or repeated packet is
/// behind the newest one: it counts as nothing and leaves the newest as it
/// is, so the next packet is not counted as a gap either.
fn lost_before(newest: &mut Option<u16>, sequence: u16) -> u64 {
    let Some(prev) = *newest else {
        *newest = Some(sequence);
        return 0;
    };
    let gap = sequence.wrapping_sub(prev.wrapping_add(1));
    // Half the sequence space: anything further ahead is behind.
    if gap >= 0x8000 {
        return 0;
    }
    *newest = Some(sequence);
    u64::from(gap)
}

#[allow(clippy::too_many_lines)] // one receive loop, easier to follow in one piece
fn stream(session: Session, sink: &mut dyn PcmSink) -> Result<()> {
    log::info!(
        "streaming from {:?}: {}, read MTU {}",
        session.device,
        session.codec.describe(&session.config),
        session.read_mtu
    );
    let mut decoder = session.codec.new_decoder(&session.config)?;
    let uses_rtp = session.codec.uses_rtp();
    // BlueZ hands the transport over non-blocking: reads must block (up to
    // the receive timeout below), or this loop spins on EAGAIN.
    let flags = rustix::fs::fcntl_getfl(&session.fd)?;
    rustix::fs::fcntl_setfl(&session.fd, flags - rustix::fs::OFlags::NONBLOCK)?;
    // Wake up regularly so `stop` is noticed even if the phone goes quiet.
    set_socket_timeout(&session.fd, Timeout::Recv, Some(Duration::from_millis(200)))?;
    let mut socket = File::from(session.fd);
    sink.reset();

    let mut packet = vec![0u8; session.read_mtu.max(64) as usize];
    let mut pcm = Vec::with_capacity(8192);
    let mut last_seq: Option<u16> = None;
    let rate = session.codec.stream_format(&session.config).map_or(48_000, |f| f.sample_rate);
    let mut skips = SkipCounter::new(rate);
    let mut last_arrival: Option<Instant> = None;
    let mut stats = StreamStats::default();
    let mut last_report = Instant::now();
    let mut last_latency_check = Instant::now();
    let mut delay = DelaySmoother::default();
    let report = |stats: &StreamStats, sink: &dyn PcmSink| {
        let stats = StreamStats {
            sink: sink.status(),
            ..stats.clone()
        };
        let _ = session.events.send(BluetoothEvent::Stats {
            device: session.device.clone(),
            stats,
        });
    };

    while !session.stop.load(Ordering::Relaxed) {
        let n = match socket.read(&mut packet) {
            Ok(0) => {
                log::info!("transport closed by remote");
                break;
            }
            Ok(n) => {
                let now = Instant::now();
                if let Some(prev) = last_arrival {
                    let gap = u64::try_from(now.duration_since(prev).as_millis()).unwrap_or(u64::MAX);
                    stats.max_packet_gap_ms = stats.max_packet_gap_ms.max(gap);
                }
                last_arrival = Some(now);
                n
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {
                continue;
            }
            Err(e) => {
                log::info!("transport read ended: {e}");
                break;
            }
        };

        let mut timestamp = None;
        let payload = if uses_rtp {
            let Some(rtp) = rtp::parse(&packet[..n]) else {
                stats.bad_packets += 1;
                continue;
            };
            stats.lost_packets += lost_before(&mut last_seq, rtp.sequence);
            timestamp = Some(rtp.timestamp);
            rtp.payload
        } else {
            // aptX classic: bare codewords, no sequence numbers (losses show
            // up as decode errors when the decoder resynchronises).
            &packet[..n]
        };

        pcm.clear();
        match decoder.decode(payload, &mut pcm) {
            Ok(()) | Err(DecodeError::Incomplete) => stats.packets += 1,
            Err(DecodeError::Bad(e)) => {
                log::debug!("decode error: {e}");
                stats.decode_errors += 1;
            }
        }
        if let Some(ts) = timestamp {
            skips.packet(ts, u32::try_from(pcm.len() / 2).unwrap_or(u32::MAX));
            stats.sender_skipped_ms = skips.skipped_ms();
        }
        if !pcm.is_empty() {
            sink.push(&pcm);
        }
        if let Some(tx) = &session.latency
            && last_latency_check.elapsed() >= LATENCY_INTERVAL
        {
            last_latency_check = Instant::now();
            if let Some(latency) = sink.latency().map(|measured| delay.update(measured)) {
                tx.send_if_modified(|reported| {
                    let changed = latency.abs_diff(*reported) >= LATENCY_STEP;
                    if changed {
                        *reported = latency;
                    }
                    changed
                });
            }
        }
        if last_report.elapsed() >= STATS_INTERVAL {
            report(&stats, sink);
            stats.max_packet_gap_ms = 0;
            last_report = Instant::now();
        }
    }
    report(&stats, sink);
    Ok(())
}

/// Audio the sender skipped, from the RTP timestamps.
///
/// RTP timestamps count samples (RFC 3550, for Opus RFC 7587 at 48 kHz). The
/// step from one packet to the next is then the number of frames the
/// previous packet decoded to, and a larger step is audio the sender
/// dropped, for example when its radio could not keep up.
///
/// Not every sender counts samples. Android's Opus encoder for A2DP counts
/// packets: the timestamp goes up by 1 per packet while each packet decodes
/// to 960 frames (20 ms). A step smaller than the decoded frames is never a
/// skip, so such a stream counts no skips, and skips from such a sender go
/// unnoticed. Playback does not depend on the timestamps: the decoded audio
/// goes to the sink as it comes.
///
/// Not counted either:
/// - the step after the first packet: the first packet decodes short (codec
///   latency, AAC and Opus)
/// - the step after a packet that decoded to nothing (a fragment)
/// - a step of a second or more: a jump (the sender restarted its clock),
///   not a skip
///
/// The first steps are logged at debug level, to see which clock a sender
/// uses.
struct SkipCounter {
    rate: u32,
    /// Timestamp and decoded frames of the previous packet.
    previous: Option<(u32, u32)>,
    packets: u32,
    skipped_frames: u64,
}

/// How many timestamp steps are logged at the start of a stream.
const LOGGED_STEPS: u32 = 5;

impl SkipCounter {
    const fn new(rate: u32) -> Self {
        Self {
            rate,
            previous: None,
            packets: 0,
            skipped_frames: 0,
        }
    }

    /// A packet with RTP timestamp `timestamp` decoded to `frames` frames.
    fn packet(&mut self, timestamp: u32, frames: u32) {
        if let Some((previous, previous_frames)) = self.previous {
            let step = timestamp.wrapping_sub(previous);
            if self.packets <= LOGGED_STEPS {
                log::debug!("RTP timestamp +{step}, previous packet decoded to {previous_frames} frames");
            }
            if self.packets >= 2 && previous_frames > 0 && step > previous_frames && step < self.rate {
                self.skipped_frames += u64::from(step - previous_frames);
            }
        }
        self.previous = Some((timestamp, frames));
        self.packets = self.packets.saturating_add(1);
    }

    fn skipped_ms(&self) -> u64 {
        self.skipped_frames * 1000 / u64::from(self.rate.max(1))
    }
}

/// The sink's latency, smoothed before it is reported to the phone.
///
/// Each report makes the phone re-adjust the A/V sync of videos. The
/// measurement swings by tens of milliseconds from one second to the next
/// (bursty packets, the device's period), more in the first seconds of a
/// stream. A moving average keeps such swings away from the phone and
/// still follows real changes, such as a sink that changes its target. The
/// first measurement replaces the estimate reported before the stream,
/// unsmoothed.
#[derive(Default)]
struct DelaySmoother {
    smoothed_ms: Option<f64>,
}

impl DelaySmoother {
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    fn update(&mut self, measured: Duration) -> Duration {
        let measured_ms = measured.as_secs_f64() * 1000.0;
        let smoothed = self
            .smoothed_ms
            .map_or(measured_ms, |previous| LATENCY_SMOOTHING.mul_add(measured_ms - previous, previous));
        self.smoothed_ms = Some(smoothed);
        Duration::from_millis(smoothed.round() as u64)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{DelaySmoother, SkipCounter, lost_before};

    fn smoothed(measured: &[u64]) -> Vec<u64> {
        let mut delay = DelaySmoother::default();
        measured
            .iter()
            .map(|&ms| u64::try_from(delay.update(Duration::from_millis(ms)).as_millis()).unwrap())
            .collect()
    }

    #[test]
    fn delay_starts_with_the_first_measurement() {
        assert_eq!(smoothed(&[430])[0], 430);
    }

    /// Measurements that swing around 450 ms: the reported delay moves by
    /// a quarter of each swing at most.
    #[test]
    fn delay_swings_are_damped() {
        let measured = [429, 463, 445, 470, 440, 455, 450, 462, 441, 451];
        let reported = smoothed(&measured);
        for pair in reported.windows(2) {
            assert!(pair[0].abs_diff(pair[1]) <= 10, "{reported:?}");
        }
        assert!(reported.iter().all(|ms| (429..=463).contains(ms)), "{reported:?}");
    }

    /// The sink lowers its target by 150 ms: the reported delay follows
    /// within seconds.
    #[test]
    fn delay_follows_a_real_change() {
        let mut measured = vec![450; 5];
        measured.extend([300; 15]);
        let reported = smoothed(&measured);
        assert!(reported[5] > 400, "{reported:?}");
        assert!(reported[19].abs_diff(300) < 10, "{reported:?}");
    }

    /// Feed packets with these timestamp steps and decoded frames, starting
    /// at `start`.
    fn skipped_ms(rate: u32, start: u32, packets: &[(u32, u32)]) -> u64 {
        let mut skips = SkipCounter::new(rate);
        let mut timestamp = start;
        for &(step, frames) in packets {
            timestamp = timestamp.wrapping_add(step);
            skips.packet(timestamp, frames);
        }
        skips.skipped_ms()
    }

    #[test]
    fn sample_clock_counts_skips() {
        // SBC at 48 kHz: 128 frames per packet, the timestamp steps by 128.
        assert_eq!(skipped_ms(48_000, 0, &[(0, 128); 100]), 0);
        let mut packets = vec![(128, 128); 10];
        // 480 frames (10 ms) missing before one packet.
        packets.push((128 + 480, 128));
        packets.extend([(128, 128); 10]);
        assert_eq!(skipped_ms(48_000, 0, &packets), 10);
    }

    /// Android's Opus encoder steps the timestamp by 1 per packet, while
    /// each packet decodes to 960 frames.
    #[test]
    fn packet_clock_counts_no_skips() {
        assert_eq!(skipped_ms(48_000, 7, &[(1, 960); 500]), 0);
    }

    #[test]
    fn first_packet_fragments_and_jumps_are_not_skips() {
        // The first packet decodes short (codec latency).
        assert_eq!(skipped_ms(48_000, 0, &[(0, 312), (960, 960), (960, 960)]), 0);
        // A fragment decodes to nothing, the next packet carries its audio.
        assert_eq!(
            skipped_ms(48_000, 0, &[(0, 960), (960, 960), (960, 0), (960, 1920), (1920, 960)]),
            0
        );
        // A jump of a second or more.
        assert_eq!(skipped_ms(48_000, 0, &[(0, 960), (960, 960), (960 + 48_000, 960), (960, 960)]), 0);
    }

    #[test]
    fn skips_across_the_timestamp_wrap() {
        let packets = [(0, 128), (128, 128), (128, 128), (128 + 480, 128), (128, 128)];
        assert_eq!(skipped_ms(48_000, u32::MAX - 300, &packets), 10);
    }

    #[test]
    fn counts_gaps_but_not_late_packets() {
        let mut newest = None;
        assert_eq!(lost_before(&mut newest, 10), 0);
        assert_eq!(lost_before(&mut newest, 11), 0);
        // 12 and 13 missing.
        assert_eq!(lost_before(&mut newest, 14), 2);
        // 13 arrives late, then a repeat of 14: neither is a loss, and 15
        // follows 14 without a gap.
        assert_eq!(lost_before(&mut newest, 13), 0);
        assert_eq!(lost_before(&mut newest, 14), 0);
        assert_eq!(lost_before(&mut newest, 15), 0);
        // Across the wrap.
        let mut newest = Some(u16::MAX - 1);
        assert_eq!(lost_before(&mut newest, u16::MAX), 0);
        assert_eq!(lost_before(&mut newest, 1), 1);
    }
}
