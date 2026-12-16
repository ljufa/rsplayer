//! A2DP SBC "Codec Specific Information Elements" (A2DP spec, section 4.3.2).
//!
//! Four bytes:
//! - byte 0: sampling frequency (high nibble) | channel mode (low nibble)
//! - byte 1: block length (high nibble) | subbands (bits 3-2) | allocation (bits 1-0)
//! - byte 2: minimum bitpool
//! - byte 3: maximum bitpool

use super::pick;

pub(super) const FREQ_16000: u8 = 0x80;
pub(super) const FREQ_32000: u8 = 0x40;
pub(super) const FREQ_44100: u8 = 0x20;
pub(super) const FREQ_48000: u8 = 0x10;

pub(super) const MODE_MONO: u8 = 0x08;
pub(super) const MODE_DUAL: u8 = 0x04;
pub(super) const MODE_STEREO: u8 = 0x02;
pub(super) const MODE_JOINT: u8 = 0x01;

pub(super) const BLOCKS_4: u8 = 0x80;
pub(super) const BLOCKS_8: u8 = 0x40;
pub(super) const BLOCKS_12: u8 = 0x20;
pub(super) const BLOCKS_16: u8 = 0x10;

pub(super) const SUBBANDS_4: u8 = 0x08;
pub(super) const SUBBANDS_8: u8 = 0x04;

pub(super) const ALLOC_SNR: u8 = 0x02;
pub(super) const ALLOC_LOUDNESS: u8 = 0x01;

/// Highest bitpool we accept. 53 is the A2DP "high quality" recommendation
/// for joint stereo at 44.1/48 kHz, and many phones go no higher anyway.
pub(super) const MAX_BITPOOL: u8 = 53;
pub(super) const MIN_BITPOOL: u8 = 2;

/// What we advertise: everything SBC allows.
pub(super) fn capabilities() -> Vec<u8> {
    vec![
        FREQ_16000 | FREQ_32000 | FREQ_44100 | FREQ_48000 | MODE_MONO | MODE_DUAL | MODE_STEREO | MODE_JOINT,
        BLOCKS_4 | BLOCKS_8 | BLOCKS_12 | BLOCKS_16 | SUBBANDS_4 | SUBBANDS_8 | ALLOC_SNR | ALLOC_LOUDNESS,
        MIN_BITPOOL,
        MAX_BITPOOL,
    ]
}

/// Pick one configuration out of the remote's capabilities. `BlueZ` only calls
/// this when *we* initiate the stream. Phones normally pick and call
/// `SetConfiguration` instead, but the method is mandatory.
pub(super) fn select(caps: &[u8]) -> Option<Vec<u8>> {
    let [b0, b1, min_bp, max_bp] = *caps else {
        return None;
    };
    let freq = pick(&[FREQ_48000, FREQ_44100, FREQ_32000, FREQ_16000], b0)?;
    let mode = pick(&[MODE_JOINT, MODE_STEREO, MODE_DUAL, MODE_MONO], b0)?;
    let blocks = pick(&[BLOCKS_16, BLOCKS_12, BLOCKS_8, BLOCKS_4], b1)?;
    let subbands = pick(&[SUBBANDS_8, SUBBANDS_4], b1)?;
    let alloc = pick(&[ALLOC_LOUDNESS, ALLOC_SNR], b1)?;
    let min = min_bp.max(MIN_BITPOOL);
    let max = max_bp.min(MAX_BITPOOL);
    if min > max {
        return None;
    }
    Some(vec![freq | mode, blocks | subbands | alloc, min, max])
}

/// Sample rate of a negotiated configuration.
pub(super) fn sample_rate(config: &[u8]) -> Option<u32> {
    let b0 = *config.first()?;
    [
        (FREQ_48000, 48_000),
        (FREQ_44100, 44_100),
        (FREQ_32000, 32_000),
        (FREQ_16000, 16_000),
    ]
    .into_iter()
    .find(|(bit, _)| b0 & bit != 0)
    .map(|(_, rate)| rate)
}

pub(super) fn describe(config: &[u8]) -> String {
    let [b0, b1, min, max] = *config else {
        return format!("invalid SBC config {config:02x?}");
    };
    let mode = match b0 & 0x0f {
        MODE_MONO => "mono",
        MODE_DUAL => "dual channel",
        MODE_STEREO => "stereo",
        MODE_JOINT => "joint stereo",
        _ => "?",
    };
    let blocks = match b1 & 0xf0 {
        BLOCKS_4 => 4,
        BLOCKS_8 => 8,
        BLOCKS_12 => 12,
        BLOCKS_16 => 16,
        _ => 0,
    };
    let subbands = if b1 & SUBBANDS_8 != 0 { 8 } else { 4 };
    format!(
        "SBC {} Hz, {mode}, {blocks} blocks, {subbands} subbands, bitpool {min}-{max}",
        sample_rate(config).unwrap_or(0)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_best_from_full_caps() {
        let cfg = select(&capabilities()).unwrap();
        assert_eq!(cfg, vec![FREQ_48000 | MODE_JOINT, BLOCKS_16 | SUBBANDS_8 | ALLOC_LOUDNESS, 2, 53]);
        assert_eq!(sample_rate(&cfg), Some(48_000));
    }

    #[test]
    fn clamps_bitpool() {
        let cfg = select(&[FREQ_44100 | MODE_STEREO, BLOCKS_16 | SUBBANDS_8 | ALLOC_SNR, 10, 250]).unwrap();
        assert_eq!(&cfg[2..], &[10, MAX_BITPOOL]);
        assert_eq!(sample_rate(&cfg), Some(44_100));
    }
}
