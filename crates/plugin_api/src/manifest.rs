//! `plugin.toml`: what a plugin is, what it can do, how to start it, and
//! which settings it takes.
//!
//! ```toml
//! id = "event-logger"
//! name = "Event logger"
//! version = "0.1.0"
//! api_version = 1
//! capabilities = ["event_listener"]
//!
//! [executable]
//! default = "event_logger"
//! windows = "event_logger.exe"
//!
//! [[settings]]
//! key = "file_name"
//! label = "Log file"
//! type = "string"
//! default = "events.log"
//! ```
//!
//! Parsing TOML is up to the host; this module only has the types.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// Unique, also the plugin's directory name: lowercase ASCII letters,
    /// digits, `-` and `_`.
    pub id: String,
    pub name: String,
    pub version: String,
    /// The protocol version the plugin speaks, see [`crate::API_VERSION`].
    pub api_version: u32,
    pub capabilities: Vec<Capability>,
    pub executable: Executable,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub settings: Vec<SettingSpec>,
}

/// What a plugin does. A host that does not know a capability (a plugin
/// newer than the host) sees [`Capability::Unknown`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    /// Receives [`crate::PlayerEvent`]s.
    EventListener,
    /// Plays audio chosen elsewhere, see [`crate::receiver`].
    Receiver,
    #[serde(other)]
    Unknown,
}

/// The executable, relative to the plugin's directory. `default` unless
/// there is one for the current OS.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Executable {
    pub default: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linux: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub macos: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub windows: Option<String>,
}

impl Executable {
    #[must_use]
    pub fn for_current_os(&self) -> &str {
        let specific = if cfg!(target_os = "linux") {
            &self.linux
        } else if cfg!(target_os = "macos") {
            &self.macos
        } else if cfg!(target_os = "windows") {
            &self.windows
        } else {
            &None
        };
        specific.as_deref().unwrap_or(&self.default)
    }
}

/// One setting, rendered by the host's settings page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingSpec {
    pub key: String,
    pub label: String,
    #[serde(rename = "type")]
    pub kind: SettingKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The choices of an `enum` setting.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<String>,
    /// Range of an `int` setting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingKind {
    String,
    /// A password or token: never shown in clear once saved.
    Secret,
    Bool,
    Int,
    Enum,
}

impl Manifest {
    /// Whether `id` is a valid plugin id.
    #[must_use]
    pub fn valid_id(id: &str) -> bool {
        !id.is_empty()
            && id.len() <= 64
            && id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
    }

    /// The settings the plugin gets: each declared setting's default,
    /// replaced by the user's value where there is one. Values for keys the
    /// manifest does not declare are left out.
    #[must_use]
    pub fn effective_settings(&self, user: &Map<String, Value>) -> Map<String, Value> {
        self.settings
            .iter()
            .filter_map(|spec| {
                let value = user.get(&spec.key).or(spec.default.as_ref())?;
                Some((spec.key.clone(), value.clone()))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const EXAMPLE: &str = r#"
        id = "event-logger"
        name = "Event logger"
        version = "0.1.0"
        api_version = 1
        capabilities = ["event_listener", "teleport"]

        [executable]
        default = "event_logger"
        windows = "event_logger.exe"

        [[settings]]
        key = "file_name"
        label = "Log file"
        type = "string"
        default = "events.log"

        [[settings]]
        key = "verbose"
        label = "Verbose"
        type = "bool"
    "#;

    #[test]
    fn parses_toml_and_tolerates_unknown_capabilities() {
        let manifest: Manifest = toml::from_str(EXAMPLE).unwrap();
        assert_eq!(manifest.id, "event-logger");
        assert_eq!(manifest.capabilities, vec![Capability::EventListener, Capability::Unknown]);
        assert_eq!(manifest.settings[1].kind, SettingKind::Bool);
        let exe = manifest.executable.for_current_os();
        if cfg!(windows) {
            assert_eq!(exe, "event_logger.exe");
        } else {
            assert_eq!(exe, "event_logger");
        }
    }

    #[test]
    fn user_values_override_defaults_and_unknown_keys_are_dropped() {
        let manifest: Manifest = toml::from_str(EXAMPLE).unwrap();
        let mut user = Map::new();
        user.insert("verbose".into(), json!(true));
        user.insert("stale".into(), json!(1));
        let settings = manifest.effective_settings(&user);
        assert_eq!(Value::Object(settings), json!({"file_name": "events.log", "verbose": true}));
    }

    #[test]
    fn ids_are_safe_directory_names() {
        assert!(Manifest::valid_id("spotify-connect_2"));
        for bad in ["", "Spotify", "a/b", "..", "a b", &"x".repeat(65)] {
            assert!(!Manifest::valid_id(bad), "{bad}");
        }
    }
}
