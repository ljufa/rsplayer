//! Settings section of the plugins: all of them on or off, and per plugin
//! its state, its switch and the settings its manifest declares. The
//! values are part of the settings (`plugin_settings`); the list and the
//! declared settings come from `/api/plugins`. Plugins read their settings
//! when they start, so changes apply after a restart.

use api_models::plugin::{PluginState, PluginStatus, PluginsOverview, SettingKind, SettingSpec};
use api_models::settings::Settings;
use dioxus::prelude::*;
use gloo_net::http::Request;
use serde_json::Value;

use super::{SettingsSection, ToggleRow};

const API_PLUGINS_PATH: &str = "/api/plugins";
const PLUGINS_REPO: &str = "https://github.com/ljufa/rsplayer_plugins";

#[component]
pub fn PluginsSection(settings: Signal<Settings>, on_save: EventHandler<()>) -> Element {
    let overview = use_resource(|| async {
        Request::get(API_PLUGINS_PATH)
            .send()
            .await
            .ok()?
            .json::<PluginsOverview>()
            .await
            .ok()
    });
    let all_on = settings.read().plugin_settings.enabled;
    let loaded = overview.read().clone().flatten();
    let off_by_env = loaded.as_ref().is_some_and(|o| o.off_by_env);
    rsx! {
        SettingsSection {
            title: "Plugins",
            icon: "extension",
            content: rsx! {
                ToggleRow {
                    label: "Enable plugins",
                    checked: all_on,
                    onchange: move |_| {
                        let v = !settings.read().plugin_settings.enabled;
                        settings.write().plugin_settings.enabled = v;
                        on_save.call(());
                    },
                }
                p { class: "text-xs opacity-60",
                    "Plugins add services such as Spotify Connect. They are separate programs you install yourself (Linux packages, or archives in the plugins folder): "
                    a { class: "link", href: PLUGINS_REPO, target: "_blank", rel: "noopener", "available plugins" }
                    ". A plugin runs with RSPlayer's permissions, so install only plugins you trust."
                }
                if off_by_env {
                    div { class: "alert alert-warning text-sm mt-2 py-2",
                        i { class: "material-icons text-base", "block" }
                        span { "RSPLAYER_PLUGINS=off is set in RSPlayer's environment: no plugin runs, whatever these settings say." }
                    }
                }
                match loaded {
                    None if overview.read().is_none() => rsx! {
                        span { class: "loading loading-spinner loading-sm mt-3" }
                    },
                    None => rsx! {
                        p { class: "text-sm text-error mt-3", "Could not load the plugin list." }
                    },
                    Some(o) if o.plugins.is_empty() => rsx! {
                        p { class: "text-sm opacity-70 mt-3", "No plugins installed." }
                    },
                    Some(o) => rsx! {
                        div { class: "mt-3 space-y-3",
                            for plugin in o.plugins {
                                PluginCard { key: "{plugin.id}", plugin, all_on, settings, on_save }
                            }
                        }
                    },
                }
            },
        }
    }
}

/// The badge for a state: classes, text, and the reason if there is one.
fn state_badge(state: &PluginState) -> (&'static str, &'static str, Option<String>) {
    match state {
        PluginState::Running => ("badge-success", "Running", None),
        PluginState::Starting => ("badge-info", "Starting", None),
        PluginState::Restarting(why) => ("badge-warning", "Restarting", Some(why.clone())),
        PluginState::Failed(why) => ("badge-error", "Failed", Some(why.clone())),
        PluginState::Invalid(why) => ("badge-error", "Cannot run", Some(why.clone())),
        PluginState::Disabled => ("badge-ghost", "Off", None),
        PluginState::Stopped => ("badge-ghost", "Stopped", None),
    }
}

#[component]
fn PluginCard(plugin: PluginStatus, all_on: bool, settings: Signal<Settings>, on_save: EventHandler<()>) -> Element {
    let id = plugin.id.clone();
    let enabled = settings.read().plugin_settings.plugins.get(&id).is_none_or(|p| p.enabled);
    let (badge, state, reason) = state_badge(&plugin.state);
    let runnable = !matches!(plugin.state, PluginState::Invalid(_));
    let toggle_id = id.clone();
    rsx! {
        div { class: "border border-base-300 rounded-lg p-3",
            div { class: "flex items-center gap-2",
                span { class: "font-medium", "{plugin.name}" }
                if !plugin.version.is_empty() {
                    span { class: "text-xs opacity-60", "{plugin.version}" }
                }
                span { class: "badge badge-sm {badge}", "{state}" }
                if runnable {
                    input {
                        r#type: "checkbox",
                        class: "toggle toggle-sm toggle-primary ml-auto",
                        title: if enabled { "Turn this plugin off" } else { "Turn this plugin on" },
                        checked: enabled,
                        disabled: !all_on,
                        onclick: move |_| {
                            let mut s = settings.write();
                            let entry = s.plugin_settings.plugins.entry(toggle_id.clone()).or_default();
                            entry.enabled = !entry.enabled;
                            drop(s);
                            on_save.call(());
                        },
                    }
                }
            }
            if let Some(description) = &plugin.description {
                p { class: "text-xs opacity-70 mt-1", "{description}" }
            }
            if let Some(reason) = reason {
                p { class: "text-xs text-error mt-1", "{reason}" }
            }
            if let Some(homepage) = &plugin.homepage {
                a { class: "link text-xs opacity-70", href: "{homepage}", target: "_blank", rel: "noopener", "{homepage}" }
            }
            if runnable && enabled && !plugin.settings.is_empty() {
                div { class: "mt-2 space-y-2",
                    for spec in plugin.settings.clone() {
                        SettingField { key: "{spec.key}", plugin_id: id.clone(), spec, settings, on_save }
                    }
                }
            }
        }
    }
}

/// Stores `value` as the user's value of setting `key` of plugin `id`.
fn store(mut settings: Signal<Settings>, id: &str, key: &str, value: Value, on_save: EventHandler<()>) {
    settings
        .write()
        .plugin_settings
        .plugins
        .entry(id.to_string())
        .or_default()
        .settings
        .insert(key.to_string(), value);
    on_save.call(());
}

#[component]
fn SettingField(plugin_id: String, spec: SettingSpec, settings: Signal<Settings>, on_save: EventHandler<()>) -> Element {
    let current = settings
        .read()
        .plugin_settings
        .plugins
        .get(&plugin_id)
        .and_then(|p| p.settings.get(&spec.key).cloned())
        .or_else(|| spec.default.clone());
    let text = match &current {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(v) => v.to_string(),
    };
    let (id, key) = (plugin_id.clone(), spec.key.clone());
    let input = match spec.kind {
        SettingKind::Bool => {
            let on = current.as_ref().and_then(Value::as_bool).unwrap_or(false);
            rsx! {
                div { class: "flex items-center justify-between",
                    span { class: "text-sm", "{spec.label}" }
                    input {
                        r#type: "checkbox",
                        class: "toggle toggle-sm toggle-primary",
                        checked: on,
                        onclick: move |_| store(settings, &id, &key, Value::Bool(!on), on_save),
                    }
                }
            }
        }
        SettingKind::Enum => rsx! {
            label { class: "label py-0.5",
                span { class: "label-text text-sm", "{spec.label}" }
            }
            select {
                class: "select select-sm select-bordered w-full",
                onchange: move |e: Event<FormData>| store(settings, &id, &key, Value::String(e.value()), on_save),
                for choice in spec.values.clone() {
                    option { value: "{choice}", selected: choice == text, "{choice}" }
                }
            }
        },
        SettingKind::Int => {
            let (min, max) = (spec.min, spec.max);
            rsx! {
                label { class: "label py-0.5",
                    span { class: "label-text text-sm", "{spec.label}" }
                }
                input {
                    r#type: "number",
                    class: "input input-sm input-bordered w-full",
                    value: "{text}",
                    min: min.map(|m| m.to_string()),
                    max: max.map(|m| m.to_string()),
                    onchange: move |e: Event<FormData>| {
                        if let Ok(v) = e.value().trim().parse::<i64>() {
                            let v = v.max(min.unwrap_or(i64::MIN)).min(max.unwrap_or(i64::MAX));
                            store(settings, &id, &key, Value::from(v), on_save);
                        }
                    },
                }
            }
        }
        SettingKind::String | SettingKind::Secret => {
            let secret = spec.kind == SettingKind::Secret;
            rsx! {
                label { class: "label py-0.5",
                    span { class: "label-text text-sm", "{spec.label}" }
                }
                input {
                    r#type: if secret { "password" } else { "text" },
                    class: "input input-sm input-bordered w-full",
                    autocomplete: if secret { "new-password" } else { "off" },
                    value: "{text}",
                    onchange: move |e: Event<FormData>| store(settings, &id, &key, Value::String(e.value()), on_save),
                }
            }
        }
    };
    rsx! {
        div { class: "form-control",
            {input}
            if let Some(description) = &spec.description {
                span { class: "text-xs opacity-60 mt-0.5", "{description}" }
            }
        }
    }
}
