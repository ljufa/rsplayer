//! AAC (A2DP codec 0x02), decoded with Symphonia's pure-Rust AAC-LC decoder.
//!
//! Capability/configuration bytes (A2DP spec 4.5.2), six bytes:
//! - byte 0: object type (0x80 MPEG-2 AAC-LC, 0x40 MPEG-4 AAC-LC, …)
//! - byte 1: sampling frequency 8000…44100 (0x80 … 0x01)
//! - byte 2: high nibble 48000/64000/88200/96000, low nibble channels (0x08 one, 0x04 two)
//! - byte 3: 0x80 VBR | bitrate bits 22..16, bytes 4-5: bitrate bits 15..0
//!
//! RTP payload: one LATM `AudioMuxElement` (see `latm.rs`), no media header.
//! An element can be split across packets and is then reassembled by length.

use symphonia::core::codecs::audio::well_known::CODEC_ID_AAC;
use symphonia::core::codecs::audio::{AudioCodecParameters, AudioDecoder, AudioDecoderOptions};
use symphonia::core::packet::PacketRef;
use symphonia::core::units::{Duration, Timestamp};
use symphonia::default::codecs::AacDecoder;

use super::latm::{AudioSpecificConfig, LatmError, LatmParser};
use super::{A2dpCodec, CodecKind, DecodeError, PacketDecoder, pick};
use crate::sink::StreamFormat;

const OBJ_MPEG2_LC: u8 = 0x80;
const OBJ_MPEG4_LC: u8 = 0x40;
/// (byte index, bit, rate), in order of preference.
const RATES: [(usize, u8, u32); 2] = [(2, 0x80, 48_000), (1, 0x01, 44_100)];
const CHANNELS_1: u8 = 0x08;
const CHANNELS_2: u8 = 0x04;
const VBR: u8 = 0x80;
/// Highest bitrate we advertise (what phones and `PipeWire` use as maximum).
const MAX_BITRATE: u32 = 320_000;
/// Reassembly limit for fragmented elements.
const MAX_ELEMENT: usize = 16 * 1024;

pub struct Aac;

impl A2dpCodec for Aac {
    fn kind(&self) -> CodecKind {
        CodecKind::Aac
    }

    fn capabilities(&self) -> Vec<u8> {
        let [_, b1, b2, b3] = MAX_BITRATE.to_be_bytes();
        // Symphonia decodes AAC-LC only (no SBR), so HE-AAC is not offered.
        vec![
            OBJ_MPEG2_LC | OBJ_MPEG4_LC,
            0x01,
            0x80 | CHANNELS_1 | CHANNELS_2,
            VBR | (b1 & 0x7f),
            b2,
            b3,
        ]
    }

    fn select_configuration(&self, caps: &[u8]) -> Option<Vec<u8>> {
        let [obj, f1, f2, br_hi, br_mid, br_lo] = *caps else {
            return None;
        };
        let object = pick(&[OBJ_MPEG2_LC, OBJ_MPEG4_LC], obj)?;
        let (byte, bit, _) = RATES.into_iter().find(|&(byte, bit, _)| [obj, f1, f2][byte] & bit != 0)?;
        let channels = pick(&[CHANNELS_2, CHANNELS_1], f2)?;
        let remote_bitrate = (u32::from(br_hi & 0x7f) << 16) | (u32::from(br_mid) << 8) | u32::from(br_lo);
        let bitrate = if remote_bitrate == 0 {
            MAX_BITRATE
        } else {
            remote_bitrate.min(MAX_BITRATE)
        };
        let [_, b1, b2, b3] = bitrate.to_be_bytes();
        let mut config = vec![object, 0, channels, (br_hi & VBR) | (b1 & 0x7f), b2, b3];
        config[byte] |= bit;
        Some(config)
    }

    fn stream_format(&self, config: &[u8]) -> Option<StreamFormat> {
        sample_rate(config).map(|sample_rate| StreamFormat { sample_rate })
    }

    fn describe(&self, config: &[u8]) -> String {
        let [obj, _, f2, br_hi, br_mid, br_lo] = *config else {
            return format!("invalid AAC config {config:02x?}");
        };
        let object = match obj {
            OBJ_MPEG2_LC => "MPEG-2 AAC-LC",
            OBJ_MPEG4_LC => "MPEG-4 AAC-LC",
            _ => "AAC (unsupported object type)",
        };
        let channels = if f2 & CHANNELS_2 != 0 { "stereo" } else { "mono" };
        let bitrate = (u32::from(br_hi & 0x7f) << 16) | (u32::from(br_mid) << 8) | u32::from(br_lo);
        let mode = if br_hi & VBR != 0 { "VBR" } else { "CBR" };
        format!(
            "{object} {} Hz, {channels}, {mode}, {} kbps max",
            sample_rate(config).unwrap_or(0),
            bitrate / 1000
        )
    }

    fn new_decoder(&self, _config: &[u8]) -> anyhow::Result<Box<dyn PacketDecoder>> {
        // The decoder itself is created from the in-band AudioSpecificConfig.
        Ok(Box::new(AacPacketDecoder::default()))
    }
}

fn sample_rate(config: &[u8]) -> Option<u32> {
    RATES
        .into_iter()
        .find(|&(byte, bit, _)| config.get(byte).is_some_and(|b| b & bit != 0))
        .map(|(_, _, rate)| rate)
}

#[derive(Default)]
pub struct AacPacketDecoder {
    latm: LatmParser,
    decoder: Option<(AudioSpecificConfig, AacDecoder)>,
    /// Pending bytes of an `AudioMuxElement` split across packets.
    fragment: Vec<u8>,
    pcm: Vec<f32>,
}

impl PacketDecoder for AacPacketDecoder {
    fn decode(&mut self, payload: &[u8], out: &mut Vec<f32>) -> Result<(), DecodeError> {
        let joined;
        let data = if self.fragment.is_empty() {
            payload
        } else {
            self.fragment.extend_from_slice(payload);
            joined = std::mem::take(&mut self.fragment);
            &joined
        };

        let element = match self.latm.parse(data) {
            Ok(element) => element,
            Err(LatmError::Incomplete) if data.len() < MAX_ELEMENT => {
                self.fragment = data.to_vec();
                return Err(DecodeError::Incomplete);
            }
            Err(e) => return Err(DecodeError::Bad(format!("LATM: {e:?}"))),
        };

        let mut pcm = std::mem::take(&mut self.pcm);
        let result = self.decode_access_units(&element, &mut pcm, out);
        self.pcm = pcm;
        result
    }
}

impl AacPacketDecoder {
    fn decode_access_units(
        &mut self,
        element: &super::latm::AudioMuxElement,
        pcm: &mut Vec<f32>,
        out: &mut Vec<f32>,
    ) -> Result<(), DecodeError> {
        let decoder = self.decoder_for(element.config)?;
        for au in &element.access_units {
            let packet = PacketRef::new(0, Timestamp::from(0i64), Duration::from(1024u64), au);
            let buf = decoder.decode_ref(&packet).map_err(|e| DecodeError::Bad(format!("AAC: {e}")))?;
            buf.copy_to_vec_interleaved::<f32>(pcm);
            if element.config.channels == 1 {
                out.extend(pcm.iter().flat_map(|&s| [s, s]));
            } else {
                out.extend_from_slice(pcm);
            }
        }
        Ok(())
    }
}

impl AacPacketDecoder {
    /// The decoder for this `AudioSpecificConfig`, (re)created when it changes.
    fn decoder_for(&mut self, asc: AudioSpecificConfig) -> Result<&mut AacDecoder, DecodeError> {
        if self.decoder.as_ref().is_none_or(|(current, _)| *current != asc) {
            if asc.frame_length_960 {
                return Err(DecodeError::Bad("AAC: 960-sample frames not supported".into()));
            }
            if asc.channels > 2 {
                return Err(DecodeError::Bad(format!("AAC: {} channels not supported", asc.channels)));
            }
            let mut params = AudioCodecParameters::new();
            params.for_codec(CODEC_ID_AAC).with_extra_data(Box::new(asc.bytes));
            let decoder =
                AacDecoder::try_new(&params, &AudioDecoderOptions::default()).map_err(|e| DecodeError::Bad(format!("AAC decoder: {e}")))?;
            log::debug!(
                "AAC decoder for object type {}, {} Hz, {} ch",
                asc.object_type,
                asc.sample_rate,
                asc.channels
            );
            self.decoder = Some((asc, decoder));
        }
        Ok(&mut self.decoder.as_mut().expect("just set").1)
    }
}

#[cfg(test)]
mod tests {
    use super::super::latm::loas_elements;
    use super::*;

    /// What a Pixel 10 Pro advertises.
    const ANDROID_CAPS: [u8; 6] = [0x80, 0x01, 0x04, 0x84, 0xe2, 0x00];

    #[test]
    fn selects_android_configuration() {
        let config = Aac.select_configuration(&ANDROID_CAPS).unwrap();
        assert_eq!(config, ANDROID_CAPS.to_vec(), "MPEG-2 LC, 44.1 kHz, stereo, VBR, 320 kbps");
        assert_eq!(Aac.stream_format(&config), Some(StreamFormat { sample_rate: 44_100 }));
        assert_eq!(Aac.describe(&config), "MPEG-2 AAC-LC 44100 Hz, stereo, VBR, 320 kbps max");
    }

    #[test]
    fn prefers_48k_and_caps_bitrate() {
        let config = Aac.select_configuration(&[0xc0, 0x01, 0x8c, 0xff, 0xff, 0xff]).unwrap();
        assert_eq!(config, vec![0x80, 0x00, 0x84, 0x84, 0xe2, 0x00]);
        assert_eq!(Aac.stream_format(&config), Some(StreamFormat { sample_rate: 48_000 }));
    }

    #[test]
    fn own_capabilities_are_selectable() {
        let caps = Aac.capabilities();
        assert_eq!(caps, vec![0xc0, 0x01, 0x8c, 0x84, 0xe2, 0x00]);
        assert!(Aac.select_configuration(&caps).is_some());
    }

    #[test]
    fn matches_ffmpeg_reference() {
        let reference: Vec<i16> = include_bytes!("../../tests/fixtures/sine_latm_ffmpeg.s16")
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]))
            .collect();
        let mut decoder = AacPacketDecoder::default();
        let mut pcm = Vec::new();
        for element in loas_elements(include_bytes!("../../tests/fixtures/sine.latm")) {
            decoder.decode(element, &mut pcm).expect("decode");
        }
        assert_eq!(pcm.len(), reference.len(), "sample count");
        let snr = snr_db(&pcm, &reference);
        println!("AAC SNR vs ffmpeg: {snr:.1} dB");
        // Same bitstream, two decoders: only rounding differs. Measured 80 dB.
        assert!(snr > 60.0, "SNR {snr:.1} dB");
    }

    /// Android's encoder uses audioMuxVersion 1: same audio must come out.
    #[test]
    fn decodes_version1_elements_like_version0() {
        let elements = loas_elements(include_bytes!("../../tests/fixtures/sine.latm"));
        let mut parser = super::super::latm::LatmParser::default();
        let (mut v0, mut v1) = (AacPacketDecoder::default(), AacPacketDecoder::default());
        let (mut a, mut b) = (Vec::new(), Vec::new());
        for (i, element) in elements.iter().enumerate() {
            v0.decode(element, &mut a).unwrap();
            let parsed = parser.parse(element).unwrap();
            let rewrapped = super::super::latm::version1_element(parsed.config.bytes, &parsed.access_units[0], i % 20 == 0);
            v1.decode(&rewrapped, &mut b).unwrap();
        }
        assert_eq!(a, b);
    }

    #[test]
    fn reassembles_fragmented_elements() {
        let elements = loas_elements(include_bytes!("../../tests/fixtures/sine.latm"));
        let (mut whole, mut split) = (AacPacketDecoder::default(), AacPacketDecoder::default());
        let (mut a, mut b) = (Vec::new(), Vec::new());
        for element in elements.iter().take(10) {
            whole.decode(element, &mut a).unwrap();
            let (first, second) = element.split_at(element.len() / 3);
            assert_eq!(split.decode(first, &mut b), Err(DecodeError::Incomplete));
            split.decode(second, &mut b).unwrap();
        }
        assert_eq!(a, b);
    }

    #[test]
    fn garbage_is_an_error() {
        let mut decoder = AacPacketDecoder::default();
        let mut pcm = Vec::new();
        // useSameStreamMux without a config
        assert!(matches!(decoder.decode(&[0x80, 0x10, 0x00], &mut pcm), Err(DecodeError::Bad(_))));
        assert_eq!(pcm, Vec::<f32>::new());
    }

    fn snr_db(a: &[f32], reference: &[i16]) -> f64 {
        let (mut signal, mut noise) = (0f64, 0f64);
        for (x, r) in a.iter().zip(reference) {
            signal += f64::from(*r).powi(2);
            noise += f64::from(*x).mul_add(32768.0, -f64::from(*r)).powi(2);
        }
        10.0 * (signal / noise.max(1.0)).log10()
    }
}
