//! Opus as Android sends it: A2DP vendor codec 0xFF, vendor 0x000000E0
//! (Google), codec 0x0001. Decoded with the pure-Rust `opus-rs` crate.
//!
//! Capability/configuration bytes (AOSP `a2dp_vendor_opus_constants.h`), seven:
//! - bytes 0-3: vendor id, little-endian (`e0 00 00 00`)
//! - bytes 4-5: codec id, little-endian (`01 00`)
//! - byte 6: channel mode (bits 0-2: 0x01 mono, 0x02 stereo, 0x04 dual mono),
//!   frame size (0x08 10 ms, 0x10 20 ms), sampling frequency (0x80 48 kHz,
//!   the only rate). No bitrate field: Android uses 256 kbps for stereo.
//!
//! RTP payload: a 1-byte media header like SBC's (F/S/L bits, frame count in
//! the low nibble), then one Opus packet (20 ms = 960 samples at 48 kHz).
//! Android always sends one frame and never fragments.

use super::{A2dpCodec, CodecKind, DecodeError, PacketDecoder, pick};
use crate::sink::{CHANNELS, StreamFormat};

const VENDOR_ID: [u8; 4] = 0x0000_00e0u32.to_le_bytes();
const CODEC_ID: [u8; 2] = 0x0001u16.to_le_bytes();

const MONO: u8 = 0x01;
const STEREO: u8 = 0x02;
const DUAL_MONO: u8 = 0x04;
const CHANNEL_MASK: u8 = 0x07;
const FRAME_10MS: u8 = 0x08;
const FRAME_20MS: u8 = 0x10;
const FRAME_MASK: u8 = 0x18;
const RATE_48K: u8 = 0x80;

const SAMPLE_RATE: u32 = 48_000;
/// Longest Opus packet: 120 ms at 48 kHz (RFC 6716 3.2.5).
const MAX_FRAME_SAMPLES: usize = 5_760;

/// Media header bits (fragmented, start, last) and frame count.
const HDR_FRAGMENT_BITS: u8 = 0xe0;
const HDR_FRAMES: u8 = 0x0f;

pub struct Opus;

impl A2dpCodec for Opus {
    fn kind(&self) -> CodecKind {
        CodecKind::Opus
    }

    fn capabilities(&self) -> Vec<u8> {
        // The decoder handles every Opus frame size and plays mono packets on
        // both channels, so all modes are acceptable.
        info(MONO | STEREO | DUAL_MONO | FRAME_10MS | FRAME_20MS | RATE_48K)
    }

    fn select_configuration(&self, caps: &[u8]) -> Option<Vec<u8>> {
        let bits = vendor_bits(caps)?;
        if bits & RATE_48K == 0 {
            return None;
        }
        let channels = pick(&[STEREO, DUAL_MONO, MONO], bits)?;
        // Android only implements 20 ms.
        let frame = pick(&[FRAME_20MS, FRAME_10MS], bits)?;
        Some(info(channels | frame | RATE_48K))
    }

    fn stream_format(&self, config: &[u8]) -> Option<StreamFormat> {
        let bits = vendor_bits(config)?;
        (bits & RATE_48K != 0).then_some(StreamFormat { sample_rate: SAMPLE_RATE })
    }

    fn describe(&self, config: &[u8]) -> String {
        let Some(bits) = vendor_bits(config) else {
            return format!("invalid Opus config {config:02x?}");
        };
        let channels = match bits & CHANNEL_MASK {
            MONO => "mono",
            STEREO => "stereo",
            DUAL_MONO => "dual mono",
            _ => "unknown channel mode",
        };
        let frame = match bits & FRAME_MASK {
            FRAME_10MS => "10 ms",
            FRAME_20MS => "20 ms",
            _ => "unknown",
        };
        format!("Opus {SAMPLE_RATE} Hz, {channels}, {frame} frames")
    }

    fn new_decoder(&self, _config: &[u8]) -> anyhow::Result<Box<dyn PacketDecoder>> {
        Ok(Box::new(OpusPacketDecoder::new()?))
    }
}

fn info(bits: u8) -> Vec<u8> {
    let mut v = Vec::with_capacity(7);
    v.extend_from_slice(&VENDOR_ID);
    v.extend_from_slice(&CODEC_ID);
    v.push(bits);
    v
}

/// The codec byte, if `info` is Google's Opus vendor codec.
fn vendor_bits(info: &[u8]) -> Option<u8> {
    match info {
        [v0, v1, v2, v3, c0, c1, bits] if [*v0, *v1, *v2, *v3] == VENDOR_ID && [*c0, *c1] == CODEC_ID => Some(*bits),
        _ => None,
    }
}

pub struct OpusPacketDecoder {
    decoder: opus_rs::OpusDecoder,
    pcm: Vec<f32>,
}

impl OpusPacketDecoder {
    pub fn new() -> anyhow::Result<Self> {
        // Always a stereo decoder: mono packets come out on both channels.
        let decoder =
            opus_rs::OpusDecoder::new(SAMPLE_RATE.cast_signed(), CHANNELS as usize).map_err(|e| anyhow::anyhow!("Opus decoder: {e}"))?;
        Ok(Self {
            decoder,
            pcm: vec![0.0; MAX_FRAME_SAMPLES * CHANNELS as usize],
        })
    }
}

impl PacketDecoder for OpusPacketDecoder {
    fn decode(&mut self, payload: &[u8], out: &mut Vec<f32>) -> Result<(), DecodeError> {
        let [header, packet @ ..] = payload else {
            return Err(DecodeError::Bad("empty Opus payload".into()));
        };
        let frames = header & HDR_FRAMES;
        if header & HDR_FRAGMENT_BITS != 0 || frames != 1 {
            // Not seen from Android. Several frames would need self-delimiting
            // framing to split. Show the bytes in case another source does it.
            let shown = &payload[..payload.len().min(8)];
            return Err(DecodeError::Bad(format!(
                "unsupported Opus media header {header:#04x}, payload starts {shown:02x?}"
            )));
        }
        if packet.len() < 2 {
            return Err(DecodeError::Bad(format!("Opus packet of {} bytes", packet.len())));
        }
        let samples = self
            .decoder
            .decode(packet, MAX_FRAME_SAMPLES, &mut self.pcm)
            .map_err(|e| DecodeError::Bad(format!("Opus: {e}")))?;
        out.extend_from_slice(&self.pcm[..samples * CHANNELS as usize]);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Android's source capability: stereo, 20 ms, 48 kHz.
    const ANDROID_CAPS: [u8; 7] = [0xe0, 0x00, 0x00, 0x00, 0x01, 0x00, 0x92];

    #[test]
    fn selects_android_configuration() {
        let config = Opus.select_configuration(&ANDROID_CAPS).unwrap();
        assert_eq!(config, ANDROID_CAPS.to_vec());
        assert_eq!(Opus.stream_format(&config), Some(StreamFormat { sample_rate: 48_000 }));
        assert_eq!(Opus.describe(&config), "Opus 48000 Hz, stereo, 20 ms frames");
    }

    #[test]
    fn own_capabilities_are_selectable() {
        let caps = Opus.capabilities();
        assert_eq!(caps, vec![0xe0, 0x00, 0x00, 0x00, 0x01, 0x00, 0x9f]);
        assert_eq!(Opus.select_configuration(&caps), Some(ANDROID_CAPS.to_vec()));
    }

    #[test]
    fn rejects_other_vendor_codecs() {
        // aptX: vendor 0x4f (APT), codec 0x01.
        assert_eq!(Opus.select_configuration(&[0x4f, 0, 0, 0, 0x01, 0x00, 0x92]), None);
        assert_eq!(Opus.stream_format(&[0xe0, 0, 0, 0, 0x01, 0x00]), None);
    }

    const TONE_HZ: f32 = 440.0;

    #[allow(clippy::cast_precision_loss)] // test tone: small indices, exact in f32
    fn tone(i: usize) -> f32 {
        0.5 * (2.0 * std::f32::consts::PI * TONE_HZ * i as f32 / SAMPLE_RATE as f32).sin()
    }

    /// 20 ms stereo packets of a 440 Hz tone at Android's 256 kbps, each with
    /// the 1-byte media header, as A2DP RTP payloads.
    fn a2dp_payloads(count: usize) -> Vec<Vec<u8>> {
        let mut enc = opus_rs::OpusEncoder::new(48_000, 2, opus_rs::Application::Audio).unwrap();
        enc.bitrate_bps = 256_000;
        (0..count)
            .map(|p| {
                let pcm: Vec<f32> = (0..960).flat_map(|i| [tone(p * 960 + i); 2]).collect();
                let mut data = vec![0u8; 1276];
                let n = enc.encode(&pcm, 960, &mut data).unwrap();
                let mut payload = vec![0x01];
                payload.extend_from_slice(&data[..n]);
                payload
            })
            .collect()
    }

    #[test]
    fn decodes_tone_at_256_kbps() {
        let payloads = a2dp_payloads(50);
        // Note: at 256 kbps VBR the first packet is ~1030 bytes and others
        // reach ~690, above the 672-byte read MTU seen with a Pixel 10 Pro,
        // minus 12 bytes of RTP. Whether Android caps this is only visible on a real phone.
        let mut decoder = OpusPacketDecoder::new().unwrap();
        let mut pcm = Vec::new();
        for payload in &payloads {
            decoder.decode(payload, &mut pcm).unwrap();
        }
        assert_eq!(pcm.len(), 50 * 960 * 2);
        let (frames, _) = pcm.as_chunks::<2>();
        for ch in 0..2 {
            let samples: Vec<f32> = frames.iter().map(|f| f[ch]).collect();
            // Align for the codec delay, then measure SNR on the second half.
            let snr = |lag: usize| {
                let (mut sig, mut err) = (0.0f64, 0.0f64);
                for (i, &got) in samples.iter().enumerate().take(48_000).skip(24_000) {
                    let (want, got) = (f64::from(tone(i - lag)), f64::from(got));
                    sig = f64::mul_add(want, want, sig);
                    err = f64::mul_add(want - got, want - got, err);
                }
                10.0 * (sig / err).log10()
            };
            let best = (0..1000).map(snr).fold(f64::MIN, f64::max);
            // Measured 46 dB (lossy codec vs. the ideal tone).
            assert!(best > 40.0, "channel {ch}: SNR {best:.1} dB");
        }
    }

    #[test]
    fn rejects_bad_payloads() {
        let mut decoder = OpusPacketDecoder::new().unwrap();
        let mut pcm = Vec::new();
        assert!(matches!(decoder.decode(&[], &mut pcm), Err(DecodeError::Bad(_))));
        assert!(matches!(
            decoder.decode(&[0x02, 0xfc, 0xff, 0xfe], &mut pcm),
            Err(DecodeError::Bad(_))
        ));
        assert!(matches!(
            decoder.decode(&[0x81, 0xfc, 0xff, 0xfe], &mut pcm),
            Err(DecodeError::Bad(_))
        ));
        assert_eq!(pcm, Vec::<f32>::new());
    }
}
