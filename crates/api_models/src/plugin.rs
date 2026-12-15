//! Plugin settings and status (see `docs/plugins_architecture.md`).
//!
//! A plugin is installed by putting its directory into `plugins/` in the
//! data directory, or on Linux by a package (`/usr/lib/rsplayer/plugins`).
//! It runs unless it is disabled here.

use std::collections::BTreeMap;

pub use rsplayer_plugin_api::manifest::{SettingKind, SettingSpec};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginSettings {
    /// All plugins at once: off starts none of them (the per-plugin
    /// switches are kept). `RSPLAYER_PLUGINS=off` in the environment turns
    /// them off whatever this says.
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
    /// Per plugin id. A plugin without an entry runs with its defaults.
    #[serde(default)]
    pub plugins: BTreeMap<String, PluginConfig>,
}

impl Default for PluginSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            plugins: BTreeMap::new(),
        }
    }
}

impl PluginSettings {
    /// Whether the plugin with `id` should run: plugins are on, and it is
    /// not switched off.
    #[must_use]
    pub fn plugin_enabled(&self, id: &str) -> bool {
        self.enabled && self.plugins.get(id).is_none_or(|p| p.enabled)
    }

    /// The user's values for the plugin's settings.
    #[must_use]
    pub fn values(&self, id: &str) -> Map<String, Value> {
        self.plugins.get(id).map(|p| p.settings.clone()).unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginConfig {
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
    /// Values for the settings the plugin's manifest declares.
    #[serde(default)]
    pub settings: Map<String, Value>,
}

const fn enabled_by_default() -> bool {
    true
}

impl Default for PluginConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            settings: Map::new(),
        }
    }
}

/// A plugin as the host sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginStatus {
    /// The directory name when the manifest could not be read.
    pub id: String,
    pub name: String,
    pub version: String,
    pub state: PluginState,
    /// From the manifest (none when it could not be read).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    /// The settings the manifest declares, for the settings page.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub settings: Vec<SettingSpec>,
}

/// `GET /api/plugins`: the installed plugins.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginsOverview {
    /// `RSPLAYER_PLUGINS=off` is set: no plugin runs, whatever the settings.
    pub off_by_env: bool,
    pub plugins: Vec<PluginStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PluginState {
    /// The manifest is missing or wrong, or the plugin needs a feature or
    /// protocol version this `RSPlayer` does not have.
    Invalid(String),
    Disabled,
    Starting,
    Running,
    /// It stopped unexpectedly and starts again after a delay.
    Restarting(String),
    /// It kept failing and is not started again until `RSPlayer` restarts.
    Failed(String),
    Stopped,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn plugins_run_unless_disabled() {
        let settings: PluginSettings = serde_json::from_value(json!({
            "plugins": {
                "off": {"enabled": false},
                "tuned": {"settings": {"bitrate": "320"}}
            }
        }))
        .unwrap();
        assert!(settings.enabled);
        assert!(!settings.plugin_enabled("off"));
        assert!(settings.plugin_enabled("tuned"));
        assert!(settings.plugin_enabled("not-mentioned"));
        assert_eq!(settings.values("tuned").get("bitrate"), Some(&json!("320")));
        assert!(settings.values("not-mentioned").is_empty());
        let all_off = PluginSettings {
            enabled: false,
            ..settings
        };
        assert!(!all_off.plugin_enabled("tuned"));
        assert!(PluginSettings::default().plugin_enabled("any"));
    }
}
