//! A2DP codecs. Each codec knows its capability bytes, how to pick a
//! configuration, and how to turn RTP payloads into PCM.
//!
//! Section numbers refer to the [A2DP specification
//! v1.4.1](https://www.bluetooth.com/specifications/specs/advanced-audio-distribution-profile/).

mod aac;
#[cfg(feature = "aptx")]
mod aptx;
#[cfg(feature = "aptx")]
mod aptx_lib;
#[cfg(fuzzing)]
#[doc(hidden)]
pub mod fuzzing;
mod latm;
mod opus;
mod sbc;
mod sbc_config;

use std::sync::Arc;

use crate::sink::StreamFormat;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CodecKind {
    Sbc,
    Aac,
    /// Google's A2DP vendor codec, as sent by Android.
    Opus,
    /// Needs the `aptx` feature and libfreeaptx / libopenaptx at runtime.
    Aptx,
    AptxHd,
}

impl CodecKind {
    pub const ALL: [CodecKind; 5] = [CodecKind::AptxHd, CodecKind::Aptx, CodecKind::Opus, CodecKind::Aac, CodecKind::Sbc];
    /// Offered unless configured otherwise. Opus is left out: offered next to
    /// other codecs it made both Android phones tested switch codec about a
    /// second into a stream, and each switch interrupts the audio for about
    /// a second. A Pixel 9a picked aptX HD and switched to Opus at every stream
    /// start. A Pixel 10 Pro stayed on aptX HD where aptX was offered, and
    /// without aptX picked Opus and switched to AAC. Other phones may behave
    /// differently again. With Opus alone the Pixel 10 Pro stayed on Opus, but
    /// then devices without Opus cannot connect (SBC is mandatory in A2DP).
    /// aptX HD and aptX come first where available (see [`Self::defaults`]).
    pub const DEFAULT: [CodecKind; 4] = [CodecKind::AptxHd, CodecKind::Aptx, CodecKind::Aac, CodecKind::Sbc];

    /// [`Self::DEFAULT`] without the codecs this build or system cannot decode.
    pub fn defaults() -> Vec<CodecKind> {
        Self::DEFAULT.into_iter().filter(|k| k.available().is_ok()).collect()
    }

    /// Whether this codec can be decoded here: aptX needs the `aptx` feature
    /// and the system library.
    pub fn available(self) -> Result<(), String> {
        match self {
            CodecKind::Aptx | CodecKind::AptxHd => {
                #[cfg(feature = "aptx")]
                return aptx::available().map_err(str::to_owned);
                #[cfg(not(feature = "aptx"))]
                return Err("built without the `aptx` feature".into());
            }
            _ => Ok(()),
        }
    }

    /// A2DP codec id (A2DP spec 4.2.5, values from Bluetooth Assigned
    /// Numbers). 0xFF is a vendor codec, identified by vendor and codec id in
    /// the capability bytes.
    pub const fn a2dp_id(self) -> u8 {
        match self {
            CodecKind::Sbc => 0x00,
            CodecKind::Aac => 0x02,
            CodecKind::Opus | CodecKind::Aptx | CodecKind::AptxHd => 0xff,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            CodecKind::Sbc => "SBC",
            CodecKind::Aac => "AAC",
            CodecKind::Opus => "Opus",
            CodecKind::Aptx => "aptX",
            CodecKind::AptxHd => "aptX HD",
        }
    }

    /// Lower-case identifier without spaces, for object paths and settings.
    pub const fn slug(self) -> &'static str {
        match self {
            CodecKind::Sbc => "sbc",
            CodecKind::Aac => "aac",
            CodecKind::Opus => "opus",
            CodecKind::Aptx => "aptx",
            CodecKind::AptxHd => "aptx_hd",
        }
    }

    /// Accepts the slug or the display name, case-insensitive, `-` for `_`.
    pub fn from_name(name: &str) -> Option<Self> {
        let name = name.trim().to_ascii_lowercase().replace('-', "_");
        Self::ALL
            .into_iter()
            .find(|k| k.slug() == name || k.name().to_ascii_lowercase() == name)
    }

    pub fn codec(self) -> Arc<dyn A2dpCodec> {
        match self {
            CodecKind::Sbc => Arc::new(sbc::Sbc),
            CodecKind::Aac => Arc::new(aac::Aac),
            CodecKind::Opus => Arc::new(opus::Opus),
            #[cfg(feature = "aptx")]
            CodecKind::Aptx => Arc::new(aptx::Aptx::classic()),
            #[cfg(feature = "aptx")]
            CodecKind::AptxHd => Arc::new(aptx::Aptx::hd()),
            #[cfg(not(feature = "aptx"))]
            CodecKind::Aptx | CodecKind::AptxHd => Arc::new(Unavailable(self)),
        }
    }
}

pub trait A2dpCodec: Send + Sync {
    fn kind(&self) -> CodecKind;
    /// What we advertise to `BlueZ` (`Capabilities` of `RegisterEndpoint`).
    fn capabilities(&self) -> Vec<u8>;
    /// Pick a configuration from the remote's capabilities. Only called when
    /// we initiate. Phones normally choose and call `SetConfiguration`.
    fn select_configuration(&self, remote_caps: &[u8]) -> Option<Vec<u8>>;
    /// Output format of a negotiated configuration.
    fn stream_format(&self, config: &[u8]) -> Option<StreamFormat>;
    fn describe(&self, config: &[u8]) -> String;
    fn new_decoder(&self, config: &[u8]) -> anyhow::Result<Box<dyn PacketDecoder>>;
    /// Whether media packets start with an RTP header (all but aptX classic).
    fn uses_rtp(&self) -> bool {
        true
    }
}

/// Placeholder for codecs compiled out. Never registered, see `available`.
#[cfg(not(feature = "aptx"))]
struct Unavailable(CodecKind);

#[cfg(not(feature = "aptx"))]
impl A2dpCodec for Unavailable {
    fn kind(&self) -> CodecKind {
        self.0
    }
    fn capabilities(&self) -> Vec<u8> {
        Vec::new()
    }
    fn select_configuration(&self, _: &[u8]) -> Option<Vec<u8>> {
        None
    }
    fn stream_format(&self, _: &[u8]) -> Option<StreamFormat> {
        None
    }
    fn describe(&self, _: &[u8]) -> String {
        format!("{} (unavailable)", self.0.name())
    }
    fn new_decoder(&self, _: &[u8]) -> anyhow::Result<Box<dyn PacketDecoder>> {
        anyhow::bail!("{} needs the `aptx` feature", self.0.name())
    }
}

/// Turns RTP payloads (RTP header already removed) into interleaved stereo
/// f32 (see [`crate::CHANNELS`]).
pub trait PacketDecoder: Send {
    fn decode(&mut self, payload: &[u8], out: &mut Vec<f32>) -> Result<(), DecodeError>;
}

/// A 16-bit sample as float in -1.0..1.0.
fn i16_to_f32(sample: i16) -> f32 {
    f32::from(sample) / 32768.0
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    /// A fragment was buffered. Its output comes with a later packet.
    Incomplete,
    /// The packet could not be parsed or decoded and was dropped.
    Bad(String),
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DecodeError::Incomplete => write!(f, "incomplete (fragment buffered)"),
            DecodeError::Bad(msg) => write!(f, "{msg}"),
        }
    }
}

/// Pick the first of `choices` (bit masks, in order of preference) present in `bits`.
fn pick(choices: &[u8], bits: u8) -> Option<u8> {
    choices.iter().copied().find(|c| bits & c != 0)
}
