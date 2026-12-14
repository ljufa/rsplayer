//! Bluetooth A2DP sink: phone → `BlueZ` → decode → PCM.
//!
//! The sink role of the [Advanced Audio Distribution Profile
//! (A2DP)](https://www.bluetooth.com/specifications/specs/advanced-audio-distribution-profile/).
//! Section numbers in the code ("A2DP spec 4.3.4") refer to A2DP v1.4.1.
//! `BlueZ` handles the Bluetooth signalling (AVDTP, AVRCP). This crate
//! registers the codec endpoints, picks the configuration, reads the audio
//! socket and decodes.
//!
//! SBC, AAC and Opus are decoded in Rust. **aptX and aptX HD are not.** They
//! use the C library libfreeaptx (or libopenaptx), loaded at runtime with the
//! `aptx` feature.
//!
//! Host integration:
//!
//! ```text
//!   host ──BluetoothConfig, Arc<dyn PcmSinkFactory>──► BluetoothService::start
//!   host ◄──────────── broadcast::Receiver<BluetoothEvent> ───────────────┘
//! ```
//!
//! - [`PcmSinkFactory`] / [`PcmSink`]: where decoded audio goes, typically
//!   a jitter buffer in front of the host's audio output.
//! - [`BluetoothEvent`]: connection, codec, stream and stats changes, for the host
//!   to map onto its own events.
//! - Track metadata and play status from the phone (AVRCP): [`TrackInfo`],
//!   [`PlayStatus`] in [`BluetoothEvent::TrackChanged`], `PlaybackStatus` and
//!   `Progress`.
//! - Remote control and volume, host → phone: [`BluetoothService::control`]
//!   with a [`RemoteCommand`], and [`BluetoothService::set_volume`]. The
//!   phone's own volume changes arrive as [`BluetoothEvent::VolumeChanged`]
//!   (see [`volume`]).
//! - [`codec`]: one [`codec::A2dpCodec`] per codec (SBC, AAC, Opus, aptX, aptX HD).
//!   Adding a codec means adding an implementation and a [`CodecKind`] variant.
//!
//! Module map: `service` (start/stop, adapter, registration) → `endpoint`
//! (`BlueZ` `MediaEndpoint1` per codec, transport watcher) → `session` (one
//! stream on its own thread) → `rtp` + `codec::*` → sink. Alongside runs
//! `player` (AVRCP metadata). [`presence`] tells a host when to start the
//! service again: after `BlueZ` restarted, or once the adapter is there.
//!
//! Linux only. On other targets the crate is empty.
#![cfg(target_os = "linux")]

mod agent;
mod bluez;
mod bluez_version;
pub mod codec;
mod endpoint;
mod event;
mod player;
pub mod presence;
mod rtp;
mod service;
mod session;
mod sink;
pub mod volume;

pub use codec::CodecKind;
pub use event::{BluetoothEvent, CodecInfo, StreamStats};
pub use player::{PlayStatus, RemoteCommand, TrackInfo};
pub use service::{BluetoothConfig, BluetoothService, PairingConfig, ThreadStartHook};
pub use sink::{CHANNELS, PcmSink, PcmSinkFactory, SinkStatus, StreamFormat};
pub use volume::MAX_VOLUME;
