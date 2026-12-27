use crate::vumeter::VisualizerType;
use api_models::{
    common::{MetadataLibraryItem, PlaybackMode, Volume},
    playback_source::PlaybackSource,
    player::Song,
    playlist::{Album, PlaylistPage, Playlists},
    podcast::{Episode, EpisodePage, Podcast, PodcastSearchResult},
    radio::RadioStation,
    settings::Settings,
    sleep_timer::SleepTimerState,
    stat::LibraryStats,
    state::{
        DirectoryListing, ExternalMount, MountStatus, MultiroomGroupState, MultiroomPeer, MusicDirStatus, PlayerInfo, PlayerState, ScanPhase,
        ScanProgress, ScanSummary, SongProgress, StateChangeEvent,
    },
};
use dioxus::prelude::*;
use std::collections::HashMap;

/// Global application state shared across all components via context.
#[derive(Clone)]
pub struct AppState {
    pub volume: Signal<Volume>,
    pub player_info: Signal<Option<PlayerInfo>>,
    pub current_song: Signal<Option<Song>>,
    pub progress: Signal<SongProgress>,
    pub playback_mode: Signal<PlaybackMode>,
    pub player_state: Signal<PlayerState>,
    /// The server reported PLAYING but no audio position yet: a remote
    /// stream (radio, podcast, S3) is still connecting and buffering.
    pub buffering: Signal<bool>,
    pub current_queue: Signal<Option<PlaylistPage>>,
    /// Raw items returned by the last Metadata query (files/artists tree).
    pub metadata_local_items: Signal<Vec<MetadataLibraryItem>>,
    pub favorite_radio_stations: Signal<Vec<String>>,
    /// Favorite stations whose details the server stored (used to backfill
    /// favorites liked before the server kept their details).
    pub favorite_radio_station_records: Signal<Vec<RadioStation>>,
    /// What the player plays from: the queue, a station or an episode.
    pub playback_source: Signal<PlaybackSource>,
    /// Radio stations the user added by hand (name + stream URL), stored by the server.
    pub custom_radio_stations: Signal<Vec<RadioStation>>,
    pub playlists: Signal<Option<Playlists>>,
    pub library_stats: Signal<Option<LibraryStats>>,
    pub playlist_items: Signal<Vec<Song>>,
    /// Outcome of the last library scan (kept by the server across restarts).
    pub metadata_scan_msg: Signal<Option<ScanSummary>>,
    /// Progress of the running library scan, `None` when none runs.
    pub scan_progress: Signal<Option<ScanProgress>>,
    pub notification: Signal<Option<StateChangeEvent>>,
    pub current_theme: Signal<String>,
    pub global_settings: Signal<Option<Settings>>,
    /// `desktop_settings.custom_titlebar`: the nav bar is the window's title
    /// bar (Linux desktop app only; see `has_window_helper`).
    pub custom_titlebar: Signal<bool>,
    pub connected: Signal<bool>,
    pub startup_error: Signal<Option<String>>,
    pub mount_statuses: Signal<Vec<MountStatus>>,
    pub music_dir_statuses: Signal<Vec<MusicDirStatus>>,
    pub external_mounts: Signal<Vec<ExternalMount>>,
    /// Last server folder listing (settings folder picker).
    pub directory_listing: Signal<Option<DirectoryListing>>,
    // VU meter
    pub vu_left: Signal<u8>,
    pub vu_right: Signal<u8>,
    pub vu_meter_enabled: Signal<bool>,
    /// False while the tab is in the background or the desktop window is in the tray.
    pub page_visible: Signal<bool>,
    pub visualizer_type: Signal<VisualizerType>,
    /// Whether browser-based playback mode is active (audio streamed via HTTP, not ALSA).
    pub local_browser_playback: Signal<bool>,
    /// Resolved album art URL for the current song (local /artwork/ or Cover Art Archive).
    pub album_image: Signal<Option<String>>,
    /// While a radio station plays: its logo, or else the first image its stream
    /// sent. Shown for tracks that carry no image of their own, and kept when
    /// the online lookup finds nothing.
    pub stream_image: Signal<Option<String>>,
    /// Whether to show the album art as a background image (`ui_preferences.show_bg_image`).
    pub show_bg_image: Signal<bool>,
    /// Whether to look up missing covers online (`ui_preferences.download_covers`). Starts
    /// off until the settings arrive, so no online request is made before the stored choice
    /// is known.
    pub download_covers: Signal<bool>,
    /// Lazily fetched albums by genre name (keyed by genre string).
    pub lazy_genre_albums: Signal<HashMap<String, Vec<Album>>>,
    /// Lazily fetched albums by decade label (keyed by decade string like "1990s").
    pub lazy_decade_albums: Signal<HashMap<String, Vec<Album>>>,
    /// Guard: true while the browser <audio> element is seeking to a new position.
    /// Suppresses stale timeupdate events that would overwrite the seek target.
    pub audio_seeking: Signal<bool>,
    /// Other rsplayer instances discovered on the LAN (multiroom).
    pub multiroom_peers: Signal<Vec<MultiroomPeer>>,
    /// This instance's multiroom role and group membership.
    pub multiroom_group: Signal<MultiroomGroupState>,
    /// Newer released version available on GitHub (None = up to date or not checked).
    pub update_available: Signal<Option<String>>,
    /// Whether the user dismissed the update notification banner for the available version.
    pub update_banner_dismissed: Signal<bool>,
    /// Podcast subscriptions (sorted by title, refreshed by the server on every change).
    pub podcasts: Signal<Vec<Podcast>>,
    /// Results of the last podcast directory search.
    pub podcast_search_results: Signal<Vec<PodcastSearchResult>>,
    /// Loaded episode pages keyed by podcast id (accumulated across "load more").
    pub podcast_episodes: Signal<HashMap<String, EpisodePage>>,
    /// True while the server's podcast worker runs a search/subscribe/refresh.
    pub podcast_busy: Signal<bool>,
    /// Server-side sleep timer (see `SleepTimerEvent`).
    pub sleep_timer: Signal<SleepTimerState>,
    /// Scrobbling connection state (Last.fm user, pending connect, queued scrobbles).
    pub scrobble_status: Signal<api_models::scrobble::ScrobbleStatus>,
    /// Bluetooth input state. `None` while Bluetooth input is off.
    pub bluetooth: Signal<Option<api_models::state::BluetoothState>>,
}

impl AppState {
    pub fn new() -> Self {
        Self {
            volume: Signal::new(Volume::default()),
            player_info: Signal::new(None),
            current_song: Signal::new(None),
            progress: Signal::new(SongProgress::default()),
            playback_mode: Signal::new(PlaybackMode::default()),
            player_state: Signal::new(PlayerState::STOPPED),
            buffering: Signal::new(false),
            current_queue: Signal::new(None),
            metadata_local_items: Signal::new(Vec::new()),
            favorite_radio_stations: Signal::new(Vec::new()),
            favorite_radio_station_records: Signal::new(Vec::new()),
            playback_source: Signal::new(PlaybackSource::Queue),
            custom_radio_stations: Signal::new(Vec::new()),
            playlists: Signal::new(None),
            library_stats: Signal::new(None),
            playlist_items: Signal::new(Vec::new()),
            metadata_scan_msg: Signal::new(None),
            scan_progress: Signal::new(None),
            notification: Signal::new(None),
            // index.html has already applied the last used theme; start from it so the first
            // render doesn't flip back to dark until /api/settings arrives.
            current_theme: Signal::new(
                web_sys::window()
                    .and_then(|w| w.document())
                    .and_then(|d| d.document_element())
                    .and_then(|html| html.get_attribute("data-theme"))
                    .unwrap_or_else(|| "dark".to_string()),
            ),
            global_settings: Signal::new(None),
            custom_titlebar: Signal::new(false),
            connected: Signal::new(false),
            startup_error: Signal::new(None),
            mount_statuses: Signal::new(Vec::new()),
            music_dir_statuses: Signal::new(Vec::new()),
            external_mounts: Signal::new(Vec::new()),
            directory_listing: Signal::new(None),
            vu_left: Signal::new(0),
            vu_right: Signal::new(0),
            vu_meter_enabled: Signal::new(false),
            page_visible: Signal::new(!page_hidden()),
            visualizer_type: Signal::new(VisualizerType::Lissajous),
            local_browser_playback: Signal::new(false),
            album_image: Signal::new(None),
            stream_image: Signal::new(None),
            lazy_genre_albums: Signal::new(HashMap::new()),
            lazy_decade_albums: Signal::new(HashMap::new()),
            audio_seeking: Signal::new(false),
            show_bg_image: Signal::new(false),
            download_covers: Signal::new(false),
            multiroom_peers: Signal::new(Vec::new()),
            multiroom_group: Signal::new(MultiroomGroupState::default()),
            update_available: Signal::new(None),
            update_banner_dismissed: Signal::new(false),
            podcasts: Signal::new(Vec::new()),
            podcast_search_results: Signal::new(Vec::new()),
            podcast_episodes: Signal::new(HashMap::new()),
            podcast_busy: Signal::new(false),
            sleep_timer: Signal::new(SleepTimerState::Off),
            scrobble_status: Signal::new(api_models::scrobble::ScrobbleStatus::default()),
            bluetooth: Signal::new(None),
        }
    }

    /// A page at offset 0 replaces what is cached for that podcast; later
    /// pages are appended (the "load more" flow).
    fn merge_episode_page(&mut self, page: EpisodePage) {
        let mut cache = self.podcast_episodes.write();
        match cache.get_mut(&page.podcast_id) {
            Some(existing) if page.offset > 0 && page.offset == existing.episodes.len() => {
                existing.total = page.total;
                existing.episodes.extend(page.episodes);
            }
            _ => {
                cache.insert(page.podcast_id.clone(), page);
            }
        }
    }

    fn patch_episode(&mut self, episode: &Episode) {
        let mut cache = self.podcast_episodes.write();
        if let Some(page) = cache.get_mut(&episode.podcast_id) {
            if let Some(slot) = page.episodes.iter_mut().find(|e| e.id == episode.id) {
                *slot = episode.clone();
            }
        }
    }

    /// Dispatch a state change event received from the WebSocket into signals.
    pub fn dispatch(&mut self, event: StateChangeEvent) {
        match event {
            StateChangeEvent::VolumeChangeEvent(vol) => {
                *self.volume.write() = vol;
            }
            StateChangeEvent::PlayerInfoEvent(pi) => {
                *self.player_info.write() = Some(pi);
            }
            StateChangeEvent::CurrentSongEvent(song) => {
                // Resolve local album art synchronously; online art is handled async in App.
                let own = song_own_image(&song);
                if self.playback_source.peek().is_radio() && self.stream_image.peek().is_none() && own.is_some() {
                    self.stream_image.set(own.clone());
                }
                let fallback = if self.playback_source.peek().is_radio() { self.stream_image.peek().clone() } else { None };
                *self.album_image.write() = own.or(fallback);
                *self.current_song.write() = Some(song);
            }
            StateChangeEvent::SongTimeEvent(st) => {
                *self.progress.write() = st;
                *self.player_state.write() = PlayerState::PLAYING;
                if *self.buffering.peek() {
                    self.buffering.set(false);
                }
            }
            StateChangeEvent::PlaybackModeChangedEvent(mode) => {
                *self.playback_mode.write() = mode;
            }
            StateChangeEvent::PlaybackStateEvent(ps) => {
                let stopped = !matches!(ps, PlayerState::PLAYING);
                // The server sends PLAYING before it opens the stream; the
                // first SongTimeEvent clears this once audio flows. Browser
                // playback gets its progress from the <audio> element instead.
                self.buffering.set(!stopped && !*self.local_browser_playback.peek());
                *self.player_state.write() = ps;
                if stopped {
                    *self.vu_left.write() = 0;
                    *self.vu_right.write() = 0;
                }
            }
            StateChangeEvent::MetadataSongScanStarted => {
                *self.scan_progress.write() = Some(ScanProgress {
                    phase: ScanPhase::Listing,
                    done: 0,
                    total: 0,
                    current: String::new(),
                });
            }
            StateChangeEvent::MetadataScanProgress(progress) => {
                *self.scan_progress.write() = Some(progress);
            }
            StateChangeEvent::MetadataSongScanFinished(summary) => {
                *self.scan_progress.write() = None;
                // MetadataScanSummary came just before: songs may be missing.
                let complete = self.metadata_scan_msg.peek().as_ref().is_none_or(|s| s.complete);
                *self.notification.write() = Some(if complete {
                    StateChangeEvent::NotificationSuccess(summary)
                } else {
                    StateChangeEvent::NotificationError(summary)
                });
            }
            StateChangeEvent::MetadataScanSummary(summary) => {
                *self.metadata_scan_msg.write() = Some(summary);
            }
            StateChangeEvent::CurrentQueueEvent(page) => {
                *self.current_queue.write() = page;
            }
            StateChangeEvent::MetadataLocalItems(items) => {
                *self.metadata_local_items.write() = items;
            }
            StateChangeEvent::FavoriteRadioStations(stations) => {
                *self.favorite_radio_stations.write() = stations;
            }
            StateChangeEvent::FavoriteRadioStationRecords(stations) => {
                *self.favorite_radio_station_records.write() = stations;
            }
            StateChangeEvent::PlaybackSourceEvent(source) => {
                // The source is re-sent on every player info query; only a
                // change of station (or leaving radio) resets the stream image.
                let changed = match (&*self.playback_source.peek(), &source) {
                    (PlaybackSource::Radio(old), PlaybackSource::Radio(new)) => old.url != new.url,
                    (old, new) => old != new,
                };
                if changed {
                    let logo = match &source {
                        PlaybackSource::Radio(station) => station.image_url.clone().filter(|u| !u.trim().is_empty()),
                        _ => None,
                    };
                    self.stream_image.set(logo.clone());
                    // The song event may have come first: show the logo now
                    // unless the song has its own image.
                    let song_has_own = self.current_song.peek().as_ref().is_some_and(|s| song_own_image(s).is_some());
                    if logo.is_some() && !song_has_own {
                        self.album_image.set(logo);
                    }
                }
                *self.playback_source.write() = source;
            }
            StateChangeEvent::CustomRadioStationsEvent(stations) => {
                *self.custom_radio_stations.write() = stations;
            }
            StateChangeEvent::PlaylistsEvent(playlists) => {
                *self.playlists.write() = Some(playlists);
            }
            StateChangeEvent::PlaylistItemsEvent(items, _page) => {
                *self.playlist_items.write() = items;
            }
            StateChangeEvent::LibraryStatsEvent(stats) => {
                *self.library_stats.write() = Some(stats);
            }
            StateChangeEvent::MountStatusEvent(statuses) => {
                *self.mount_statuses.write() = statuses;
            }
            StateChangeEvent::MusicDirStatusEvent(statuses) => {
                *self.music_dir_statuses.write() = statuses;
            }
            StateChangeEvent::ExternalMountsEvent(mounts) => {
                *self.external_mounts.write() = mounts;
            }
            StateChangeEvent::DirectoryListingEvent(listing) => {
                *self.directory_listing.write() = Some(listing);
            }
            StateChangeEvent::GenreAlbumsEvent(genre, albums) => {
                self.lazy_genre_albums.write().insert(genre, albums);
            }
            StateChangeEvent::DecadeAlbumsEvent(decade, albums) => {
                self.lazy_decade_albums.write().insert(decade, albums);
            }
            ev @ (StateChangeEvent::NotificationSuccess(_) | StateChangeEvent::NotificationError(_)) => {
                *self.notification.write() = Some(ev);
            }
            StateChangeEvent::VUEvent(l, r) => {
                // Each update redraws the visualizer canvas. A hidden page (desktop
                // window in the tray, background tab) never renders, so WebKitGTK
                // queues those draws until the window is shown again: memory grows by
                // GBs and the UI freezes while the backlog is replayed.
                if page_hidden() {
                    return;
                }
                *self.vu_left.write() = l;
                *self.vu_right.write() = r;
            }
            StateChangeEvent::VuMeterEnabledEvent(enabled) => {
                *self.vu_meter_enabled.write() = enabled;
            }
            StateChangeEvent::MultiroomPeersEvent(peers) => {
                *self.multiroom_peers.write() = peers;
            }
            StateChangeEvent::MultiroomGroupEvent(group) => {
                *self.multiroom_group.write() = group;
            }
            StateChangeEvent::PodcastsEvent(podcasts) => {
                *self.podcasts.write() = podcasts;
            }
            StateChangeEvent::PodcastSearchResultsEvent(results) => {
                *self.podcast_search_results.write() = results;
            }
            StateChangeEvent::PodcastEpisodesEvent(page) => {
                self.merge_episode_page(page);
            }
            StateChangeEvent::PodcastEpisodeUpdatedEvent(episode) => {
                self.patch_episode(&episode);
            }
            StateChangeEvent::PodcastBusyEvent(busy) => {
                *self.podcast_busy.write() = busy;
            }
            StateChangeEvent::SleepTimerEvent(timer) => {
                self.sleep_timer.set(timer);
            }
            StateChangeEvent::ScrobbleStatusEvent(status) => {
                *self.scrobble_status.write() = status;
            }
            StateChangeEvent::BluetoothStateEvent(bt) => {
                self.bluetooth.set(Some(bt));
            }
            _ => {}
        }
    }
}

fn page_hidden() -> bool {
    web_sys::window().and_then(|w| w.document()).is_some_and(|d| d.hidden())
}

/// The image a song brings itself: local artwork or one sent with it (radio
/// track art, a receiver plugin's cover). `None` means it is worth looking up online.
pub fn song_own_image(song: &Song) -> Option<String> {
    song.image_id
        .as_ref()
        .map(|id| format!("/artwork/{id}"))
        .or_else(|| song.image_url.clone().filter(|u| !u.trim().is_empty()))
}
