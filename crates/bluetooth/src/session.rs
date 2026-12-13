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

pub struct Session {
    pub fd: OwnedFd,
    pub read_mtu: u16,
    pub codec: Arc<dyn A2dpCodec>,
    pub config: Vec<u8>,
    pub device: String,
    pub stop: Arc<AtomicBool>,
    pub events: broadcast::Sender<BluetoothEvent>,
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
    // (timestamp, decoded frames) of the previous packet, for skip detection.
    // The first packet is only a reference: it decodes short (codec latency).
    let mut last_ts: Option<(u32, u32)> = None;
    let mut ts_packets = 0u32;
    let mut skipped_frames = 0u64;
    let mut timing_logged = 0;
    let mut last_arrival: Option<Instant> = None;
    let mut stats = StreamStats::default();
    let mut last_report = Instant::now();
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

        let Some(rtp) = rtp::parse(&packet[..n]) else {
            stats.bad_packets += 1;
            continue;
        };
        stats.lost_packets += lost_before(&mut last_seq, rtp.sequence);

        pcm.clear();
        match decoder.decode(rtp.payload, &mut pcm) {
            Ok(()) | Err(DecodeError::Incomplete) => stats.packets += 1,
            Err(DecodeError::Bad(e)) => {
                log::debug!("decode error: {e}");
                stats.decode_errors += 1;
            }
        }
        let frames = u32::try_from(pcm.len() / 2).unwrap_or(u32::MAX);
        if let Some((prev_ts, prev_frames)) = last_ts {
            let delta = rtp.timestamp.wrapping_sub(prev_ts);
            if timing_logged < 5 {
                timing_logged += 1;
                log::debug!("RTP timestamp +{delta}, previous packet decoded to {prev_frames} frames");
            }
            // Ignore the first packet (codec latency) and packets that
            // decoded to nothing (fragments).
            if ts_packets >= 2 && prev_frames > 0 && delta > prev_frames && delta < rate {
                skipped_frames += u64::from(delta - prev_frames);
                stats.sender_skipped_ms = skipped_frames * 1000 / u64::from(rate);
            }
        }
        last_ts = Some((rtp.timestamp, frames));
        ts_packets = ts_packets.saturating_add(1);
        if !pcm.is_empty() {
            sink.push(&pcm);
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

#[cfg(test)]
mod tests {
    use super::lost_before;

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
