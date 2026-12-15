//! What each plugin is doing, shared between the supervisors and the host.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use api_models::plugin::{PluginState, PluginStatus};

#[derive(Clone, Default)]
pub struct Statuses {
    inner: Arc<Mutex<BTreeMap<String, PluginStatus>>>,
}

impl Statuses {
    pub(crate) fn insert(&self, status: PluginStatus) {
        self.lock().insert(status.id.clone(), status);
    }

    /// Change the state of a plugin that is already listed.
    pub(crate) fn set(&self, id: &str, state: PluginState) {
        // Supervisors started without the host (tests) are not listed yet.
        self.lock()
            .entry(id.to_string())
            .or_insert_with(|| PluginStatus {
                id: id.to_string(),
                name: id.to_string(),
                version: String::new(),
                state: PluginState::Stopped,
                description: None,
                homepage: None,
                settings: Vec::new(),
            })
            .state = state;
    }

    #[must_use]
    pub fn state(&self, id: &str) -> Option<PluginState> {
        self.lock().get(id).map(|s| s.state.clone())
    }

    /// All plugins, sorted by id.
    #[must_use]
    pub fn all(&self) -> Vec<PluginStatus> {
        self.lock().values().cloned().collect()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, PluginStatus>> {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}
