use api_models::podcast::PodcastDirectory;
use api_models::{
    common::{MetadataCommand, StorageCommand, SystemRequest, UserCommand, VolumeCrtlType},
    settings::{
        DspFilter, FilterConfig, NetworkMountConfig, NetworkMountType, NormalizationSource, RemoteLibrary, RemoteLibraryKind,
        Settings,
    },
};
use dioxus::prelude::*;
use gloo_net::http::Request;
use strum::IntoEnumIterator;
use strum_macros::EnumIter;
use wasm_bindgen::JsCast;
use web_sys::WebSocket;

use crate::dsp::get_dsp_presets;
use crate::{hooks::ws_send, page::dir_picker::DirPicker, state::AppState, ws_system};

const API_SETTINGS_PATH: &str = "/api/settings";

mod bluetooth;
mod plugins;
mod subsonic;

// ─── Local state helpers ──────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
enum ConfirmAction {
    FullRescan,
    RestartPlayer,
    RestartSystem,
    ShutdownSystem,
    RemoveMusicDirectory(usize),
    RemoveNetworkMount(String),
    ClearDspFilters,
}

#[derive(Debug, Clone, PartialEq, EnumIter)]
enum DspFilterType {
    Peaking,
    LowShelf,
    HighShelf,
    LowPass,
    HighPass,
    BandPass,
    Notch,
    AllPass,
    LowPassFO,
    HighPassFO,
    LowShelfFO,
    HighShelfFO,
    Gain,
}

impl DspFilterType {
    const fn label(&self) -> &'static str {
        match self {
            DspFilterType::Peaking => "Peaking",
            DspFilterType::LowShelf => "LowShelf",
            DspFilterType::HighShelf => "HighShelf",
            DspFilterType::LowPass => "LowPass",
            DspFilterType::HighPass => "HighPass",
            DspFilterType::BandPass => "BandPass",
            DspFilterType::Notch => "Notch",
            DspFilterType::AllPass => "AllPass",
            DspFilterType::LowPassFO => "LowPassFO",
            DspFilterType::HighPassFO => "HighPassFO",
            DspFilterType::LowShelfFO => "LowShelfFO",
            DspFilterType::HighShelfFO => "HighShelfFO",
            DspFilterType::Gain => "Gain",
        }
    }
    const fn default_filter(&self) -> DspFilter {
        match self {
            DspFilterType::Peaking => DspFilter::Peaking {
                freq: 1000.0,
                gain: 0.0,
                q: 0.707,
            },
            DspFilterType::LowShelf => DspFilter::LowShelf {
                freq: 80.0,
                gain: 0.0,
                q: Some(0.707),
                slope: None,
            },
            DspFilterType::HighShelf => DspFilter::HighShelf {
                freq: 12000.0,
                gain: 0.0,
                q: Some(0.707),
                slope: None,
            },
            DspFilterType::LowPass => DspFilter::LowPass { freq: 20000.0, q: 0.707 },
            DspFilterType::HighPass => DspFilter::HighPass { freq: 20.0, q: 0.707 },
            DspFilterType::BandPass => DspFilter::BandPass { freq: 1000.0, q: 0.707 },
            DspFilterType::Notch => DspFilter::Notch { freq: 1000.0, q: 0.707 },
            DspFilterType::AllPass => DspFilter::AllPass { freq: 1000.0, q: 0.707 },
            DspFilterType::LowPassFO => DspFilter::LowPassFO { freq: 20000.0 },
            DspFilterType::HighPassFO => DspFilter::HighPassFO { freq: 20.0 },
            DspFilterType::LowShelfFO => DspFilter::LowShelfFO { freq: 80.0, gain: 0.0 },
            DspFilterType::HighShelfFO => DspFilter::HighShelfFO { freq: 12000.0, gain: 0.0 },
            DspFilterType::Gain => DspFilter::Gain { gain: 0.0 },
        }
    }
}

const fn filter_type_of(f: &DspFilter) -> DspFilterType {
    match f {
        DspFilter::Peaking { .. } => DspFilterType::Peaking,
        DspFilter::LowShelf { .. } => DspFilterType::LowShelf,
        DspFilter::HighShelf { .. } => DspFilterType::HighShelf,
        DspFilter::LowPass { .. } => DspFilterType::LowPass,
        DspFilter::HighPass { .. } => DspFilterType::HighPass,
        DspFilter::BandPass { .. } => DspFilterType::BandPass,
        DspFilter::Notch { .. } => DspFilterType::Notch,
        DspFilter::AllPass { .. } => DspFilterType::AllPass,
        DspFilter::LowPassFO { .. } => DspFilterType::LowPassFO,
        DspFilter::HighPassFO { .. } => DspFilterType::HighPassFO,
        DspFilter::LowShelfFO { .. } => DspFilterType::LowShelfFO,
        DspFilter::HighShelfFO { .. } => DspFilterType::HighShelfFO,
        DspFilter::Gain { .. } | DspFilter::LinkwitzTransform { .. } => DspFilterType::Gain,
    }
}

// ─── Page ─────────────────────────────────────────────────────────────────────

#[component]
pub fn SettingsPage() -> Element {
    let state = use_context::<AppState>();
    let ws = use_context::<Signal<Option<WebSocket>>>();

    let mut settings: Signal<Settings> = use_signal(Settings::default);
    let mut loading = use_signal(|| true);
    let mut saving = use_signal(|| false);
    let mut confirm: Signal<Option<ConfirmAction>> = use_signal(|| None);
    let mut dsp_dirty = use_signal(|| false);
    let mut pending_restart = use_signal(|| false);
    let global_settings = state.global_settings;
    let mut custom_titlebar = state.custom_titlebar;

    // Fetch settings on mount
    use_effect(move || {
        spawn(async move {
            if let Ok(resp) = Request::get(API_SETTINGS_PATH).send().await {
                if let Ok(s) = resp.json::<Settings>().await {
                    *settings.write() = s;
                }
            }
            *loading.write() = false;
            // Query mount/dir status
            ws_send(&ws, &UserCommand::Storage(StorageCommand::QueryMountStatus));
            ws_send(&ws, &UserCommand::Storage(StorageCommand::QueryMusicDirStatus));
        });
    });

    // Sync <select>.value property after render.
    // Dioxus' `selected` attribute sets the content attribute, not the IDL
    // property, so the <select> won't visually update without this.
    use_effect(move || {
        let _ = settings.read();
        if let Some(window) = web_sys::window() {
            if let Some(doc) = window.document() {
                if let Some(el) = doc.get_element_by_id("audio-interface-select") {
                    let select: web_sys::HtmlSelectElement = el.unchecked_into();
                    let val = if settings.read().local_browser_playback {
                        "browser".to_string()
                    } else {
                        settings.read().alsa_settings.output_device.card_id.clone()
                    };
                    if !val.is_empty() {
                        select.set_value(&val);
                    }
                }
            }
        }
    });

    let mut auto_save = move || {
        *saving.write() = true;
        let s = settings.read().clone();
        spawn(async move {
            let _ = Request::post(API_SETTINGS_PATH).json(&s).expect("serialize settings").send().await;
            *saving.write() = false;
        });
    };

    let mut auto_save_restart = move || {
        *pending_restart.write() = true;
        auto_save();
    };

    let mut do_confirm = move || {
        let action = confirm.read().clone();
        match action {
            Some(ConfirmAction::FullRescan) => {
                let s = settings.read().clone();
                spawn(async move {
                    let _ = Request::post(API_SETTINGS_PATH).json(&s).expect("s").send().await;
                });
                ws_send(&ws, &UserCommand::Metadata(MetadataCommand::RescanMetadata(String::new(), true)));
            }
            Some(ConfirmAction::RestartPlayer) => {
                *pending_restart.write() = false;
                ws_system(&ws, SystemRequest::RestartRSPlayer);
            }
            Some(ConfirmAction::RestartSystem) => {
                ws_system(&ws, SystemRequest::RestartSystem);
            }
            Some(ConfirmAction::ShutdownSystem) => {
                ws_system(&ws, SystemRequest::PowerOff);
            }
            Some(ConfirmAction::RemoveMusicDirectory(idx)) => {
                let mut s = settings.write();
                s.metadata_settings.music_directories.remove(idx);
                drop(s);
                auto_save();
            }
            Some(ConfirmAction::RemoveNetworkMount(ref name)) => {
                let mount_point = settings
                    .read()
                    .network_storage_settings
                    .mounts
                    .iter()
                    .find(|m| &m.name == name)
                    .map(|m| m.mount_point.clone().unwrap_or_else(|| format!("/mnt/rsplayer/{}", m.name)))
                    .unwrap_or_default();
                {
                    let mut s = settings.write();
                    s.network_storage_settings.mounts.retain(|m| &m.name != name);
                    s.metadata_settings.music_directories.retain(|d| d != &mount_point);
                }
                ws_send(&ws, &UserCommand::Storage(StorageCommand::Remove(name.clone())));
                auto_save();
            }
            Some(ConfirmAction::ClearDspFilters) => {
                settings.write().rs_player_settings.dsp_settings.filters.clear();
                *dsp_dirty.write() = true;
            }
            None => {}
        }
        *confirm.write() = None;
    };

    if loading() {
        return rsx! {
            div { class: "flex items-center justify-center py-20",
                span { class: "loading loading-spinner loading-lg" }
            }
        };
    }

    rsx! {
        div { class: "max-w-2xl mx-auto px-3 py-4 pb-20 space-y-3",

            // ── Header ──────────────────────────────────────────────────────
            div { class: "flex items-center justify-between",
                // h1 { class: "text-xl font-bold", "Settings" }
                if saving() {
                    span { class: "loading loading-spinner loading-sm text-primary" }
                }
            }

            // ── Demo mode banner ─────────────────────────────────────────────
            if settings.read().demo_mode {
                div { class: "alert alert-warning shadow-sm",
                    i { class: "material-icons text-lg", "info" }
                    span { "Demo mode: some features are not available." }
                }
            }

            // ── Appearance section ───────────────────────────────────────────
            SettingsSection {
                title: "Appearance",
                icon: "palette",
                content: rsx! {
                    AppearanceSection {}
                },
            }

            // ── Desktop app section (not Android: no tray there) ─────────────
            if settings.read().desktop_mode
                && settings.read().install_method != api_models::settings::InstallMethod::Android
            {
                SettingsSection {
                    title: "Desktop App",
                    icon: "desktop_windows",
                    content: rsx! {
                        ToggleRow {
                            label: "Minimize to tray on close",
                            checked: settings.read().desktop_settings.close_to_tray,
                            onchange: move |_| {
                                let v = !settings.read().desktop_settings.close_to_tray;
                                settings.write().desktop_settings.close_to_tray = v;
                                sync_desktop_settings(global_settings, &settings.read().desktop_settings);
                                auto_save();
                            },
                        }
                        p { class: "text-xs opacity-60",
                            "Closing the window keeps RSPlayer playing in the system tray; quit from the tray menu. Turn this off if your desktop shows no tray icons (e.g. GNOME without the AppIndicator extension)."
                        }
                        // Linux only: the other platforms keep the OS title bar.
                        if crate::has_window_helper() {
                            ToggleRow {
                                label: "Compact title bar",
                                checked: settings.read().desktop_settings.custom_titlebar,
                                onchange: move |_| {
                                    let v = !settings.read().desktop_settings.custom_titlebar;
                                    settings.write().desktop_settings.custom_titlebar = v;
                                    sync_desktop_settings(global_settings, &settings.read().desktop_settings);
                                    custom_titlebar.set(v);
                                    let _ = js_sys::eval(&format!("window.__RSPLAYER_WINDOW__.setDecorations({})", !v));
                                    auto_save();
                                },
                            }
                            p { class: "text-xs opacity-60",
                                "Replaces the desktop's title bar with the navigation bar, which then holds the window buttons and can be dragged. Off: the desktop's own title bar."
                            }
                        }
                    },
                }
            }

            // ── Remote access (desktop app and Android; the headless server always listens) ──
            if settings.read().desktop_mode {
                SettingsSection {
                    title: "Remote Access",
                    icon: "devices",
                    content: rsx! {
                        ToggleRow {
                            label: "Allow access from other devices",
                            checked: settings.read().allow_remote_access,
                            onchange: move |_| {
                                let v = !settings.read().allow_remote_access;
                                settings.write().allow_remote_access = v;
                                auto_save_restart();
                            },
                        }
                        p { class: "text-xs opacity-60",
                            "Lets phones, tablets and browsers on the same network open RSPlayer, at the address shown at the bottom of this page. There is no login: anyone on that network can then control playback, change settings and download your music, so leave it off on networks you don't trust. Off: only this device can reach the player. Multiroom works either way. Takes effect after Restart RSPlayer."
                        }
                    },
                }
            }

            // ── Subsonic API (not Android: the server refuses it there) ──────
            if settings.read().install_method != api_models::settings::InstallMethod::Android {
                subsonic::SubsonicSection { settings, on_save: move |()| auto_save() }
            }

            // ── Bluetooth input (servers built with it, on Linux) ────────────
            if settings.read().bluetooth_available {
                bluetooth::BluetoothSection {
                    settings,
                    on_save: move |()| auto_save(),
                    on_save_restart: move |()| auto_save_restart(),
                }
            }

            // ── Playback section ─────────────────────────────────────────────
            SettingsSection {
                title: "Playback",
                icon: "speaker",
                content: rsx! {
                    // Audio card selection
                    div { class: "form-control mb-3",
                        label { class: "label",
                            span { class: "label-text font-medium", "Audio interface" }
                        }
                        select {
                            class: "select select-bordered select-sm w-full",
                            id: "audio-interface-select",
                            onchange: {
                                move |e: Event<FormData>| {
                                    let val = e.value();
                                    if val == "browser" {
                                        let mut s = settings.write();
                                        s.local_browser_playback = true;
                                        s.alsa_settings.output_device.card_id.clear();
                                    } else {
                                        {
                                            let mut s = settings.write();
                                            s.local_browser_playback = false;
                                            // Auto-select the first PCM device for the chosen card so
                                            // output_device.name is never empty after a card change.
                                            let first_pcm = s.alsa_settings.available_audio_cards
                                                .iter()
                                                .find(|card| card.id == val)
                                                .and_then(|card| card.pcm_devices.first())
                                                .cloned();
                                            if let Some(pcm) = first_pcm {
                                                s.alsa_settings.output_device = pcm;
                                            } else {
                                                s.alsa_settings.output_device.card_id.clone_from(&val);
                                            }
                                            if val == "pipewire" {
                                                s.volume_ctrl_settings.ctrl_device = VolumeCrtlType::Pipewire;
                                            } else {
                                                let available = s.available_volume_control_types.clone();
                                                let default_ctrl = available.iter().find(|t| **t == VolumeCrtlType::Alsa)
                                                    .or_else(|| available.iter().find(|t| **t == VolumeCrtlType::Software))
                                                    .copied()
                                                    .unwrap_or(VolumeCrtlType::Off);
                                                s.volume_ctrl_settings.ctrl_device = default_ctrl;
                                            }
                                        }
                                    }
                                    auto_save_restart();
                                }
                            },
                            // Options use `selected` for the initial render;
                            // the use_effect below syncs the .value property after hydration.
                            option { value: "--", "-- Select audio card --" }
                            option {
                                value: "browser",
                                selected: settings.read().local_browser_playback,
                                "Browser (local playback)"
                            }
                            {
                                let cards = settings.read().alsa_settings.available_audio_cards.clone();
                                cards
                                    .into_iter()
                                    .map(|card| {
                                        let selected = settings.read().alsa_settings.output_device.card_id
                                            == card.id;
                                        rsx! {
                                            option { value: "{card.id}", selected, "{card.name} - {card.description}" }
                                        }
                                    })
                            }
                        }
                    }

                    // PCM device (only shown when a card is selected and not browser)
                    {
                        let card_id = settings.read().alsa_settings.output_device.card_id.clone();
                        let pcms = settings.read().alsa_settings.find_pcms_by_card_id(&card_id);
                        let show = !card_id.is_empty() && !card_id.starts_with("--")
                            && !settings.read().local_browser_playback;
                        if show && !pcms.is_empty() {
                            rsx! {
                                div { class: "form-control mb-3",
                                    label { class: "label",
                                        span { class: "label-text font-medium", "PCM output device" }
                                    }
                                    select {
                                        class: "select select-bordered select-sm w-full",
                                        onchange: move |e: Event<FormData>| {
                                            let pcm_name = e.value();
                                            let cid = settings.read().alsa_settings.output_device.card_id.clone();
                                            settings.write().alsa_settings.set_output_device(&cid, &pcm_name);
                                            auto_save_restart();
                                        },
                                        {
                                            let current_pcm = settings.read().alsa_settings.output_device.name.clone();
                                            pcms.into_iter()
                                                .map(move |pcm| {
                                                    let selected = pcm.name == current_pcm;
                                                    rsx! {
                                                        option { value: "{pcm.name}", selected, "{pcm.description}" }
                                                    }
                                                })
                                        }
                                    }
                                }
                            }
                        } else {
                            rsx! {}
                        }
                    }

                    // Auto-resume
                    ToggleRow {
                        label: "Auto-resume playback on startup",
                        checked: settings.read().auto_resume_playback,
                        onchange: move |_| {
                            let v = !settings.read().auto_resume_playback;
                            settings.write().auto_resume_playback = v;
                            auto_save();
                        },
                    }

                    // RSPlayer advanced (hidden when browser local playback is selected)
                    if !settings.read().local_browser_playback {
                        div { class: "divider text-xs text-base-content/40 my-2", "RSPlayer Engine" }
                        NumberInput {
                            label: "Input buffer (MB)",
                            value: settings.read().rs_player_settings.input_stream_buffer_size_mb.to_string(),
                            min: "1",
                            max: "200",
                            onchange: move |v: String| {
                                if let Ok(n) = v.parse::<usize>() {
                                    settings.write().rs_player_settings.input_stream_buffer_size_mb = n;
                                    auto_save_restart();
                                }
                            },
                        }
                        NumberInput {
                            label: "Ring buffer (ms)",
                            value: settings.read().rs_player_settings.ring_buffer_size_ms.to_string(),
                            min: "100",
                            max: "10000",
                            onchange: move |v: String| {
                                if let Ok(n) = v.parse::<usize>() {
                                    settings.write().rs_player_settings.ring_buffer_size_ms = n;
                                    auto_save_restart();
                                }
                            },
                        }
                        NumberInput {
                            label: "Thread priority (1-99)",
                            value: settings.read().rs_player_settings.player_threads_priority.to_string(),
                            min: "1",
                            max: "99",
                            onchange: move |v: String| {
                                if let Ok(n) = v.parse::<u8>() {
                                    settings.write().rs_player_settings.player_threads_priority = n;
                                    auto_save_restart();
                                }
                            },
                        }
                        {
                            let has_alsa = settings.read().available_volume_control_types.contains(&VolumeCrtlType::Alsa);
                            if has_alsa {
                                rsx! {
                                    NumberInput {
                                        label: "ALSA buffer size (frames, 0=default)",
                                        value: settings.read().rs_player_settings.alsa_buffer_size.unwrap_or(0).to_string(),
                                        min: "0",
                                        max: "100000",
                                        onchange: move |v: String| {
                                            let n = v.parse::<u32>().unwrap_or(0);
                                            settings.write().rs_player_settings.alsa_buffer_size = if n == 0 {
                                                None
                                            } else {
                                                Some(n)
                                            };
                                            auto_save_restart();
                                        },
                                    }
                                }
                            } else {
                                rsx! {}
                            }
                        }
                        div { class: "form-control mb-2",
                            label { class: "label py-0.5",
                                span { class: "label-text text-sm", "Fixed output sample rate" }
                            }
                            select {
                                class: "select select-sm select-bordered w-full",
                                onchange: move |e: Event<FormData>| {
                                    let n = e.value().parse::<u32>().unwrap_or(0);
                                    settings.write().rs_player_settings.fixed_output_sample_rate = if n == 0 {
                                        None
                                    } else {
                                        Some(n)
                                    };
                                    auto_save_restart();
                                },
                                {
                                    let current = settings
                                        .read()
                                        .rs_player_settings
                                        .fixed_output_sample_rate
                                        .unwrap_or(0);
                                    [
                                        0u32, 44_100, 48_000, 88_200, 96_000, 176_400, 192_000, 352_800, 384_000, 705_600,
                                        768_000,
                                    ]
                                        .iter()
                                        .map(move |&v| {
                                            rsx! {
                                                option { value: "{v}", selected: current == v,
                                                    if v == 0 {
                                                        "Off"
                                                    } else {
                                                        "{v} Hz"
                                                    }
                                                }
                                            }
                                        })
                                }
                            }
                        }
                    }
                },
            }

            // ── Volume section ───────────────────────────────────────────────
            // Hidden when USB firmware control channel is enabled (firmware owns
            // the volume) or when browser local playback is selected (volume is
            // handled by the browser).
            if !settings.read().usb_settings.enabled && !settings.read().local_browser_playback {
                SettingsSection {
                title: "Volume Control",
                icon: "volume_up",
                content: rsx! {
                    div { class: "form-control mb-3",
                        label { class: "label",
                            span { class: "label-text font-medium", "Volume control type" }
                        }
                        select {
                            class: "select select-bordered select-sm w-full",
                            onchange: move |e: Event<FormData>| {
                                if let Ok(v) = e.value().parse::<VolumeCrtlType>() {
                                    settings.write().volume_ctrl_settings.ctrl_device = v;
                                    auto_save_restart();
                                }
                            },
                            {
                                let current = settings.read().volume_ctrl_settings.ctrl_device;
                                settings.read().available_volume_control_types.clone()
                                    .into_iter()
                                    .map(move |vt| {
                                        let label: &'static str = vt.into();
                                        rsx! {
                                            option { value: "{label}", selected: current == vt, "{label}" }
                                        }
                                    })
                            }
                        }
                    }

                    // ALSA mixer selection
                    {
                        let card_id = settings.read().alsa_settings.output_device.card_id.clone();
                        let mixers = settings.read().alsa_settings.find_mixers_by_card_id(&card_id);
                        let ctrl = settings.read().volume_ctrl_settings.ctrl_device;
                        if ctrl == VolumeCrtlType::Alsa && !mixers.is_empty() {
                            rsx! {
                                div { class: "form-control mb-3",
                                    label { class: "label",
                                        span { class: "label-text font-medium", "ALSA mixer" }
                                    }
                                    select {
                                        class: "select select-bordered select-sm w-full",
                                        onchange: move |e: Event<FormData>| {
                                            settings.write().volume_ctrl_settings.alsa_mixer_name = Some(e.value());
                                            auto_save_restart();
                                        },
                                        {
                                            let current = settings.read().volume_ctrl_settings.alsa_mixer_name.clone();
                                            mixers
                                                .into_iter()
                                                .map(move |m| {
                                                    let selected = current.as_deref() == Some(&m.name);
                                                    rsx! {
                                                        option { value: "{m.name}", selected, "{m.name}" }
                                                    }
                                                })
                                        }
                                    }
                                }
                            }
                        } else {
                            rsx! {}
                        }
                    }

                    NumberInput {
                        label: "Volume step",
                        value: settings.read().volume_ctrl_settings.volume_step.to_string(),
                        min: "1",
                        max: "50",
                        onchange: move |v: String| {
                            if let Ok(n) = v.parse::<u8>() {
                                settings.write().volume_ctrl_settings.volume_step = n;
                                auto_save();
                            }
                        },
                    }
                },
                }
            }

            // ── VU Meter & Normalization ──────────────────────────────────────
            SettingsSection {
                title: "Visualization & Normalization",
                icon: "graphic_eq",
                content: rsx! {
                    ToggleRow {
                        label: "Enable Visualization",
                        checked: settings.read().rs_player_settings.vu_meter_enabled,
                        onchange: move |_| {
                            let v = !settings.read().rs_player_settings.vu_meter_enabled;
                            settings.write().rs_player_settings.vu_meter_enabled = v;
                            auto_save_restart();
                        },
                    }
                    div { class: "divider my-2" }
                    ToggleRow {
                        label: "Enable loudness normalization",
                        checked: settings.read().rs_player_settings.loudness_normalization_enabled,
                        onchange: move |_| {
                            let v = !settings.read().rs_player_settings.loudness_normalization_enabled;
                            settings.write().rs_player_settings.loudness_normalization_enabled = v;
                            auto_save_restart();
                        },
                    }
                    if settings.read().rs_player_settings.loudness_normalization_enabled {
                        div { class: "mt-3 space-y-3",
                            // Gains from file tags are used as they are, without the target.
                            if matches!(
                                settings.read().rs_player_settings.loudness_normalization_source,
                                NormalizationSource::Auto | NormalizationSource::Calculated
                            ) {
                                NumberInput {
                                    label: "Target LUFS",
                                    value: settings.read().rs_player_settings.loudness_normalization_target_lufs.to_string(),
                                    min: "-40",
                                    max: "0",
                                    onchange: move |v: String| {
                                        if let Ok(n) = v.parse::<f64>() {
                                            settings.write().rs_player_settings.loudness_normalization_target_lufs = n;
                                            auto_save_restart();
                                        }
                                    },
                                }
                            }
                            div { class: "form-control",
                                label { class: "label",
                                    span { class: "label-text font-medium", "Normalization source" }
                                }
                                select {
                                    class: "select select-bordered select-sm w-full",
                                    onchange: move |e: Event<FormData>| {
                                        let src = match e.value().as_str() {
                                            "FileTagsTrack" => NormalizationSource::FileTagsTrack,
                                            "FileTagsAlbum" => NormalizationSource::FileTagsAlbum,
                                            "Calculated" => NormalizationSource::Calculated,
                                            _ => NormalizationSource::Auto,
                                        };
                                        settings.write().rs_player_settings.loudness_normalization_source = src;
                                        auto_save_restart();
                                    },
                                    {
                                        let current = settings
                                            .read()
                                            .rs_player_settings
                                            .loudness_normalization_source
                                            .clone();
                                        [
                                            ("Auto", NormalizationSource::Auto),
                                            ("FileTagsTrack", NormalizationSource::FileTagsTrack),
                                            ("FileTagsAlbum", NormalizationSource::FileTagsAlbum),
                                            ("Calculated", NormalizationSource::Calculated),
                                        ]
                                            .into_iter()
                                            .map(move |(label, src)| {
                                                rsx! {
                                                    option { value: "{label}", selected: current == src, "{label}" }
                                                }
                                            })
                                    }
                                }
                            }
                        }
                    }
                },
            }

            // ── Multiroom section ─────────────────────────────────────────────
            SettingsSection {
                title: "Multiroom (beta)",
                icon: "speaker_group",
                content: rsx! {
                    ToggleRow {
                        label: "Enable multiroom (synchronized playback)",
                        checked: settings.read().multiroom_settings.enabled,
                        onchange: move |_| {
                            let v = !settings.read().multiroom_settings.enabled;
                            settings.write().multiroom_settings.enabled = v;
                            auto_save_restart();
                        },
                    }
                    if settings.read().multiroom_settings.enabled {
                        div { class: "mt-3 space-y-3",
                            div { class: "form-control",
                                label { class: "label",
                                    span { class: "label-text font-medium", "Room name" }
                                }
                                input {
                                    class: "input input-sm input-bordered w-full",
                                    r#type: "text",
                                    placeholder: "Living room",
                                    value: "{settings.read().multiroom_settings.room_name}",
                                    onchange: move |e: Event<FormData>| {
                                        let name = e.value();
                                        if !name.trim().is_empty() {
                                            settings.write().multiroom_settings.room_name = name.trim().to_string();
                                            auto_save_restart();
                                        }
                                    },
                                }
                            }
                            NumberInput {
                                label: "Sync buffer (ms)",
                                value: settings.read().multiroom_settings.buffer_ms.to_string(),
                                min: "200",
                                max: "2000",
                                onchange: move |v: String| {
                                    if let Ok(n) = v.parse::<u32>() {
                                        settings.write().multiroom_settings.buffer_ms = n.clamp(200, 2000);
                                        auto_save_restart();
                                    }
                                },
                            }
                            NumberInput {
                                label: "Output latency trim (ms)",
                                value: settings.read().multiroom_settings.output_latency_offset_ms.to_string(),
                                min: "-500",
                                max: "500",
                                onchange: move |v: String| {
                                    if let Ok(n) = v.parse::<i32>() {
                                        settings.write().multiroom_settings.output_latency_offset_ms = n.clamp(-500, 500);
                                        auto_save_restart();
                                    }
                                },
                            }
                            p { class: "text-xs opacity-60",
                                "Instances with multiroom enabled discover each other automatically on the local network. Group rooms from the player page. Changes take effect after a restart. Multiroom is in beta. If sync misbehaves on your hardware or network, please report it on GitHub."
                            }
                        }
                    }
                },
            }

            // ── Podcasts section ──────────────────────────────────────────────
            SettingsSection {
                title: "Podcasts",
                icon: "podcasts",
                content: rsx! {
                    div { class: "space-y-3",
                        div { class: "form-control",
                            label { class: "label",
                                span { class: "label-text font-medium", "Search directory" }
                            }
                            select {
                                class: "select select-bordered select-sm w-full",
                                onchange: move |e: Event<FormData>| {
                                    let dir = match e.value().as_str() {
                                        "podcast_index" => PodcastDirectory::PodcastIndex,
                                        "none" => PodcastDirectory::None,
                                        _ => PodcastDirectory::Itunes,
                                    };
                                    settings.write().podcast_settings.directory = dir;
                                    auto_save();
                                },
                                option {
                                    value: "itunes",
                                    selected: settings.read().podcast_settings.directory == PodcastDirectory::Itunes,
                                    "Apple Podcasts (iTunes Search, no account needed)"
                                }
                                option {
                                    value: "podcast_index",
                                    selected: settings.read().podcast_settings.directory == PodcastDirectory::PodcastIndex,
                                    "Podcast Index (needs API key)"
                                }
                                option {
                                    value: "none",
                                    selected: settings.read().podcast_settings.directory == PodcastDirectory::None,
                                    "None (add podcasts by feed URL only)"
                                }
                            }
                        }
                        if settings.read().podcast_settings.directory == PodcastDirectory::PodcastIndex {
                            div { class: "grid grid-cols-1 sm:grid-cols-2 gap-2",
                                div { class: "form-control",
                                    label { class: "label py-0.5",
                                        span { class: "label-text text-sm", "Podcast Index API key" }
                                    }
                                    input {
                                        class: "input input-sm input-bordered w-full",
                                        r#type: "text",
                                        value: "{settings.read().podcast_settings.podcast_index_api_key}",
                                        onchange: move |e: Event<FormData>| {
                                            settings.write().podcast_settings.podcast_index_api_key = e.value().trim().to_string();
                                            auto_save();
                                        },
                                    }
                                }
                                div { class: "form-control",
                                    label { class: "label py-0.5",
                                        span { class: "label-text text-sm", "Podcast Index API secret" }
                                    }
                                    input {
                                        class: "input input-sm input-bordered w-full",
                                        r#type: "password",
                                        value: "{settings.read().podcast_settings.podcast_index_api_secret}",
                                        onchange: move |e: Event<FormData>| {
                                            settings.write().podcast_settings.podcast_index_api_secret = e.value().trim().to_string();
                                            auto_save();
                                        },
                                    }
                                }
                            }
                            p { class: "text-xs opacity-60",
                                "Free keys are issued at api.podcastindex.org. Without a key, searches fall back to Apple Podcasts."
                            }
                        }
                        NumberInput {
                            label: "Refresh feeds every (minutes)",
                            value: settings.read().podcast_settings.refresh_interval_minutes.to_string(),
                            min: "5",
                            max: "1440",
                            onchange: move |v: String| {
                                if let Ok(n) = v.parse::<u32>() {
                                    settings.write().podcast_settings.refresh_interval_minutes = n.clamp(5, 1440);
                                    auto_save();
                                }
                            },
                        }
                        NumberInput {
                            label: "Episodes kept per podcast",
                            value: settings.read().podcast_settings.max_episodes_per_feed.to_string(),
                            min: "10",
                            max: "5000",
                            onchange: move |v: String| {
                                if let Ok(n) = v.parse::<u32>() {
                                    settings.write().podcast_settings.max_episodes_per_feed = n.clamp(10, 5000);
                                    auto_save();
                                }
                            },
                        }
                        NumberInput {
                            label: "Mark played after (% listened)",
                            value: settings.read().podcast_settings.played_threshold_percent.to_string(),
                            min: "50",
                            max: "100",
                            onchange: move |v: String| {
                                if let Ok(n) = v.parse::<u8>() {
                                    settings.write().podcast_settings.played_threshold_percent = n.clamp(50, 100);
                                    auto_save();
                                }
                            },
                        }
                        p { class: "text-xs opacity-60",
                            "Episodes resume where you stopped. Positions are tracked when RSPlayer plays the audio itself, not in browser playback mode."
                        }
                    }
                },
            }

            // ── Scrobbling section ────────────────────────────────────────────
            SettingsSection {
                title: "Scrobbling",
                icon: "history",
                content: rsx! {
                    crate::page::settings_scrobble::ScrobbleSection { settings, ws, saving }
                },
            }

            // ── Plugins (not Android or the demo: no plugins run there) ───────
            if settings.read().install_method != api_models::settings::InstallMethod::Android && !settings.read().demo_mode {
                plugins::PluginsSection { settings, on_save: move |()| auto_save_restart() }
            }

            // ── DSP section ───────────────────────────────────────────────────
            SettingsSection {
                title: "DSP Equalizer",
                icon: "tune",
                content: rsx! {
                    ToggleRow {
                        label: "Enable DSP",
                        checked: settings.read().rs_player_settings.dsp_settings.enabled,
                        onchange: move |_| {
                            let v = !settings.read().rs_player_settings.dsp_settings.enabled;
                            settings.write().rs_player_settings.dsp_settings.enabled = v;
                            auto_save_restart();
                        },
                    }

                    if settings.read().rs_player_settings.dsp_settings.enabled {
                        div { class: "mt-3",
                            // Presets dropdown
                            div { class: "mb-3",
                                label { class: "label text-xs", "Load Preset" }
                                select {
                                    class: "select select-bordered select-sm w-full",
                                    onchange: move |e: Event<FormData>| {
                                        if let Ok(idx) = e.value().parse::<usize>() {
                                            if let Some(preset) = get_dsp_presets().get(idx) {
                                                settings
                                                    .write()
                                                    .rs_player_settings
                                                    .dsp_settings
                                                    .filters
                                                    .clone_from(&preset.filters);
                                                *dsp_dirty.write() = true;
                                            }
                                        }
                                    },
                                    option { value: "", "Select a preset..." }
                                    {
                                        get_dsp_presets()
                                            .iter()
                                            .enumerate()
                                            .map(|(i, preset)| {
                                                rsx! {
                                                    option { value: "{i}", "{preset.name}" }
                                                }
                                            })
                                    }
                                }
                            }

                            // Filter list
                            {
                                settings
                                    .read()
                                    .rs_player_settings
                                    .dsp_settings
                                    .filters
                                    .iter()
                                    .cloned()
                                    .enumerate()
                                    .map(|(i, fc)| {
                                        let ft = filter_type_of(&fc.filter);
                                        rsx! {
                                            div { class: "border border-base-300 rounded p-2 mb-2",
                                                div { class: "flex items-center gap-2 mb-2",
                                                    select {
                                                        class: "select select-bordered select-xs flex-1",
                                                        onchange: move |e: Event<FormData>| {
                                                            let new_ft = DspFilterType::iter()
                                                                .find(|t| t.label() == e.value())
                                                                .unwrap_or(DspFilterType::Peaking);
                                                            if let Some(fc) = settings
                                                                .write()
                                                                .rs_player_settings
                                                                .dsp_settings
                                                                .filters
                                                                .get_mut(i)
                                                            {
                                                                fc.filter = new_ft.default_filter();
                                                            }
                                                            *dsp_dirty.write() = true;
                                                        },
                                                        {
                                                            DspFilterType::iter()
                                                                .map(move |t| {
                                                                    rsx! {
                                                                        option { value: "{t.label()}", selected: t == ft, "{t.label()}" }
                                                                    }
                                                                })
                                                        }
                                                    }
                                                    button {
                                                        class: "btn btn-ghost btn-xs text-error",
                                                        onclick: move |_| {
                                                            settings.write().rs_player_settings.dsp_settings.filters.remove(i);
                                                            *dsp_dirty.write() = true;
                                                        },
                                                        i { class: "material-icons text-sm", "delete" }
                                                    }
                                                }
                                                DspFilterFields {
                                                    filter: fc.filter,
                                                    index: i,
                                                    settings,
                                                    dsp_dirty,
                                                }
                                            }
                                        }
                                    })
                            }

                            // Add filter / clear / apply buttons
                            div { class: "flex gap-2 mt-2 flex-wrap",
                                button {
                                    class: "btn btn-sm btn-ghost",
                                    onclick: move |_| {
                                        settings
                                            .write()
                                            .rs_player_settings
                                            .dsp_settings
                                            .filters
                                            .push(FilterConfig {
                                                filter: DspFilter::Peaking {
                                                    freq: 1000.0,
                                                    gain: 0.0,
                                                    q: 0.707,
                                                },
                                                channels: vec![],
                                            });
                                        *dsp_dirty.write() = true;
                                    },
                                    i { class: "material-icons text-sm mr-1", "add" }
                                    "Add filter"
                                }
                                if !settings.read().rs_player_settings.dsp_settings.filters.is_empty() {
                                    button {
                                        class: "btn btn-sm btn-ghost text-error",
                                        onclick: move |_| *confirm.write() = Some(ConfirmAction::ClearDspFilters),
                                        i { class: "material-icons text-sm mr-1", "clear_all" }
                                        "Clear all"
                                    }
                                }
                                if dsp_dirty() {
                                    button {
                                        class: "btn btn-sm btn-primary",
                                        onclick: move |_| {
                                            let dsp = settings.read().rs_player_settings.dsp_settings.clone();
                                            ws_send(
                                                &ws,
                                                &UserCommand::UpdateDsp(dsp),
                                            );
                                            *dsp_dirty.write() = false;
                                            auto_save();
                                        },
                                        i { class: "material-icons text-sm mr-1", "check" }
                                        "Apply DSP"
                                    }
                                }
                            }
                        }
                    }
                },
            }

            // ── Music Library section ─────────────────────────────────────────
            SettingsSection {
                title: "Music Library",
                icon: "library_music",
                // Visible while collapsed: the last scan left songs out.
                warning: state.metadata_scan_msg.read().as_ref().is_some_and(|s| !s.complete),
                content: rsx! {
                    MusicLibraryContent {
                        settings,
                        confirm,
                        ws,
                        saving,
                    }
                },
            }

            // ── USB ───────────────────────────────────────────────────────────
            if !settings.read().desktop_mode && !settings.read().demo_mode {
            SettingsSection {
                title: "RSPlayer firmware control channel",
                icon: "usb",
                content: rsx! {
                    ToggleRow {
                        label: "Enable USB command channel",
                        checked: settings.read().usb_settings.enabled,
                        onchange: move |_| {
                            let v = !settings.read().usb_settings.enabled;
                            settings.write().usb_settings.enabled = v;
                            auto_save_restart();
                        },
                    }
                    if settings.read().usb_settings.enabled {
                        div { class: "flex flex-wrap gap-2 mt-3",
                            button {
                                class: "btn btn-sm btn-error w-fit",
                                onclick: move |_| ws_system(&ws, SystemRequest::SetFirmwarePower(false)),
                                i { class: "material-icons text-sm mr-1", "power_off" }
                                "Power Off"
                            }
                            button {
                                class: "btn btn-sm btn-success w-fit",
                                onclick: move |_| ws_system(&ws, SystemRequest::SetFirmwarePower(true)),
                                i { class: "material-icons text-sm mr-1", "power" }
                                "Power On"
                            }
                        }
                    }
                },
            }
            } // desktop_mode gate

            // ── Restart pending banner ────────────────────────────────────────
            if pending_restart() {
                div { class: "alert alert-warning shadow-sm",
                    i { class: "material-icons text-lg", "restart_alt" }
                    span { "Some changes require a player restart to take effect." }
                    button {
                        class: "btn btn-sm btn-warning ml-auto",
                        onclick: move |_| *confirm.write() = Some(ConfirmAction::RestartPlayer),
                        "Restart now"
                    }
                }
            }

            // ── Sleep timer: extra steps when it ends (same rules as the buttons) ──
            if settings.read().system_power_available() {
                SettingsSection {
                    title: "Sleep timer",
                    icon: "bedtime",
                    content: rsx! {
                        p { class: "text-sm text-base-content/60 mb-1", "When the timer ends, playback is paused. Also:" }
                        if settings.read().firmware_power_available() {
                            ToggleRow {
                                label: "Power off (firmware control channel)",
                                checked: settings.read().sleep_timer_settings.firmware_power_off,
                                onchange: move |_| {
                                    let v = !settings.read().sleep_timer_settings.firmware_power_off;
                                    settings.write().sleep_timer_settings.firmware_power_off = v;
                                    auto_save();
                                },
                            }
                        }
                        ToggleRow {
                            label: "Shut down the system",
                            checked: settings.read().sleep_timer_settings.shutdown_system,
                            onchange: move |_| {
                                let v = !settings.read().sleep_timer_settings.shutdown_system;
                                settings.write().sleep_timer_settings.shutdown_system = v;
                                auto_save();
                            },
                        }
                    },
                }
            }

            // ── System ────────────────────────────────────────────────────────
            if !settings.read().desktop_mode && !settings.read().demo_mode {
                SettingsSection {
                    title: "System",
                    icon: "settings_power",
                    content: rsx! {
                        div { class: "flex flex-wrap gap-2",
                            button {
                                class: "btn btn-sm btn-warning w-fit",
                                onclick: move |_| *confirm.write() = Some(ConfirmAction::RestartPlayer),
                                i { class: "material-icons text-sm mr-1", "restart_alt" }
                                "Restart RSPlayer"
                            }
                            button {
                                class: "btn btn-sm btn-warning w-fit",
                                onclick: move |_| *confirm.write() = Some(ConfirmAction::RestartSystem),
                                i { class: "material-icons text-sm mr-1", "power_settings_new" }
                                "Restart system"
                            }
                            button {
                                class: "btn btn-sm btn-error w-fit",
                                onclick: move |_| *confirm.write() = Some(ConfirmAction::ShutdownSystem),
                                i { class: "material-icons text-sm mr-1", "power_off" }
                                "Shutdown"
                            }
                        }
                    },
                }
            }

            div { class: "flex flex-wrap items-center gap-2 mt-2 px-1",
                p { class: "text-xs text-base-content/40", "Version: {settings.read().version}" }
                if let Some(latest) = state.update_available.read().clone() {
                    a {
                        class: "badge badge-info badge-sm gap-1",
                        href: crate::update::RELEASES_PAGE,
                        target: "_blank",
                        rel: "noopener",
                        i { class: "material-icons text-xs", "system_update" }
                        "{latest} available"
                    }
                    if let Some(cmd) = crate::update::update_command(settings.read().install_method) {
                        div { class: "flex items-center gap-1",
                            code { class: "text-xs bg-base-200 rounded px-1.5 py-0.5 select-all", "{cmd}" }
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
            }
            if let Some(url) = settings.read().remote_access_url.clone() {
                div { class: "flex items-center gap-2 mt-1 px-1",
                    p { class: "text-xs text-base-content/40",
                        "Open on another device (phone, tablet, browser): "
                        span { class: "font-mono select-all", "{url}" }
                    }
                    button {
                        class: "btn btn-xs btn-ghost",
                        title: "Copy URL",
                        onclick: move |_| {
                            let _ = js_sys::eval(&format!(
                                "navigator.clipboard.writeText('{url}')"
                            ));
                        },
                        i { class: "material-icons text-sm", "content_copy" }
                    }
                }
            }

        }

        // ── Confirm dialog ────────────────────────────────────────────────────
        if confirm.read().is_some() {
            div { class: "modal modal-open",
                div { class: "modal-box",
                    h3 { class: "font-bold text-lg", "Confirm" }
                    p { class: "py-4",
                        match confirm.read().as_ref() {
                            Some(ConfirmAction::FullRescan) => {
                                "Perform a full rescan of the music library? This may take a while."
                            }
                            Some(ConfirmAction::RestartPlayer) if settings.read().desktop_mode => {
                                "Restart RSPlayer? The app will close and will NOT restart automatically. You need to start it again yourself."
                            }
                            Some(ConfirmAction::RestartPlayer) => "Restart RSPlayer service?",
                            Some(ConfirmAction::RestartSystem) => "Restart the system?",
                            Some(ConfirmAction::ShutdownSystem) => "Shut down the system?",
                            Some(ConfirmAction::RemoveMusicDirectory(_)) => "Remove this music directory?",
                            Some(ConfirmAction::RemoveNetworkMount(_)) => "Remove this network mount?",
                            Some(ConfirmAction::ClearDspFilters) => "Remove all DSP filters?",
                            None => "",
                        }
                    }
                    div { class: "modal-action",
                        button {
                            class: "btn btn-sm",
                            onclick: move |_| *confirm.write() = None,
                            "Cancel"
                        }
                        button {
                            class: "btn btn-sm btn-error",
                            onclick: move |_| do_confirm(),
                            "Confirm"
                        }
                    }
                }
            }
        }
    }
}

// ─── Music Library component ──────────────────────────────────────────────────
// Owns its own signal subscriptions so that add/remove immediately re-renders this
// component without waiting for the parent to propagate new content props.

#[component]
fn MusicLibraryContent(
    settings: Signal<Settings>,
    confirm: Signal<Option<ConfirmAction>>,
    ws: Signal<Option<WebSocket>>,
    saving: Signal<bool>,
) -> Element {
    let state = use_context::<AppState>();

    let mut mf_name = use_signal(String::new);
    let mut mf_type = use_signal(|| NetworkMountType::Nfs);
    let mut mf_server = use_signal(String::new);
    let mut mf_share = use_signal(String::new);
    let mut mf_username = use_signal(String::new);
    let mut mf_password = use_signal(String::new);
    let mut mf_domain = use_signal(String::new);
    let mut network_mounts_open = use_signal(|| false);
    let mut new_dir = use_signal(String::new);
    let mut picker_open = use_signal(|| false);

    let mount_statuses = state.mount_statuses.read().clone();
    let music_dir_statuses = state.music_dir_statuses.read().clone();
    let external_mounts = state.external_mounts.read().clone();

    // Re-fetch settings whenever the detected external mounts change — the
    // backend broadcasts ExternalMountsEvent after persisting a saved mount,
    // so the managed mounts and music directory lists above update without
    // a page refresh.
    let external_mounts_signal = state.external_mounts;
    use_effect(move || {
        let _ = external_mounts_signal.read();
        spawn(async move {
            let mut settings = settings;
            if let Ok(resp) = Request::get(API_SETTINGS_PATH).send().await {
                if let Ok(s) = resp.json::<Settings>().await {
                    *settings.write() = s;
                }
            }
        });
    });

    let mut auto_save = move || {
        *saving.write() = true;
        let s = settings.read().clone();
        spawn(async move {
            let _ = Request::post(API_SETTINGS_PATH).json(&s).expect("serialize settings").send().await;
            *saving.write() = false;
        });
    };

    // Add a music directory once, from the text field or the folder picker.
    let mut add_dir = move |dir: String| {
        let dir = dir.trim().to_string();
        if dir.is_empty() || settings.read().metadata_settings.music_directories.contains(&dir) {
            return;
        }
        settings.write().metadata_settings.music_directories.push(dir);
        auto_save();
    };

    rsx! {
        // Existing network mounts with status badge
        if settings.read().network_mounts_available {
            {
                let mounts = settings.read().network_storage_settings.mounts.clone();
                mounts
                    .into_iter()
                    .map(|m| {
                    let name = m.name.clone();
                    let name2 = m.name.clone();
                    let name3 = m.name.clone();
                    let status = mount_statuses.iter().find(|s| s.name == m.name).cloned();
                    let mount_point = m
                        .mount_point
                        .clone()
                        .unwrap_or_else(|| format!("/mnt/rsplayer/{}", m.name));
                    let type_label = match m.mount_type {
                        NetworkMountType::Smb => "SMB",
                        NetworkMountType::Nfs => "NFS",
                    };
                    let source = match m.mount_type {
                        NetworkMountType::Smb => format!("//{}/{}", m.server, m.share),
                        NetworkMountType::Nfs => format!("{}:{}", m.server, m.share),
                    };
                    let is_mounted = status.as_ref().is_some_and(|s| s.is_mounted);
                    let (status_label, status_class) = match status.as_ref() {
                        Some(s) if s.readable && s.writable => {
                            ("Read / Write", "badge-success")
                        }
                        Some(s) if s.readable => ("Read only", "badge-warning"),
                        Some(s) if s.is_mounted => ("Not accessible", "badge-error"),
                        Some(_) => ("Not mounted", "badge-error"),
                        None => ("Unknown", "badge-ghost"),
                    };
                    rsx! {
                        div { class: "flex items-center gap-2 py-1.5 border-b border-base-300",
                            span { class: "badge badge-sm {status_class} shrink-0", "{status_label}" }
                            div { class: "flex-1 min-w-0",
                                p { class: "text-sm font-medium truncate", "{m.name} ({type_label})" }
                                p { class: "text-xs text-base-content/50 truncate", "{source} → {mount_point}" }
                            }
                            if is_mounted {
                                button {
                                    class: "btn btn-warning btn-xs",
                                    onclick: move |_| ws_send(&ws, &UserCommand::Storage(StorageCommand::Unmount(name.clone()))),
                                    "Unmount"
                                }
                            } else {
                                button {
                                    class: "btn btn-success btn-xs",
                                    onclick: move |_| {
                                        let cfg = NetworkMountConfig {
                                            name: name2.clone(),
                                            mount_type: m.mount_type.clone(),
                                            server: m.server.clone(),
                                            share: m.share.clone(),
                                            username: m.username.clone(),
                                            password: m.password.clone(),
                                            domain: m.domain.clone(),
                                            mount_point: m.mount_point.clone(),
                                        };
                                        ws_send(&ws, &UserCommand::Storage(StorageCommand::Mount(cfg)));
                                    },
                                    "Mount"
                                }
                            }
                            button {
                                class: "btn btn-ghost btn-xs text-error",
                                onclick: move |_| *confirm.write() = Some(ConfirmAction::RemoveNetworkMount(name3.clone())),
                                i { class: "material-icons text-sm", "delete" }
                            }
                        }
                    }
                })
            }
        }

        // Local directories (excluding network mount points) with status badge
        {
            let mount_points: Vec<String> = settings
                .read()
                .network_storage_settings
                .mounts
                .iter()
                .map(|m| {
                    m
                        .mount_point
                        .clone()
                        .unwrap_or_else(|| format!("/mnt/rsplayer/{}", m.name))
                })
                .collect();
            settings
                .read()
                .metadata_settings
                .effective_directories()
                .into_iter()
                .enumerate()
                .filter(move |(_, dir)| !mount_points.contains(dir))
                .map(|(i, dir)| {
                    let dir_status = music_dir_statuses
                        .iter()
                        .find(|s| s.path == dir)
                        .cloned();
                    let (status_label, status_class) = match dir_status.as_ref() {
                        Some(s) if s.readable && s.writable => {
                            ("Read / Write", "badge-success")
                        }
                        Some(s) if s.readable => ("Read only", "badge-warning"),
                        Some(_) => ("Not accessible", "badge-error"),
                        None => ("Unknown", "badge-ghost"),
                    };
                    rsx! {
                        div { class: "flex items-center gap-2 py-1.5 border-b border-base-300",
                            span { class: "badge badge-sm {status_class} shrink-0", "{status_label}" }
                            div { class: "flex-1 min-w-0",
                                p { class: "text-sm font-medium truncate", "{dir}" }
                                p { class: "text-xs text-base-content/50", "Local directory" }
                            }
                            button {
                                class: "btn btn-ghost btn-xs text-error",
                                onclick: move |_| *confirm.write() = Some(ConfirmAction::RemoveMusicDirectory(i)),
                                i { class: "material-icons text-sm", "delete" }
                            }
                        }
                    }
                })
        }

        // Add Local Directory: browse the server's folders, or type a path
        div { class: "mt-3 p-3 bg-base-200 rounded",
            p { class: "text-sm font-medium mb-2", "Add Local Directory" }
            button {
                class: "btn btn-sm btn-primary w-full sm:w-auto mb-2",
                onclick: move |_| picker_open.set(true),
                i { class: "material-icons text-sm", "folder_open" }
                "Browse folders…"
            }
            div { class: "flex gap-2",
                input {
                    class: "input input-sm input-bordered flex-1 min-w-0",
                    r#type: "text",
                    placeholder: "or type a path, e.g. /path/to/music",
                    oninput: move |e| new_dir.set(e.value()),
                    value: "{new_dir}",
                }
                button {
                    class: "btn btn-sm",
                    onclick: move |_| {
                        add_dir(new_dir());
                        new_dir.set(String::new());
                    },
                    "Add"
                }
            }
        }
        if picker_open() {
            DirPicker {
                ws,
                on_select: move |dir: String| {
                    add_dir(dir);
                    picker_open.set(false);
                },
                on_close: move |_| picker_open.set(false),
            }
        }

        RemoteLibrariesSection { settings, ws, saving }

        // Collapsible Network Mounts subsection
        if settings.read().network_mounts_available {
            div { class: "mt-3",
            div {
                class: "flex items-center justify-between cursor-pointer select-none py-2 border-b border-base-300",
                onclick: move |_| {
                    let v = !*network_mounts_open.read();
                    *network_mounts_open.write() = v;
                },
                span { class: "text-sm font-medium", "Network Mounts" }
                i {
                    class: "material-icons text-sm transition-transform",
                    style: if *network_mounts_open.read() { "transform: rotate(180deg)" } else { "" },
                    "expand_more"
                }
            }
            if *network_mounts_open.read() {
                div { class: "mt-3 space-y-2",
                    p { class: "text-sm font-medium", "Add Network Mount" }
                    div { class: "flex flex-wrap gap-2",
                        div { class: "flex flex-col gap-1",
                            label { class: "text-xs text-base-content/60", "Type" }
                            select {
                                class: "select select-bordered select-sm",
                                onchange: move |e: Event<FormData>| {
                                    *mf_type.write() = match e.value().as_str() {
                                        "Nfs" => NetworkMountType::Nfs,
                                        _ => NetworkMountType::Smb,
                                    };
                                },
                                option {
                                    value: "Nfs",
                                    selected: *mf_type.read() == NetworkMountType::Nfs,
                                    "NFS"
                                }
                                option {
                                    value: "Smb",
                                    selected: *mf_type.read() == NetworkMountType::Smb,
                                    "SMB/CIFS"
                                }
                            }
                        }
                        div { class: "flex flex-col gap-1",
                            label { class: "text-xs text-base-content/60", "Server *" }
                            input {
                                class: "input input-sm input-bordered",
                                placeholder: "192.168.1.100",
                                value: "{mf_server}",
                                oninput: move |e| mf_server.set(e.value()),
                            }
                        }
                        div { class: "flex flex-col gap-1",
                            label { class: "text-xs text-base-content/60", "Share (remote dir) *" }
                            input {
                                class: "input input-sm input-bordered",
                                placeholder: "music",
                                value: "{mf_share}",
                                oninput: move |e| mf_share.set(e.value()),
                            }
                        }
                        div { class: "flex flex-col gap-1",
                            label { class: "text-xs text-base-content/60", "Name - local dir (optional)" }
                            input {
                                class: "input input-sm input-bordered",
                                placeholder: "auto from share",
                                value: "{mf_name}",
                                oninput: move |e| mf_name.set(e.value()),
                            }
                        }

                    }
                    if *mf_type.read() == NetworkMountType::Smb {
                        div { class: "flex flex-wrap gap-2",
                            div { class: "flex flex-col gap-1",
                                label { class: "text-xs text-base-content/60", "Username (optional)" }
                                input {
                                    class: "input input-sm input-bordered",
                                    placeholder: "guest",
                                    value: "{mf_username}",
                                    oninput: move |e| mf_username.set(e.value()),
                                }
                            }
                            div { class: "flex flex-col gap-1",
                                label { class: "text-xs text-base-content/60", "Password (optional)" }
                                input {
                                    class: "input input-sm input-bordered",
                                    r#type: "password",
                                    value: "{mf_password}",
                                    oninput: move |e| mf_password.set(e.value()),
                                }
                            }
                            div { class: "flex flex-col gap-1",
                                label { class: "text-xs text-base-content/60", "Domain (optional)" }
                                input {
                                    class: "input input-sm input-bordered",
                                    placeholder: "WORKGROUP",
                                    value: "{mf_domain}",
                                    oninput: move |e| mf_domain.set(e.value()),
                                }
                            }
                        }
                    }
                    button {
                        class: "btn btn-sm btn-primary",
                        onclick: move |_| {
                            let name = {
                                let n = mf_name();
                                let raw = if n.is_empty() { mf_share() } else { n };
                                raw.replace('/', "_")
                            };
                            let cfg = NetworkMountConfig {
                                name: name.clone(),
                                mount_type: mf_type.read().clone(),
                                server: mf_server(),
                                share: mf_share(),
                                username: if mf_username().is_empty() { None } else { Some(mf_username()) },
                                password: if mf_password().is_empty() { None } else { Some(mf_password()) },
                                domain: if mf_domain().is_empty() { None } else { Some(mf_domain()) },
                                mount_point: None,
                            };
                            let mount_point = format!("/mnt/rsplayer/{name}");
                            {
                                let mut s = settings.write();
                                s.network_storage_settings.mounts.push(cfg.clone());
                                if !s.metadata_settings.music_directories.contains(&mount_point) {
                                    s.metadata_settings.music_directories.push(mount_point);
                                }
                            }
                            ws_send(&ws, &UserCommand::Storage(StorageCommand::Mount(cfg)));
                            auto_save();
                            mf_name.set(String::new());
                            mf_server.set(String::new());
                            mf_share.set(String::new());
                            mf_username.set(String::new());
                            mf_password.set(String::new());
                            mf_domain.set(String::new());
                        },
                        "Mount"
                    }
                    div { class: "alert alert-info py-2 text-xs",
                        i { class: "material-icons text-sm mr-1", "info" }
                        span {
                            "Mounts are created under /mnt/rsplayer/<name> and automatically added as music directories."
                        }
                    }
                }
            }
        }
        }

        // Detected external network mounts
        if settings.read().network_mounts_available && !external_mounts.is_empty() {
            div { class: "mt-3 p-3 rounded border border-info bg-info/10",
                p { class: "text-sm font-medium mb-1", "Detected External Network Mounts" }
                p { class: "text-xs text-base-content/60 mb-3",
                    "These network mounts were found on the system but are not managed by rsplayer. Click Save to add them as music sources."
                }
                {
                    external_mounts
                        .iter()
                        .map(|em| {
                            let mp = em.mount_point.clone();
                            let (status_label, status_class) = match (em.readable, em.writable) {
                                (true, true) => ("Read / Write", "badge-success"),
                                (true, false) => ("Read only", "badge-warning"),
                                _ => ("Not accessible", "badge-error"),
                            };
                            rsx! {
                                div { class: "flex items-center gap-2 py-1",
                                    span { class: "badge badge-sm {status_class} shrink-0", "{status_label}" }
                                    div { class: "flex-1 min-w-0",
                                        p { class: "text-sm font-medium truncate", "{em.source}" }
                                        p { class: "text-xs text-base-content/50 truncate", "{em.mount_point}" }
                                    }
                                    button {
                                        class: "btn btn-sm btn-primary",
                                        onclick: move |_| ws_send(
                                            &ws,
                                            &UserCommand::Storage(StorageCommand::SaveExternalMount(mp.clone())),
                                        ),
                                        "Save"
                                    }
                                }
                            }
                        })
                }
            }
        }

        ToggleRow {
            label: "Follow symlinks",
            checked: settings.read().metadata_settings.follow_links,
            onchange: move |_| {
                let v = !settings.read().metadata_settings.follow_links;
                settings.write().metadata_settings.follow_links = v;
                auto_save();
            },
        }

        // Scan status: progress while a scan runs, else the last summary.
        {
            let progress = state.scan_progress.read().clone();
            let summary = state.metadata_scan_msg.read().clone();
            match (progress, summary) {
                (Some(progress), _) => {
                    let (label, percent) = crate::scan_status_label(&progress);
                    rsx! {
                        div { class: "mt-3 p-3 bg-base-200 rounded space-y-1",
                            div { class: "flex items-center gap-2 text-sm",
                                span { class: "loading loading-spinner loading-xs shrink-0" }
                                span { class: "font-medium", "{label}" }
                            }
                            if let Some(percent) = percent {
                                progress { class: "progress progress-primary w-full", value: "{percent}", max: "100" }
                            } else {
                                progress { class: "progress progress-primary w-full" }
                            }
                            p { class: "text-xs text-base-content/60 truncate", "{progress.current}" }
                        }
                    }
                }
                (None, Some(summary)) if summary.complete => rsx! {
                    // Wraps: it may name unreadable files.
                    p { class: "text-xs text-base-content/60 mt-2 break-words", "Last update: {summary.text}" }
                },
                (None, Some(summary)) => rsx! {
                    div { class: "alert alert-warning mt-3 py-2 text-sm", role: "status",
                        i { class: "material-icons", aria_hidden: "true", "warning" }
                        div {
                            p { "Last update: {summary.text}" }
                            p { class: "text-xs opacity-80",
                                "Some songs may be missing. Run Update library again to read them."
                            }
                        }
                    }
                },
                (None, None) => rsx! {},
            }
        }

        div { class: "flex gap-2 mt-3 justify-end",
            button {
                class: "btn btn-sm",
                disabled: state.scan_progress.read().is_some(),
                onclick: move |_| {
                    ws_send(
                        &ws,
                        &UserCommand::Metadata(MetadataCommand::RescanMetadata(String::new(), false)),
                    );
                },
                if state.scan_progress.read().is_some() { "Updating…" } else { "Update library" }
            }
            button {
                class: "btn btn-sm btn-warning",
                disabled: state.scan_progress.read().is_some(),
                onclick: move |_| *confirm.write() = Some(ConfirmAction::FullRescan),
                "Full rescan"
            }
        }
    }
}

/// Libraries on S3-compatible storage (a NAS behind `rclone serve s3`, B2,
/// R2, MinIO…), read over the network without mounting anything.
#[component]
fn RemoteLibrariesSection(settings: Signal<Settings>, ws: Signal<Option<WebSocket>>, saving: Signal<bool>) -> Element {
    let mut open = use_signal(|| false);
    let mut advanced_open = use_signal(|| false);
    let name = use_signal(String::new);
    let url = use_signal(String::new);
    let region = use_signal(String::new);
    let access_key = use_signal(String::new);
    let secret_key = use_signal(String::new);

    let mut auto_save = move || {
        *saving.write() = true;
        let s = settings.read().clone();
        spawn(async move {
            let _ = Request::post(API_SETTINGS_PATH).json(&s).expect("serialize settings").send().await;
            *saving.write() = false;
        });
    };

    // Everything but the keys comes from the URL; an explicit region (Advanced)
    // overrides the one derived from the host, empty means detect on connect.
    let parsed = use_memo(move || {
        if url().trim().is_empty() {
            return None;
        }
        Some(RemoteLibraryKind::from_url(&url(), &access_key(), &secret_key()).map(|mut kind| {
            let RemoteLibraryKind::S3 { region: r, .. } = &mut kind;
            if !region().trim().is_empty() {
                *r = region().trim().to_string();
            }
            kind
        }))
    });
    let form_library = move || {
        let kind = parsed().and_then(Result::ok)?;
        let name = if name().trim().is_empty() { kind.default_name() } else { name().trim().to_string() };
        let existing: Vec<String> = settings.read().metadata_settings.remote_libraries.iter().map(|l| l.id.clone()).collect();
        Some(RemoteLibrary {
            id: unique_library_id(&name, &existing),
            name,
            enabled: true,
            kind,
        })
    };
    let form_valid = matches!(parsed(), Some(Ok(_)));
    let url_error = parsed().and_then(Result::err);
    let libraries = settings.read().metadata_settings.remote_libraries.clone();

    rsx! {
        div { class: "mt-3",
            div {
                class: "flex items-center justify-between cursor-pointer select-none py-2 border-b border-base-300",
                onclick: move |_| open.set(!open()),
                span { class: "text-sm font-medium", "Remote Libraries (S3)" }
                i {
                    class: "material-icons text-sm transition-transform",
                    style: if open() { "transform: rotate(180deg)" } else { "" },
                    "expand_more"
                }
            }
            for (i , lib) in libraries.into_iter().enumerate() {
                {
                    let location = lib.kind.url();
                    let test_lib = lib.clone();
                    rsx! {
                        div { class: "flex items-center gap-2 py-1.5 border-b border-base-300",
                            input {
                                r#type: "checkbox",
                                class: "toggle toggle-sm toggle-primary shrink-0",
                                title: "Enabled",
                                checked: lib.enabled,
                                onclick: move |_| {
                                    let enabled = !settings.read().metadata_settings.remote_libraries[i].enabled;
                                    settings.write().metadata_settings.remote_libraries[i].enabled = enabled;
                                    auto_save();
                                },
                            }
                            div { class: "flex-1 min-w-0",
                                p { class: "text-sm font-medium truncate", "{lib.name}" }
                                p { class: "text-xs text-base-content/50 truncate", "{location}" }
                            }
                            button {
                                class: "btn btn-ghost btn-xs",
                                title: "Test connection",
                                onclick: move |_| ws_send(&ws, &UserCommand::Storage(StorageCommand::TestRemoteLibrary(test_lib.clone()))),
                                i { class: "material-icons text-sm", "network_check" }
                            }
                            button {
                                class: "btn btn-ghost btn-xs text-error",
                                title: "Remove (its songs leave the library on the next update)",
                                onclick: move |_| {
                                    settings.write().metadata_settings.remote_libraries.remove(i);
                                    auto_save();
                                },
                                i { class: "material-icons text-sm", "delete" }
                            }
                        }
                    }
                }
            }
            if open() {
                div { class: "mt-3 p-3 bg-base-200 rounded space-y-2",
                    p { class: "text-sm font-medium", "Add Remote Library" }
                    p { class: "text-xs text-base-content/60", "Any S3-compatible storage." }
                    div { class: "flex flex-col gap-1",
                        label { class: "text-xs text-base-content/60", "URL *" }
                        input {
                            class: if url_error.is_some() { "input input-sm input-bordered input-error w-full" } else { "input input-sm input-bordered w-full" },
                            r#type: "text",
                            placeholder: "https://host/bucket/folder  or  s3://bucket/folder",
                            value: "{url}",
                            oninput: move |e| { let mut url = url; url.set(e.value()); },
                        }
                        if let Some(err) = &url_error {
                            p { class: "text-xs text-error", "{err}" }
                        } else {
                            p { class: "text-xs text-base-content/50",
                                "Bucket first in the path; s3:// means a bucket on AWS."
                            }
                        }
                    }
                    div { class: "flex flex-wrap gap-2",
                        TextField { label: "Access key", placeholder: "", value: access_key, password: false }
                        TextField { label: "Secret key", placeholder: "", value: secret_key, password: true }
                        TextField { label: "Name", placeholder: "auto from URL", value: name, password: false }
                    }
                    div {
                        class: "flex items-center gap-1 text-xs text-base-content/60 cursor-pointer select-none",
                        onclick: move |_| advanced_open.set(!advanced_open()),
                        i {
                            class: "material-icons text-sm transition-transform",
                            style: if advanced_open() { "transform: rotate(90deg)" } else { "" },
                            "chevron_right"
                        }
                        "Advanced"
                    }
                    if advanced_open() {
                        div { class: "flex flex-wrap gap-2",
                            TextField { label: "Region", placeholder: "auto", value: region, password: false }
                        }
                    }
                    div { class: "flex gap-2 justify-end",
                        button {
                            class: "btn btn-sm",
                            disabled: !form_valid,
                            onclick: move |_| {
                                if let Some(library) = form_library() {
                                    ws_send(&ws, &UserCommand::Storage(StorageCommand::TestRemoteLibrary(library)));
                                }
                            },
                            "Test connection"
                        }
                        button {
                            class: "btn btn-sm btn-primary",
                            disabled: !form_valid,
                            onclick: move |_| {
                                let Some(library) = form_library() else { return };
                                settings.write().metadata_settings.remote_libraries.push(library);
                                auto_save();
                                for mut field in [name, url, region, access_key, secret_key] {
                                    field.set(String::new());
                                }
                            },
                            "Add"
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn TextField(label: &'static str, placeholder: &'static str, value: Signal<String>, password: bool) -> Element {
    let mut value = value;
    rsx! {
        div { class: "flex flex-col gap-1",
            label { class: "text-xs text-base-content/60", "{label}" }
            input {
                class: "input input-sm input-bordered",
                r#type: if password { "password" } else { "text" },
                placeholder,
                value: "{value}",
                oninput: move |e| value.set(e.value()),
            }
        }
    }
}

/// Stable id for a new remote library: the slugged name, made unique. It
/// becomes part of every song key of the library, so it never changes.
fn unique_library_id(name: &str, existing: &[String]) -> String {
    let slug: String = name
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let base = if slug.is_empty() { "remote".to_string() } else { slug };
    let mut id = base.clone();
    let mut n = 1;
    while existing.contains(&id) {
        n += 1;
        id = format!("{base}-{n}");
    }
    id
}

// ─── Sub-components ───────────────────────────────────────────────────────────

#[component]
fn SettingsSection(
    title: &'static str,
    icon: &'static str,
    content: Element,
    /// Shows a warning icon in the header.
    #[props(default)]
    warning: bool,
) -> Element {
    let mut open = use_signal(|| false);
    rsx! {
        div { class: "border border-base-300 rounded-lg overflow-hidden",
            button {
                class: "w-full flex items-center gap-3 px-4 py-3 text-left bg-base-200 hover:bg-base-300 transition-colors",
                onclick: move |_| open.toggle(),
                i { class: "material-icons text-base text-primary", "{icon}" }
                span { class: "flex-1 font-medium", "{title}" }
                if warning {
                    i { class: "material-icons text-base text-warning", title: "Needs attention", "warning" }
                }
                i { class: if open() { "material-icons text-base transition-transform rotate-180" } else { "material-icons text-base transition-transform" },
                    "expand_more"
                }
            }
            if open() {
                div { class: "px-4 py-3", {content} }
            }
        }
    }
}

/// Other settings controls (Appearance) save a copy of the global settings;
/// keep its desktop section current so they don't revert these toggles.
fn sync_desktop_settings(mut global: Signal<Option<Settings>>, desktop: &api_models::settings::DesktopSettings) {
    if let Some(s) = global.write().as_mut() {
        s.desktop_settings = desktop.clone();
    }
}

#[component]
fn ToggleRow(label: &'static str, checked: bool, onchange: EventHandler<MouseEvent>) -> Element {
    rsx! {
        div { class: "flex items-center justify-between py-1.5",
            span { class: "text-sm", "{label}" }
            input {
                r#type: "checkbox",
                class: "toggle toggle-sm toggle-primary",
                checked,
                onclick: move |e| onchange.call(e),
            }
        }
    }
}

#[component]
fn NumberInput(label: &'static str, value: String, min: &'static str, max: &'static str, onchange: EventHandler<String>) -> Element {
    rsx! {
        div { class: "form-control mb-2",
            label { class: "label py-0.5",
                span { class: "label-text text-sm", "{label}" }
            }
            input {
                r#type: "number",
                class: "input input-sm input-bordered w-full",
                value,
                min,
                max,
                onchange: move |e| onchange.call(e.value()),
            }
        }
    }
}

#[component]
fn DspFilterFields(filter: DspFilter, index: usize, mut settings: Signal<Settings>, mut dsp_dirty: Signal<bool>) -> Element {
    let mut update = move |field: &'static str, val: String| {
        if let Ok(v) = val.parse::<f64>() {
            if let Some(fc) = settings.write().rs_player_settings.dsp_settings.filters.get_mut(index) {
                match (&mut fc.filter, field) {
                    (
                        DspFilter::Peaking { freq, .. }
                        | DspFilter::LowShelf { freq, .. }
                        | DspFilter::HighShelf { freq, .. }
                        | DspFilter::LowPass { freq, .. }
                        | DspFilter::HighPass { freq, .. }
                        | DspFilter::BandPass { freq, .. }
                        | DspFilter::Notch { freq, .. }
                        | DspFilter::AllPass { freq, .. }
                        | DspFilter::LowPassFO { freq }
                        | DspFilter::HighPassFO { freq }
                        | DspFilter::LowShelfFO { freq, .. }
                        | DspFilter::HighShelfFO { freq, .. },
                        "freq",
                    ) => *freq = v,
                    (
                        DspFilter::Peaking { gain, .. }
                        | DspFilter::LowShelf { gain, .. }
                        | DspFilter::HighShelf { gain, .. }
                        | DspFilter::LowShelfFO { gain, .. }
                        | DspFilter::HighShelfFO { gain, .. }
                        | DspFilter::Gain { gain },
                        "gain",
                    ) => *gain = v,
                    (
                        DspFilter::Peaking { q, .. }
                        | DspFilter::LowPass { q, .. }
                        | DspFilter::HighPass { q, .. }
                        | DspFilter::BandPass { q, .. }
                        | DspFilter::Notch { q, .. }
                        | DspFilter::AllPass { q, .. },
                        "q",
                    ) => *q = v,
                    (DspFilter::LowShelf { q, .. } | DspFilter::HighShelf { q, .. }, "q") => *q = Some(v),
                    _ => {}
                }
            }
            *dsp_dirty.write() = true;
        }
    };

    let fields: Vec<(&'static str, String)> = match &filter {
        DspFilter::Peaking { freq, gain, q } => vec![("freq", format!("{freq}")), ("gain", format!("{gain}")), ("q", format!("{q}"))],
        DspFilter::LowShelf { freq, gain, q, .. } | DspFilter::HighShelf { freq, gain, q, .. } => vec![
            ("freq", format!("{freq}")),
            ("gain", format!("{gain}")),
            ("q", format!("{}", q.unwrap_or(0.707))),
        ],
        DspFilter::LowPass { freq, q }
        | DspFilter::HighPass { freq, q }
        | DspFilter::BandPass { freq, q }
        | DspFilter::Notch { freq, q }
        | DspFilter::AllPass { freq, q } => vec![("freq", format!("{freq}")), ("q", format!("{q}"))],
        DspFilter::LowPassFO { freq } | DspFilter::HighPassFO { freq } => vec![("freq", format!("{freq}"))],
        DspFilter::LowShelfFO { freq, gain } | DspFilter::HighShelfFO { freq, gain } => {
            vec![("freq", format!("{freq}")), ("gain", format!("{gain}"))]
        }
        DspFilter::Gain { gain } => vec![("gain", format!("{gain}"))],
        DspFilter::LinkwitzTransform {
            freq_act,
            q_act,
            freq_target,
            q_target,
        } => vec![
            ("freq", format!("{freq_act}")),
            ("q", format!("{q_act}")),
            ("freq", format!("{freq_target}")),
            ("q", format!("{q_target}")),
        ],
    };

    rsx! {
        div { class: "grid grid-cols-3 gap-1",
            {
                fields
                    .into_iter()
                    .map(|(field, val)| {
                        rsx! {
                            div { class: "form-control",
                                label { class: "label py-0",
                                    span { class: "label-text text-xs", "{field}" }
                                }
                                input {
                                    r#type: "number",
                                    class: "input input-xs input-bordered w-full",
                                    value: "{val}",
                                    step: "0.001",
                                    onchange: move |e| update(field, e.value()),
                                }
                            }
                        }
                    })
            }
        }
    }
}

// ─── Appearance / Theme picker ────────────────────────────────────────────────

/// (id, display label)
const THEMES: &[(&str, &str)] = &[
    ("dark", "Dark"),
    ("light", "Light"),
    ("synthwave", "Synthwave"),
    ("dracula", "Dracula"),
    ("nord", "Nord"),
    ("dim", "Dim"),
    ("aqua", "Aqua"),
    ("coffee", "Coffee"),
    ("caramellatte", "Caramel"),
    ("black", "Black"),
];

#[component]
fn AppearanceSection() -> Element {
    let mut state = use_context::<AppState>();
    let current = state.current_theme.read().clone();
    let show_bg = *state.show_bg_image.read();
    let download_covers = *state.download_covers.read();

    rsx! {
        div { class: "flex items-center justify-between py-1.5",
            span { class: "text-sm", "Album art background" }
            input {
                r#type: "checkbox",
                class: "toggle toggle-sm toggle-primary",
                checked: show_bg,
                onclick: move |_| {
                    let next = !*state.show_bg_image.peek();
                    let download = *state.download_covers.peek();
                    *state.show_bg_image.write() = next;
                    crate::save_ui_prefs_with(state.global_settings, |prefs| {
                        prefs.show_bg_image = next;
                        // An unset download choice follows the background: keep it as it is.
                        prefs.download_covers = Some(download);
                    });
                },
            }
        }
        p { class: "text-xs opacity-60 mb-3", "Shows the cover of the current song behind the page." }
        div { class: "flex items-center justify-between py-1.5",
            span { class: "text-sm", "Download missing covers" }
            input {
                r#type: "checkbox",
                class: "toggle toggle-sm toggle-primary",
                checked: download_covers,
                onclick: move |_| {
                    let next = !*state.download_covers.peek();
                    *state.download_covers.write() = next;
                    crate::save_ui_prefs_with(state.global_settings, |prefs| prefs.download_covers = Some(next));
                },
            }
        }
        p { class: "text-xs opacity-60 mb-3",
            "Looks up covers missing from your files on MusicBrainz and the Cover Art Archive (sends artist and album or song title). Your music files are never changed. Off: only covers in your music files or stored next to them (cover.jpg, folder.jpg, ...) are shown, and nothing is sent."
        }
        div { class: "flex flex-wrap gap-3",
            {
                THEMES
                    .iter()
                    .map(|(id, label)| {
                        let id = *id;
                        let label = *label;
                        let active = current == id;
                        rsx! {
                            button {
                                key: "{id}",
                                class: if active { "flex flex-col items-center gap-1 p-1 rounded-lg border-2 border-primary cursor-pointer" } else { "flex flex-col items-center gap-1 p-1 rounded-lg border-2 border-transparent cursor-pointer hover:border-base-content/20" }, // Swatch preview — rendered in its own data-theme context so colors
                                onclick: move |_| {
                                    *state.current_theme.write() = id.to_string();
                                    crate::save_ui_prefs_with(state.global_settings, |prefs| prefs.theme = id.to_string());
                                },
                                // Swatch preview — rendered in its own data-theme context so colors
                                // reflect that theme regardless of the active page theme.
                                div {
                                    "data-theme": id,
                                    class: "w-14 h-10 rounded overflow-hidden grid grid-cols-2",
                                    div { class: "bg-base-100 col-span-1 row-span-2" }
                                    div { class: "bg-primary" }
                                    div { class: "bg-secondary" }
                                }
                                span { class: "text-xs font-medium", "{label}" }
                            }
                        }
                    })
            }
        }
    }
}
