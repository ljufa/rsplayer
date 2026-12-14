//! Settings section of the Bluetooth input (phones play through `RSPlayer`).

use api_models::common::{BluetoothCommand, UserCommand};
use api_models::settings::{BluetoothCodec, BluetoothSettings, Settings};
use dioxus::prelude::*;
use web_sys::WebSocket;

use super::{SettingsSection, ToggleRow};
use crate::{hooks::ws_send, state::AppState};

const OPUS: &str = "opus";
const OPUS_WARNING: &str = "Opus: phones may switch codec right after playback starts, which interrupts the audio for about a second.";

/// `on_save` for what applies at once (the pairing window), `on_save_restart`
/// for what needs a restart.
#[component]
pub fn BluetoothSection(settings: Signal<Settings>, on_save: EventHandler<()>, on_save_restart: EventHandler<()>) -> Element {
    let state = use_context::<AppState>();
    let s = settings.read().bluetooth_settings.clone();
    let codecs = settings.read().bluetooth_settings.offered_codecs();
    let live = state.bluetooth.read().clone();
    // The adapter keeps its name while the field is empty.
    let adapter_name = live
        .as_ref()
        .and_then(|l| l.name.clone())
        .unwrap_or_else(|| "The adapter's current name".to_string());
    rsx! {
        SettingsSection {
            title: "Bluetooth Input",
            icon: "bluetooth_audio",
            content: rsx! {
                ToggleRow {
                    label: "Play from phones over Bluetooth",
                    checked: s.enabled,
                    onchange: move |_| {
                        let v = !settings.read().bluetooth_settings.enabled;
                        settings.write().bluetooth_settings.enabled = v;
                        on_save_restart.call(());
                    },
                }
                p { class: "text-xs opacity-60",
                    "Phones and tablets connect to this player like to a Bluetooth speaker. While one plays, the player's buttons control it and local playback pauses it. Linux with BlueZ only. Changes take effect after Restart RSPlayer."
                }
                if s.enabled {
                    if let Some(live) = live {
                        div { class: "mt-2 text-sm space-y-1",
                            if !live.ready {
                                if let Some(problem) = &live.problem {
                                    p { class: "text-warning", "Not running: {problem}" }
                                } else {
                                    p { class: "opacity-60", "Starting." }
                                }
                            } else if let Some(device) = &live.device {
                                p {
                                    i { class: "material-icons text-sm align-middle mr-1", "bluetooth_connected" }
                                    "{device}"
                                    if let Some(codec) = &live.codec {
                                        span { class: "opacity-60", " · {codec}" }
                                    }
                                }
                            } else {
                                p { class: "opacity-60", "Ready, no phone connected." }
                            }
                            if live.ready {
                                PairingRow { pairing_secs: live.pairing_secs }
                            }
                        }
                    }
                    div { class: "mt-3 space-y-3",
                        div { class: "form-control",
                            label { class: "label",
                                span { class: "label-text font-medium", "Name shown on phones" }
                            }
                            input {
                                class: "input input-sm input-bordered w-full",
                                r#type: "text",
                                maxlength: "{BluetoothSettings::NAME_MAX_LEN}",
                                placeholder: "{adapter_name}",
                                value: "{s.name}",
                                onchange: move |e: Event<FormData>| {
                                    settings.write().bluetooth_settings.name = e.value().trim().to_string();
                                    on_save_restart.call(());
                                },
                            }
                        }
                        div { class: "form-control",
                            label { class: "label",
                                span { class: "label-text font-medium", "Pairing window (seconds)" }
                            }
                            input {
                                class: "input input-sm input-bordered w-full",
                                r#type: "number",
                                min: "{BluetoothSettings::PAIRING_WINDOW_MIN_SECS}",
                                max: "{BluetoothSettings::PAIRING_WINDOW_MAX_SECS}",
                                value: "{s.pairing_window_secs}",
                                onchange: move |e: Event<FormData>| {
                                    if let Ok(v) = e.value().parse::<u32>() {
                                        settings.write().bluetooth_settings.pairing_window_secs =
                                            v.clamp(BluetoothSettings::PAIRING_WINDOW_MIN_SECS, BluetoothSettings::PAIRING_WINDOW_MAX_SECS);
                                        // Read when a window opens: no restart needed.
                                        on_save.call(());
                                    }
                                },
                            }
                            p { class: "text-xs opacity-60 mt-1",
                                "How long new phones can pair after Pair new phone. Anyone nearby can pair during that time. Paired phones connect any time. While no device is paired, the window also opens when RSPlayer starts."
                            }
                        }
                        div { class: "form-control",
                            label { class: "label",
                                span { class: "label-text font-medium", "Extra output delay (ms)" }
                            }
                            input {
                                class: "input input-sm input-bordered w-full",
                                r#type: "number",
                                min: "0",
                                max: "{BluetoothSettings::OUTPUT_DELAY_MAX_MS}",
                                value: "{s.output_delay_ms}",
                                onchange: move |e: Event<FormData>| {
                                    if let Ok(v) = e.value().parse::<u32>() {
                                        settings.write().bluetooth_settings.output_delay_ms = v.min(BluetoothSettings::OUTPUT_DELAY_MAX_MS);
                                        on_save_restart.call(());
                                    }
                                },
                            }
                            p { class: "text-xs opacity-60 mt-1",
                                "Added to the delay reported to phones. Phones that use it delay the picture of videos by as much. Raise it if the picture runs ahead, for example with an amplifier that adds its own delay."
                            }
                        }
                        div { class: "form-control",
                            label { class: "label",
                                span { class: "label-text font-medium", "Codecs" }
                            }
                            div { class: "flex flex-wrap gap-x-4 gap-y-1",
                                for BluetoothCodec { id: slug, name, .. } in BluetoothSettings::CODECS {
                                    label { class: "label cursor-pointer gap-2 py-0.5",
                                        input {
                                            r#type: "checkbox",
                                            class: "checkbox checkbox-sm checkbox-primary",
                                            checked: codecs.iter().any(|c| c == slug),
                                            // At least one codec stays offered: the last one can't
                                            // be unticked.
                                            disabled: codecs.len() == 1 && codecs.iter().any(|c| c == slug),
                                            onclick: move |_| {
                                                let mut current = settings.read().bluetooth_settings.offered_codecs();
                                                if let Some(i) = current.iter().position(|c| c == slug) {
                                                    if current.len() == 1 {
                                                        return;
                                                    }
                                                    current.remove(i);
                                                } else {
                                                    current.push(slug.to_string());
                                                }
                                                // Keep them in preference order.
                                                let ordered: Vec<String> = BluetoothSettings::CODECS
                                                    .iter()
                                                    .filter(|c| current.iter().any(|x| x == c.id))
                                                    .map(|c| c.id.to_string())
                                                    .collect();
                                                settings.write().bluetooth_settings.codecs = ordered;
                                                on_save_restart.call(());
                                            },
                                        }
                                        span { class: "label-text text-sm", "{name}" }
                                    }
                                }
                            }
                            if codecs.iter().any(|c| c == OPUS) {
                                p { class: "text-xs text-warning mt-1", "{OPUS_WARNING}" }
                            }
                            p { class: "text-xs opacity-60 mt-1",
                                "The phone picks among these. aptX needs the libfreeaptx library. Without SBC, devices that only support SBC cannot connect."
                            }
                        }
                    }
                }
            },
        }
    }
}

/// Lets new phones pair, and shows how long they still can.
#[component]
fn PairingRow(pairing_secs: Option<u32>) -> Element {
    let ws = use_context::<Signal<Option<WebSocket>>>();
    // The server sends the time left when the window opens or closes. The
    // countdown runs here.
    let mut ends_at = use_signal(|| None::<f64>);
    let mut now = use_signal(js_sys::Date::now);
    use_effect(use_reactive!(|pairing_secs| {
        ends_at.set(pairing_secs.map(|secs| f64::from(secs).mul_add(1000.0, js_sys::Date::now())));
        now.set(js_sys::Date::now());
    }));
    use_future(move || async move {
        loop {
            gloo_timers::future::TimeoutFuture::new(1_000).await;
            if ends_at.peek().is_some() {
                now.set(js_sys::Date::now());
            }
        }
    });
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let left = ends_at()
        .map(|end| ((end - now()) / 1000.0).ceil().max(0.0) as u64)
        .filter(|secs| *secs > 0);
    rsx! {
        div { class: "flex items-center gap-3 pt-1",
            if let Some(secs) = left {
                p { class: "text-info flex-1",
                    "Open for pairing, {secs / 60}:{secs % 60:02} left."
                }
                button {
                    class: "btn btn-sm btn-outline",
                    onclick: move |_| ws_send(&ws, &UserCommand::Bluetooth(BluetoothCommand::StopPairing)),
                    "Stop"
                }
            } else {
                p { class: "opacity-60 flex-1", "Only paired phones can connect." }
                button {
                    class: "btn btn-sm btn-primary",
                    onclick: move |_| ws_send(&ws, &UserCommand::Bluetooth(BluetoothCommand::StartPairing)),
                    "Pair new phone"
                }
            }
        }
    }
}
