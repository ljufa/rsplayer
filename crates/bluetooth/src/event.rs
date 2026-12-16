//! Events for the host, as plain data. A host maps them onto its own event
//! model.

use std::time::Duration;

use crate::codec::CodecKind;
use crate::player::{PlayStatus, TrackInfo};
use crate::sink::{SinkStatus, StreamFormat};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodecInfo {
    pub kind: CodecKind,
    /// Human-readable configuration, e.g. "SBC 44100 Hz, joint stereo, …".
    pub description: String,
    pub format: StreamFormat,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StreamStats {
    pub packets: u64,
    pub lost_packets: u64,
    pub bad_packets: u64,
    pub decode_errors: u64,
    /// Audio the sender skipped: RTP timestamps advanced further than the
    /// audio received. The phone drops audio when the link cannot keep up,
    /// and no packet number is missing then. RTP codecs only. Always 0 for
    /// senders whose timestamps count packets instead of samples, such as
    /// Android's Opus encoder.
    pub sender_skipped_ms: u64,
    /// Longest pause between two received packets since the last report.
    pub max_packet_gap_ms: u64,
    pub sink: SinkStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BluetoothEvent {
    /// The service started, with endpoints registered for these codecs.
    Ready {
        adapter: String,
        address: String,
        /// The adapter's Bluetooth name, as phones see it.
        name: String,
        codecs: Vec<CodecKind>,
    },
    /// Discoverable and accepting pairing for this long. 0: the window was
    /// closed early.
    PairingWindow {
        seconds: u32,
    },
    DeviceTrusted {
        device: String,
    },
    /// A phone configured a codec (on connect, or when it switches codec).
    Connected {
        device: String,
        codec: CodecInfo,
    },
    StreamStarted {
        device: String,
    },
    StreamStopped {
        device: String,
    },
    /// The codec configuration ended: the phone disconnected, or it is
    /// switching codec (then a `Connected` with the new codec follows).
    TransportClosed {
        device: String,
    },
    /// Track metadata from the phone (AVRCP).
    TrackChanged {
        device: String,
        track: TrackInfo,
    },
    /// Play status on the phone, with the position at that moment.
    PlaybackStatus {
        device: String,
        status: PlayStatus,
        position: Duration,
    },
    /// Once a second while playing, interpolated between the phone's updates.
    Progress {
        device: String,
        position: Duration,
        duration: Option<Duration>,
    },
    /// The phone's absolute volume (0–[`crate::MAX_VOLUME`]): on connect, when
    /// its volume buttons are pressed, and after [`crate::BluetoothService::set_volume`].
    /// The phone then sends full-level audio, and the host applies the volume
    /// (see [`crate::volume::to_range`]).
    VolumeChanged {
        device: String,
        volume: u8,
    },
    /// Periodic (every 10 s) and at the end of each streaming session.
    Stats {
        device: String,
        stats: StreamStats,
    },
    Error {
        message: String,
    },
}
