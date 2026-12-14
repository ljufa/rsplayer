//! Whether `BlueZ` runs and has the adapter, and when that may have changed.
//!
//! [`BluetoothService::start`](crate::BluetoothService::start) registers with
//! the `BlueZ` that runs at that moment. When `bluetoothd` restarts, the
//! registration is gone. When the adapter appears later (a USB dongle
//! plugged in, a built-in adapter that comes up after the host) there was
//! nothing to register with. A host follows [`Bluez::state`] with
//! [`BluezWatch`] and starts the service again once it is
//! [`BluezState::Ready`].

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use futures_util::StreamExt;
use zbus::{Connection, MatchRule, MessageStream, message::Type};

/// The system D-Bus socket, unless `DBUS_SYSTEM_BUS_ADDRESS` names another.
const SYSTEM_BUS_SOCKET: &str = "/run/dbus/system_bus_socket";

/// Whether this system has a system D-Bus to talk to `BlueZ` over.
///
/// Without one (a container, for example) Bluetooth input cannot work. Only
/// checks that the socket exists: whether `BlueZ` runs is [`Bluez::state`].
#[must_use]
pub fn system_bus_present() -> bool {
    // A socket path is checked. Other addresses (abstract sockets, TCP)
    // cannot be checked without connecting and count as present.
    std::env::var("DBUS_SYSTEM_BUS_ADDRESS").map_or_else(
        |_| Path::new(SYSTEM_BUS_SOCKET).exists(),
        |address| {
            address
                .split(';')
                .any(|a| socket_path(a).map_or_else(|| !a.trim().is_empty(), |path| Path::new(path).exists()))
        },
    )
}

/// The socket path of a D-Bus address like `unix:path=/run/dbus/socket`.
fn socket_path(address: &str) -> Option<&str> {
    address.strip_prefix("unix:")?.split(',').find_map(|kv| kv.strip_prefix("path="))
}

/// What `BlueZ` offers for an adapter right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BluezState {
    /// `bluetoothd` does not run. `installed`: D-Bus could start it, so the
    /// `bluez` package is installed.
    NotRunning { installed: bool },
    /// `BlueZ` runs, but does not have the adapter: not plugged in, or not
    /// found by the kernel.
    NoAdapter,
    /// `BlueZ` runs and has the adapter. Registering can still fail, for
    /// example when the adapter is blocked (rfkill), see [`Bluez::powered`].
    Ready,
}

/// A connection to the system D-Bus, to follow `BlueZ`.
pub struct Bluez {
    conn: Connection,
}

impl Bluez {
    /// Connect to the system D-Bus.
    pub async fn connect() -> Result<Self> {
        Ok(Self {
            conn: Connection::system().await.context("connecting to the system D-Bus")?,
        })
    }

    /// What `BlueZ` offers for `adapter` (e.g. "hci0").
    pub async fn state(&self, adapter: &str) -> BluezState {
        if self.adapter_present(adapter).await {
            return BluezState::Ready;
        }
        let Ok(dbus) = zbus::fdo::DBusProxy::new(&self.conn).await else {
            return BluezState::NotRunning { installed: false };
        };
        let Ok(name) = zbus::names::BusName::from_static_str("org.bluez") else {
            return BluezState::NotRunning { installed: false };
        };
        if dbus.name_has_owner(name).await.unwrap_or(false) {
            return BluezState::NoAdapter;
        }
        let installed = dbus
            .list_activatable_names()
            .await
            .is_ok_and(|names| names.iter().any(|n| n.as_str() == "org.bluez"));
        BluezState::NotRunning { installed }
    }

    /// Whether `adapter` is switched on. Off when it is blocked (rfkill) or
    /// switched off by another program. `None` when there is no such adapter.
    pub async fn powered(&self, adapter: &str) -> Option<bool> {
        let proxy = async {
            zbus::fdo::PropertiesProxy::builder(&self.conn)
                .destination("org.bluez")?
                .path(format!("/org/bluez/{adapter}"))?
                .cache_properties(zbus::proxy::CacheProperties::No)
                .build()
                .await
        };
        let interface = zbus::names::InterfaceName::from_static_str("org.bluez.Adapter1").ok()?;
        let value = proxy.await.ok()?.get(interface, "Powered").await.ok()?;
        bool::try_from(value).ok()
    }

    async fn adapter_present(&self, adapter: &str) -> bool {
        let path = format!("/org/bluez/{adapter}");
        let manager = async {
            zbus::fdo::ObjectManagerProxy::builder(&self.conn)
                .destination("org.bluez")?
                .path("/")?
                .cache_properties(zbus::proxy::CacheProperties::No)
                .build()
                .await
        };
        let Ok(manager) = manager.await else {
            return false;
        };
        // Fails while BlueZ does not run.
        manager.get_managed_objects().await.is_ok_and(|objects| {
            objects
                .iter()
                .any(|(p, interfaces)| p.as_str() == path && interfaces.keys().any(|i| i.as_str() == "org.bluez.Adapter1"))
        })
    }

    /// Follow changes. Check [`Self::state`] after this, so no change
    /// between the check and the subscription is missed.
    pub async fn watch(&self) -> Result<BluezWatch> {
        BluezWatch::new(&self.conn).await
    }
}

/// Signals after which [`Bluez::state`] or [`Bluez::powered`] may have
/// changed: `BlueZ` starting or stopping, objects appearing or disappearing
/// (adapters among them), and adapter properties.
pub struct BluezWatch {
    owner: MessageStream,
    objects: MessageStream,
    adapter: MessageStream,
}

impl BluezWatch {
    async fn new(conn: &Connection) -> Result<Self> {
        let owner = MatchRule::builder()
            .msg_type(Type::Signal)
            .sender("org.freedesktop.DBus")?
            .interface("org.freedesktop.DBus")?
            .member("NameOwnerChanged")?
            .add_arg("org.bluez")?
            .build();
        // BlueZ's object manager is at "/". The sender is left out: BlueZ's
        // unique name changes when it restarts. Another service's object
        // manager at "/" only causes an extra check.
        let objects = MatchRule::builder()
            .msg_type(Type::Signal)
            .interface("org.freedesktop.DBus.ObjectManager")?
            .path("/")?
            .build();
        // Any adapter's properties: another adapter's only cause an extra
        // check.
        let properties = MatchRule::builder()
            .msg_type(Type::Signal)
            .interface("org.freedesktop.DBus.Properties")?
            .member("PropertiesChanged")?
            .path_namespace("/org/bluez")?
            .add_arg("org.bluez.Adapter1")?
            .build();
        Ok(Self {
            owner: MessageStream::for_match_rule(owner, conn, None)
                .await
                .context("watching BlueZ start and stop")?,
            objects: MessageStream::for_match_rule(objects, conn, None)
                .await
                .context("watching Bluetooth adapters")?,
            adapter: MessageStream::for_match_rule(properties, conn, None)
                .await
                .context("watching the Bluetooth adapter")?,
        })
    }

    /// Wait for the next signal that may change [`Bluez::state`], or at
    /// most `timeout`.
    pub async fn changed(&mut self, timeout: Duration) -> Change {
        tokio::select! {
            msg = self.owner.next() => if msg.is_some() { Change::Restarted } else { Change::Closed },
            msg = self.objects.next() => if msg.is_some() { Change::Objects } else { Change::Closed },
            msg = self.adapter.next() => if msg.is_some() { Change::Adapter } else { Change::Closed },
            () = tokio::time::sleep(timeout) => Change::Timeout,
        }
    }
}

/// What [`BluezWatch::changed`] saw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// `BlueZ` started or stopped. Whatever was registered with it is gone.
    Restarted,
    /// An object appeared or went away, maybe the adapter.
    Objects,
    /// A property of an adapter changed, maybe whether it is on.
    Adapter,
    /// Nothing happened within the timeout.
    Timeout,
    /// The connection to the system D-Bus is gone.
    Closed,
}

#[cfg(test)]
mod tests {
    #[test]
    fn system_bus_from_the_environment() {
        let dir = std::env::temp_dir();
        // Only the existence of the path counts, not what it is.
        let existing = format!("unix:path={}", dir.display());
        let missing = "unix:path=/nonexistent/system_bus_socket";
        // SAFETY: this test is the only one in the crate that touches the
        // environment.
        unsafe { std::env::set_var("DBUS_SYSTEM_BUS_ADDRESS", format!("{missing};{existing}")) };
        assert!(super::system_bus_present());
        unsafe { std::env::set_var("DBUS_SYSTEM_BUS_ADDRESS", missing) };
        assert!(!super::system_bus_present());
        unsafe { std::env::set_var("DBUS_SYSTEM_BUS_ADDRESS", "tcp:host=localhost,port=1") };
        assert!(super::system_bus_present(), "cannot be checked without connecting");
        unsafe { std::env::remove_var("DBUS_SYSTEM_BUS_ADDRESS") };
    }

    /// Against the machine's own `BlueZ`, read-only. Run by hand:
    /// `cargo test -p bluetooth -- --ignored finds_the_local_adapter`.
    #[tokio::test]
    #[ignore = "needs a system D-Bus with BlueZ and an adapter hci0"]
    async fn finds_the_local_adapter() {
        use super::BluezState;
        let bluez = super::Bluez::connect().await.unwrap();
        let mut watch = bluez.watch().await.unwrap();
        assert_eq!(bluez.state("hci0").await, BluezState::Ready);
        assert_eq!(bluez.state("hci99").await, BluezState::NoAdapter);
        assert_eq!(bluez.powered("hci0").await, Some(true));
        assert_eq!(bluez.powered("hci99").await, None);
        assert_eq!(watch.changed(std::time::Duration::from_millis(100)).await, super::Change::Timeout);
    }
}
