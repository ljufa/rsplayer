// Canvas/visualizer pixel math makes numeric cast lints noise here, wasm is
// single-threaded so futures never cross threads, and `volatile_composites`
// fires inside the dioxus `asset!` macro.
#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::future_not_send,
    clippy::volatile_composites
)]

mod dsp;
mod hooks;
pub mod lyrics;
mod page;
mod range;
mod sleep_timer;
mod state;
mod update;
pub mod vumeter;

use api_models::{
    common::{dur_to_string, MetadataCommand, PlayerCommand, PlaylistCommand, QueueCommand, SystemRequest, UserCommand},
    playback_source::PlaybackSource,
    settings::{InstallMethod, Settings, UiPreferences},
    state::{CurrentQueueQuery, PlayerState, ScanPhase, ScanProgress, StateChangeEvent},
};
use dioxus::prelude::*;
use gloo_net::http::Request;
use hooks::ws_send;
use state::AppState;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::JsCast;
use wasm_bindgen::JsValue;
use wasm_bindgen_futures::spawn_local;
use web_sys::WebSocket;

use page::{
    home::HomePage, library_artists::LibraryArtistsPage, library_files::LibraryFilesPage, library_playlists::LibraryPlaylistsPage,
    library_podcasts::LibraryPodcastsPage, library_radio::LibraryRadioPage, library_stats::LibraryStatsPage,
    not_found::NotFoundPage, player::BrowserAudioPlayback,
    player::PlayerPage, queue::QueuePage, settings::SettingsPage,
};

fn main() {
    std::panic::set_hook(Box::new(|info| {
        // Log to browser console (same as console_error_panic_hook).
        console_error_panic_hook::hook(info);
        // Inject a visible recovery overlay so the user isn't stuck on a blank screen.
        show_panic_overlay(&info.to_string());
    }));
    dioxus::launch(App);
}

/// Injects a full-screen error overlay into the DOM.
/// Uses only inline styles so it works even when the Tailwind stylesheet is unreachable.
/// Buttons use inline `onclick` JS so they continue to function after the WASM module aborts.
fn show_panic_overlay(message: &str) {
    let Some(window) = web_sys::window() else { return };
    let Some(document) = window.document() else { return };
    let Some(body) = document.body() else { return };

    let Ok(overlay) = document.create_element("div") else {
        return;
    };

    // HTML-escape the message so it displays safely inside <pre>.
    let escaped = message
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;");

    overlay.set_inner_html(&format!(
        r#"<div style="position:fixed;top:0;left:0;right:0;bottom:0;z-index:99999;
                       background:#1a1a2e;color:#e2e8f0;display:flex;flex-direction:column;
                       align-items:center;justify-content:center;padding:2rem;font-family:sans-serif;">
            <div style="max-width:560px;width:100%;text-align:center;">
                <span class="material-icons" style="font-size:3rem;color:#f59e0b;">warning</span>
                <h2 style="font-size:1.4rem;font-weight:700;margin:0.75rem 0 0.5rem;">
                    Something went wrong
                </h2>
                <p style="color:#94a3b8;font-size:0.9rem;margin-bottom:1.5rem;">
                    The app encountered an unexpected error. Navigate away or reload to continue.
                </p>
                <details style="text-align:left;background:#0f172a;border:1px solid #334155;
                                border-radius:8px;padding:0.75rem 1rem;margin-bottom:1.5rem;">
                    <summary style="cursor:pointer;font-size:0.85rem;color:#94a3b8;">
                        Error details
                    </summary>
                    <pre style="margin-top:0.5rem;overflow:auto;white-space:pre-wrap;
                                font-size:0.75rem;color:#cbd5e1;">{escaped}</pre>
                </details>
                <div style="display:flex;gap:0.75rem;justify-content:center;flex-wrap:wrap;">
                    <button onclick="window.location.href='/'"
                            style="padding:0.5rem 1.25rem;background:#3b82f6;color:#fff;
                                   border:none;border-radius:6px;cursor:pointer;font-size:0.95rem;">
                        Go Home
                    </button>
                    <button onclick="window.location.reload()"
                            style="padding:0.5rem 1.25rem;background:#475569;color:#fff;
                                   border:none;border-radius:6px;cursor:pointer;font-size:0.95rem;">
                        Reload
                    </button>
                </div>
            </div>
        </div>"#
    ));

    let _ = body.append_child(&overlay);
}

// ─── UI state (modals etc.) shared via context ───────────────────────────────

#[derive(Clone, Copy)]
pub struct UiState {
    pub lyrics_open: Signal<bool>,
    pub sleep_timer_open: Signal<bool>,
    pub shortcuts_open: Signal<bool>,
    pub welcome_open: Signal<bool>,
    pub playlist_modal_open: Signal<bool>,
    pub playlist_modal_id: Signal<Option<String>>,
    pub playlist_modal_name: Signal<String>,
    pub playlist_modal_is_album: Signal<bool>,
    pub queue_add_url_open: Signal<bool>,
    pub queue_add_url_input: Signal<String>,
    pub queue_save_playlist_open: Signal<bool>,
    pub queue_save_playlist_input: Signal<String>,
    pub queue_clear_confirm_open: Signal<bool>,
}

// ─── Navigation ─────────────────────────────────────────────────────────────

/// Newtype so `use_context` can distinguish our path signal from other `Signal<String>`s.
#[derive(Clone, Copy)]
pub struct CurrentPath(pub Signal<String>);

fn current_pathname() -> String {
    web_sys::window()
        .and_then(|w| w.location().pathname().ok())
        .unwrap_or_else(|| "/".to_string())
}

/// Push a new path via the History API and update the path signal (SPA navigation).
pub fn navigate(mut path_sig: Signal<String>, to: &str) {
    if let Some(window) = web_sys::window() {
        let _ = window.history().unwrap().push_state_with_url(&JsValue::NULL, "", Some(to));
    }
    let pathname = to.split('?').next().unwrap_or(to).to_string();
    *path_sig.write() = pathname;
}

// ─── Helpers ────────────────────────────────────────────────────────────────

/// Send a `UserCommand` JSON over WebSocket.
pub fn ws_user_cmd(ws: &Signal<Option<WebSocket>>, cmd: &UserCommand) {
    hooks::ws_send(ws, cmd);
}

/// Send a `SystemRequest` over the WebSocket, wrapped in `UserCommand::System`.
pub fn ws_system(ws: &Signal<Option<WebSocket>>, req: SystemRequest) {
    hooks::ws_send(ws, &UserCommand::System(req));
}

/// Saves the current ui preferences and marks the welcome dialog as seen.
pub fn save_ui_prefs(state: &AppState) {
    let visualizer = state.visualizer_type.peek().as_str().to_string();
    let theme = state.current_theme.peek().clone();
    let show_bg_image = *state.show_bg_image.peek();
    let download_covers = *state.download_covers.peek();
    save_ui_prefs_with(state.global_settings, move |prefs| {
        prefs.welcome_shown = true;
        prefs.visualizer = visualizer;
        prefs.theme = theme;
        prefs.show_bg_image = show_bg_image;
        prefs.download_covers = Some(download_covers);
    });
}

/// Changes ui preferences in the startup settings snapshot and saves only
/// them (`/api/settings/ui`). Never post that snapshot whole to
/// `/api/settings`: it predates everything changed since, and posting it
/// erased music folders and remote libraries added in the settings page.
pub fn save_ui_prefs_with(mut global: Signal<Option<Settings>>, update: impl FnOnce(&mut UiPreferences)) {
    let prefs = {
        let mut guard = global.write();
        let Some(settings) = guard.as_mut() else { return };
        update(&mut settings.ui_preferences);
        settings.ui_preferences.clone()
    };
    spawn_local(async move {
        let _ = Request::post("/api/settings/ui").json(&prefs).unwrap().send().await;
    });
}

// ─── Root App ───────────────────────────────────────────────────────────────

#[component]
fn App() -> Element {
    let app_state = AppState::new();
    use_context_provider(|| app_state.clone());
    let app_state_kb = app_state.clone();
    let ws = hooks::use_websocket(app_state);
    use_context_provider(|| ws);

    let mut path = use_signal(current_pathname);
    use_context_provider(|| CurrentPath(path));

    let ui_state = UiState {
        lyrics_open: use_signal(|| false),
        sleep_timer_open: use_signal(|| false),
        shortcuts_open: use_signal(|| false),
        welcome_open: use_signal(|| false),
        playlist_modal_open: use_signal(|| false),
        playlist_modal_id: use_signal(|| None),
        playlist_modal_name: use_signal(String::new),
        playlist_modal_is_album: use_signal(|| false),
        queue_add_url_open: use_signal(|| false),
        queue_add_url_input: use_signal(String::new),
        queue_save_playlist_open: use_signal(|| false),
        queue_save_playlist_input: use_signal(String::new),
        queue_clear_confirm_open: use_signal(|| false),
    };
    use_context_provider(|| ui_state);

    // Apply theme to <html data-theme="..."> whenever it changes.
    let theme_ctx = use_context::<AppState>();
    use_effect(move || {
        let theme = theme_ctx.current_theme.read().clone();
        if let Some(window) = web_sys::window() {
            if let Some(doc) = window.document() {
                if let Some(html) = doc.document_element() {
                    let _ = html.set_attribute("data-theme", &theme);
                }
            }
            // Read by index.html on the next load, before any CSS or wasm is available.
            if let Ok(Some(storage)) = window.local_storage() {
                let _ = storage.set_item("rsplayer_theme", &theme);
            }
        }
    });

    // Fetch global settings from the backend — also applies ui_preferences to local state.
    {
        let global_state = use_context::<AppState>();
        let mut welcome = ui_state.welcome_open;
        use_effect(move || {
            let mut gs = global_state.clone();
            spawn_local(async move {
                if let Ok(resp) = Request::get("/api/settings").send().await {
                    if let Ok(settings) = resp.json::<Settings>().await {
                        let prefs = &settings.ui_preferences;
                        (*gs.current_theme.write()).clone_from(&prefs.theme);
                        *gs.show_bg_image.write() = prefs.show_bg_image;
                        *gs.download_covers.write() = prefs.downloads_covers();
                        if let Some(vt) = crate::vumeter::VisualizerType::create_from_str(&prefs.visualizer) {
                            *gs.visualizer_type.write() = vt;
                        }
                        if !prefs.welcome_shown {
                            welcome.set(true);
                        }
                        *gs.custom_titlebar.write() = settings.desktop_settings.custom_titlebar;
                        *gs.global_settings.write() = Some(settings.clone());
                        *gs.local_browser_playback.write() = settings.local_browser_playback;
                        // Android updates arrive through the store the app came from (F-Droid etc.)
                        if settings.install_method == InstallMethod::Android {
                            return;
                        }
                        if let Some(latest) = update::check_for_update(&settings.version).await {
                            gs.update_banner_dismissed.set(update::is_dismissed(&latest));
                            gs.update_available.set(Some(latest));
                        }
                    }
                }
            });
        });
    }

    // VU events only while a visualizer is on screen: the player page is open,
    // visualization is on and not set to None, and the page is visible. Re-sent
    // on every reconnect, since a new connection starts unsubscribed.
    {
        // use_context like the effect below: the AppState built in this body is not the one events update.
        let state = use_context::<AppState>();
        // A memo, so switching between visualizer styles sends nothing.
        let wants_vu = use_memo(move || {
            *state.vu_meter_enabled.read()
                && *state.visualizer_type.read() != crate::vumeter::VisualizerType::None
                && *state.page_visible.read()
                && path.read().as_str() == "/"
        });
        use_effect(move || {
            ws_send(&ws, &UserCommand::SubscribeVuEvents(wants_vu()));
        });
    }

    // Fetch online album art (MusicBrainz + Cover Art Archive) when the song has no local image. Only while "Download missing covers"
    // is on: that toggle is the opt-in for the online lookup (off by default on
    // Android). Local artwork is shown either way.
    // Uses use_context (same pattern as child components) to get a stable signal reference.
    let app_state_ctx = use_context::<AppState>();
    use_effect(move || {
        let song = app_state_ctx.current_song.read().clone();
        let online_covers = *app_state_ctx.download_covers.read();
        let mut album_image = app_state_ctx.album_image;
        if let Some(ref s) = song {
            // Look up songs without an image of their own. A radio track may
            // already show the station's image as a fallback; keep it on a miss.
            if online_covers && state::song_own_image(s).is_none() {
                let s = s.clone();
                let is_radio = matches!(*app_state_ctx.playback_source.peek(), PlaybackSource::Radio(_));
                spawn_local(async move {
                    let cover = page::player::fetch_album_cover(&s, is_radio).await;
                    // Radio titles change often; drop a reply that arrives after the song changed.
                    let still_current = app_state_ctx.current_song.peek().as_ref().is_some_and(|cur| {
                        cur.file == s.file && cur.artist == s.artist && cur.title == s.title
                    });
                    if still_current && cover.is_some() {
                        album_image.set(cover);
                    }
                });
            }
        } else {
            album_image.set(None);
        }
    });

    // Handle browser back / forward buttons (popstate).
    use_hook(|| {
        let closure = Closure::wrap(Box::new(move || {
            *path.write() = current_pathname();
        }) as Box<dyn FnMut()>);
        if let Some(window) = web_sys::window() {
            let _ = window.add_event_listener_with_callback("popstate", closure.as_ref().unchecked_ref());
        }
        closure.forget();
    });

    setup_keyboard_shortcuts(path, ws, app_state_kb, ui_state);

    let show_bg = *app_state_ctx.show_bg_image.read();
    let bg_style = match (show_bg, &*(app_state_ctx.album_image.read())) {
        (true, Some(url)) => format!("--bg-image: url({url});"),
        _ => String::new(),
    };

    rsx! {
        // Not `asset!()`: it embeds the absolute source path in the wasm, which makes the build
        // depend on where it runs (reproducible builds). The server caches static files for 3
        // days, so the query string carries a hash of the CSS (build.rs) to bust the cache
        // whenever the styles change.
        document::Stylesheet { href: concat!("/tw.css?v=", env!("TW_CSS_HASH")) }
        // The server also sends a Referrer-Policy header; this covers `dx serve`.
        document::Meta { name: "referrer", content: "no-referrer" }
        if (ui_state.welcome_open)() {
            WelcomeModal {}
        }
        if (ui_state.shortcuts_open)() {
            KeyboardShortcutsModal {}
        }
        if (ui_state.playlist_modal_open)() {
            PlaylistModal {}
        }
        if (ui_state.queue_add_url_open)() {
            QueueAddUrlModal {}
        }
        if (ui_state.queue_save_playlist_open)() {
            QueueSavePlaylistModal {}
        }
        if (ui_state.queue_clear_confirm_open)() {
            QueueClearConfirmModal {}
        }
        div { class: "app-shell", style: "{bg_style}",
            if show_bg && app_state_ctx.album_image.read().is_some() {
                div { class: "app-bg" }
            }
            NavBar {}
            // No backdrop-filter here: it would turn `main` into the containing
            // block for position:fixed descendants, breaking viewport centering
            // of modals rendered inside pages. The blur lives on .app-bg instead.
            main { class: "flex-1",
                {
                    match path().as_str() {
                        "/" => rsx! {
                            PlayerPage {}
                        },
                        "/queue" => rsx! {
                            QueuePage {}
                        },
                        "/settings" => rsx! {
                            SettingsPage {}
                        },
                        p if p.starts_with("/library/") => rsx! {
                            LibrarySubNav {}
                            {
                                match p {
                                    "/library/files" => rsx! {
                                        LibraryFilesPage {}
                                    },
                                    "/library/artists" => rsx! {
                                        LibraryArtistsPage {}
                                    },
                                    "/library/radio" => rsx! {
                                        LibraryRadioPage {}
                                    },
                                    "/library/podcasts" => rsx! {
                                        LibraryPodcastsPage {}
                                    },
                                    "/library/playlists" => rsx! {
                                        LibraryPlaylistsPage {}
                                    },
                                    "/library/stats" => rsx! {
                                        LibraryStatsPage {}
                                    },
                                    other => rsx! {
                                        NotFoundPage { route: other.to_string() }
                                    },
                                }
                            }
                        },
                        "/setup" => rsx! {
                            HomePage {}
                        },
                        other => rsx! {
                            NotFoundPage { route: other.to_string() }
                        },
                    }
                }
            }
            FooterPlayer {}
            Notifications {}
            BrowserAudioPlayback {}
        }
    }
}

// ─── Keyboard shortcuts ──────────────────────────────────────────────────────

fn is_typing_in_input(e: &web_sys::KeyboardEvent) -> bool {
    if let Some(target) = e.target() {
        if let Ok(el) = target.dyn_into::<web_sys::HtmlElement>() {
            let tag = el.tag_name().to_lowercase();
            return tag == "input" || tag == "textarea" || el.is_content_editable();
        }
    }
    false
}

/// Custom hook — must be called directly inside a component body.
fn setup_keyboard_shortcuts(path: Signal<String>, ws: Signal<Option<WebSocket>>, mut app_state: AppState, mut ui: UiState) {
    use_hook(|| {
        let handler = Closure::wrap(Box::new(move |e: web_sys::KeyboardEvent| {
            if is_typing_in_input(&e) {
                return;
            }
            let key = e.key();
            let shift = e.shift_key();
            let on_player = *path.peek() == "/";

            match key.as_str() {
                // ── Global navigation ──
                "1" => navigate(path, "/"),
                "2" => navigate(path, "/queue"),
                "3" | "p" | "P" => navigate(path, "/library/playlists"),
                "4" => navigate(path, "/settings"),
                // ── Library sub-pages ──
                "f" | "F" => navigate(path, "/library/files"),
                "a" | "A" => navigate(path, "/library/artists"),
                "r" | "R" => navigate(path, "/library/radio"),
                "o" | "O" => navigate(path, "/library/podcasts"),
                "t" | "T" => navigate(path, "/library/stats"),
                "?" => {
                    let open = *ui.shortcuts_open.peek();
                    ui.shortcuts_open.set(!open);
                }
                "Escape" => {
                    if *ui.welcome_open.peek() {
                        save_ui_prefs(&app_state);
                        ui.welcome_open.set(false);
                    }
                    ui.shortcuts_open.set(false);
                    ui.lyrics_open.set(false);
                    ui.sleep_timer_open.set(false);
                    ui.playlist_modal_open.set(false);
                    ui.queue_add_url_open.set(false);
                    ui.queue_save_playlist_open.set(false);
                    ui.queue_clear_confirm_open.set(false);
                }
                // ── Player shortcuts (only on / page) ──
                " " if on_player => {
                    e.prevent_default();
                    ws_send(&ws, &UserCommand::Player(PlayerCommand::TogglePlay));
                }
                "ArrowLeft" if on_player => {
                    e.prevent_default();
                    let cmd = if shift { PlayerCommand::SeekBackward } else { PlayerCommand::Prev };
                    ws_send(&ws, &UserCommand::Player(cmd));
                }
                "ArrowRight" if on_player => {
                    e.prevent_default();
                    let cmd = if shift { PlayerCommand::SeekForward } else { PlayerCommand::Next };
                    ws_send(&ws, &UserCommand::Player(cmd));
                }
                "ArrowUp" if on_player => {
                    e.prevent_default();
                    ws_system(&ws, SystemRequest::VolUp);
                }
                "ArrowDown" if on_player => {
                    e.prevent_default();
                    ws_system(&ws, SystemRequest::VolDown);
                }
                "m" | "M" if on_player => {
                    ws_system(&ws, SystemRequest::ToggleMute);
                }
                "l" | "L" if on_player => {
                    if let Some(song) = app_state.current_song.peek().clone() {
                        let liked = song.statistics.as_ref().is_some_and(|st| st.liked_count > 0);
                        let cmd = if liked {
                            MetadataCommand::DislikeMediaItem(song.file)
                        } else {
                            MetadataCommand::LikeMediaItem(song.file)
                        };
                        ws_send(&ws, &UserCommand::Metadata(cmd));
                    }
                }
                "y" | "Y" if on_player => {
                    let open = *ui.lyrics_open.peek();
                    ui.lyrics_open.set(!open);
                }
                "s" | "S" if on_player => {
                    ws_send(&ws, &UserCommand::Player(PlayerCommand::CyclePlaybackMode));
                }
                "v" | "V" if on_player => {
                    let current = *app_state.visualizer_type.peek();
                    let next = current.cycle();
                    app_state.visualizer_type.set(next);
                    save_ui_prefs_with(app_state.global_settings, |prefs| prefs.visualizer = next.as_str().to_string());
                }
                _ => {}
            }
        }) as Box<dyn FnMut(web_sys::KeyboardEvent)>);

        if let Some(window) = web_sys::window() {
            let _ = window.add_event_listener_with_callback("keydown", handler.as_ref().unchecked_ref());
        }
        handler.forget();
    });
}

#[component]
fn WelcomeModal() -> Element {
    let mut ui = use_context::<UiState>();
    let state = use_context::<AppState>();
    let CurrentPath(path) = use_context::<CurrentPath>();

    let state_d1 = state.clone();
    let state_d2 = state.clone();
    let state_gs = state;
    let dismiss_backdrop = move |_| {
        save_ui_prefs(&state_d1);
        ui.welcome_open.set(false);
    };
    let dismiss_btn = move |_| {
        save_ui_prefs(&state_d2);
        ui.welcome_open.set(false);
    };

    let go_to_settings = move |e: Event<MouseData>| {
        e.prevent_default();
        save_ui_prefs(&state_gs);
        ui.welcome_open.set(false);
        navigate(path, "/settings");
    };

    rsx! {
        div { class: "modal modal-open",
            div { class: "modal-backdrop", onclick: dismiss_backdrop }
            div { class: "modal-box max-w-lg",
                // Header
                div { class: "flex flex-col items-center text-center mb-6",
                    i { class: "material-icons text-5xl text-primary mb-2", "music_note" }
                    h2 { class: "text-2xl font-bold", "Welcome to RSPlayer" }
                    p { class: "text-base-content/60 text-sm mt-1",
                        "Your personal music streaming server"
                    }
                }

                // Ready-to-play notice
                div { class: "alert alert-success mb-5",
                    i { class: "material-icons", "check_circle" }
                    div {
                        p { class: "font-semibold", "Ready to Play" }
                        p { class: "text-sm",
                            "RSPlayer picked a working audio output for this system. Add your music and start listening."
                        }
                    }
                }

                // Steps
                div { class: "space-y-4 mb-6",
                    div { class: "flex gap-3 items-start",
                        div { class: "badge badge-primary badge-lg shrink-0 mt-0.5",
                            "1"
                        }
                        div {
                            div { class: "flex items-center gap-2",
                                span { class: "font-semibold", "Music Library" }
                                span { class: "badge badge-info badge-sm", "Recommended" }
                            }
                            p { class: "text-sm text-base-content/60 mt-0.5",
                                "In Settings → Music Library, add directories containing your music files."
                            }
                        }
                    }
                    div { class: "flex gap-3 items-start",
                        div { class: "badge badge-secondary badge-lg shrink-0 mt-0.5",
                            "2"
                        }
                        div {
                            div { class: "flex items-center gap-2",
                                span { class: "font-semibold", "Audio Interface" }
                                span { class: "badge badge-info badge-sm", "Recommended" }
                            }
                            p { class: "text-sm text-base-content/60 mt-0.5",
                                "Playback works out of the box through your system's default output. For the best experience and quality, select your DAC directly in Settings → Playback."
                            }
                        }
                    }
                    div { class: "flex gap-3 items-start",
                        div { class: "badge badge-ghost badge-lg shrink-0 mt-0.5", "3" }
                        div {
                            div { class: "flex items-center gap-2",
                                span { class: "font-semibold", "Network Mounts" }
                                span { class: "badge badge-ghost badge-sm", "Optional" }
                            }
                            p { class: "text-sm text-base-content/60 mt-0.5",
                                "For music stored on a NAS or network drive, configure mounts in Settings → Music Library."
                            }
                        }
                    }
                    div { class: "flex gap-3 items-start",
                        div { class: "badge badge-ghost badge-lg shrink-0 mt-0.5", "4" }
                        div {
                            div { class: "flex items-center gap-2",
                                span { class: "font-semibold", "Internet Radio" }
                                span { class: "badge badge-ghost badge-sm", "Optional" }
                            }
                            p { class: "text-sm text-base-content/60 mt-0.5",
                                "Browse Library → Radio by Country, Language, or Tags to discover stations. Add favourites to save them."
                            }
                        }
                    }
                    div { class: "flex gap-3 items-start",
                        div { class: "badge badge-ghost badge-lg shrink-0 mt-0.5", "5" }
                        div {
                            span { class: "font-semibold", "Start Listening" }
                            p { class: "text-sm text-base-content/60 mt-0.5",
                                "Browse your library, add songs to the queue, and enjoy! Press ? for keyboard shortcuts."
                            }
                        }
                    }
                }

                // Actions
                div { class: "modal-action",
                    button { class: "btn", onclick: dismiss_btn, "Dismiss" }
                    a {
                        class: "btn btn-primary",
                        href: "/settings",
                        onclick: go_to_settings,
                        "Go to Settings"
                    }
                }
            }
        }
    }
}

#[component]
fn KeyboardShortcutsModal() -> Element {
    let mut ui = use_context::<UiState>();
    rsx! {
        div { class: "modal modal-open",
            div {
                class: "modal-backdrop",
                onclick: move |_| ui.shortcuts_open.set(false),
            }
            div { class: "modal-box max-w-md",
                button {
                    class: "btn btn-sm btn-circle btn-ghost absolute right-2 top-2",
                    onclick: move |_| ui.shortcuts_open.set(false),
                    "✕"
                }
                h3 { class: "font-bold text-lg mb-4", "Keyboard Shortcuts" }
                h4 { class: "font-semibold text-sm text-base-content/60 uppercase mb-1",
                    "Navigation"
                }
                table { class: "table table-sm mb-4 w-full",
                    tbody {
                        ShortcutRow {
                            key_label: "1 / 2 / 3 / 4",
                            description: "Now Playing / Queue / Library / Settings",
                        }
                        ShortcutRow {
                            key_label: "P / F / A / R / O / T",
                            description: "Playlists / Files / Artists / Radio / Podcasts / Stats",
                        }
                        ShortcutRow {
                            key_label: "?",
                            description: "Show / hide this help",
                        }
                        ShortcutRow { key_label: "Esc", description: "Close modal" }
                    }
                }
                h4 { class: "font-semibold text-sm text-base-content/60 uppercase mb-1",
                    "Player (Now Playing page)"
                }
                table { class: "table table-sm w-full",
                    tbody {
                        ShortcutRow { key_label: "Space", description: "Play / Pause" }
                        ShortcutRow {
                            key_label: "← / →",
                            description: "Previous / Next track",
                        }
                        ShortcutRow {
                            key_label: "Shift + ← / →",
                            description: "Seek back / forward 10 s",
                        }
                        ShortcutRow {
                            key_label: "↑ / ↓",
                            description: "Volume up / down",
                        }
                        ShortcutRow { key_label: "M", description: "Mute / Unmute" }
                        ShortcutRow {
                            key_label: "L",
                            description: "Like / Unlike track",
                        }
                        ShortcutRow { key_label: "Y", description: "Toggle lyrics" }
                        ShortcutRow {
                            key_label: "S",
                            description: "Cycle playback mode",
                        }
                        ShortcutRow { key_label: "V", description: "Cycle visualizer" }
                    }
                }
            }
        }
    }
}

#[component]
fn ShortcutRow(key_label: &'static str, description: &'static str) -> Element {
    rsx! {
        tr {
            td { class: "w-40",
                kbd { class: "kbd kbd-sm", "{key_label}" }
            }
            td { class: "text-sm", "{description}" }
        }
    }
}

#[component]
fn PlaylistModal() -> Element {
    let mut ui = use_context::<UiState>();
    let state = use_context::<AppState>();
    let ws = use_context::<Signal<Option<WebSocket>>>();
    let playlist_items = state.playlist_items;

    let close = move |_| {
        ui.playlist_modal_open.set(false);
        ui.playlist_modal_id.set(None);
        ui.playlist_modal_name.set(String::new());
    };

    rsx! {
        div { class: "modal modal-open modal-viewport",
            div { class: "modal-backdrop", onclick: close }
            div { class: "modal-box max-w-md",
                div { class: "flex items-center gap-2 px-4 py-3 border-b border-base-300 shrink-0",
                    h3 { class: "font-bold text-base flex-1 truncate", "{ui.playlist_modal_name}" }
                    button {
                        class: "btn btn-xs btn-circle btn-ghost",
                        onclick: close,
                        "✕"
                    }
                }
                div { class: "overflow-y-auto flex-1",
                    {
                        playlist_items
                            .read()
                            .iter()
                            .map(|song| {
                                let song = song.clone();
                                let file = song.file.clone();
                                let file2 = song.file.clone();
                                let file3 = song.file.clone();
                                let title = song.get_title();
                                let artist = song.artist.clone().unwrap_or_default();
                                let dur = song
                                    .time
                                    .as_ref()
                                    .map(|t| format!(" • {}", dur_to_string(t)))
                                    .unwrap_or_default();
                                rsx! {
                                    div { class: "flex items-center gap-2 py-1.5 px-3 hover:bg-base-200 group",
                                        div { class: "flex-1 min-w-0",
                                            p { class: "text-sm font-medium truncate", "{title}" }
                                            p { class: "text-xs text-base-content/50 truncate", "{artist}{dur}" }
                                        }
                                        div { class: "hidden group-hover:flex gap-1",
                                            button {
                                                class: "btn btn-ghost btn-xs",
                                                title: "Add to queue",
                                                onclick: move |_| ws_send(
                                                    &ws,
                                                    &UserCommand::Queue(QueueCommand::AddSongToQueue(file.clone())),
                                                ),
                                                i { class: "material-icons text-sm", "queue_music" }
                                            }
                                            button {
                                                class: "btn btn-ghost btn-xs",
                                                title: "Play next",
                                                onclick: move |_| ws_send(
                                                    &ws,
                                                    &UserCommand::Queue(QueueCommand::AddSongAfterCurrent(file2.clone())),
                                                ),
                                                i { class: "material-icons text-sm", "playlist_play" }
                                            }
                                            button {
                                                class: "btn btn-ghost btn-xs",
                                                title: "Add and play",
                                                onclick: move |_| ws_send(
                                                    &ws,
                                                    &UserCommand::Queue(QueueCommand::AddSongAndPlay(file3.clone())),
                                                ),
                                                i { class: "material-icons text-sm", "play_arrow" }
                                            }
                                        }
                                    }
                                }
                            })
                    }
                }
                div { class: "flex gap-2 px-3 py-2 border-t border-base-300 shrink-0",
                    if let Some(ref id) = *ui.playlist_modal_id.read() {
                        if *ui.playlist_modal_is_album.read() {
                            button {
                                class: "btn btn-primary btn-sm flex-1",
                                onclick: {
                                    let id = id.clone();
                                    move |_| ws_send(
                                        &ws,
                                        &UserCommand::Queue(QueueCommand::LoadAlbumInQueue(id.clone())),
                                    )
                                },
                                i { class: "material-icons text-sm", "playlist_play" }
                                "Load"
                            }
                            button {
                                class: "btn btn-sm flex-1",
                                onclick: {
                                    let id = id.clone();
                                    move |_| ws_send(
                                        &ws,
                                        &UserCommand::Queue(QueueCommand::AddAlbumToQueue(id.clone())),
                                    )
                                },
                                i { class: "material-icons text-sm", "queue" }
                                "Add"
                            }
                        } else {
                            button {
                                class: "btn btn-primary btn-sm flex-1",
                                onclick: {
                                    let id = id.clone();
                                    move |_| ws_send(
                                        &ws,
                                        &UserCommand::Queue(QueueCommand::LoadPlaylistInQueue(id.clone())),
                                    )
                                },
                                i { class: "material-icons text-sm", "playlist_play" }
                                "Load"
                            }
                            button {
                                class: "btn btn-sm flex-1",
                                onclick: {
                                    let id = id.clone();
                                    move |_| ws_send(
                                        &ws,
                                        &UserCommand::Queue(QueueCommand::AddPlaylistToQueue(id.clone())),
                                    )
                                },
                                i { class: "material-icons text-sm", "queue" }
                                "Add"
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn QueueAddUrlModal() -> Element {
    let mut ui = use_context::<UiState>();
    let ws = use_context::<Signal<Option<WebSocket>>>();

    let close = move |_| {
        ui.queue_add_url_open.set(false);
        ui.queue_add_url_input.set(String::new());
    };

    rsx! {
        div { class: "modal modal-open modal-viewport",
            div { class: "modal-backdrop", onclick: close }
            div { class: "modal-box",
                button {
                    class: "btn btn-sm btn-circle btn-ghost absolute right-2 top-2",
                    onclick: close,
                    "✕"
                }
                h3 { class: "font-bold text-lg mb-4", "Add streaming URL(s)" }
                textarea {
                    class: "textarea textarea-bordered w-full",
                    placeholder: "Enter one URL per line",
                    autofocus: true,
                    oninput: move |e| ui.queue_add_url_input.set(e.value()),
                }
                div { class: "modal-action",
                    button {
                        class: "btn btn-primary",
                        onclick: move |_| {
                            let val = ui.queue_add_url_input.read().clone();
                            if val.len() > 3 {
                                for line in val.lines() {
                                    if line.len() > 5 {
                                        ws_send(
                                            &ws,
                                            &UserCommand::Queue(
                                                QueueCommand::AddSongToQueue(line.to_string()),
                                            ),
                                        );
                                    }
                                }
                            }
                            ws_send(
                                &ws,
                                &UserCommand::Queue(
                                    QueueCommand::QueryCurrentQueue(
                                        CurrentQueueQuery::WithSearchTerm(String::new(), 0),
                                    ),
                                ),
                            );
                            ui.queue_add_url_open.set(false);
                            ui.queue_add_url_input.set(String::new());
                        },
                        "Add"
                    }
                    button { class: "btn", onclick: close, "Cancel" }
                }
            }
        }
    }
}

#[component]
fn QueueSavePlaylistModal() -> Element {
    let mut ui = use_context::<UiState>();
    let ws = use_context::<Signal<Option<WebSocket>>>();

    let close = move |_| {
        ui.queue_save_playlist_open.set(false);
        ui.queue_save_playlist_input.set(String::new());
    };

    rsx! {
        div { class: "modal modal-open modal-viewport",
            div { class: "modal-backdrop", onclick: close }
            div { class: "modal-box",
                button {
                    class: "btn btn-sm btn-circle btn-ghost absolute right-2 top-2",
                    onclick: close,
                    "✕"
                }
                h3 { class: "font-bold text-lg mb-4", "Save as playlist" }
                input {
                    class: "input input-bordered w-full",
                    placeholder: "Playlist name",
                    autofocus: true,
                    oninput: move |e| ui.queue_save_playlist_input.set(e.value()),
                }
                div { class: "modal-action",
                    button {
                        class: "btn btn-primary",
                        onclick: move |_| {
                            let name = ui.queue_save_playlist_input.read().clone();
                            if name.len() > 3 {
                                ws_send(
                                    &ws,
                                    &UserCommand::Playlist(PlaylistCommand::SaveQueueAsPlaylist(name)),
                                );
                                ui.queue_save_playlist_open.set(false);
                                ui.queue_save_playlist_input.set(String::new());
                            }
                        },
                        "Save"
                    }
                    button { class: "btn", onclick: close, "Cancel" }
                }
            }
        }
    }
}

#[component]
fn QueueClearConfirmModal() -> Element {
    let mut ui = use_context::<UiState>();
    let ws = use_context::<Signal<Option<WebSocket>>>();

    let close = move |_| {
        ui.queue_clear_confirm_open.set(false);
    };

    rsx! {
        div { class: "modal modal-open modal-viewport",
            div { class: "modal-backdrop", onclick: close }
            div { class: "modal-box",
                h3 { class: "font-bold text-lg", "Clear queue?" }
                p { class: "py-4", "This will remove all items from the current queue." }
                div { class: "modal-action",
                    button {
                        class: "btn btn-warning",
                        onclick: move |_| {
                            ws_send(&ws, &UserCommand::Queue(QueueCommand::ClearQueue));
                            ws_send(
                                &ws,
                                &UserCommand::Queue(
                                    QueueCommand::QueryCurrentQueue(
                                        CurrentQueueQuery::WithSearchTerm(String::new(), 0),
                                    ),
                                ),
                            );
                            ui.queue_clear_confirm_open.set(false);
                        },
                        "Confirm"
                    }
                    button { class: "btn", onclick: close, "Cancel" }
                }
            }
        }
    }
}

// ─── SPA link component ─────────────────────────────────────────────────────

#[component]
pub fn NavLink(to: String, #[props(optional)] class: Option<String>, children: Element) -> Element {
    let CurrentPath(path) = use_context::<CurrentPath>();
    let cls = class.unwrap_or_default();
    let to_nav = to.clone();
    rsx! {
        a {
            class: "{cls}",
            href: "{to}",
            onclick: move |e| {
                e.prevent_default();
                navigate(path, &to_nav);
            },
            {children}
        }
    }
}

// ─── Navigation bar ─────────────────────────────────────────────────────────

/// The Linux desktop app injects window controls as `window.__RSPLAYER_WINDOW__`;
/// with `desktop_settings.custom_titlebar` on, the nav bar is the title bar.
pub fn has_window_helper() -> bool {
    web_sys::window()
        .and_then(|w| js_sys::Reflect::get(&w, &"__RSPLAYER_WINDOW__".into()).ok())
        .is_some_and(|v| !v.is_undefined())
}

#[component]
fn NavBar() -> Element {
    let CurrentPath(path) = use_context::<CurrentPath>();
    let current = path();
    let is_library = current.starts_with("/library/");
    let state = use_context::<AppState>();
    let has_helper = use_hook(has_window_helper);
    let titlebar = has_helper && *state.custom_titlebar.read();
    // Empty nav space drags the window (double-click maximizes); links and
    // buttons inside keep working.
    let drag = titlebar.then_some("true");

    rsx! {
        nav {
            class: if titlebar { "app-nav app-nav--titlebar" } else { "app-nav" },
            "data-tauri-drag-region": drag,
            ul { class: "app-nav__items", "data-tauri-drag-region": drag,
                NavItem {
                    label: "Now Playing",
                    icon: "music_note",
                    active: current == "/",
                    to: "/",
                }
                NavItem {
                    label: "Queue",
                    icon: "queue_music",
                    active: current == "/queue",
                    to: "/queue",
                }
                NavItem {
                    label: "Library",
                    icon: "library_music",
                    active: is_library,
                    to: "/library/playlists",
                }
                NavItem {
                    label: "Settings",
                    icon: "tune",
                    active: current == "/settings",
                    to: "/settings",
                }
            }
            if titlebar {
                div { class: "app-nav__window-controls",
                    WindowButton { title: "Minimize", icon: "remove", action: "minimize" }
                    WindowButton { title: "Maximize", icon: "crop_square", action: "toggleMaximize" }
                    WindowButton { title: "Close", icon: "close", action: "close" }
                }
            }
            ScanStatusBar {}
        }
    }
}

/// Library scan status under the navigation, on every page while a scan runs.
#[component]
fn ScanStatusBar() -> Element {
    let state = use_context::<AppState>();
    let Some(progress) = state.scan_progress.read().clone() else {
        return rsx! {};
    };
    let (label, percent) = scan_status_label(&progress);
    rsx! {
        div { class: "scan-status", role: "status",
            div { class: "flex items-center gap-2 px-3 py-1 text-xs",
                span { class: "loading loading-spinner loading-xs shrink-0" }
                span { class: "font-medium shrink-0", "{label}" }
                span { class: "truncate min-w-0 text-base-content/60", "{progress.current}" }
            }
            if let Some(percent) = percent {
                progress { class: "progress progress-primary scan-status__bar", value: "{percent}", max: "100" }
            } else {
                // Indeterminate while the total is unknown.
                progress { class: "progress progress-primary scan-status__bar" }
            }
        }
    }
}

/// Status text and, once the total is known, the percentage done.
pub fn scan_status_label(progress: &ScanProgress) -> (String, Option<u32>) {
    let percent = (progress.total > 0).then(|| progress.done.saturating_mul(100) / progress.total);
    let label = match progress.phase {
        ScanPhase::Listing if progress.done > 0 => {
            format!("Looking for new music: {} files checked", thousands(progress.done))
        }
        ScanPhase::Listing => "Looking for new music…".to_string(),
        ScanPhase::Reading => {
            format!("Reading new songs {} / {}", thousands(progress.done), thousands(progress.total))
        }
        ScanPhase::Removing => {
            format!("Removing missing songs {} / {}", thousands(progress.done), thousands(progress.total))
        }
    };
    (label, percent)
}

/// `15600` -> "15,600".
fn thousands(n: u32) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[component]
fn WindowButton(title: &'static str, icon: &'static str, action: &'static str) -> Element {
    rsx! {
        button {
            class: if action == "close" { "app-nav__window-btn app-nav__window-btn--close" } else { "app-nav__window-btn" },
            title,
            aria_label: title,
            onclick: move |_| {
                let _ = js_sys::eval(&format!("window.__RSPLAYER_WINDOW__.{action}()"));
            },
            i { class: "material-icons", aria_hidden: "true", "{icon}" }
        }
    }
}

// ── Library sub-navigation (rendered at page-content level) ─────────────────

#[component]
fn LibrarySubNav() -> Element {
    let CurrentPath(path) = use_context::<CurrentPath>();
    let current = path();
    rsx! {
        div { class: "flex gap-2 px-3 py-2 border-b border-base-300 overflow-x-auto",
            for (label , to) in [
                ("Playlists", "/library/playlists"),
                ("Files", "/library/files"),
                ("Artists", "/library/artists"),
                ("Radio", "/library/radio"),
                ("Podcasts", "/library/podcasts"),
                ("Stats", "/library/stats"),
            ]
            {
                button {
                    class: if current == to { "btn btn-sm btn-primary" } else { "btn btn-sm btn-ghost" },
                    onclick: move |_| navigate(path, to),
                    "{label}"
                }
            }
        }
    }
}

#[component]
fn NavItem(label: &'static str, icon: &'static str, active: bool, to: &'static str) -> Element {
    let CurrentPath(path) = use_context::<CurrentPath>();
    rsx! {
        li { class: if active { "app-nav__item is-active" } else { "app-nav__item" },
            a {
                class: "app-nav__link",
                href: "{to}",
                onclick: move |e| {
                    e.prevent_default();
                    navigate(path, to);
                },
                i { class: "material-icons", aria_hidden: "true", "{icon}" }
                span { class: "app-nav__label", "{label}" }
            }
            if active {
                div { class: "h-0.5 bg-primary rounded-full mx-3" }
            }
        }
    }
}

// ─── Footer mini-player (hidden on Player page) ────────────────────────────

#[component]
fn FooterPlayer() -> Element {
    let CurrentPath(path_sig) = use_context::<CurrentPath>();
    if path_sig() == "/" {
        return rsx! {};
    }

    let state = use_context::<AppState>();
    let ws = use_context::<Signal<Option<WebSocket>>>();
    let song = state.current_song.read().clone();
    let progress = state.progress.read().clone();
    let player_state = state.player_state.read().clone();
    let volume = *state.volume.read();
    let playing = player_state == PlayerState::PLAYING;
    let buffering = *state.buffering.read();

    let title = song.as_ref().and_then(|s| s.title.clone()).unwrap_or_default();
    let artist = song.as_ref().and_then(|s| s.artist.clone()).unwrap_or_default();
    let album = song.as_ref().and_then(|s| s.album.clone()).unwrap_or_default();
    let subtitle = match (artist.is_empty(), album.is_empty()) {
        (false, false) => format!("{artist} · {album}"),
        (false, true) => artist,
        _ => album,
    };
    let cover = state.album_image.read().clone();
    let cur = progress.current_time.as_secs();
    let tot = progress.total_time.as_secs();
    let pct = if tot > 0 { (cur as f64 / tot as f64 * 100.0) as u8 } else { 0 };
    let is_muted = volume.current == 0;
    let vol_pct = if volume.max > 0 {
        (f32::from(volume.current) / f32::from(volume.max) * 100.0) as u8
    } else {
        0
    };

    rsx! {
        div { class: "player-footer",
            div { class: "w-full bg-base-content/10 h-1",
                div { class: "bg-primary h-1 transition-[width] duration-500", style: "width:{pct}%" }
            }
            div { class: "flex items-center gap-3 px-3 py-2.5 sm:gap-4 sm:px-4 sm:py-3",
                a {
                    class: "flex flex-1 min-w-0 items-center gap-3 cursor-pointer",
                    href: "/",
                    onclick: move |e| {
                        e.prevent_default();
                        navigate(path_sig, "/");
                    },
                    div { class: "player-footer__cover",
                        if let Some(src) = cover {
                            img { src, alt: "", class: "w-full h-full object-cover" }
                        } else {
                            i { class: "material-icons text-base-content/40", "music_note" }
                        }
                    }
                    div { class: "min-w-0",
                        p { class: "text-sm sm:text-base font-medium truncate", "{title}" }
                        p { class: "text-xs sm:text-sm text-base-content/60 truncate", "{subtitle}" }
                        if tot > 0 {
                            p { class: "hidden sm:block text-xs text-base-content/50 tabular-nums",
                                "{page::player::format_time(cur)} / {page::player::format_time(tot)}"
                            }
                        }
                    }
                    sleep_timer::SleepTimerBadge {}
                }
                div { class: "flex items-center sm:gap-2",
                    button {
                        class: "btn btn-ghost btn-circle btn-md",
                        title: "Previous",
                        onclick: move |_| ws_user_cmd(&ws, &UserCommand::Player(PlayerCommand::Prev)),
                        i { class: "material-icons", "skip_previous" }
                    }
                    button {
                        class: "btn btn-primary btn-circle btn-md",
                        title: if playing { "Pause" } else { "Play" },
                        onclick: move |_| ws_user_cmd(&ws, &UserCommand::Player(PlayerCommand::TogglePlay)),
                        if buffering {
                            span { class: "loading loading-spinner loading-sm" }
                        } else {
                            i { class: "material-icons text-3xl",
                                if playing {
                                    "pause"
                                } else {
                                    "play_arrow"
                                }
                            }
                        }
                    }
                    button {
                        class: "btn btn-ghost btn-circle btn-md",
                        title: "Next",
                        onclick: move |_| ws_user_cmd(&ws, &UserCommand::Player(PlayerCommand::Next)),
                        i { class: "material-icons", "skip_next" }
                    }
                }
                div { class: "hidden sm:flex items-center gap-1 w-44 md:w-52",
                    button {
                        class: "btn btn-ghost btn-circle btn-sm",
                        title: if is_muted { "Unmute" } else { "Mute" },
                        onclick: move |_| ws_system(&ws, SystemRequest::ToggleMute),
                        i { class: "material-icons text-base-content/70",
                            if is_muted {
                                "volume_off"
                            } else if vol_pct < 50 {
                                "volume_down"
                            } else {
                                "volume_up"
                            }
                        }
                    }
                    range::RangeSlider {
                        class: "range range-primary range-sm flex-1",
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
                    span { class: "w-9 text-right text-xs text-base-content/60 tabular-nums", "{vol_pct}%" }
                }
            }
        }
    }
}

// ─── Notifications ──────────────────────────────────────────────────────────

/// How long the WebSocket must be down before the connection notice shows.
const CONNECTION_NOTICE_DELAY_MS: u32 = 3_500;

#[component]
fn Notifications() -> Element {
    let state = use_context::<AppState>();
    let connected_signal = state.connected;
    let mut notification = state.notification;
    let mut show_connection_notice = use_signal(|| false);
    let mut ever_connected = use_signal(|| false);
    let mut disconnect_epoch = use_signal(|| 0u32);
    let mut was_connected: Signal<Option<bool>> = use_signal(|| None);

    // The UI stays usable while the WebSocket (re)connects; a notice appears
    // only if that takes longer than CONNECTION_NOTICE_DELAY_MS, so quick
    // reconnects — e.g. the Android app returning from the background — are
    // invisible.
    use_effect(move || {
        let connected = connected_signal();
        // React to transitions only, so repeated writes of the same value
        // don't restart the delay.
        if *was_connected.peek() == Some(connected) {
            return;
        }
        was_connected.set(Some(connected));
        if connected {
            ever_connected.set(true);
            show_connection_notice.set(false);
            return;
        }
        let epoch = disconnect_epoch.peek().wrapping_add(1);
        disconnect_epoch.set(epoch);
        spawn_local(async move {
            gloo_timers::future::TimeoutFuture::new(CONNECTION_NOTICE_DELAY_MS).await;
            if *disconnect_epoch.peek() == epoch && !*connected_signal.peek() {
                show_connection_notice.set(true);
            }
        });
    });

    // Auto-dismiss notification after 4 seconds
    use_effect(move || {
        let notif = notification.read().clone();
        if notif.is_some() {
            spawn_local(async move {
                gloo_timers::future::TimeoutFuture::new(4_000).await;
                notification.set(None);
            });
        }
    });

    rsx! {
        if show_connection_notice() {
            div { class: "alert alert-warning fixed top-0 left-0 right-0 z-50 rounded-none justify-center py-1 transform-gpu",
                span { class: "loading loading-spinner loading-xs mr-2" }
                span { if ever_connected() { "Reconnecting…" } else { "Connecting…" } }
            }
        }
        if let Some(notif) = notification.read().clone() {
            div { class: "fixed top-4 right-4 z-50 max-w-xs transform-gpu",
                match notif {
                    StateChangeEvent::NotificationSuccess(msg) => rsx! {
                        div { class: "alert alert-success shadow-lg",
                            span { "{msg}" }
                        }
                    },
                    StateChangeEvent::NotificationError(msg) => rsx! {
                        div { class: "alert alert-error shadow-lg",
                            span { "{msg}" }
                        }
                    },
                    _ => rsx! {},
                }
            }
        }
        UpdateAvailableBanner {}
    }
}

/// Persistent (until dismissed) banner shown when a newer release exists on GitHub.
#[component]
fn UpdateAvailableBanner() -> Element {
    let state = use_context::<AppState>();
    let mut dismissed = state.update_banner_dismissed;
    let Some(latest) = state.update_available.read().clone() else {
        return rsx! {};
    };
    if *dismissed.read() {
        return rsx! {};
    }
    let latest_dismiss = latest.clone();
    let method = state
        .global_settings
        .read()
        .as_ref()
        .map(|s| s.install_method)
        .unwrap_or_default();
    let command = update::update_command(method);

    rsx! {
        div { class: "alert alert-info shadow-lg fixed bottom-20 right-4 z-50 max-w-sm transform-gpu",
            i { class: "material-icons", "system_update" }
            div {
                p { class: "font-semibold", "Update available" }
                p { class: "text-sm", "RSPlayer {latest} has been released." }
                if method == InstallMethod::Snap {
                    p { class: "text-xs opacity-70", "Snap updates install automatically, or update now:" }
                }
                if let Some(cmd) = command {
                    div { class: "flex items-center gap-1 mt-1",
                        code { class: "text-xs bg-base-300 text-base-content rounded px-1.5 py-0.5 select-all", "{cmd}" }
                        button {
                            class: "btn btn-ghost btn-xs",
                            title: "Copy command",
                            onclick: move |_| {
                                let _ = js_sys::eval(&format!("navigator.clipboard.writeText('{cmd}')"));
                            },
                            i { class: "material-icons text-sm", "content_copy" }
                        }
                    }
                }
            }
            a {
                class: "btn btn-sm btn-primary",
                href: update::RELEASES_PAGE,
                target: "_blank",
                rel: "noopener",
                "View"
            }
            button {
                class: "btn btn-sm btn-circle btn-ghost",
                title: "Dismiss for this version",
                onclick: move |_| {
                    update::dismiss(&latest_dismiss);
                    dismissed.set(true);
                },
                "✕"
            }
        }
    }
}
