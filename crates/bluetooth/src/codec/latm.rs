//! MPEG-4 LATM `AudioMuxElement(muxConfigPresent = 1)` parsing
//! (ISO/IEC 14496-3, 1.7.3), as used by A2DP AAC: each RTP payload is one
//! `AudioMuxElement`, which may carry a `StreamMuxConfig` (with the
//! `AudioSpecificConfig`) in-band or refer to the previous one.
//!
//! Supports what encoders send: audioMuxVersion 0 (ffmpeg) and 1 with
//! audioMuxVersionA 0 (Android's fdk-aac A2DP encoder), one program, one
//! layer, allStreamsSameTimeFraming, frameLengthType 0, AAC object types
//! without SBR.

/// The parts of the `AudioSpecificConfig` the decoder needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioSpecificConfig {
    pub object_type: u8,
    pub sample_rate: u32,
    pub channels: u8,
    /// 960-sample frames. Symphonia cannot decode them, so they are reported, not handled.
    pub frame_length_960: bool,
    /// Re-encoded 2-byte ASC to hand to a decoder as extra data.
    pub bytes: [u8; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct StreamMuxConfig {
    asc: AudioSpecificConfig,
    num_sub_frames: u8,
    other_data_bits: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LatmError {
    /// Ran out of bits: the element continues in the next packet.
    Incomplete,
    /// `useSameStreamMux` before any `StreamMuxConfig` was seen.
    NoConfig,
    Unsupported(String),
}

#[derive(Default)]
pub struct LatmParser {
    config: Option<StreamMuxConfig>,
}

/// One parsed `AudioMuxElement`.
#[derive(Debug, PartialEq, Eq)]
pub struct AudioMuxElement {
    pub config: AudioSpecificConfig,
    /// Raw AAC access units (one per subframe).
    pub access_units: Vec<Vec<u8>>,
}

const SAMPLE_RATES: [u32; 13] = [
    96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
];

impl LatmParser {
    /// Parse one `AudioMuxElement`. On error nothing is changed, so an
    /// `Incomplete` element can be retried once more bytes arrived.
    pub fn parse(&mut self, data: &[u8]) -> Result<AudioMuxElement, LatmError> {
        let mut r = BitReader::new(data);
        let use_same_stream_mux = r.bit()?;
        let config = if use_same_stream_mux {
            self.config.ok_or(LatmError::NoConfig)?
        } else {
            stream_mux_config(&mut r)?
        };

        let mut access_units = Vec::with_capacity(config.num_sub_frames as usize + 1);
        for _ in 0..=config.num_sub_frames {
            // PayloadLengthInfo (frameLengthType 0): bytes, 255 means "more".
            let mut len = 0usize;
            loop {
                let tmp = r.bits(8)? as usize;
                len += tmp;
                if tmp != 255 {
                    break;
                }
            }
            // PayloadMux: not byte-aligned in general.
            access_units.push(r.bytes(len)?);
        }
        r.skip(config.other_data_bits as usize)?;

        self.config = Some(config);
        Ok(AudioMuxElement {
            config: config.asc,
            access_units,
        })
    }
}

fn stream_mux_config(r: &mut BitReader) -> Result<StreamMuxConfig, LatmError> {
    let version1 = r.bit()?;
    if version1 {
        if r.bit()? {
            return Err(LatmError::Unsupported("audioMuxVersionA 1".into()));
        }
        let _tara_buffer_fullness = r.latm_value()?;
    }
    let all_streams_same_time_framing = r.bit()?;
    let num_sub_frames = r.bits_u8(6)?;
    let num_program = r.bits(4)?;
    let num_layer = r.bits(3)?;
    if num_program != 0 || num_layer != 0 {
        return Err(LatmError::Unsupported(format!(
            "{} programs, {} layers",
            num_program + 1,
            num_layer + 1
        )));
    }
    if !all_streams_same_time_framing {
        return Err(LatmError::Unsupported("allStreamsSameTimeFraming = 0".into()));
    }
    let asc = if version1 {
        // Length-prefixed, possibly followed by fill bits (or extensions we skip).
        let asc_len = r.latm_value()? as usize;
        let start = r.pos;
        let asc = audio_specific_config(r)?;
        let used = r.pos - start;
        if used > asc_len {
            return Err(LatmError::Unsupported(format!(
                "AudioSpecificConfig: {used} bits, length says {asc_len}"
            )));
        }
        r.skip(asc_len - used)?;
        asc
    } else {
        audio_specific_config(r)?
    };
    let frame_length_type = r.bits(3)?;
    if frame_length_type != 0 {
        return Err(LatmError::Unsupported(format!("frameLengthType {frame_length_type}")));
    }
    let _latm_buffer_fullness = r.bits(8)?;
    let mut other_data_bits = 0u32;
    let other_data_present = r.bit()?;
    if other_data_present && version1 {
        other_data_bits = r.latm_value()?;
    } else if other_data_present {
        // otherDataLenBits, version 0 escape coding.
        loop {
            let escape = r.bit()?;
            other_data_bits = other_data_bits.saturating_mul(256).saturating_add(r.bits(8)?);
            if !escape {
                break;
            }
        }
    }
    if r.bit()? {
        let _crc = r.bits(8)?;
    }
    Ok(StreamMuxConfig {
        asc,
        num_sub_frames,
        other_data_bits,
    })
}

fn audio_specific_config(r: &mut BitReader) -> Result<AudioSpecificConfig, LatmError> {
    let mut object_type = r.bits_u8(5)?;
    if object_type == 31 {
        object_type = 32 + r.bits_u8(6)?;
    }
    let freq_index = r.bits(4)? as usize;
    let sample_rate = if freq_index == 15 {
        r.bits(24)?
    } else {
        *SAMPLE_RATES
            .get(freq_index)
            .ok_or_else(|| LatmError::Unsupported(format!("sampling frequency index {freq_index}")))?
    };
    let channels = r.bits_u8(4)?;
    if matches!(object_type, 5 | 29) {
        return Err(LatmError::Unsupported("HE-AAC (SBR/PS)".into()));
    }
    // GASpecificConfig, for the AAC object types.
    if !matches!(object_type, 1 | 2 | 3 | 4 | 6 | 7 | 17 | 19 | 20 | 21 | 22 | 23) {
        return Err(LatmError::Unsupported(format!("audio object type {object_type}")));
    }
    let frame_length_960 = r.bit()?;
    if r.bit()? {
        let _core_coder_delay = r.bits(14)?;
    }
    let extension_flag = r.bit()?;
    if channels == 0 {
        return Err(LatmError::Unsupported("program config element".into()));
    }
    if matches!(object_type, 6 | 20) {
        let _layer_nr = r.bits(3)?;
    }
    if extension_flag {
        if object_type == 22 {
            let _ = r.bits(5)?;
            let _ = r.bits(11)?;
        }
        if matches!(object_type, 17 | 19 | 20 | 23) {
            let _ = r.bits(3)?;
        }
        let _extension_flag3 = r.bit()?;
    }

    // Plain 2-byte ASC: object type, frequency index, channels, GA flags 0.
    let index = if freq_index == 15 {
        SAMPLE_RATES.iter().position(|&f| f == sample_rate).unwrap_or(4)
    } else {
        freq_index
    };
    let word = (u16::from(object_type.min(30)) << 11)
        | (u16::try_from(index).expect("frequency index < 16") << 7)
        | (u16::from(channels) << 3)
        | (u16::from(frame_length_960) << 2);
    Ok(AudioSpecificConfig {
        object_type,
        sample_rate,
        channels,
        frame_length_960,
        bytes: word.to_be_bytes(),
    })
}

/// MSB-first bit reader that reports running out of data as `Incomplete`.
struct BitReader<'a> {
    data: &'a [u8],
    pos: usize, // in bits
}

impl<'a> BitReader<'a> {
    const fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    const fn remaining(&self) -> usize {
        self.data.len() * 8 - self.pos
    }

    /// `LatmGetValue()`: 2-bit byte count minus one, then that many bytes.
    fn latm_value(&mut self) -> Result<u32, LatmError> {
        let bytes = self.bits(2)? + 1;
        let mut value = 0u32;
        for _ in 0..bytes {
            value = (value << 8) | self.bits(8)?;
        }
        Ok(value)
    }

    fn bit(&mut self) -> Result<bool, LatmError> {
        Ok(self.bits(1)? == 1)
    }

    fn bits(&mut self, n: u32) -> Result<u32, LatmError> {
        debug_assert!(n <= 32);
        if self.remaining() < n as usize {
            return Err(LatmError::Incomplete);
        }
        let mut v = 0u32;
        for _ in 0..n {
            let byte = self.data[self.pos / 8];
            let bit = (byte >> (7 - self.pos % 8)) & 1;
            v = (v << 1) | u32::from(bit);
            self.pos += 1;
        }
        Ok(v)
    }

    /// Up to 8 bits as a byte.
    fn bits_u8(&mut self, n: u32) -> Result<u8, LatmError> {
        debug_assert!(n <= 8);
        #[allow(clippy::cast_possible_truncation)] // n <= 8 bits
        Ok(self.bits(n)? as u8)
    }

    fn bytes(&mut self, n: usize) -> Result<Vec<u8>, LatmError> {
        if self.remaining() < n * 8 {
            return Err(LatmError::Incomplete);
        }
        if self.pos.is_multiple_of(8) {
            let start = self.pos / 8;
            self.pos += n * 8;
            return Ok(self.data[start..start + n].to_vec());
        }
        (0..n).map(|_| self.bits_u8(8)).collect()
    }

    const fn skip(&mut self, n: usize) -> Result<(), LatmError> {
        if self.remaining() < n {
            return Err(LatmError::Incomplete);
        }
        self.pos += n;
        Ok(())
    }
}

/// Split a LOAS stream (`AudioSyncStream`: 11-bit sync 0x2B7, 13-bit length)
/// into its `AudioMuxElements`. Used by tests with ffmpeg's `-f latm` output.
#[cfg(test)]
pub fn loas_elements(mut data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    while data.len() >= 3 {
        let sync = (u16::from(data[0]) << 3) | u16::from(data[1] >> 5);
        assert_eq!(sync, 0x2b7, "LOAS sync");
        let len = ((usize::from(data[1]) & 0x1f) << 8) | usize::from(data[2]);
        out.push(&data[3..3 + len]);
        data = &data[3 + len..];
    }
    out
}

/// Build an `AudioMuxElement` with audioMuxVersion 1 / audioMuxVersionA 0 and an
/// in-band `StreamMuxConfig`, as Android's fdk-aac A2DP encoder sends it.
#[cfg(test)]
pub fn version1_element(asc: [u8; 2], access_unit: &[u8], with_config: bool) -> Vec<u8> {
    let mut w = BitWriter::default();
    w.put(u32::from(!with_config), 1); // useSameStreamMux
    if with_config {
        w.put(1, 1); // audioMuxVersion
        w.put(0, 1); // audioMuxVersionA
        w.latm_value(0xff); // taraBufferFullness
        w.put(1, 1); // allStreamsSameTimeFraming
        w.put(0, 6); // numSubFrames
        w.put(0, 4); // numProgram
        w.put(0, 3); // numLayer
        w.latm_value(16 + 3); // ascLen: 16 bits of ASC + 3 fill bits
        w.put(u32::from(u16::from_be_bytes(asc)), 16);
        w.put(0, 3); // fill bits
        w.put(0, 3); // frameLengthType
        w.put(0xff, 8); // latmBufferFullness
        w.put(1, 1); // otherDataPresent
        w.latm_value(5); // otherDataLenBits
        w.put(0, 1); // crcCheckPresent
    }
    let mut len = access_unit.len();
    while len >= 255 {
        w.put(255, 8);
        len -= 255;
    }
    w.put(u32::try_from(len).unwrap(), 8);
    for &b in access_unit {
        w.put(u32::from(b), 8);
    }
    if with_config {
        w.put(0b10101, 5); // the announced other data
    }
    w.finish()
}

#[cfg(test)]
#[derive(Default)]
struct BitWriter {
    bytes: Vec<u8>,
    bits: usize,
}

#[cfg(test)]
impl BitWriter {
    fn put(&mut self, value: u32, n: u32) {
        for i in (0..n).rev() {
            if self.bits.is_multiple_of(8) {
                self.bytes.push(0);
            }
            let bit = ((value >> i) & 1) as u8;
            *self.bytes.last_mut().unwrap() |= bit << (7 - self.bits % 8);
            self.bits += 1;
        }
    }

    fn latm_value(&mut self, value: u32) {
        let bytes = if value < 0x100 {
            1
        } else if value < 0x1_0000 {
            2
        } else {
            3
        };
        self.put(bytes - 1, 2);
        self.put(value, 8 * bytes);
    }

    fn finish(self) -> Vec<u8> {
        self.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_android_style_version1_elements() {
        let mut v0 = LatmParser::default();
        let mut v1 = LatmParser::default();
        for (i, element) in loas_elements(LATM).iter().enumerate() {
            let original = v0.parse(element).unwrap();
            let au = &original.access_units[0];
            let rewrapped = version1_element(original.config.bytes, au, i % 3 == 0);
            let parsed = v1.parse(&rewrapped).unwrap_or_else(|e| panic!("element {i}: {e:?}"));
            assert_eq!(parsed, original, "element {i}");
        }
    }

    #[test]
    fn version1_with_long_access_unit() {
        let au: Vec<u8> = (0..700u32).map(|i| (i * 13).to_le_bytes()[0]).collect();
        let element = version1_element([0x12, 0x10], &au, true);
        let parsed = LatmParser::default().parse(&element).unwrap();
        assert_eq!(parsed.access_units, vec![au]);
    }

    const LATM: &[u8] = include_bytes!("../../tests/fixtures/sine.latm");

    #[test]
    fn parses_ffmpeg_latm_stream() {
        let elements = loas_elements(LATM);
        assert!(elements.len() > 40);
        let mut parser = LatmParser::default();
        let mut with_config = 0;
        for (i, element) in elements.iter().enumerate() {
            if element[0] & 0x80 == 0 {
                with_config += 1;
            }
            let parsed = parser.parse(element).unwrap_or_else(|e| panic!("element {i}: {e:?}"));
            assert_eq!(parsed.config.object_type, 2, "AAC-LC");
            assert_eq!(parsed.config.sample_rate, 44100);
            assert_eq!(parsed.config.channels, 2);
            assert_eq!(parsed.access_units.len(), 1);
            assert_ne!(parsed.access_units[0], [] as [u8; 0]);
        }
        // ffmpeg repeats the StreamMuxConfig every 20 frames: both paths are exercised.
        assert!(with_config >= 2 && with_config < elements.len(), "{with_config}");
        // AAC-LC, 44.1 kHz (index 4), stereo → 0x12 0x10
        assert_eq!(parser.config.unwrap().asc.bytes, [0x12, 0x10]);
    }

    #[test]
    fn same_stream_mux_needs_a_config_first() {
        let elements = loas_elements(LATM);
        let reuse = elements.iter().find(|e| e[0] & 0x80 != 0).unwrap();
        assert_eq!(LatmParser::default().parse(reuse), Err(LatmError::NoConfig));
    }

    #[test]
    fn truncated_element_is_incomplete_and_leaves_state_alone() {
        let first = loas_elements(LATM)[0];
        let mut parser = LatmParser::default();
        assert_eq!(parser.parse(&first[..first.len() / 2]), Err(LatmError::Incomplete));
        assert!(parser.config.is_none());
        assert!(parser.parse(first).is_ok());
    }
}
