//! aptX and aptX HD (A2DP vendor codecs), decoded with the system's
//! libfreeaptx / libopenaptx, a C library loaded at runtime (see
//! `aptx_lib.rs`): the only codecs here that are not decoded in Rust.
//!
//! Capability/configuration bytes (`PipeWire` `a2dp-codec-caps.h`):
//! - aptX: vendor 0x0000004F (APT), codec 0x0001, then one byte
//! - aptX HD: vendor 0x000000D7 (Qualcomm), codec 0x0024, one byte, 4 reserved bytes
//! - the byte: sampling frequency in the high nibble (0x1 48 kHz, 0x2 44.1 kHz,
//!   0x4 32 kHz, 0x8 16 kHz), channel mode in the low nibble (0x1 mono, 0x2 stereo)
//!
//! Media packets: aptX classic is sent **without** an RTP header, just
//! codewords (4 bytes per 4 stereo samples). aptX HD has an RTP header and
//! 6-byte codewords. Decoded PCM is 24-bit and passed on as float, so aptX
//! HD keeps its full resolution.

use super::aptx_lib::{self, Context};
use super::{A2dpCodec, CodecKind, DecodeError, PacketDecoder, pick};
use crate::sink::StreamFormat;

const FREQ_48K: u8 = 0x10;
const FREQ_44K: u8 = 0x20;
const STEREO: u8 = 0x02;
/// (bit, rate), in order of preference.
const RATES: [(u8, u32); 2] = [(FREQ_48K, 48_000), (FREQ_44K, 44_100)];

/// 4 stereo samples, 3 bytes each.
const GROUP_PCM_BYTES: usize = 24;

#[derive(Clone, Copy)]
struct Variant {
    kind: CodecKind,
    vendor: [u8; 4],
    codec: [u8; 2],
    reserved: usize,
    codeword: usize,
}

const APTX: Variant = Variant {
    kind: CodecKind::Aptx,
    vendor: 0x4fu32.to_le_bytes(),
    codec: 0x0001u16.to_le_bytes(),
    reserved: 0,
    codeword: 4,
};
const APTX_HD: Variant = Variant {
    kind: CodecKind::AptxHd,
    vendor: 0xd7u32.to_le_bytes(),
    codec: 0x0024u16.to_le_bytes(),
    reserved: 4,
    codeword: 6,
};

pub struct Aptx(Variant);

impl Aptx {
    pub const fn classic() -> Self {
        Self(APTX)
    }

    pub const fn hd() -> Self {
        Self(APTX_HD)
    }

    fn info(&self, bits: u8) -> Vec<u8> {
        let mut v = Vec::with_capacity(7 + self.0.reserved);
        v.extend_from_slice(&self.0.vendor);
        v.extend_from_slice(&self.0.codec);
        v.push(bits);
        v.resize(7 + self.0.reserved, 0);
        v
    }

    /// The codec byte, if `info` is this variant.
    fn bits(&self, info: &[u8]) -> Option<u8> {
        (info.len() == 7 + self.0.reserved && info[..4] == self.0.vendor && info[4..6] == self.0.codec).then(|| info[6])
    }

    fn sample_rate(&self, info: &[u8]) -> Option<u32> {
        let bits = self.bits(info)?;
        RATES.into_iter().find(|&(bit, _)| bits & bit != 0).map(|(_, rate)| rate)
    }
}

/// Whether the aptX library can be loaded on this system.
pub fn available() -> Result<(), &'static str> {
    aptx_lib::get().map(|_| ())
}

impl A2dpCodec for Aptx {
    fn kind(&self) -> CodecKind {
        self.0.kind
    }

    fn uses_rtp(&self) -> bool {
        self.0.kind == CodecKind::AptxHd
    }

    fn capabilities(&self) -> Vec<u8> {
        // The library decodes stereo only (LLRR / LLLRRR codewords).
        self.info(FREQ_48K | FREQ_44K | STEREO)
    }

    fn select_configuration(&self, caps: &[u8]) -> Option<Vec<u8>> {
        let bits = self.bits(caps)?;
        if bits & STEREO == 0 {
            return None;
        }
        let freq = pick(&[FREQ_48K, FREQ_44K], bits)?;
        Some(self.info(freq | STEREO))
    }

    fn stream_format(&self, config: &[u8]) -> Option<StreamFormat> {
        self.sample_rate(config).map(|sample_rate| StreamFormat { sample_rate })
    }

    fn describe(&self, config: &[u8]) -> String {
        match (self.bits(config), self.sample_rate(config)) {
            (Some(bits), Some(rate)) => {
                let channels = if bits & STEREO != 0 { "stereo" } else { "mono" };
                format!("{} {rate} Hz, {channels}", self.0.kind.name())
            }
            _ => format!("invalid {} config {config:02x?}", self.0.kind.name()),
        }
    }

    fn new_decoder(&self, _config: &[u8]) -> anyhow::Result<Box<dyn PacketDecoder>> {
        let lib = aptx_lib::get().map_err(|e| anyhow::anyhow!("{e}"))?;
        log::debug!("{} decoder from {}", self.0.kind.name(), lib.name);
        Ok(Box::new(AptxDecoder {
            ctx: Context::new(lib, self.0.kind == CodecKind::AptxHd)?,
            codeword: self.0.codeword,
            pcm24: Vec::new(),
        }))
    }
}

/// A 24-bit little-endian sample as float in -1.0..1.0.
fn s24_to_f32(s: [u8; 3]) -> f32 {
    // In the top 24 bits of an i32: low 8 bits zero, so exact in f32.
    #[allow(clippy::cast_precision_loss)]
    let wide = i32::from_le_bytes([0, s[0], s[1], s[2]]) as f32;
    wide / 2_147_483_648.0
}

pub struct AptxDecoder {
    ctx: Context,
    codeword: usize,
    pcm24: Vec<u8>,
}

impl PacketDecoder for AptxDecoder {
    fn decode(&mut self, payload: &[u8], out: &mut Vec<f32>) -> Result<(), DecodeError> {
        let needed = payload.len().div_ceil(self.codeword) * GROUP_PCM_BYTES + GROUP_PCM_BYTES;
        if self.pcm24.len() < needed {
            self.pcm24.resize(needed, 0);
        }
        let result = self.ctx.decode_sync(payload, &mut self.pcm24);
        // 24-bit little-endian → float, all 24 bits kept.
        let (samples, _) = self.pcm24[..result.written].as_chunks::<3>();
        out.extend(samples.iter().map(|s| s24_to_f32(*s)));
        if result.dropped > 0 || !result.synced {
            return Err(DecodeError::Bad(format!(
                "aptX parity error: {} bytes dropped, {}",
                result.dropped,
                if result.synced { "resynchronised" } else { "not yet synchronised" }
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a Pixel 10 Pro advertises: 44.1 + 48 kHz, stereo.
    const ANDROID_APTX: [u8; 7] = [0x4f, 0, 0, 0, 0x01, 0x00, 0x32];
    const ANDROID_APTX_HD: [u8; 11] = [0xd7, 0, 0, 0, 0x24, 0x00, 0x32, 0, 0, 0, 0];

    #[test]
    fn selects_android_configurations() {
        let config = Aptx::classic().select_configuration(&ANDROID_APTX).unwrap();
        assert_eq!(config, vec![0x4f, 0, 0, 0, 0x01, 0x00, 0x12]);
        assert_eq!(Aptx::classic().describe(&config), "aptX 48000 Hz, stereo");

        let config = Aptx::hd().select_configuration(&ANDROID_APTX_HD).unwrap();
        assert_eq!(config, vec![0xd7, 0, 0, 0, 0x24, 0x00, 0x12, 0, 0, 0, 0]);
        assert_eq!(Aptx::hd().stream_format(&config), Some(StreamFormat { sample_rate: 48_000 }));
    }

    #[test]
    fn own_capabilities_and_variants_are_distinct() {
        assert_eq!(Aptx::classic().capabilities(), ANDROID_APTX.to_vec());
        assert_eq!(Aptx::hd().capabilities(), ANDROID_APTX_HD.to_vec());
        assert_eq!(Aptx::classic().select_configuration(&ANDROID_APTX_HD), None);
        assert_eq!(Aptx::hd().select_configuration(&ANDROID_APTX), None);
        assert!(!Aptx::classic().uses_rtp());
        assert!(Aptx::hd().uses_rtp());
    }

    const LATENCY_FRAMES: usize = 90;

    fn reference(bytes: &[u8]) -> Vec<i16> {
        bytes.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect()
    }

    /// Decode a raw codeword stream in A2DP-sized chunks, to compare with ffmpeg.
    /// Returns the decoded samples (empty if the library is missing).
    fn check_against_ffmpeg(codec: &Aptx, stream: &[u8], reference: &[i16], chunk: usize) -> Vec<f32> {
        if let Err(e) = available() {
            eprintln!("skipped: {e}");
            return Vec::new();
        }
        let config = codec.capabilities();
        let mut decoder = codec.new_decoder(&config).unwrap();
        let mut pcm = Vec::new();
        for part in stream.chunks(chunk) {
            decoder.decode(part, &mut pcm).unwrap();
        }
        // aptX has 90 samples of latency: ffmpeg outputs them, the library
        // skips them. After that the top 16 bits are identical to ffmpeg's
        // s16 output (which drops the low byte).
        let reference = &reference[2 * LATENCY_FRAMES..];
        assert_eq!(pcm.len(), reference.len(), "decoded samples");
        #[allow(clippy::cast_possible_truncation)] // floor of a value in the i16 range
        let top16: Vec<i16> = pcm.iter().map(|&s| (s * 32768.0).floor() as i16).collect();
        assert!(top16 == reference, "differs from ffmpeg");
        pcm
    }

    #[test]
    fn aptx_matches_ffmpeg() {
        let reference = reference(include_bytes!("../../tests/fixtures/sine_aptx_ffmpeg.s16"));
        // ~660 bytes per packet, a multiple of the 4-byte codeword.
        let _ = check_against_ffmpeg(&Aptx::classic(), include_bytes!("../../tests/fixtures/sine.aptx"), &reference, 660);
    }

    #[test]
    fn aptx_hd_matches_ffmpeg() {
        let reference = reference(include_bytes!("../../tests/fixtures/sine_aptx_hd_ffmpeg.s16"));
        let pcm = check_against_ffmpeg(&Aptx::hd(), include_bytes!("../../tests/fixtures/sine.aptx_hd"), &reference, 648);
        // The 24-bit resolution reaches the output: most samples have low bits.
        let fine = pcm.iter().filter(|&&s| (s * 32768.0).fract() != 0.0).count();
        assert!(
            pcm.is_empty() || fine > pcm.len() / 2,
            "{fine} of {} samples use 24 bits",
            pcm.len()
        );
    }

    #[test]
    fn lost_packet_resynchronises() {
        if available().is_err() {
            return;
        }
        let stream = include_bytes!("../../tests/fixtures/sine.aptx");
        let mut decoder = Aptx::classic().new_decoder(&Aptx::classic().capabilities()).unwrap();
        let mut pcm = Vec::new();
        let chunks: Vec<_> = stream.chunks(660).collect();
        let mut errors = 0;
        for (i, part) in chunks.iter().enumerate() {
            if i == 10 {
                continue; // lost packet
            }
            if decoder.decode(part, &mut pcm).is_err() {
                errors += 1;
            }
        }
        // A lost packet must not stop decoding: almost all audio still comes out.
        assert!(pcm.len() > (stream.len() - 2 * 660) * 2, "decoded {} samples", pcm.len());
        assert!(errors <= 3, "{errors} packets with errors");
    }
}
