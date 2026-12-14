//! Bluetooth input (A2DP sink): phones stream to this player as to a
//! Bluetooth speaker.
//!
//! The rest of the server uses this facade whether or not the build has
//! Bluetooth (the `bluetooth` feature, Linux only). Without it,
//! [`BluetoothInput`] reports nothing and [`prepare`] starts nothing.
//!
//! [`prepare`] runs in the composition root, and `lib.rs` spawns the returned
//! [`Runner`]. It waits for `BlueZ` and the adapter, starts the service, starts
//! it again after `BlueZ` restarted or the adapter came back, and stops it
//! when the server shuts down. Settings are read once, at server start.

#[cfg(all(target_os = "linux", feature = "bluetooth"))]
mod service;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use api_models::settings::BluetoothSettings;
use api_models::state::{BluetoothState, PlayerInfo, StateChangeEvent};
use playback::rsp::external_input::ExternalInputs;
use playback::rsp::player_service::PlayerService;
use tokio::sync::broadcast;

use crate::volume_sync::VolumeSync;

/// What the Bluetooth input needs from the rest of the server.
///
/// A phone that streams becomes an external input, which plays on the
/// player's output. A phone whose player does not play (system sounds)
/// leaves local playback alone, and a multiroom follower does not take a
/// phone.
pub struct ServerParts {
    pub external_inputs: Arc<ExternalInputs>,
    pub player_service: Arc<PlayerService>,
    pub multiroom_follower_active: Arc<AtomicBool>,
    pub changes_tx: broadcast::Sender<StateChangeEvent>,
}

/// Handle for the command handlers. Cheap to clone. The default is a
/// Bluetooth input that is off.
#[derive(Clone, Default)]
pub struct BluetoothInput {
    #[cfg(all(target_os = "linux", feature = "bluetooth"))]
    handle: Option<service::Handle>,
}

impl BluetoothInput {
    /// The Bluetooth state for the UI. `None` when Bluetooth input is off or
    /// unsupported.
    #[must_use]
    pub fn state(&self) -> Option<BluetoothState> {
        #[cfg(all(target_os = "linux", feature = "bluetooth"))]
        return self.handle.as_ref().map(service::Handle::state);
        #[cfg(not(all(target_os = "linux", feature = "bluetooth")))]
        None
    }

    /// The phone's audio format and codec, while the phone is the input in
    /// charge.
    #[must_use]
    pub fn player_info(&self) -> Option<PlayerInfo> {
        #[cfg(all(target_os = "linux", feature = "bluetooth"))]
        return self.handle.as_ref().and_then(service::Handle::player_info);
        #[cfg(not(all(target_os = "linux", feature = "bluetooth")))]
        None
    }

    /// Accept new phones for `seconds`, or stop accepting them (`None`).
    #[allow(clippy::unused_self)]
    pub fn set_pairing(&self, seconds: Option<u32>) {
        #[cfg(all(target_os = "linux", feature = "bluetooth"))]
        if let Some(handle) = &self.handle {
            handle.set_pairing(seconds);
        }
        #[cfg(not(all(target_os = "linux", feature = "bluetooth")))]
        let _ = seconds;
    }
}

/// Starts the Bluetooth service and handles its events.
pub struct Runner {
    #[cfg(all(target_os = "linux", feature = "bluetooth"))]
    inner: service::Runner,
}

impl Runner {
    /// Start the service on its own task. It runs until [`Running::stop`].
    /// `volume` shares the volume with the phone while it is in charge
    /// (`None`: the player has no volume control).
    pub fn spawn(self, volume: Option<Arc<VolumeSync>>) -> Running {
        #[cfg(all(target_os = "linux", feature = "bluetooth"))]
        {
            let (stop, stop_rx) = tokio::sync::oneshot::channel();
            Running {
                stop,
                task: tokio::spawn(self.inner.run(volume, stop_rx)),
            }
        }
        #[cfg(not(all(target_os = "linux", feature = "bluetooth")))]
        {
            let _ = volume;
            Running {}
        }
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
    /// and restore the adapter's pairing settings and name. Waits at most
    /// two seconds.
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

/// Whether Bluetooth input can work here.
///
/// It needs a build with it, on a system with a system D-Bus to reach
/// `BlueZ` over (a container usually has none). `BlueZ` itself and the
/// adapter may come later: the runner waits for them.
pub fn supported() -> bool {
    #[cfg(all(target_os = "linux", feature = "bluetooth"))]
    {
        bluetooth::presence::system_bus_present()
    }
    #[cfg(not(all(target_os = "linux", feature = "bluetooth")))]
    {
        false
    }
}

/// The Bluetooth input as configured. `server` is only called when it is
/// enabled. No runner when it is off or this build has no Bluetooth.
pub fn prepare(settings: &BluetoothSettings, server: impl FnOnce() -> ServerParts) -> (BluetoothInput, Option<Runner>) {
    if !settings.enabled {
        return (BluetoothInput::default(), None);
    }
    #[cfg(all(target_os = "linux", feature = "bluetooth"))]
    {
        if !supported() {
            log::warn!("Bluetooth input is enabled, but this system has no system D-Bus to reach BlueZ over");
            return (BluetoothInput::default(), None);
        }
        let (handle, inner) = service::prepare(settings.clone(), server());
        (BluetoothInput { handle: Some(handle) }, Some(Runner { inner }))
    }
    #[cfg(not(all(target_os = "linux", feature = "bluetooth")))]
    {
        let _ = server;
        log::warn!("Bluetooth input is enabled, but this build has no Bluetooth support");
        (BluetoothInput::default(), None)
    }
}
