//! `BlueZ` D-Bus proxies (the parts of the `BlueZ` API this crate calls).
//!
//! Reference: `BlueZ` `doc/org.bluez.*.rst` (Adapter1, Media1, `MediaEndpoint1`,
//! `MediaTransport1`, `MediaPlayer1`, `AgentManager1`, Agent1, Device1).

use std::collections::HashMap;

use zbus::zvariant::{ObjectPath, OwnedFd, OwnedObjectPath, OwnedValue, Value};

/// A2DP sink service class UUID: we *receive* audio.
pub const A2DP_SINK_UUID: &str = "0000110b-0000-1000-8000-00805f9b34fb";

#[zbus::proxy(interface = "org.bluez.Adapter1", default_service = "org.bluez")]
pub trait Adapter {
    #[zbus(property)]
    fn address(&self) -> zbus::Result<String>;
    #[zbus(property)]
    fn set_powered(&self, value: bool) -> zbus::Result<()>;
    #[zbus(property)]
    fn powered(&self) -> zbus::Result<bool>;
    #[zbus(property)]
    fn set_alias(&self, value: &str) -> zbus::Result<()>;
    #[zbus(property)]
    fn alias(&self) -> zbus::Result<String>;
    /// The system's name for the adapter. Setting the alias to "" goes back
    /// to it.
    #[zbus(property)]
    fn name(&self) -> zbus::Result<String>;
    /// The services the adapter offers, among them [`A2DP_SINK_UUID`] while
    /// any program has an A2DP sink endpoint registered.
    #[zbus(property, name = "UUIDs")]
    fn uuids(&self) -> zbus::Result<Vec<String>>;
    #[zbus(property)]
    fn set_pairable(&self, value: bool) -> zbus::Result<()>;
    #[zbus(property)]
    fn pairable(&self) -> zbus::Result<bool>;
    #[zbus(property)]
    fn set_pairable_timeout(&self, value: u32) -> zbus::Result<()>;
    #[zbus(property)]
    fn pairable_timeout(&self) -> zbus::Result<u32>;
    #[zbus(property)]
    fn set_discoverable(&self, value: bool) -> zbus::Result<()>;
    #[zbus(property)]
    fn discoverable(&self) -> zbus::Result<bool>;
    #[zbus(property)]
    fn set_discoverable_timeout(&self, value: u32) -> zbus::Result<()>;
    #[zbus(property)]
    fn discoverable_timeout(&self) -> zbus::Result<u32>;
}

/// `org.bluez.Media1` lives on the adapter object (e.g. `/org/bluez/hci0`).
#[zbus::proxy(interface = "org.bluez.Media1", default_service = "org.bluez")]
pub trait Media {
    fn register_endpoint(&self, endpoint: &ObjectPath<'_>, properties: HashMap<&str, Value<'_>>) -> zbus::Result<()>;
    fn unregister_endpoint(&self, endpoint: &ObjectPath<'_>) -> zbus::Result<()>;
}

#[zbus::proxy(interface = "org.bluez.AgentManager1", default_service = "org.bluez", default_path = "/org/bluez")]
pub trait AgentManager {
    fn register_agent(&self, agent: &ObjectPath<'_>, capability: &str) -> zbus::Result<()>;
    fn request_default_agent(&self, agent: &ObjectPath<'_>) -> zbus::Result<()>;
    fn unregister_agent(&self, agent: &ObjectPath<'_>) -> zbus::Result<()>;
}

#[zbus::proxy(interface = "org.bluez.Device1", default_service = "org.bluez")]
pub trait Device {
    #[zbus(property)]
    fn alias(&self) -> zbus::Result<String>;
    #[zbus(property)]
    fn set_trusted(&self, value: bool) -> zbus::Result<()>;
    #[zbus(property)]
    fn trusted(&self) -> zbus::Result<bool>;
}

#[zbus::proxy(interface = "org.bluez.MediaTransport1", default_service = "org.bluez")]
pub trait MediaTransport {
    /// Only succeeds while `State` is "pending" (the phone started streaming).
    /// Returns the L2CAP SEQPACKET socket plus read/write MTU.
    fn try_acquire(&self) -> zbus::Result<(OwnedFd, u16, u16)>;
    fn release(&self) -> zbus::Result<()>;

    /// "idle" | "pending" | "active"
    #[zbus(property)]
    fn state(&self) -> zbus::Result<String>;
    /// Codec-specific configuration blob (4 bytes for SBC).
    #[zbus(property)]
    fn configuration(&self) -> zbus::Result<Vec<u8>>;
    #[zbus(property)]
    fn device(&self) -> zbus::Result<OwnedObjectPath>;
    /// AVRCP absolute volume, 0–127. Only present when the phone uses it.
    /// Setting it moves the phone's volume slider.
    #[zbus(property)]
    fn volume(&self) -> zbus::Result<u16>;
    #[zbus(property)]
    fn set_volume(&self, value: u16) -> zbus::Result<()>;
    /// Receiver delay in 1/10 ms, reported to the phone (A/V sync). Needs
    /// `DelayReporting` on the endpoint.
    #[zbus(property)]
    fn delay(&self) -> zbus::Result<u16>;
    #[zbus(property)]
    fn set_delay(&self, value: u16) -> zbus::Result<()>;
}

/// The phone's media player (AVRCP), `/org/bluez/hciN/dev_…/playerN`.
#[zbus::proxy(interface = "org.bluez.MediaPlayer1", default_service = "org.bluez")]
pub trait MediaPlayer {
    /// Title, Artist, Album and Genre are strings. `TrackNumber`, `NumberOfTracks` and Duration (ms) are u32.
    #[zbus(property)]
    fn track(&self) -> zbus::Result<HashMap<String, OwnedValue>>;
    /// "playing" | "stopped" | "paused" | "forward-seek" | "reverse-seek" | "error"
    #[zbus(property)]
    fn status(&self) -> zbus::Result<String>;
    /// Milliseconds, updated by the phone only now and then.
    #[zbus(property)]
    fn position(&self) -> zbus::Result<u32>;
    #[zbus(property)]
    fn device(&self) -> zbus::Result<OwnedObjectPath>;

    fn play(&self) -> zbus::Result<()>;
    fn pause(&self) -> zbus::Result<()>;
    fn stop(&self) -> zbus::Result<()>;
    fn next(&self) -> zbus::Result<()>;
    fn previous(&self) -> zbus::Result<()>;
    /// Runs until another method is called.
    fn fast_forward(&self) -> zbus::Result<()>;
    /// Runs until another method is called.
    fn rewind(&self) -> zbus::Result<()>;
}
