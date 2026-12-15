//! Settings section of the Bluetooth input (phones play through `RSPlayer`).

use api_models::settings::{BluetoothCodec, BluetoothSettings, Settings};
use dioxus::prelude::*;

use super::{SettingsSection, ToggleRow};
use crate::state::AppState;

const OPUS: &str = "opus";
const OPUS_WARNING: &str = "Opus: phones may switch codec right after playback starts, which interrupts the audio for about a second.";

#[component]
pub fn BluetoothSection(settings: Signal<Settings>, on_save_restart: EventHandler<()>) -> Element {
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
                                p { class: "text-warning", "Not running: check the notifications and the server log." }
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
                            if let Some(secs) = live.pairing_secs {
                                p { class: "text-info", "Accepting new phones for {secs} more seconds." }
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
                                span { class: "label-text font-medium", "Pairing window (seconds after start)" }
                            }
                            input {
                                class: "input input-sm input-bordered w-full",
                                r#type: "number",
                                min: "0",
                                max: "{BluetoothSettings::PAIRING_WINDOW_MAX_SECS}",
                                value: "{s.pairing_window_secs}",
                                onchange: move |e: Event<FormData>| {
                                    if let Ok(v) = e.value().parse::<u32>() {
                                        settings.write().bluetooth_settings.pairing_window_secs = v.min(BluetoothSettings::PAIRING_WINDOW_MAX_SECS);
                                        on_save_restart.call(());
                                    }
                                },
                            }
                            p { class: "text-xs opacity-60 mt-1",
                                "New phones can pair only this long after RSPlayer starts; paired phones connect any time. Anyone nearby can pair during the window. 0: no new phones."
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
                                "Added to the delay reported to phones, so videos stay in sync with the sound. Raise it if the picture runs ahead (e.g. a DAC or amplifier with its own delay)."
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
