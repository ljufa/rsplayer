//! The protocol between `RSPlayer` and its plugins.
//!
//! A plugin is a separate executable. `RSPlayer` starts it, talks to it with
//! JSON-RPC 2.0 over its stdin and stdout (one JSON message per line), and
//! logs what it writes to stderr. See `docs/plugins_architecture.md`.
//!
//! ```text
//! host → plugin   request       initialize  InitializeParams → InitializeResult
//! host → plugin   notification  event       PlayerEvent        (event listeners)
//! host → plugin   notification  shutdown    (then stdin closes)
//! plugin → host   notification  notify      NotifyParams       (shown in the UI)
//!
//! receivers (see [`receiver`]), plus an audio connection:
//! plugin → host   notification  receiver.activate | receiver.release
//! plugin → host   notification  receiver.now_playing  NowPlaying
//! plugin → host   notification  receiver.state        StateParams
//! plugin → host   notification  receiver.position     PositionParams
//! host → plugin   notification  receiver.control      ControlParams
//! ```
//!
//! This crate deliberately does not use `RSPlayer`'s internal types:
//! [`PlayerEvent`] and [`Track`] are a small, stable view of the player, so
//! plugins keep working when `RSPlayer`'s internals change. Compatibility
//! rules: a new [`API_VERSION`] only for breaking changes. Within a version,
//! new optional fields, new methods and new event types may be added, and
//! both sides ignore what they do not know.

pub mod manifest;
pub mod receiver;
pub mod rpc;

pub use manifest::{Capability, Executable, Manifest, SettingKind, SettingSpec};
pub use rpc::{Message, RpcError};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The protocol version. A plugin built for another version is not started.
pub const API_VERSION: u32 = 1;

/// Method names.
pub mod method {
    /// Request, host → plugin: [`super::InitializeParams`] → [`super::InitializeResult`].
    pub const INITIALIZE: &str = "initialize";
    /// Notification, host → plugin: a [`super::PlayerEvent`].
    pub const EVENT: &str = "event";
    /// Notification, host → plugin: stop now. stdin closes right after, and
    /// the process is killed if it has not exited within two seconds.
    pub const SHUTDOWN: &str = "shutdown";
    /// Notification, plugin → host: [`super::NotifyParams`].
    pub const NOTIFY: &str = "notify";
}

/// Sent with `initialize`, the first message a plugin receives.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InitializeParams {
    pub api_version: u32,
    pub plugin_id: String,
    /// `RSPlayer`'s version, e.g. "5.8.1".
    pub host_version: String,
    /// A directory for the plugin's own files (tokens, caches). It survives
    /// plugin updates. Also the plugin's working directory.
    pub data_dir: String,
    /// The plugin's settings: the manifest defaults, overridden by what the
    /// user set.
    #[serde(default)]
    pub settings: Map<String, Value>,
    /// Where to send audio (plugins with the `receiver` capability).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<receiver::AudioEndpoint>,
}

/// The answer to `initialize`. An error answer instead makes the host give
/// up on the plugin until it restarts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InitializeResult {
    pub api_version: u32,
}

/// What the player does, for event listeners.
// A wire type: boxing the track would only make it clumsier to use.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PlayerEvent {
    /// A new track is current. Sent when it starts, and again when a
    /// stream's title changes (radio).
    TrackChanged { track: Track },
    /// Playing, paused, stopped. `message` explains an error stop.
    PlaybackState {
        state: PlaybackState,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
    /// The position in the current track, about once a second while
    /// playing.
    Position {
        position_ms: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_ms: Option<u64>,
    },
    /// The volume changed, in the range of the output's volume control.
    Volume { volume: u8, min: u8, max: u8 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackState {
    Playing,
    Paused,
    Stopped,
}

/// A track as plugins see it. Every field but `uri` may be missing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track {
    /// What plays: a library path, a stream URL, ...
    pub uri: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genre: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_number: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disc_number: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
}

/// A message for the user, shown as a notification in the web UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotifyParams {
    pub level: NotifyLevel,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotifyLevel {
    Info,
    Error,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn events_have_a_stable_wire_form() {
        let event = PlayerEvent::TrackChanged {
            track: Track {
                uri: "music/a.flac".into(),
                title: Some("A".into()),
                duration_ms: Some(1500),
                ..Track::default()
            },
        };
        assert_eq!(
            serde_json::to_value(&event).unwrap(),
            json!({"type": "track_changed", "track": {"uri": "music/a.flac", "title": "A", "duration_ms": 1500}})
        );
        let state = PlayerEvent::PlaybackState {
            state: PlaybackState::Paused,
            message: None,
        };
        assert_eq!(serde_json::to_value(&state).unwrap(), json!({"type": "playback_state", "state": "paused"}));
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let event: PlayerEvent =
            serde_json::from_value(json!({"type": "volume", "volume": 3, "min": 0, "max": 10, "added_later": true})).unwrap();
        assert_eq!(event, PlayerEvent::Volume { volume: 3, min: 0, max: 10 });
    }
}
