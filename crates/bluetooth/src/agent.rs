//! Pairing agent with "`NoInputNoOutput`" capability: during the pairing
//! window it accepts every pairing and service request and marks the device
//! trusted so it can reconnect. Afterwards it rejects pairing requests.
//!
//! Anyone in radio range can pair during the window, as there is no PIN or
//! confirmation step. The service also makes the adapter pairable only for
//! the window (`PairableTimeout`). The deadline here covers a `BlueZ` that
//! keeps it pairable anyway. The service moves the deadline when it opens
//! or closes a window.

// The D-Bus interfaces below: zbus calls their methods as async (also the ones
// that never await), and underscore parameters are part of BlueZ's signatures.
#![allow(clippy::unused_async, clippy::unused_async_trait_impl, clippy::used_underscore_binding)]

use std::sync::{Arc, Mutex};
use std::time::Instant;

use tokio::sync::broadcast;
use zbus::Connection;
use zbus::zvariant::OwnedObjectPath;

use crate::bluez::DeviceProxy;
use crate::event::BluetoothEvent;

pub struct AutoAcceptAgent {
    pub events: broadcast::Sender<BluetoothEvent>,
    /// End of the pairing window, shared with the service.
    pub deadline: Arc<Mutex<Instant>>,
}

/// `org.bluez.Error.*` replies.
#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.bluez.Error")]
pub enum AgentError {
    #[zbus(error)]
    ZBus(zbus::Error),
    Rejected(String),
}

impl AutoAcceptAgent {
    fn window_open(&self) -> bool {
        Instant::now() < *self.deadline.lock().expect("lock poisoned")
    }

    fn check_window(&self, device: &OwnedObjectPath) -> Result<(), AgentError> {
        if self.window_open() {
            return Ok(());
        }
        log::warn!("rejected pairing with {}: the pairing window has ended", device.as_str());
        Err(AgentError::Rejected("pairing window ended".into()))
    }
}

async fn trust(conn: &Connection, device: &OwnedObjectPath, events: &broadcast::Sender<BluetoothEvent>) {
    let result = async {
        let dev = DeviceProxy::builder(conn).path(device.clone())?.build().await?;
        dev.set_trusted(true).await?;
        let alias = dev.alias().await.unwrap_or_default();
        Ok::<_, zbus::Error>(alias)
    }
    .await;
    match result {
        Ok(alias) => {
            log::info!("trusted {alias:?} ({})", device.as_str());
            let _ = events.send(BluetoothEvent::DeviceTrusted { device: alias });
        }
        Err(e) => log::warn!("could not trust {}: {e}", device.as_str()),
    }
}

/// A2DP and AVRCP: the Bluetooth base UUIDs 0x110A (audio source) to
/// 0x110F (remote control controller).
fn is_audio_service(uuid: &str) -> bool {
    let uuid = uuid.to_ascii_lowercase();
    uuid.strip_prefix("0000110")
        .and_then(|rest| rest.strip_suffix("-0000-1000-8000-00805f9b34fb"))
        .is_some_and(|short| matches!(short, "a" | "b" | "c" | "d" | "e" | "f"))
}

#[zbus::interface(name = "org.bluez.Agent1")]
impl AutoAcceptAgent {
    async fn release(&self) {
        log::info!("agent released");
    }

    async fn request_pin_code(&self, device: OwnedObjectPath) -> Result<String, AgentError> {
        self.check_window(&device)?;
        log::info!("RequestPinCode for {} → 0000", device.as_str());
        Ok("0000".into())
    }

    async fn display_pin_code(&self, device: OwnedObjectPath, pincode: String) {
        log::info!("PIN for {}: {pincode}", device.as_str());
    }

    async fn request_passkey(&self, device: OwnedObjectPath) -> Result<u32, AgentError> {
        self.check_window(&device)?;
        log::info!("RequestPasskey for {} → 0", device.as_str());
        Ok(0)
    }

    async fn display_passkey(&self, device: OwnedObjectPath, passkey: u32, _entered: u16) {
        log::info!("passkey for {}: {passkey:06}", device.as_str());
    }

    async fn request_confirmation(
        &self,
        #[zbus(connection)] conn: &Connection,
        device: OwnedObjectPath,
        passkey: u32,
    ) -> Result<(), AgentError> {
        self.check_window(&device)?;
        log::info!("auto-confirming pairing with {} (passkey {passkey:06})", device.as_str());
        trust(conn, &device, &self.events).await;
        Ok(())
    }

    async fn request_authorization(&self, #[zbus(connection)] conn: &Connection, device: OwnedObjectPath) -> Result<(), AgentError> {
        self.check_window(&device)?;
        log::info!("auto-authorizing {}", device.as_str());
        trust(conn, &device, &self.events).await;
        Ok(())
    }

    /// Only reached by devices that are already paired. Audio (A2DP,
    /// AVRCP) stays open after the window, so a phone paired earlier (also by
    /// another agent) can connect. Other services are rejected: this agent
    /// is the system's default agent and must not open them. A device is
    /// marked trusted only during the window.
    async fn authorize_service(
        &self,
        #[zbus(connection)] conn: &Connection,
        device: OwnedObjectPath,
        uuid: String,
    ) -> Result<(), AgentError> {
        if !is_audio_service(&uuid) {
            log::warn!("rejected service {uuid} for {}: not an audio service", device.as_str());
            return Err(AgentError::Rejected(format!("service {uuid} not offered")));
        }
        log::info!("authorizing audio service {uuid} for {}", device.as_str());
        if self.window_open() {
            trust(conn, &device, &self.events).await;
        }
        Ok(())
    }

    async fn cancel(&self) {
        log::info!("pairing cancelled");
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn accepts_only_during_the_window() {
        let device = OwnedObjectPath::try_from("/org/bluez/hci0/dev_00_11_22_33_44_55").unwrap();
        let (events, _) = broadcast::channel(1);
        let agent = AutoAcceptAgent {
            events,
            deadline: Arc::new(Mutex::new(Instant::now() + Duration::from_secs(60))),
        };
        assert!(agent.check_window(&device).is_ok());
        // The service closes the window early.
        *agent.deadline.lock().unwrap() = Instant::now();
        assert!(matches!(agent.check_window(&device), Err(AgentError::Rejected(_))));
    }

    #[test]
    fn authorizes_audio_services_only() {
        assert!(is_audio_service(crate::bluez::A2DP_SINK_UUID));
        assert!(is_audio_service("0000110E-0000-1000-8000-00805F9B34FB")); // AVRCP
        assert!(!is_audio_service("00001124-0000-1000-8000-00805f9b34fb")); // HID
        assert!(!is_audio_service("00001116-0000-1000-8000-00805f9b34fb")); // PAN
        assert!(!is_audio_service("00001105-0000-1000-8000-00805f9b34fb")); // OBEX push
        assert!(!is_audio_service("0000110b-0000-1000-8000-00805f9b34fc"));
    }
}
