//! What the player is playing from.
//!
//! The queue is only one source: a radio station or a podcast episode is
//! played directly, without being added to the queue, so the queue (and its
//! position) survives a detour to the radio. Next/Prev and end-of-track
//! behaviour depend on the source: the queue advances, radio cycles through
//! the favorite and custom stations, podcasts continue with the next
//! unplayed episode of the same show.

use serde::{Deserialize, Serialize};

use crate::player::Song;
use crate::radio::RadioStation;

/// `Song::file` of a receiver plugin's track starts with this, followed by
/// the plugin id, `:` and the plugin's own URI.
pub const EXTERNAL_FILE_PREFIX: &str = "external:";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum PlaybackSource {
    #[default]
    Queue,
    Radio(RadioStation),
    Podcast { podcast_id: String, episode_id: String },
    /// A receiver plugin (Spotify Connect, ...) is in charge of the output.
    /// Only broadcast for display: the player's own source stays what it
    /// was, and Return to queue (or any local play) takes over again.
    External { id: String, name: String },
}

impl PlaybackSource {
    #[must_use]
    pub const fn is_queue(&self) -> bool {
        matches!(self, Self::Queue)
    }

    #[must_use]
    pub const fn is_radio(&self) -> bool {
        matches!(self, Self::Radio(_))
    }

    #[must_use]
    pub const fn is_podcast(&self) -> bool {
        matches!(self, Self::Podcast { .. })
    }

    #[must_use]
    pub const fn is_external(&self) -> bool {
        matches!(self, Self::External { .. })
    }
}

impl Song {
    /// `file` value for a track a receiver plugin plays.
    #[must_use]
    pub fn external_file(plugin_id: &str, uri: &str) -> String {
        format!("{EXTERNAL_FILE_PREFIX}{plugin_id}:{uri}")
    }

    /// A receiver plugin's track: not in the library, never scrobbled or
    /// counted (the service it comes from does that itself).
    #[must_use]
    pub fn is_external(&self) -> bool {
        self.file.starts_with(EXTERNAL_FILE_PREFIX)
    }
}

