//! Command enums and small shared value types.
//!
//! [`UserCommand`] is the single entry point for everything a client can ask
//! the server to do; it fans out into per-domain enums (player, queue,
//! playlist, metadata, storage, system, multiroom). Commands arrive as JSON
//! over the WebSocket, get routed through one mpsc channel in
//! `server::command_handler`, and results come back as
//! [`crate::state::StateChangeEvent`]s — there are no per-command replies.

use std::time::Duration;

use crate::{
    player::Song,
    radio::RadioStation,
    settings::{DspSettings, NetworkMountConfig},
    state::CurrentQueueQuery,
};
use chrono::{DateTime, Utc};
use num_derive::ToPrimitive;
use serde::{Deserialize, Serialize};
use strum_macros::{EnumIter, EnumString, IntoStaticStr};
use validator::Validate;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[allow(clippy::large_enum_variant)]
pub enum MetadataLibraryItem {
    SongItem(Song),
    Directory {
        name: String,
    },
    Artist {
        name: String,
    },
    Album {
        name: String,
        #[serde(default)]
        id: String,
        year: Option<DateTime<Utc>>,
    },
    Empty,
}

impl MetadataLibraryItem {
    pub fn get_title(&self) -> String {
        match self {
            MetadataLibraryItem::SongItem(song) => song.get_title(),
            MetadataLibraryItem::Directory { name } | MetadataLibraryItem::Artist { name } => name.clone(),
            MetadataLibraryItem::Album { name, year, .. } => year
                .as_ref()
                .map_or_else(|| name.clone(), |year| format!("{name} ({})", year.format("%Y"))),
            MetadataLibraryItem::Empty => String::new(),
        }
    }
    pub fn get_id(&self) -> String {
        match self {
            MetadataLibraryItem::Directory { name } => format!("{name}/"),
            MetadataLibraryItem::Artist { name } => name.to_owned(),
            MetadataLibraryItem::Album { id, name, .. } => {
                if id.is_empty() {
                    name.to_owned()
                } else {
                    id.to_owned()
                }
            }
            MetadataLibraryItem::SongItem(song) => song.get_file_name_without_path(),
            MetadataLibraryItem::Empty => String::new(),
        }
    }
    pub const fn is_dir(&self) -> bool {
        matches!(self, MetadataLibraryItem::Directory { name: _ })
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default, Validate)]
pub struct PcmOutputDevice {
    #[validate(length(min = 2))]
    pub name: String,
    pub description: String,
    pub card_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct CardMixer {
    pub index: u32,
    pub name: String,
    pub card_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct AudioCard {
    pub id: String,
    pub index: i32,
    pub name: String,
    pub description: String,
    pub pcm_devices: Vec<PcmOutputDevice>,
    pub mixers: Vec<CardMixer>,
}

#[derive(Debug, Hash, Serialize, Clone, Copy, PartialEq, Eq, ToPrimitive, Deserialize, EnumString, EnumIter, IntoStaticStr, Default)]
pub enum VolumeCrtlType {
    Off,
    #[cfg_attr(target_os = "linux", default)]
    Alsa,
    Pipewire,
    #[cfg_attr(not(target_os = "linux"), default)]
    Software,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Volume {
    pub step: u8,
    pub min: u8,
    pub max: u8,
    pub current: u8,
}
impl Default for Volume {
    fn default() -> Self {
        Self {
            step: 3,
            min: 0,
            max: 255,
            current: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub enum UserCommand {
    Player(PlayerCommand),
    Queue(QueueCommand),
    Playlist(PlaylistCommand),
    Metadata(MetadataCommand),
    UpdateDsp(DspSettings),
    Storage(StorageCommand),
    System(SystemRequest),
    Multiroom(MultiroomCommand),
    Bluetooth(BluetoothCommand),
    Podcast(crate::podcast::PodcastCommand),
    Scrobble(crate::scrobble::ScrobbleCommand),
    /// Whether this websocket client wants `VUEvent`s. Off until a client asks,
    /// so clients that show no visualizer don't get ~10 messages a second.
    /// Handled per connection by the websocket loop, not by the command handler.
    SubscribeVuEvents(bool),
}

/// Bluetooth input (phones play through this player).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum BluetoothCommand {
    /// Accept new phones for the configured pairing window.
    StartPairing,
    /// Stop accepting new phones now.
    StopPairing,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub enum MultiroomCommand {
    QueryState,
    /// Add a discovered peer (by endpoint id) to this leader's group.
    AddToGroup(String),
    /// Remove a peer (by endpoint id) from this leader's group.
    RemoveFromGroup(String),
    /// Follower-side: leave the group this instance is currently part of.
    LeaveGroup,
    /// Register a peer manually as `endpoint_id` or `endpoint_id@ip:port`
    /// (fallback for networks where mDNS discovery does not work).
    AddManualPeer(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub enum SystemRequest {
    VolUp,
    VolDown,
    SetVol(u8),
    ToggleMute,
    QueryCurrentVolume,
    PowerOff,
    RestartSystem,
    RestartRSPlayer,
    SetFirmwarePower(bool),
}

impl From<SystemRequest> for SystemCommand {
    fn from(req: SystemRequest) -> Self {
        match req {
            SystemRequest::VolUp => SystemCommand::VolUp,
            SystemRequest::VolDown => SystemCommand::VolDown,
            SystemRequest::SetVol(v) => SystemCommand::SetVol(v),
            SystemRequest::ToggleMute => SystemCommand::ToggleMute,
            SystemRequest::QueryCurrentVolume => SystemCommand::QueryCurrentVolume,
            SystemRequest::PowerOff => SystemCommand::PowerOff,
            SystemRequest::RestartSystem => SystemCommand::RestartSystem,
            SystemRequest::RestartRSPlayer => SystemCommand::RestartRSPlayer,
            SystemRequest::SetFirmwarePower(b) => SystemCommand::SetFirmwarePower(b),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub enum StorageCommand {
    Mount(NetworkMountConfig),
    Unmount(String),
    Remove(String),
    QueryMountStatus,
    QueryMusicDirStatus,
    SaveExternalMount(String),
    /// List the sub-folders of a server-side directory for the settings
    /// folder picker; an empty path lists the platform's library roots.
    ListDirectories(String),
    /// Check that a remote library is reachable with the given settings;
    /// answered with a success or error notification.
    TestRemoteLibrary(crate::settings::RemoteLibrary),
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, EnumString, EnumIter, IntoStaticStr)]
pub enum PlayerCommand {
    Next,
    Prev,
    Pause,
    Stop,
    Play,
    PlayItem(String),
    CyclePlaybackMode,
    Seek(u16),
    SeekForward,
    SeekBackward,
    QueryCurrentPlayerInfo,
    TogglePlay,
    /// Play a station directly, without adding it to the queue.
    PlayRadioStation(RadioStation),
    /// Leave radio/podcast playback and resume the queue where it was.
    ReturnToQueue,
    /// Answered by `PlaybackSourceEvent`.
    QueryPlaybackSource,
    /// Set, replace or cancel the sleep timer; answered by `SleepTimerEvent`.
    SetSleepTimer(crate::sleep_timer::SleepTimerRequest),
    /// Answered by `SleepTimerEvent`.
    QuerySleepTimer,
}

pub use wire::PlaybackMode;

#[must_use]
pub fn all_playback_modes() -> Vec<PlaybackMode> {
    use strum::IntoEnumIterator;
    PlaybackMode::iter().collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub enum MetadataCommand {
    QueryLocalFiles(String, usize),
    SearchLocalFiles(String, usize),
    QueryArtists,
    SearchArtists(String),
    QueryAlbumsByArtist(String),
    QuerySongsByAlbum(String),
    RescanMetadata(String, bool),
    LikeMediaItem(String),
    DislikeMediaItem(String),
    QueryFavoriteRadioStations,
    /// Like a radio-browser station and remember its details (the id is the
    /// `radio_browser_uuid`), so the server can switch stations on Next/Prev.
    LikeRadioStation(RadioStation),
    /// All hand-added stations, answered with `CustomRadioStationsEvent`.
    QueryCustomRadioStations,
    /// Creates the station when `id` is empty, otherwise updates that one.
    SaveCustomRadioStation(RadioStation),
    DeleteCustomRadioStation(String),
    QueryLibraryStats,
    /// Answered with `MetadataScanProgress` while a scan runs, nothing otherwise.
    QueryScanStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub enum PlaylistCommand {
    SaveQueueAsPlaylist(String),
    QueryPlaylistItems(String, usize),
    QueryAlbumItems(String, usize),
    QueryPlaylist,
    QueryAlbumsByGenre(String),
    QueryAlbumsByDecade(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub enum QueueCommand {
    LoadPlaylistInQueue(String),
    LoadAlbumInQueue(String),
    /// Replace the queue with the playlist (first id; also `most_played` and
    /// `liked`) and start at the song with the second id.
    LoadPlaylistInQueueFrom(String, String),
    /// Replace the queue with the album (first id) and start at the song
    /// with the second id.
    LoadAlbumInQueueFrom(String, String),
    LoadArtistInQueue(String),
    LoadSongToQueue(String),
    LoadLocalLibDirectory(String),
    AddSongToQueue(String),
    AddArtistToQueue(String),
    AddLocalLibDirectory(String),
    AddPlaylistToQueue(String),
    AddAlbumToQueue(String),
    ClearQueue,
    QueryCurrentSong,
    QueryCurrentQueue(CurrentQueueQuery),
    RemoveItem(String),
    AddSongAfterCurrent(String),
    AddSongAndPlay(String),
    AddDirectoryAfterCurrent(String),
    AddDirectoryAndPlay(String),
    AddArtistAfterCurrent(String),
    AddArtistAndPlay(String),
    AddAlbumAfterCurrent(String),
    AddAlbumAndPlay(String),
    LoadGenreInQueue(String),
    AddGenreToQueue(String),
    LoadDecadeInQueue(String),
    AddDecadeToQueue(String),
    /// Move the song with the first id to the position of the song with the second id.
    MoveItem(String, String),
    MoveItemAfterCurrent(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub enum SystemCommand {
    VolUp,
    VolDown,
    SetVol(u8),
    ToggleMute,
    ReportVolume(u8),
    PowerOff,
    RestartSystem,
    RestartRSPlayer,
    QueryCurrentVolume,
    SetFirmwarePower(bool),
}

#[must_use]
pub fn dur_to_string(duration: &Duration) -> String {
    let mut result = "00:00:00".to_string();
    let secs = duration.as_secs();
    if secs > 0 {
        let seconds = secs % 60;
        let minutes = (secs / 60) % 60;
        let hours = (secs / 60) / 60;
        result = format!("{hours:0>2}:{minutes:0>2}:{seconds:0>2}");
    }
    result
}
