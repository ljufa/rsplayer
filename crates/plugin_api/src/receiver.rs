//! The receiver capability: a plugin that plays audio chosen elsewhere (a
//! phone app, a cloud service), such as a Spotify Connect receiver.
//!
//! Two channels:
//!
//! - **Control**, on the plugin's stdin and stdout like everything else.
//!   The plugin tells `RSPlayer` what it plays with notifications
//!   ([`method::ACTIVATE`], [`method::NOW_PLAYING`], [`method::STATE`],
//!   [`method::POSITION`], [`method::VOLUME`], [`method::RELEASE`]);
//!   `RSPlayer` sends it [`method::CONTROL`] (play, pause, next, previous,
//!   seek, volume, yield).
//! - **Audio**, a TCP connection to the loopback address in
//!   [`InitializeParams::audio`](crate::InitializeParams::audio). The plugin
//!   connects, writes one [`StreamHeader`] as a JSON line, reads one line
//!   back (`ok`, or `error: <reason>`), then writes interleaved samples in
//!   the header's format until the stream ends. One connection is one
//!   stream: close it when playback pauses or stops, so the audio device is
//!   free, and connect again to resume.
//!
//! Opening a stream puts the plugin *in charge* of the output if it was not
//! already: local playback pauses and `RSPlayer` shows the plugin's track.
//! `RSPlayer` takes the output back when the listener plays something
//! local: the plugin gets [`ControlAction::Yield`], its audio connection is
//! closed, and it should stop (pause) on its side. A multiroom follower
//! refuses receivers (the stream answer is an error).
//!
//! [`StreamHeader::clock`] tells how the audio is timed. A decoder that
//! produces audio as fast as it may (librespot) uses [`Clock::Paced`], and
//! the samples are played untouched. The player paces it: after the `ok`
//! line it sends acknowledgements, each the total number of sample bytes it
//! has taken so far as an 8-byte little-endian integer, and the plugin
//! keeps at most [`PACED_WINDOW_MS`] of audio written but not acknowledged.
//! (Socket buffers alone would let a plugin run seconds ahead, so a pause
//! would be heard late.) A sender on its own clock (a network stream) uses
//! [`Clock::Realtime`]: writes never block, and `RSPlayer` absorbs jitter
//! and clock drift by playing very slightly faster or slower.

use serde::{Deserialize, Serialize};

use crate::{PlaybackState, Track};

pub mod method {
    /// Plugin to host, notification, no params: take charge of the output
    /// without audio yet (the session started, nothing plays). Optional:
    /// opening a stream does the same.
    pub const ACTIVATE: &str = "receiver.activate";
    /// Plugin to host, notification, no params: the session ended. The
    /// player shows local playback again (paused).
    pub const RELEASE: &str = "receiver.release";
    /// Plugin to host, notification, [`super::NowPlaying`].
    pub const NOW_PLAYING: &str = "receiver.now_playing";
    /// Plugin to host, notification, [`super::StateParams`].
    pub const STATE: &str = "receiver.state";
    /// Plugin to host, notification, [`super::PositionParams`].
    pub const POSITION: &str = "receiver.position";
    /// Plugin to host, notification, [`super::VolumeParams`]: the remote
    /// side changed the volume. Applied only while the plugin is in charge.
    pub const VOLUME: &str = "receiver.volume";
    /// Host to plugin, notification, [`super::ControlParams`].
    pub const CONTROL: &str = "receiver.control";
}

/// Where to connect for audio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioEndpoint {
    /// `host:port` on the loopback interface.
    pub address: String,
    /// Secret for [`StreamHeader::token`]. Do not log or share it.
    pub token: String,
}

/// The first line on an audio connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamHeader {
    pub token: String,
    /// Frames per second, e.g. 44100.
    pub rate: u32,
    pub channels: u16,
    pub format: SampleFormat,
    pub clock: Clock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SampleFormat {
    /// 32-bit float, little endian, interleaved, full scale ±1.0.
    F32le,
    /// 16-bit signed integer, little endian, interleaved.
    S16le,
}

impl SampleFormat {
    #[must_use]
    pub const fn bytes_per_sample(self) -> usize {
        match self {
            Self::F32le => 4,
            Self::S16le => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Clock {
    Paced,
    Realtime,
}

/// Most audio a paced stream may have written and not yet acknowledged.
pub const PACED_WINDOW_MS: u64 = 100;

/// [`PACED_WINDOW_MS`] in bytes for a stream: whole frames, at least one.
#[must_use]
pub fn paced_window_bytes(header: &StreamHeader) -> u64 {
    let frame = u64::from(header.channels) * header.format.bytes_per_sample() as u64;
    let frames = (u64::from(header.rate) * PACED_WINDOW_MS / 1000).max(1);
    frames * frame
}

/// The host's answer line on an audio connection.
pub const STREAM_OK: &str = "ok";
/// Prefix of the host's answer line when it refuses the stream.
pub const STREAM_ERROR_PREFIX: &str = "error: ";

/// What the receiver plays. `track.uri` is the plugin's own id for it (a
/// Spotify URI).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NowPlaying {
    pub track: Track,
    /// Cover art the web UI loads directly (https).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateParams {
    pub state: PlaybackState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PositionParams {
    pub position_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
}

/// A volume level in percent, 0 to 100, of the player's volume range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VolumeParams {
    pub percent: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlParams {
    pub action: ControlAction,
    /// For [`ControlAction::Seek`]: the position to go to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position_ms: Option<u64>,
    /// For [`ControlAction::Volume`]: the new level in percent, 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume_percent: Option<u8>,
}

impl ControlParams {
    /// An action without arguments.
    #[must_use]
    pub const fn new(action: ControlAction) -> Self {
        Self {
            action,
            position_ms: None,
            volume_percent: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlAction {
    Play,
    Pause,
    Next,
    Prev,
    Seek,
    /// The player's volume changed (sent when the plugin takes charge too):
    /// show it on the remote side. Do not scale the audio, the player
    /// already applies its volume.
    Volume,
    /// `RSPlayer` took the output for something else: stop playing. The
    /// plugin is no longer in charge; it takes charge again by opening a
    /// stream (when its remote side plays again).
    Yield,
    /// A newer action this plugin does not know.
    #[serde(other)]
    Unknown,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn wire_forms() {
        let header = StreamHeader {
            token: "t".into(),
            rate: 44_100,
            channels: 2,
            format: SampleFormat::F32le,
            clock: Clock::Paced,
        };
        assert_eq!(
            serde_json::to_value(&header).unwrap(),
            json!({"token": "t", "rate": 44100, "channels": 2, "format": "f32le", "clock": "paced"})
        );
        let seek = ControlParams {
            action: ControlAction::Seek,
            position_ms: Some(1500),
            volume_percent: None,
        };
        assert_eq!(serde_json::to_value(&seek).unwrap(), json!({"action": "seek", "position_ms": 1500}));
        let volume = ControlParams {
            volume_percent: Some(40),
            ..ControlParams::new(ControlAction::Volume)
        };
        assert_eq!(serde_json::to_value(&volume).unwrap(), json!({"action": "volume", "volume_percent": 40}));
        assert_eq!(serde_json::to_value(VolumeParams { percent: 7 }).unwrap(), json!({"percent": 7}));
        let future: ControlParams = serde_json::from_value(json!({"action": "shuffle", "on": true})).unwrap();
        assert_eq!(future.action, ControlAction::Unknown);
    }
}
