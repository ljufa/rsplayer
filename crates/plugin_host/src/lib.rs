//! Runs `RSPlayer`'s plugins (see `docs/plugins_architecture.md`).
//!
//! A plugin is a directory in the plugins directory with a `plugin.toml`
//! ([`rsplayer_plugin_api::Manifest`]) and an executable. [`PluginHost::start`]
//! finds them ([`discovery`]) and runs each enabled one on its own task
//! ([`supervisor`]): a separate process that speaks JSON-RPC over stdio,
//! restarted with a growing delay when it dies. Event listeners get the
//! player's events in the stable plugin form ([`events`]). Receivers play
//! through the player's [`receiver::Receivers`] and send their audio to the
//! [`receiver::AudioServer`], started when the first receiver is found.
//!
//! Settings (all plugins on, each one on, values) are read once at start.

pub mod discovery;
pub mod events;
pub mod receiver;
pub mod status;
pub mod supervisor;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use api_models::plugin::{PluginSettings, PluginState, PluginStatus};
use api_models::state::StateChangeEvent;
use log::{info, warn};
use rsplayer_plugin_api::Capability;
use tokio::sync::{broadcast, watch};
use tokio::task::JoinHandle;

pub use status::Statuses;
pub use supervisor::Timing;

pub struct HostConfig {
    /// Where plugins are installed, one directory each, in priority order:
    /// a plugin in an earlier directory hides the one with the same name in
    /// later ones (the user's directory comes before the system one).
    pub plugins_dirs: Vec<PathBuf>,
    /// Where plugins keep their files, one directory each (kept when a
    /// plugin is replaced by a newer version).
    pub data_dir: PathBuf,
    pub host_version: String,
    pub settings: PluginSettings,
    pub timing: Timing,
    /// The player, for receiver plugins. `None`: receivers are not started.
    pub receivers: Option<Arc<dyn receiver::Receivers>>,
}

/// The running plugins.
pub struct PluginHost {
    statuses: Statuses,
    stop_tx: watch::Sender<bool>,
    tasks: Vec<JoinHandle<()>>,
    stop_grace: Duration,
    /// Kept for its lifetime: dropping it stops accepting audio.
    _audio: Option<receiver::AudioServer>,
}

impl PluginHost {
    /// Find the plugins and start the enabled ones. Call within a tokio
    /// runtime.
    #[must_use]
    pub fn start(config: &HostConfig, changes_tx: &broadcast::Sender<StateChangeEvent>) -> Self {
        let statuses = Statuses::default();
        let (stop_tx, stop_rx) = watch::channel(false);
        let mut tasks = Vec::new();
        let registry = receiver::Registry::default();
        let mut audio: Option<receiver::AudioServer> = None;
        for found in discovery::discover_all(&config.plugins_dirs) {
            let (manifest, executable) = match found.plugin {
                Ok(plugin) => plugin,
                Err(reason) => {
                    warn!("Plugin in {}: {reason}", found.dir.display());
                    statuses.insert(PluginStatus {
                        id: found.dir_name.clone(),
                        name: found.dir_name,
                        version: String::new(),
                        state: PluginState::Invalid(reason),
                        description: None,
                        homepage: None,
                        settings: Vec::new(),
                    });
                    continue;
                }
            };
            let enabled = config.settings.plugin_enabled(&manifest.id);
            statuses.insert(PluginStatus {
                id: manifest.id.clone(),
                name: manifest.name.clone(),
                version: manifest.version.clone(),
                state: if enabled { PluginState::Starting } else { PluginState::Disabled },
                description: manifest.description.clone(),
                homepage: manifest.homepage.clone(),
                settings: manifest.settings.clone(),
            });
            if !enabled {
                info!("Plugin {} {} is disabled", manifest.id, manifest.version);
                continue;
            }
            let receiver = if manifest.capabilities.contains(&Capability::Receiver) {
                match receiver_link(config, &registry, &mut audio) {
                    Ok(link) => Some(link),
                    Err(reason) => {
                        warn!("Plugin {}: {reason}", manifest.id);
                        statuses.set(&manifest.id, PluginState::Invalid(reason));
                        continue;
                    }
                }
            } else {
                None
            };
            info!("Starting plugin {} {}", manifest.id, manifest.version);
            let spec = supervisor::Spec {
                receiver,
                data_dir: config.data_dir.join(&manifest.id),
                settings: manifest.effective_settings(&config.settings.values(&manifest.id)),
                listens: manifest.capabilities.contains(&Capability::EventListener),
                host_version: config.host_version.clone(),
                executable,
                args: Vec::new(),
                id: manifest.id,
                name: manifest.name,
            };
            tasks.push(tokio::spawn(supervisor::supervise(
                spec,
                config.timing.clone(),
                changes_tx.clone(),
                statuses.clone(),
                stop_rx.clone(),
            )));
        }
        Self {
            statuses,
            stop_tx,
            tasks,
            stop_grace: config.timing.stop_grace,
            _audio: audio,
        }
    }

    /// Every plugin found, with what it is doing.
    #[must_use]
    pub fn statuses(&self) -> Vec<PluginStatus> {
        self.statuses.all()
    }

    /// A handle on the statuses that stays current, for the settings page.
    #[must_use]
    pub fn status_handle(&self) -> Statuses {
        self.statuses.clone()
    }

    /// Stop all plugins and wait for them, at most a little longer than one
    /// plugin's stop grace (they stop in parallel).
    pub async fn stop(self) {
        if self.tasks.is_empty() {
            return;
        }
        let _ = self.stop_tx.send(true);
        let all = futures_join(self.tasks);
        if tokio::time::timeout(self.stop_grace + Duration::from_secs(1), all).await.is_err() {
            warn!("Some plugins did not stop in time");
        }
    }
}

/// What a receiver plugin gets, starting the audio server for the first one.
fn receiver_link(
    config: &HostConfig,
    registry: &receiver::Registry,
    audio: &mut Option<receiver::AudioServer>,
) -> Result<supervisor::ReceiverLink, String> {
    let receivers = config
        .receivers
        .clone()
        .ok_or_else(|| "receivers are not supported here".to_string())?;
    if audio.is_none() {
        let server = receiver::AudioServer::start(receivers.clone(), registry.clone())
            .map_err(|e| format!("cannot listen for audio: {e}"))?;
        *audio = Some(server);
    }
    Ok(supervisor::ReceiverLink {
        receivers,
        registry: registry.clone(),
        address: audio.as_ref().map(receiver::AudioServer::address).unwrap_or_default(),
    })
}

async fn futures_join(tasks: Vec<JoinHandle<()>>) {
    for task in tasks {
        let _ = task.await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use api_models::plugin::PluginConfig;

    #[tokio::test]
    async fn lists_invalid_and_disabled_plugins_without_running_them() {
        let root = tempfile::tempdir().unwrap();
        let plugins = root.path().join("plugins");
        std::fs::create_dir_all(plugins.join("broken")).unwrap();
        let off = plugins.join("off");
        std::fs::create_dir_all(&off).unwrap();
        std::fs::write(
            off.join("plugin.toml"),
            "id = \"off\"\nname = \"Off\"\nversion = \"2\"\napi_version = 1\ncapabilities = [\"event_listener\"]\n\
             [executable]\ndefault = \"run\"\n",
        )
        .unwrap();
        std::fs::write(off.join("run"), "").unwrap();

        let mut settings = PluginSettings::default();
        settings.plugins.insert(
            "off".into(),
            PluginConfig {
                enabled: false,
                ..PluginConfig::default()
            },
        );
        let (changes_tx, _) = broadcast::channel(8);
        let host = PluginHost::start(
            &HostConfig {
                plugins_dirs: vec![plugins],
                data_dir: root.path().join("plugin_data"),
                host_version: "0".into(),
                settings,
                timing: Timing::default(),
                receivers: None,
            },
            &changes_tx,
        );
        let statuses = host.statuses();
        assert_eq!(statuses.len(), 2);
        assert!(matches!(&statuses[0].state, PluginState::Invalid(r) if r.contains("plugin.toml")));
        assert_eq!(statuses[1].state, PluginState::Disabled);
        assert_eq!((statuses[1].name.as_str(), statuses[1].version.as_str()), ("Off", "2"));
        assert!(!root.path().join("plugin_data").exists(), "nothing started");
        host.stop().await;
    }

    #[tokio::test]
    async fn plugins_switched_off_all_at_once_are_listed_with_their_settings() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("plugins").join("on");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("run"), "").unwrap();
        std::fs::write(
            dir.join("plugin.toml"),
            "id = \"on\"\nname = \"On\"\nversion = \"1\"\napi_version = 1\ncapabilities = [\"event_listener\"]\n\
             description = \"Says hello\"\n[executable]\ndefault = \"run\"\n\
             [[settings]]\nkey = \"greeting\"\nlabel = \"Greeting\"\ntype = \"string\"\ndefault = \"hi\"\n",
        )
        .unwrap();
        let (changes_tx, _) = broadcast::channel(8);
        let host = PluginHost::start(
            &HostConfig {
                plugins_dirs: vec![root.path().join("plugins")],
                data_dir: root.path().join("plugin_data"),
                host_version: "0".into(),
                settings: PluginSettings {
                    enabled: false,
                    ..PluginSettings::default()
                },
                timing: Timing::default(),
                receivers: None,
            },
            &changes_tx,
        );
        let statuses = host.status_handle().all();
        assert_eq!(statuses[0].state, PluginState::Disabled);
        assert_eq!(statuses[0].description.as_deref(), Some("Says hello"));
        assert_eq!(statuses[0].settings[0].key, "greeting");
        assert!(!root.path().join("plugin_data").exists(), "nothing started");
        host.stop().await;
    }
}
