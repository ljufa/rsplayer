//! SBC (mandatory A2DP codec), decoded with the pure-Rust `nanoaudio-sbc`
//! crate (MIT, `no_std`, CRC-checked).
//!
//! RTP payload: 1-byte media header (A2DP spec 4.3.4), then whole SBC frames.

use nanoaudio_sbc::{SBC_MAXIMUM_FRAME_SAMPLES, SbcChannelMode};

use super::sbc_config as cfg;
use super::{A2dpCodec, CodecKind, DecodeError, PacketDecoder};
use crate::sink::StreamFormat;

/// A2DP packs at most 15 SBC frames into one packet (4-bit frame count).
const MAX_FRAMES_PER_PACKET: usize = 15;

pub struct Sbc;

impl A2dpCodec for Sbc {
    fn kind(&self) -> CodecKind {
        CodecKind::Sbc
    }
    fn capabilities(&self) -> Vec<u8> {
        cfg::capabilities()
    }
    fn select_configuration(&self, remote_caps: &[u8]) -> Option<Vec<u8>> {
        cfg::select(remote_caps)
    }
    fn stream_format(&self, config: &[u8]) -> Option<StreamFormat> {
        cfg::sample_rate(config).map(|sample_rate| StreamFormat { sample_rate })
    }
    fn describe(&self, config: &[u8]) -> String {
        cfg::describe(config)
    }
    fn new_decoder(&self, _config: &[u8]) -> anyhow::Result<Box<dyn PacketDecoder>> {
        // Every SBC frame header carries its own parameters.
        Ok(Box::new(SbcDecoder::default()))
    }
}

pub struct SbcDecoder {
    inner: nanoaudio_sbc::SbcDecoder,
    scratch: Vec<i16>,
}

impl Default for SbcDecoder {
    fn default() -> Self {
        Self {
            inner: nanoaudio_sbc::SbcDecoder::new(),
            scratch: vec![0; SBC_MAXIMUM_FRAME_SAMPLES * MAX_FRAMES_PER_PACKET],
        }
    }
}

impl PacketDecoder for SbcDecoder {
    fn decode(&mut self, payload: &[u8], out: &mut Vec<f32>) -> Result<(), DecodeError> {
        let (&media_header, frames) = payload.split_first().ok_or_else(|| DecodeError::Bad("empty SBC payload".into()))?;
        if media_header & 0x80 != 0 {
            // One SBC frame fragmented across packets: rare, not supported.
            return Err(DecodeError::Bad("fragmented SBC frame".into()));
        }
        self.decode_frames(frames, out)
    }
}

impl SbcDecoder {
    /// Decode whole SBC frames (no media header), appending interleaved stereo.
    fn decode_frames(&mut self, data: &[u8], out: &mut Vec<f32>) -> Result<(), DecodeError> {
        let progress = self
            .inner
            .decode_into(data, &mut self.scratch)
            .map_err(|e| DecodeError::Bad(format!("SBC: {e:?}")))?;
        let pcm = &self.scratch[..progress.produced];
        let mono = self
            .inner
            .parameters()
            .is_some_and(|p| matches!(p.channel_mode, SbcChannelMode::Mono));
        if mono {
            out.extend(pcm.iter().flat_map(|&s| [super::i16_to_f32(s); 2]));
        } else {
            out.extend(pcm.iter().map(|&s| super::i16_to_f32(s)));
        }
        if progress.consumed < data.len() {
            return Err(DecodeError::Bad(format!(
                "SBC: bad frame after {} of {} bytes, rest of packet dropped",
                progress.consumed,
                data.len()
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Compare against ffmpeg's SBC decoder on a fixture made with
    /// `tests/fixtures/make.sh`: a 440 Hz / 1 kHz stereo sine, SBC 44.1 kHz.
    #[test]
    fn matches_ffmpeg_reference_stereo() {
        check_against_ffmpeg(
            include_bytes!("../../tests/fixtures/sine.sbc"),
            include_bytes!("../../tests/fixtures/sine_ffmpeg.s16"),
        );
    }

    /// Joint stereo is what phones send.
    #[test]
    fn matches_ffmpeg_reference_joint_stereo() {
        let sbc = include_bytes!("../../tests/fixtures/sine_joint.sbc");
        assert_eq!((sbc[1] >> 2) & 3, 3, "fixture must be joint stereo");
        check_against_ffmpeg(sbc, include_bytes!("../../tests/fixtures/sine_joint_ffmpeg.s16"));
    }

    fn check_against_ffmpeg(sbc: &[u8], reference: &[u8]) {
        let reference: Vec<i16> = reference
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| i16::from_le_bytes([b[0], b[1]]))
            .collect();

        // Feed it in packets of whole frames, like RTP would.
        let mut decoder = SbcDecoder::default();
        let mut pcm = Vec::new();
        let frame_len = frame_length(sbc);
        for packet in sbc.chunks(frame_len * 5) {
            decoder.decode_frames(packet, &mut pcm).expect("decode");
        }

        assert_eq!(pcm.len(), reference.len(), "sample count");
        let (mut signal, mut noise) = (0f64, 0f64);
        for (a, b) in pcm.iter().zip(&reference) {
            signal += f64::from(*b).powi(2);
            noise += f64::from(*a).mul_add(32768.0, -f64::from(*b)).powi(2);
        }
        let snr = 10.0 * (signal / noise.max(1.0)).log10();
        println!("SNR vs ffmpeg: {snr:.1} dB");
        // Same bitstream, two decoders: only rounding differs. Measured 72 dB.
        assert!(snr > 60.0, "SNR {snr:.1} dB");
    }

    #[test]
    fn corrupted_input_is_an_error_not_a_panic() {
        let mut decoder = SbcDecoder::default();
        let mut pcm = Vec::new();
        let mut data = include_bytes!("../../tests/fixtures/sine.sbc")[..600].to_vec();
        data[125] ^= 0x5a; // frame 2's scale factors → CRC mismatch
        let result = decoder.decode_frames(&data, &mut pcm);
        assert!(
            matches!(&result, Err(DecodeError::Bad(m)) if m.contains("after 120 of 600")),
            "{result:?}"
        );
        assert_eq!(pcm.len(), 128 * 2, "first frame still decoded");
        assert!(decoder.decode_frames(&[0x12, 0x34, 0x56, 0x78, 0x9a], &mut pcm).is_err());
        assert!(decoder.decode(&[0x81, 0x9c], &mut pcm).is_err(), "fragmented");
        assert!(decoder.decode(&[], &mut pcm).is_err());
    }

    /// SBC frame length from its header (A2DP spec B.9).
    fn frame_length(data: &[u8]) -> usize {
        let b1 = data[1];
        let blocks = [4, 8, 12, 16][((b1 >> 4) & 3) as usize];
        let mode = (b1 >> 2) & 3;
        let channels = if mode == 0 { 1 } else { 2 };
        let subbands = if b1 & 1 != 0 { 8 } else { 4 };
        let bitpool = data[2] as usize;
        let bits = match mode {
            0 | 1 => blocks * channels * bitpool,
            2 => blocks * bitpool,
            _ => subbands + blocks * bitpool,
        };
        4 + (4 * subbands * channels) / 8 + bits.div_ceil(8)
    }
}
