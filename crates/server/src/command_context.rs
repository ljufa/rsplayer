//! [`CommandContext`] — the service bundle passed to every command handler,
//! plus the `multiroom_follower_active` flag that locks local transport
//! while grouped, and the [`ExternalInputs`] arbiter that sends transport
//! to a receiver plugin while one is in charge.

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use tokio::sync::broadcast::Sender;

use api_models::player::Song;
use api_models::state::StateChangeEvent;
use config::ArcConfiguration;
use hardware::audio_device::audio_service::ArcAudioInterfaceSvc;
use hardware::usb::ArcUsbService;
use metadata::metadata_service::MetadataService;
use metadata::playlist_service::PlaylistService;
use metadata::ports::{
    album_repository::ArcAlbumRepository, loudness_repository::ArcLoudnessRepository, song_repository::ArcSongRepository,
};
use metadata::queue_service::QueueService;
use playback::rsp::external_input::ExternalInputs;
use playback::rsp::player_service::PlayerService;
use podcast::PodcastService;

pub struct CommandContext {
    pub player_service: Arc<PlayerService>,
    pub external_inputs: Arc<ExternalInputs>,
    pub metadata_service: Arc<MetadataService>,
    pub playlist_service: Arc<PlaylistService>,
    pub queue_service: Arc<QueueService>,
    pub podcast_service: Arc<PodcastService>,
    pub album_repository: ArcAlbumRepository,
    pub song_repository: ArcSongRepository,
    pub loudness_repository: ArcLoudnessRepository,
    pub config_store: ArcConfiguration,
    /// True while this instance plays as a grouped multiroom follower.
    pub multiroom_follower_active: Arc<AtomicBool>,
    pub state_changes_sender: Sender<StateChangeEvent>,
    pub sleep_timer: crate::sleep_timer::SleepTimerHandle,
    /// The Bluetooth state for the UI.
    pub bluetooth_input: crate::bluetooth_input::BluetoothInput,
}

impl CommandContext {
    #[allow(clippy::too_many_arguments)]
    pub const fn new(
        player_service: Arc<PlayerService>,
        external_inputs: Arc<ExternalInputs>,
        metadata_service: Arc<MetadataService>,
        playlist_service: Arc<PlaylistService>,
        queue_service: Arc<QueueService>,
        podcast_service: Arc<PodcastService>,
        album_repository: ArcAlbumRepository,
        song_repository: ArcSongRepository,
        loudness_repository: ArcLoudnessRepository,
        config_store: ArcConfiguration,
        multiroom_follower_active: Arc<AtomicBool>,
        state_changes_sender: Sender<StateChangeEvent>,
        sleep_timer: crate::sleep_timer::SleepTimerHandle,
        bluetooth_input: crate::bluetooth_input::BluetoothInput,
    ) -> Self {
        Self {
            player_service,
            external_inputs,
            metadata_service,
            playlist_service,
            queue_service,
            podcast_service,
            album_repository,
            song_repository,
            loudness_repository,
            config_store,
            multiroom_follower_active,
            state_changes_sender,
            sleep_timer,
            bluetooth_input,
        }
    }

    pub fn send_event(&self, event: StateChangeEvent) {
        let _ = self.state_changes_sender.send(event);
    }

    /// The song clients should display: a receiver plugin's track while one
    /// is in charge, what the player last broadcast while playback is
    /// active (the live ICY title only exists there), otherwise the current
    /// queue entry, station or episode.
    pub fn current_song(&self) -> Option<Song> {
        if let Some(input) = self.external_inputs.in_charge() {
            return input.song;
        }
        let queued = self.player_service.current_source_song();
        let Some(mut live) = self.player_service.get_current_song() else {
            return queued;
        };
        // Statistics may have changed (like/dislike) since the broadcast.
        if let Some(q) = queued.filter(|q| q.file == live.file) {
            live.statistics = q.statistics;
        }
        Some(live)
    }

    pub fn send_notification(&self, message: &str) {
        let _ = self
            .state_changes_sender
            .send(StateChangeEvent::NotificationSuccess(message.to_string()));
    }

    pub fn send_error(&self, message: &str) {
        let _ = self
            .state_changes_sender
            .send(StateChangeEvent::NotificationError(message.to_string()));
    }
}

pub struct SystemCommandContext {
    pub audio_service: ArcAudioInterfaceSvc,
    pub usb_service: Option<ArcUsbService>,
    pub config: ArcConfiguration,
    pub state_changes_sender: Sender<StateChangeEvent>,
    /// Present when running inside the desktop app: `RestartRSPlayer`
    /// signals here so the wrapper can relaunch the whole process,
    /// instead of `exit(1)` which relies on systemd to bring us back.
    pub restart_sender: Option<tokio::sync::mpsc::Sender<()>>,
}

impl SystemCommandContext {
    pub const fn new(
        audio_service: ArcAudioInterfaceSvc,
        usb_service: Option<ArcUsbService>,
        config: ArcConfiguration,
        state_changes_sender: Sender<StateChangeEvent>,
        restart_sender: Option<tokio::sync::mpsc::Sender<()>>,
    ) -> Self {
        Self {
            audio_service,
            usb_service,
            config,
            state_changes_sender,
            restart_sender,
        }
    }

    pub fn send_event(&self, event: StateChangeEvent) {
        let _ = self.state_changes_sender.send(event);
    }
}
