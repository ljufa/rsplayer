//! Shared data model for the backend and the web UI.
//!
//! Everything here is serde-serializable: these types cross the HTTP/WebSocket
//! API as JSON and are persisted by `rsplayer_config` and `rsplayer_metadata`,
//! so changes must stay backward-compatible (add fields with `#[serde(default)]`;
//! do not rename serialized names — see `AlsaSettings` for a historical example).
//!
//! Layout: [`common`] — commands and small shared value types; [`state`] —
//! `StateChangeEvent`, the one enum broadcast to every WebSocket client;
//! [`settings`] — the persisted `Settings` tree edited in the UI; [`player`],
//! [`playlist`], [`stat`] — songs, albums/playlists and library statistics;
//! [`podcast`] — subscriptions, episodes and their commands; [`radio`] —
//! hand-added and favorite radio stations; [`playback_source`]: whether the
//! player plays the queue, a radio station or a podcast episode; [`scrobble`]:
//! ListenBrainz/Last.fm scrobbling settings, commands and status;
//! [`sleep_timer`]: the server-side "pause after N minutes" timer;
//! [`plugin`]: plugin settings and status.

pub mod common;
pub mod playback_source;
pub mod player;
pub mod playlist;
pub mod plugin;
pub mod podcast;
pub mod radio;
pub mod scrobble;
pub mod settings;
pub mod sleep_timer;
pub mod stat;
pub mod state;
pub use num_derive;
pub use num_traits;
pub use serde;
pub use serde_json;
pub use validator;
