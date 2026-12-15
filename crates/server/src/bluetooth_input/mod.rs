//! Bluetooth input (A2DP sink): phones stream to this player as to a
//! Bluetooth speaker.
//!
//! The rest of the server uses this facade whether or not the build has
//! Bluetooth (the `bluetooth` feature, Linux only). Without it, [`prepare`]
//! starts nothing.
//!
//! [`prepare`] runs in the composition root, and `lib.rs` spawns the returned
//! [`Runner`], which starts the service, and stops it when the server shuts
//! down. Settings are read once, at server start.

#[cfg(all(target_os = "linux", feature = "bluetooth"))]
mod service;

use std::sync::Arc;

use api_models::settings::BluetoothSettings;
use api_models::state::StateChangeEvent;
use playback::rsp::external_input::ExternalInputs;
use tokio::sync::broadcast;

/// What the Bluetooth input needs from the rest of the server: a phone
/// that streams becomes an external input, which plays on the player's
/// output.
pub struct ServerParts {
    pub external_inputs: Arc<ExternalInputs>,
    pub changes_tx: broadcast::Sender<StateChangeEvent>,
}

/// Starts the Bluetooth service and handles its events.
pub struct Runner {
    #[cfg(all(target_os = "linux", feature = "bluetooth"))]
    inner: service::Runner,
}

impl Runner {
    /// Start the service on its own task. It runs until [`Running::stop`].
    pub fn spawn(self) -> Running {
        #[cfg(all(target_os = "linux", feature = "bluetooth"))]
        {
            let (stop, stop_rx) = tokio::sync::oneshot::channel();
            Running {
                stop,
                task: tokio::spawn(self.inner.run(stop_rx)),
            }
        }
        #[cfg(not(all(target_os = "linux", feature = "bluetooth")))]
        Running {}
    }
}

/// How long [`Running::stop`] waits for the service to shut down.
#[cfg(all(target_os = "linux", feature = "bluetooth"))]
const STOP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

/// The running Bluetooth service.
pub struct Running {
    #[cfg(all(target_os = "linux", feature = "bluetooth"))]
    stop: tokio::sync::oneshot::Sender<()>,
    #[cfg(all(target_os = "linux", feature = "bluetooth"))]
    task: tokio::task::JoinHandle<()>,
}

impl Running {
    /// Shut the service down when the server stops: unregister from `BlueZ`
    /// and restore the adapter's pairing settings. Waits at most two
    /// seconds.
    #[allow(clippy::unused_async)]
    pub async fn stop(self) {
        #[cfg(all(target_os = "linux", feature = "bluetooth"))]
        {
            let _ = self.stop.send(());
            if tokio::time::timeout(STOP_TIMEOUT, self.task).await.is_err() {
                log::warn!("Bluetooth input did not shut down in time");
            } else {
                log::info!("Bluetooth input shut down");
            }
        }
    }
}

/// The Bluetooth input as configured. `server` is only called when it is
/// enabled. `None` when it is off or this build has no Bluetooth.
pub fn prepare(settings: &BluetoothSettings, server: impl FnOnce() -> ServerParts) -> Option<Runner> {
    if !settings.enabled {
        return None;
    }
    #[cfg(all(target_os = "linux", feature = "bluetooth"))]
    {
        Some(Runner {
            inner: service::prepare(settings.clone(), server()),
        })
    }
    #[cfg(not(all(target_os = "linux", feature = "bluetooth")))]
    {
        let _ = server;
        log::warn!("Bluetooth input is enabled, but this build has no Bluetooth support");
        None
    }
}
