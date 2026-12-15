use std::time::Duration;

use api_models::{
    common::{MetadataCommand, MultiroomCommand, PlaybackMode, PlayerCommand, SystemRequest, UserCommand, Volume},
    playback_source::PlaybackSource,
    player::Song,
    state::{MultiroomRole, PlayerInfo, PlayerState, SongProgress},
};
use dioxus::prelude::*;
use gloo_net::http::Request;
use serde::Deserialize;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::JsCast;
use web_sys::WebSocket;

use crate::{
    hooks::ws_send,
    lyrics::{self, LrcLibResponse, LyricLine},
    navigate,
    range::RangeSlider,
    state::AppState,
    vumeter::{VUMeter, VisualizerType},
    ws_system, CurrentPath, UiState,
};

// ─── Online album art (MusicBrainz + Cover Art Archive) ─────────────────────

#[derive(Debug, Deserialize)]
struct MbReleaseGroupSearch {
    #[serde(rename = "release-groups", default)]
    release_groups: Vec<MbReleaseGroup>,
}

#[derive(Debug, Deserialize)]
struct MbRecordingSearch {
    #[serde(default)]
    recordings: Vec<MbRecording>,
}

#[derive(Debug, Deserialize)]
struct MbRecording {
    #[serde(default)]
    releases: Vec<MbRelease>,
}

#[derive(Debug, Deserialize)]
struct MbRelease {
    #[serde(rename = "release-group")]
    release_group: Option<MbReleaseGroup>,
}

#[derive(Debug, Deserialize)]
struct MbReleaseGroup {
    id: String,
    #[serde(rename = "secondary-types", default)]
    secondary_types: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct CaaListing {
    #[serde(default)]
    images: Vec<CaaImage>,
}

#[derive(Debug, Deserialize)]
struct CaaImage {
    #[serde(default)]
    front: bool,
    image: String,
    #[serde(default)]
    thumbnails: std::collections::HashMap<String, String>,
}

/// Release groups whose cover art is tried, at most. Each one is a Cover Art
/// Archive request; the `MusicBrainz` search itself is a single request.
const MAX_COVER_CANDIDATES: usize = 3;

/// Quotes `s` as a Lucene phrase for a `MusicBrainz` search query.
fn mb_phrase(s: &str) -> String {
    format!("\"{}\"", s.trim().replace('\\', "\\\\").replace('"', "\\\""))
}

/// The first credited artist: "A & B", "A feat. B", "A, B" all give "A".
fn primary_artist(artist: &str) -> &str {
    let lower = artist.to_lowercase();
    let cut = [" & ", " feat. ", " feat ", " ft. ", " featuring ", ", ", " x ", " vs. ", " vs ", " and ", "; ", " / "]
        .iter()
        .filter_map(|sep| lower.find(sep))
        .min()
        .unwrap_or(artist.len());
    // `cut` is a byte offset into `lower`; it equals the offset in `artist`
    // as long as lowercasing kept the byte length, which holds for ASCII.
    artist.get(..cut).map_or(artist, str::trim)
}

/// The title without a trailing "(... Mix)" / "[Live]" style suffix, which
/// radio stations add in many spellings.
fn base_title(title: &str) -> &str {
    let t = title.trim();
    let cut = [" (", " ["].iter().filter_map(|sep| t.find(sep)).min().unwrap_or(t.len());
    t[..cut].trim_end_matches(['-', ' '])
}

async fn mb_search<T: for<'de> Deserialize<'de>>(entity: &str, query: &str) -> Option<T> {
    let url = format!(
        "https://musicbrainz.org/ws/2/{entity}/?fmt=json&limit=5&query={}",
        js_sys::encode_uri_component(query)
    );
    let resp = Request::get(&url).send().await.ok()?;
    if !resp.ok() {
        return None;
    }
    resp.json().await.ok()
}

/// Release groups for a track: compilations last, as they rarely have art and
/// are the least specific match.
fn ordered_candidates(groups: impl Iterator<Item = MbReleaseGroup>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut groups: Vec<MbReleaseGroup> = groups.filter(|g| seen.insert(g.id.clone())).collect();
    groups.sort_by_key(|g| g.secondary_types.iter().any(|t| t == "Compilation"));
    groups.into_iter().take(MAX_COVER_CANDIDATES).map(|g| g.id).collect()
}

/// Front cover of the first release group that has one in the Cover Art Archive.
async fn caa_front_cover(release_group_ids: &[String]) -> Option<String> {
    for id in release_group_ids {
        let Ok(resp) = Request::get(&format!("https://coverartarchive.org/release-group/{id}")).send().await else {
            continue;
        };
        if !resp.ok() {
            continue; // 404: no art for this release group
        }
        let Ok(listing) = resp.json::<CaaListing>().await else {
            continue;
        };
        let Some(front) = listing.images.into_iter().find(|i| i.front) else {
            continue;
        };
        let url = front
            .thumbnails
            .get("500")
            .or_else(|| front.thumbnails.get("large"))
            .cloned()
            .unwrap_or(front.image);
        // The archive hands out http:// links; the UI may be served over https.
        return Some(url.replacen("http://", "https://", 1));
    }
    None
}

// ─── Album art helper ────────────────────────────────────────────────────────

/// `is_radio`: the song is a live radio track, whose `album` is the station
/// description and `file` may be the station homepage (from `icy-url`).
pub async fn fetch_album_cover(song: &Song, is_radio: bool) -> Option<String> {
    if let Some(image_id) = &song.image_id {
        return Some(format!("/artwork/{image_id}"));
    }
    // A receiver plugin (Spotify, ...) sends the service's own cover.
    if song.is_external() {
        if let Some(url) = song.image_url.as_ref().filter(|u| !u.trim().is_empty()) {
            return Some(url.clone());
        }
    }
    let artist = primary_artist(song.artist.as_deref()?);
    if artist.is_empty() {
        return None;
    }
    let candidates = if is_radio || song.file.starts_with("http://") || song.file.starts_with("https://") {
        // Radio: `album` holds the station description, so look the track up instead.
        let title = base_title(song.title.as_deref()?);
        if title.is_empty() {
            return None;
        }
        let query = format!("recording:{} AND artist:{}", mb_phrase(title), mb_phrase(artist));
        let found: MbRecordingSearch = mb_search("recording", &query).await?;
        ordered_candidates(found.recordings.into_iter().flat_map(|r| r.releases).filter_map(|r| r.release_group))
    } else {
        let album = song.album.as_deref().map(str::trim).filter(|a| !a.is_empty())?;
        let query = format!("releasegroup:{} AND artist:{}", mb_phrase(album), mb_phrase(artist));
        let found: MbReleaseGroupSearch = mb_search("release-group", &query).await?;
        ordered_candidates(found.release_groups.into_iter())
    };
    caa_front_cover(&candidates).await
}

async fn fetch_lyrics(song: &Song) -> Option<LrcLibResponse> {
    let artist = song.artist.as_deref().unwrap_or_default();
    let title = song.title.as_deref().unwrap_or_default();
    let album = song.album.as_deref().unwrap_or_default();
    let duration = song.time.map_or(0, |d| d.as_secs());
    let url = format!(
        "https://lrclib.net/api/get?artist_name={}&track_name={}&album_name={}&duration={}",
        js_sys::encode_uri_component(artist),
        js_sys::encode_uri_component(title),
        js_sys::encode_uri_component(album),
        duration
    );
    let resp = Request::get(&url).send().await.ok()?;
    if resp.status() == 200 {
        resp.json().await.ok()
    } else {
        None
    }
}

// ─── Player Page ─────────────────────────────────────────────────────────────

#[component]
pub fn PlayerPage() -> Element {
    let state = use_context::<AppState>();
    let ws = use_context::<Signal<Option<WebSocket>>>();

    let current_song = state.current_song;
    let player_info = state.player_info;
    let progress = state.progress;
    let volume = state.volume;
    let player_state = state.player_state;
    let playback_mode = state.playback_mode;
    let vu_meter_enabled = state.vu_meter_enabled;

    let mut ui = use_context::<UiState>();
    let mut lyrics_data = use_signal(|| None::<Vec<LyricLine>>);
    let mut plain_lyrics = use_signal(|| None::<String>);
    let mut lyrics_loading = use_signal(|| false);

    // Reset lyrics when song changes
    use_effect(move || {
        let _ = current_song.read(); // subscribe
        lyrics_data.set(None);
        plain_lyrics.set(None);
    });

    // Fetch lyrics when lyrics panel opens
    use_effect(move || {
        if (ui.lyrics_open)() && lyrics_data.peek().is_none() && plain_lyrics.peek().is_none() {
            if let Some(song) = current_song.peek().clone() {
                *lyrics_loading.write() = true;
                wasm_bindgen_futures::spawn_local(async move {
                    if let Some(resp) = fetch_lyrics(&song).await {
                        if let Some(synced) = resp.synced_lyrics {
                            lyrics_data.set(Some(lyrics::parse_lrc(&synced)));
                        }
                        if let Some(plain) = resp.plain_lyrics {
                            plain_lyrics.set(Some(plain));
                        }
                    }
                    *lyrics_loading.write() = false;
                });
            }
        }
    });

    rsx! {
        div { class: "player-page",
            // VU meter canvas layer
            if *vu_meter_enabled.read()
                && !matches!(*state.visualizer_type.read(), VisualizerType::None | VisualizerType::Analog)
            {
                VUMeterCanvas { class: "player-page__vumeter" }
            }
            // Space above the content. The analog dials carry information,
            // so they sit here instead of behind the content, using the full
            // player width
            div { class: "player-page__top",
                if *vu_meter_enabled.read() && *state.visualizer_type.read() == VisualizerType::Analog {
                    VUMeterCanvas { class: "player-page__analog" }
                }
            }
            // Content
            div { class: "player-page__content",
                if state.multiroom_group.read().role == MultiroomRole::Follower {
                    // A grouped follower plays the leader's stream: transport
                    // controls are inactive, only the local volume applies.
                    FollowerBanner { ws, group: state.multiroom_group }
                    TrackInfo {
                        song: current_song.read().clone(),
                        player_info: player_info.read().clone(),
                    }
                    div { class: "mt-4",
                        VolumeControl { ws, volume: *volume.read() }
                    }
                } else {
                    if !state.playback_source.read().is_queue() {
                        SourceBanner { ws, source: state.playback_source.read().clone() }
                    }
                    TrackInfo {
                        song: current_song.read().clone(),
                        player_info: player_info.read().clone(),
                    }
                    Controls {
                        ws,
                        source: state.playback_source.read().clone(),
                        player_state: player_state.read().clone(),
                        buffering: *state.buffering.read(),
                        playback_mode: *playback_mode.read(),
                        progress: progress.read().clone(),
                        volume: *volume.read(),
                        current_song: current_song.read().clone(),
                        vu_meter_enabled: *vu_meter_enabled.read(),
                        visualizer_type: state.visualizer_type,
                        on_lyrics: move |()| {
                            let open = *ui.lyrics_open.peek();
                            ui.lyrics_open.set(!open);
                        },
                    }
                    MultiroomPanel {
                        ws,
                        peers: state.multiroom_peers,
                        group: state.multiroom_group,
                    }
                }
            }
            div { class: "player-page__bottom" }
            // Page level: `.player-controls` (backdrop-filter) would clip a fixed modal.
            if (ui.sleep_timer_open)() {
                crate::sleep_timer::SleepTimerMenu { ws }
            }
            if (ui.lyrics_open)() {
                LyricsModal {
                    on_close: move |()| ui.lyrics_open.set(false),
                    lyrics_data: lyrics_data.read().clone(),
                    plain_lyrics: plain_lyrics.read().clone(),
                    loading: *lyrics_loading.read(),
                    progress: progress.read().clone(),
                }
            }
        }
    }
}

// ─── VU Meter Canvas ─────────────────────────────────────────────────────────

#[component]
fn VUMeterCanvas(class: &'static str) -> Element {
    let state = use_context::<AppState>();
    let vu_left = state.vu_left;
    let vu_right = state.vu_right;
    let visualizer_type = state.visualizer_type;

    let mut meter: Signal<Option<VUMeter>> = use_signal(|| None);

    use_effect(move || {
        let vt = *visualizer_type.read();
        if vt == VisualizerType::None {
            meter.set(None);
        } else if let Some(m) = VUMeter::with_type("vumeter", vt) {
            meter.set(Some(m));
        }
    });

    use_effect(move || {
        let l = *vu_left.read();
        let r = *vu_right.read();
        if let Some(ref mut m) = *meter.write() {
            m.update(l, r);
        }
    });

    rsx! {
        div { class,
            canvas { id: "vumeter" }
        }
    }
}

// ─── Playback source ─────────────────────────────────────────────────────────

/// Shown while a station, an episode or a receiver plugin (Spotify, ...)
/// plays: what is playing and a way back to the (untouched) queue.
#[component]
fn SourceBanner(ws: Signal<Option<WebSocket>>, source: PlaybackSource) -> Element {
    let (icon, label) = match &source {
        PlaybackSource::Radio(station) => ("radio", format!("Live radio · {}", station.name)),
        PlaybackSource::Podcast { .. } => ("podcasts", "Podcast".to_string()),
        PlaybackSource::External { name, .. } => ("cast_connected", format!("Playing from {name}")),
        PlaybackSource::Queue => return rsx! {},
    };
    rsx! {
        div { class: "flex items-center justify-center gap-2 mb-3 flex-wrap",
            span { class: "badge badge-primary badge-outline gap-1 py-3 max-w-full",
                i { class: "material-icons text-sm", "{icon}" }
                span { class: "truncate", "{label}" }
            }
            button {
                class: "btn btn-ghost btn-xs",
                title: "Stop and continue the queue where it was",
                onclick: move |_| ws_send(&ws, &UserCommand::Player(PlayerCommand::ReturnToQueue)),
                i { class: "material-icons text-sm", "queue_music" }
                "Back to queue"
            }
        }
    }
}

// ─── Track Info ──────────────────────────────────────────────────────────────

#[component]
fn TrackInfo(song: Option<Song>, player_info: Option<PlayerInfo>) -> Element {
    let CurrentPath(path) = use_context::<CurrentPath>();
    match song {
        None => rsx! {
            div { class: "track-info text-center py-8",
                div { class: "skeleton-player",
                    div { class: "skeleton skeleton-player-image" }
                    div { class: "skeleton skeleton-player-title" }
                    div { class: "skeleton skeleton-player-artist" }
                }
                p { class: "text-base-content/30 text-sm mt-5",
                    "Ready to play: add songs from your library"
                }
            }
        },
        Some(ps) => {
            let title = ps.title.as_deref().unwrap_or("Unknown Track");
            let title_class = match title.len() {
                0..=19 => "text-4xl",
                20..=31 => "text-3xl",
                _ => "text-2xl",
            };
            let codec_info = player_info.as_ref().map_or_else(
                || "No file playing".to_string(),
                |pi| {
                    format!(
                        "{} - {} / {} Hz",
                        pi.codec.as_deref().unwrap_or(""),
                        pi.audio_format_bit.unwrap_or(0),
                        pi.audio_format_rate.unwrap_or(0),
                    )
                },
            );
            let loudness = player_info
                .as_ref()
                .and_then(|pi| match (pi.track_loudness_lufs, pi.normalization_gain_db) {
                    (Some(l), Some(g)) => Some(format!(
                        "{:.1} LUFS  →  {:+.1} dB  →  {:.1} LUFS",
                        f64::from(l) / 100.0,
                        f64::from(g) / 100.0,
                        f64::from(l + g) / 100.0
                    )),
                    (Some(l), None) => Some(format!("{:.1} LUFS", f64::from(l) / 100.0)),
                    (None, Some(g)) => Some(format!("{:+.1} dB (file tag)", f64::from(g) / 100.0)),
                    _ => None,
                });
            let artist = ps.artist.clone();
            let album = ps.album.clone();
            // Podcast episodes link to their show instead of the artist search.
            let artist_href = ps.podcast_id().map_or_else(
                || artist.as_ref().map(|a| format!("/library/artists?search={a}")),
                |id| Some(format!("/library/podcasts?podcast={id}")),
            );
            rsx! {
                div { class: "track-info text-center",
                    h1 { class: "font-bold text-base-content {title_class} mb-1", "{title}" }
                    if let (Some(ref artist), Some(href)) = (artist.as_ref(), artist_href) {
                        a {
                            class: "text-xl text-base-content/80 hover:underline block cursor-pointer",
                            href: "{href}",
                            onclick: {
                                let href = href.clone();
                                move |e: Event<MouseData>| {
                                    e.prevent_default();
                                    navigate(path, &href);
                                }
                            },
                            "{artist}"
                        }
                    }
                    if let Some(ref album) = album {
                        a {
                            class: "text-base text-base-content/60 hover:underline block cursor-pointer",
                            href: "/library/files?search={album}",
                            onclick: {
                                let album = album.clone();
                                move |e: Event<MouseData>| {
                                    e.prevent_default();
                                    navigate(path, &format!("/library/files?search={album}"));
                                }
                            },
                            "{album}"
                        }
                    }
                    if let Some(genre) = &ps.genre {
                        p { class: "track-info__meta text-sm text-base-content/50", "{genre}" }
                    }
                    if let Some(date) = &ps.date {
                        p { class: "track-info__meta text-sm text-base-content/50", "{date}" }
                    }
                    p { class: "text-sm text-base-content/50 mt-1", "{codec_info}" }
                    if let Some(l) = loudness {
                        p { class: "track-info__meta text-xs text-base-content/40", "{l}" }
                    }
                }
            }
        }
    }
}

// ─── Controls ────────────────────────────────────────────────────────────────

#[component]
fn Controls(
    ws: Signal<Option<WebSocket>>,
    source: PlaybackSource,
    player_state: PlayerState,
    buffering: bool,
    playback_mode: PlaybackMode,
    progress: SongProgress,
    volume: Volume,
    current_song: Option<Song>,
    on_lyrics: EventHandler,
    vu_meter_enabled: bool,
    visualizer_type: Signal<VisualizerType>,
) -> Element {
    let playing = player_state == PlayerState::PLAYING;
    let (shuffle_icon, shuffle_title) = match playback_mode {
        PlaybackMode::Sequential => ("format_list_numbered", "Sequential"),
        PlaybackMode::Random => ("shuffle", "Random"),
        PlaybackMode::LoopSingle => ("repeat_one", "Loop Single"),
        PlaybackMode::LoopQueue => ("repeat", "Loop Queue"),
    };
    let app_state = use_context::<AppState>();
    // Radio: the heart (un)favorites the station; hand-added stations have
    // no radio-browser id and are managed on the Radio page.
    let station_uuid = match &source {
        PlaybackSource::Radio(st) => st.radio_browser_uuid.clone(),
        _ => None,
    };
    let liked = if let Some(uuid) = &station_uuid {
        app_state.favorite_radio_stations.read().contains(uuid)
    } else {
        current_song
            .as_ref()
            .and_then(|s| s.statistics.as_ref())
            .is_some_and(|st| st.liked_count > 0)
    };
    let like_target = match &source {
        PlaybackSource::Radio(st) => station_uuid.as_ref().map(|_| LikeTarget::Station(st.clone())),
        // Not in the library: nothing to like here.
        PlaybackSource::External { .. } => None,
        _ => current_song.as_ref().map(|s| LikeTarget::Item(s.file.clone())),
    };
    let is_muted = volume.current == 0;
    // Live streams report no duration and cannot seek.
    let seekable = !source.is_radio() && !progress.total_time.is_zero();
    let (prev_title, next_title) = match &source {
        PlaybackSource::Queue | PlaybackSource::External { .. } => ("Previous", "Next"),
        PlaybackSource::Radio(_) => ("Previous station", "Next station"),
        PlaybackSource::Podcast { .. } => ("Previous episode", "Next episode"),
    };

    rsx! {
        div { class: "player-controls",
            // ── Main controls row: prev / play-pause / next ───────────────────────────────────────
            div { class: "player-controls__main-row",
                button {
                    class: "btn btn-ghost btn-md",
                    title: "{prev_title}",
                    onclick: {
                        let ws = ws;
                        move |_| ws_send(&ws, &UserCommand::Player(PlayerCommand::Prev))
                    },
                    i { class: "material-icons text-xl", "skip_previous" }
                }
                if !source.is_radio() {
                    button {
                        class: "btn btn-ghost btn-md",
                        title: "Back 10 seconds (Shift+Left)",
                        disabled: !seekable,
                        onclick: {
                            let ws = ws;
                            let state = app_state.clone();
                            move |_| skip_seconds(&ws, &state, -10)
                        },
                        i { class: "material-icons text-xl", "replay_10" }
                    }
                }
                button {
                    class: "btn btn-primary btn-circle btn-lg",
                    title: if buffering { "Buffering (click to stop)" } else if playing { "Pause" } else { "Play" },
                    onclick: {
                        let ws = ws;
                        move |_| ws_send(
                            &ws,
                            &UserCommand::Player(
                                if playing { PlayerCommand::Pause } else { PlayerCommand::Play },
                            ),
                        )
                    },
                    if buffering {
                        span { class: "loading loading-spinner loading-sm" }
                    } else {
                        i { class: "material-icons text-xl",
                            if playing {
                                "pause"
                            } else {
                                "play_arrow"
                            }
                        }
                    }
                }
                if !source.is_radio() {
                    button {
                        class: "btn btn-ghost btn-md",
                        title: "Forward 10 seconds (Shift+Right)",
                        disabled: !seekable,
                        onclick: {
                            let ws = ws;
                            let state = app_state.clone();
                            move |_| skip_seconds(&ws, &state, 10)
                        },
                        i { class: "material-icons text-xl", "forward_10" }
                    }
                }
                button {
                    class: "btn btn-ghost btn-md",
                    title: "{next_title}",
                    onclick: {
                        let ws = ws;
                        move |_| ws_send(&ws, &UserCommand::Player(PlayerCommand::Next))
                    },
                    i { class: "material-icons text-xl", "skip_next" }
                }
            }
            // ── Secondary buttons row ───────────────────────────────────────
            div { class: "player-controls__secondary-row",
                if vu_meter_enabled {
                    button {
                        class: "btn btn-ghost btn-sm",
                        title: "Toggle visualizer (V)",
                        onclick: {
                            let mut vt = visualizer_type;
                            let state = use_context::<crate::state::AppState>();
                            move |_| {
                                let current = *vt.read();
                                let next = current.cycle();
                                vt.set(next);
                                crate::save_ui_prefs_with(state.global_settings, |prefs| prefs.visualizer = next.as_str().to_string());
                            }
                        },
                        i { class: "material-icons", "equalizer" }
                    }
                }
                // Playback mode only applies to the queue.
                if source.is_queue() {
                    button {
                        class: "btn btn-ghost btn-sm",
                        title: "{shuffle_title}",
                        onclick: {
                            let ws = ws;
                            move |_| ws_send(&ws, &UserCommand::Player(PlayerCommand::CyclePlaybackMode))
                        },
                        i { class: "material-icons", "{shuffle_icon}" }
                    }
                }
                if let Some(target) = like_target {
                    button {
                        class: "btn btn-ghost btn-sm",
                        title: if station_uuid.is_some() { "Favorite station" } else { "Like / Unlike" },
                        onclick: {
                            let ws = ws;
                            move |_| {
                                let cmd = match (&target, liked) {
                                    (LikeTarget::Station(st), true) => MetadataCommand::DislikeMediaItem(format!(
                                        "radio_uuid_{}",
                                        st.radio_browser_uuid.clone().unwrap_or_default()
                                    )),
                                    (LikeTarget::Station(st), false) => MetadataCommand::LikeRadioStation(st.clone()),
                                    (LikeTarget::Item(id), true) => MetadataCommand::DislikeMediaItem(id.clone()),
                                    (LikeTarget::Item(id), false) => MetadataCommand::LikeMediaItem(id.clone()),
                                };
                                let refresh_favorites = matches!(target, LikeTarget::Station(_));
                                ws_send(&ws, &UserCommand::Metadata(cmd));
                                if refresh_favorites {
                                    ws_send(&ws, &UserCommand::Metadata(MetadataCommand::QueryFavoriteRadioStations));
                                }
                            }
                        },
                        i { class: if liked { "material-icons text-error" } else { "material-icons" },
                            if liked {
                                "favorite"
                            } else {
                                "favorite_border"
                            }
                        }
                    }
                }
                crate::sleep_timer::SleepTimerButton {}
                button {
                    class: "btn btn-ghost btn-sm",
                    title: "Lyrics",
                    onclick: move |_| on_lyrics.call(()),
                    i { class: "material-icons", "lyrics" }
                }
                button {
                    class: "btn btn-ghost btn-sm",
                    title: if is_muted { "Unmute" } else { "Mute" },
                    onclick: {
                        let ws = ws;
                        move |_| ws_system(&ws, SystemRequest::ToggleMute)
                    },
                    i { class: "material-icons",
                        if is_muted {
                            "volume_off"
                        } else {
                            "volume_up"
                        }
                    }
                }
            }
            if !source.is_radio() {
                SeekBar { ws, progress }
            }
            VolumeControl { ws, volume }
        }
    }
}

/// What the heart button (un)likes.
#[derive(Clone, PartialEq)]
enum LikeTarget {
    Station(api_models::radio::RadioStation),
    Item(String),
}

// ─── Multiroom ───────────────────────────────────────────────────────────────

/// Banner shown while this instance plays as a grouped multiroom follower.
#[component]
fn FollowerBanner(ws: Signal<Option<WebSocket>>, group: Signal<api_models::state::MultiroomGroupState>) -> Element {
    let leader = group.read().leader_name.clone().unwrap_or_else(|| "another room".to_string());
    rsx! {
        div { class: "alert alert-info shadow-sm mb-4",
            i { class: "material-icons text-lg", "speaker_group" }
            span { "Grouped with '{leader}': playback is controlled by the leader." }
            button {
                class: "btn btn-sm btn-outline",
                onclick: move |_| ws_send(&ws, &UserCommand::Multiroom(MultiroomCommand::LeaveGroup)),
                "Leave group"
            }
        }
    }
}

/// Discovered rsplayer instances with group membership toggles (leader side).
#[component]
fn MultiroomPanel(
    ws: Signal<Option<WebSocket>>,
    peers: Signal<Vec<api_models::state::MultiroomPeer>>,
    group: Signal<api_models::state::MultiroomGroupState>,
) -> Element {
    let role = group.read().role;
    // Hidden when multiroom is disabled or nothing was discovered.
    if role == MultiroomRole::Off || (peers.read().is_empty() && role != MultiroomRole::Leader) {
        return rsx! {};
    }
    rsx! {
        div { class: "mt-6 mx-auto w-full max-w-md",
            div { class: "flex items-center gap-2 mb-2 opacity-70",
                i { class: "material-icons text-lg", "speaker_group" }
                span { class: "text-sm font-medium", "Multiroom" }
            }
            div { class: "space-y-1",
                for peer in peers.read().iter().cloned() {
                    div { class: "flex items-center justify-between rounded-lg bg-base-200/60 px-3 py-2",
                        div { class: "flex items-center gap-2 min-w-0",
                            span {
                                class: if peer.online { "w-2 h-2 rounded-full bg-success shrink-0" } else { "w-2 h-2 rounded-full bg-base-content/30 shrink-0" },
                            }
                            span { class: "text-sm truncate", title: "{peer.endpoint_id}", "{peer.room_name}" }
                        }
                        input {
                            r#type: "checkbox",
                            class: "toggle toggle-sm toggle-primary",
                            checked: peer.in_group,
                            disabled: !peer.online && !peer.in_group,
                            onchange: {
                                let id = peer.endpoint_id.clone();
                                let in_group = peer.in_group;
                                move |_| {
                                    let cmd = if in_group {
                                        MultiroomCommand::RemoveFromGroup(id.clone())
                                    } else {
                                        MultiroomCommand::AddToGroup(id.clone())
                                    };
                                    ws_send(&ws, &UserCommand::Multiroom(cmd));
                                }
                            },
                        }
                    }
                }
            }
        }
    }
}

// ─── Browser Audio Playback ──────────────────────────────────────────────────

#[component]
pub fn BrowserAudioPlayback() -> Element {
    let state = use_context::<AppState>();
    let ws = use_context::<Signal<Option<WebSocket>>>();

    if !*state.local_browser_playback.read() {
        return rsx! {};
    }

    let audio_id = "local-audio-player";
    let mut listeners_attached = use_signal(|| false);
    let mut src_changing = use_signal(|| false);

    let state_a = state.clone();
    let ws_a = ws;

    // Create the <audio> element imperatively in <body> on first mount
    // so it survives Dioxus re-renders and page navigation.
    // Read current_song inside the closure so Dioxus tracks it as a dependency
    // and re-runs the effect when the song changes.
    use_effect(move || {
        let cur_song = state_a.current_song.read().clone();
        if let Some(window) = web_sys::window() {
            if let Some(doc) = window.document() {
                // Create once if missing — attach to <body> so it survives
                // Dioxus re-renders and page navigation.
                if doc.get_element_by_id(audio_id).is_none() {
                    if let Ok(el) = doc.create_element("audio") {
                        let _ = el.set_attribute("id", audio_id);
                        let _ = el.set_attribute("preload", "metadata");
                        let _ = el.set_attribute("style", "display: none;");
                        if let Some(body) = doc.body() {
                            let _ = body.append_child(&el);
                        }
                    }
                }

                if let Some(el) = doc.get_element_by_id(audio_id) {
                    let audio: web_sys::HtmlAudioElement = el.unchecked_into();

                    let src = cur_song
                        .as_ref()
                        .map(|s| {
                            let file = &s.file;
                            if file.starts_with("http://") || file.starts_with("https://") {
                                file.clone()
                            } else {
                                let encoded = String::from(js_sys::encode_uri_component(file));
                                let encoded = encoded.replace("%2F", "/");
                                format!("/music/{encoded}")
                            }
                        })
                        .unwrap_or_default();

                    if !src.is_empty() {
                        src_changing.set(true);
                        audio.set_src(&src);
                        audio.set_loop(false);
                        let _ = audio.play();
                        // Give the browser a moment to process the new src before
                        // clearing the guard so the spurious pause event is suppressed.
                        wasm_bindgen_futures::spawn_local(async move {
                            gloo_timers::future::TimeoutFuture::new(200).await;
                            src_changing.set(false);
                        });
                    }

                    if !*listeners_attached.read() {
                        let mut s1 = state_a.clone();
                        let a1 = audio.clone();
                        let on_timeupdate = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                            if *s1.audio_seeking.read() {
                                return;
                            }
                            let current = a1.current_time();
                            let duration = a1.duration();
                            if current.is_finite() {
                                s1.progress.write().current_time = Duration::from_secs_f64(current);
                            }
                            if duration.is_finite() && duration > 0.0 {
                                s1.progress.write().total_time = Duration::from_secs_f64(duration);
                            }
                        });
                        audio
                            .add_event_listener_with_callback("timeupdate", on_timeupdate.as_ref().unchecked_ref())
                            .ok();
                        on_timeupdate.forget();

                        let ws2 = ws_a;
                        let on_ended = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                            ws_send(&ws2, &UserCommand::Player(PlayerCommand::Next));
                        });
                        audio
                            .add_event_listener_with_callback("ended", on_ended.as_ref().unchecked_ref())
                            .ok();
                        on_ended.forget();

                        let mut s3 = state_a.clone();
                        let s3_sc = src_changing;
                        let on_pause = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                            if *s3_sc.read() {
                                return;
                            }
                            *s3.player_state.write() = PlayerState::PAUSED;
                        });
                        audio
                            .add_event_listener_with_callback("pause", on_pause.as_ref().unchecked_ref())
                            .ok();
                        on_pause.forget();

                        let mut s4 = state_a.clone();
                        let on_play = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                            *s4.player_state.write() = PlayerState::PLAYING;
                        });
                        audio
                            .add_event_listener_with_callback("play", on_play.as_ref().unchecked_ref())
                            .ok();
                        on_play.forget();

                        let mut s5 = state_a.clone();
                        let on_seeked = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                            *s5.audio_seeking.write() = false;
                        });
                        audio
                            .add_event_listener_with_callback("seeked", on_seeked.as_ref().unchecked_ref())
                            .ok();
                        on_seeked.forget();

                        *listeners_attached.write() = true;
                    }
                }
            }
        }
    });

    // Sync play/pause from backend state changes.
    let state_p = state.clone();
    use_effect(move || {
        let ps = state_p.player_state.read().clone();
        if !*state_p.local_browser_playback.read() {
            return;
        }
        if let Some(window) = web_sys::window() {
            if let Some(doc) = window.document() {
                if let Some(el) = doc.get_element_by_id(audio_id) {
                    let audio: web_sys::HtmlAudioElement = el.unchecked_into();
                    match ps {
                        PlayerState::PLAYING => {
                            let _ = audio.play();
                        }
                        PlayerState::PAUSED | PlayerState::STOPPED => {
                            let _ = audio.pause();
                        }
                        PlayerState::ERROR(_) => {}
                    }
                }
            }
        }
    });

    // Sync volume from backend state changes.
    let state_v = state.clone();
    use_effect(move || {
        let vol = *state_v.volume.read();
        if !*state_v.local_browser_playback.read() {
            return;
        }
        if let Some(window) = web_sys::window() {
            if let Some(doc) = window.document() {
                if let Some(el) = doc.get_element_by_id(audio_id) {
                    let audio: web_sys::HtmlAudioElement = el.unchecked_into();
                    if vol.max > 0 {
                        audio.set_volume(f64::from(vol.current) / f64::from(vol.max));
                    }
                }
            }
        }
    });

    // Remove the <audio> element from <body> when browser playback is disabled.
    {
        let lbp = state.local_browser_playback;
        use_effect(move || {
            let enabled = *lbp.read();
            if !enabled {
                if let Some(window) = web_sys::window() {
                    if let Some(doc) = window.document() {
                        if let Some(el) = doc.get_element_by_id("local-audio-player") {
                            el.remove();
                        }
                    }
                }
            }
        });
    }

    rsx! {}
}

// ─── Seek Bar ────────────────────────────────────────────────────────────────

#[component]
fn SeekBar(ws: Signal<Option<WebSocket>>, progress: SongProgress) -> Element {
    let state = use_context::<AppState>();
    let browser = *state.local_browser_playback.read();
    let cur = progress.current_time.as_secs();
    let tot = progress.total_time.as_secs();
    rsx! {
        div { class: "player-controls__seek",
            div { class: "flex justify-between text-xs text-base-content/60 mb-1",
                span { "{format_time(cur)}" }
                span { "{format_time(tot)}" }
            }
            RangeSlider {
                class: "range range-primary range-xs w-full",
                min: 0,
                max: tot as i64,
                value: cur as i64,
                aria_label: "Track progress",
                on_commit: {
                    let progress_sig = state.progress;
                    let seeking_sig = state.audio_seeking;
                    move |v: String| {
                        if let Ok(v) = v.parse::<u16>() {
                            ws_send(&ws, &UserCommand::Player(PlayerCommand::Seek(v)));
                            if browser {
                                browser_seek_to(v, seeking_sig, progress_sig);
                            }
                        }
                    }
                },
            }
        }
    }
}

/// Move the local `<audio>` element (browser playback mode) to `secs` and
/// show the new position right away.
fn browser_seek_to(secs: u16, mut seeking: Signal<bool>, mut progress: Signal<SongProgress>) {
    *seeking.write() = true;
    if let Some(el) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id("local-audio-player"))
    {
        let audio: web_sys::HtmlAudioElement = el.unchecked_into();
        audio.set_current_time(f64::from(secs));
    }
    progress.write().current_time = std::time::Duration::from_secs(secs.into());
}

/// Skip `offset` seconds within the current track. The backend applies it
/// to its own playback; in browser playback mode the `<audio>` element
/// follows as well.
fn skip_seconds(ws: &Signal<Option<WebSocket>>, state: &AppState, offset: i32) {
    let cmd = if offset < 0 { PlayerCommand::SeekBackward } else { PlayerCommand::SeekForward };
    ws_send(ws, &UserCommand::Player(cmd));
    if *state.local_browser_playback.peek() {
        let p = state.progress.peek().clone();
        let cur = i64::try_from(p.current_time.as_secs()).unwrap_or(0);
        let tot = i64::try_from(p.total_time.as_secs()).unwrap_or(0);
        let target = u16::try_from((cur + i64::from(offset)).clamp(0, tot)).unwrap_or(0);
        browser_seek_to(target, state.audio_seeking, state.progress);
    }
}

// ─── Volume Control ──────────────────────────────────────────────────────────

#[component]
fn VolumeControl(ws: Signal<Option<WebSocket>>, volume: Volume) -> Element {
    let pct = if volume.max > 0 {
        (f32::from(volume.current) / f32::from(volume.max) * 100.0) as u8
    } else {
        0
    };
    rsx! {
        div { class: "player-controls__volume",
            div { class: "player-controls__volume-row",
                button {
                    class: "btn btn-ghost btn-sm",
                    title: "Volume down",
                    onclick: {
                        let ws = ws;
                        move |_| ws_system(&ws, SystemRequest::VolDown)
                    },
                    i { class: "material-icons", "remove_circle" }
                }
                RangeSlider {
                    class: "range range-sm flex-1",
                    min: i64::from(volume.min),
                    max: i64::from(volume.max),
                    value: i64::from(volume.current),
                    aria_label: "Volume",
                    on_commit: move |v: String| {
                        if let Ok(v) = v.parse::<u8>() {
                            ws_system(&ws, SystemRequest::SetVol(v));
                        }
                    },
                }
                button {
                    class: "btn btn-ghost btn-sm",
                    title: "Volume up",
                    onclick: {
                        let ws = ws;
                        move |_| ws_system(&ws, SystemRequest::VolUp)
                    },
                    i { class: "material-icons", "add_circle" }
                }
            }
            span { class: "text-sm text-base-content/60", "Volume: {pct}%" }
        }
    }
}

// ─── Lyrics Modal ────────────────────────────────────────────────────────────

#[component]
fn LyricsModal(
    on_close: EventHandler,
    lyrics_data: Option<Vec<LyricLine>>,
    plain_lyrics: Option<String>,
    loading: bool,
    progress: SongProgress,
) -> Element {
    let current_time = progress.current_time.as_secs_f64();
    let active_index = lyrics_data
        .as_ref()
        .and_then(|lines| lines.iter().rposition(|line| line.time_secs <= current_time));

    rsx! {
        div { class: "modal modal-open",
            div { class: "modal-backdrop", onclick: move |_| on_close.call(()) }
            div { class: "modal-box max-w-lg max-h-[80vh] overflow-y-auto bg-base-300",
                button {
                    class: "btn btn-sm btn-circle btn-ghost absolute right-2 top-2",
                    onclick: move |_| on_close.call(()),
                    "✕"
                }
                if loading {
                    div { class: "text-center py-8 text-base-content/50", "Loading lyrics..." }
                } else if let Some(ref lines) = lyrics_data {
                    div { class: "lyrics-list py-4",
                        {
                            lines
                                .iter()
                                .enumerate()
                                .map(|(idx, line)| {
                                    let is_active = Some(idx) == active_index;
                                    rsx! {
                                        div {
                                            key: "lyric-{idx}",
                                            id: if is_active { "lyric-active" } else { "" },
                                            class: if is_active { "lyric-line is-active" } else { "lyric-line" },
                                            "{line.text}"
                                        }
                                    }
                                })
                        }
                    }
                } else if let Some(ref plain) = plain_lyrics {
                    div {
                        class: "py-4 text-center text-lg",
                        style: "white-space: pre-wrap;",
                        "{plain}"
                    }
                } else {
                    div { class: "text-center py-8 text-base-content/50", "Lyrics not found." }
                }
            }
        }
    }
}

pub fn format_time(seconds: u64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}
