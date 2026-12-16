//! Which `BlueZ` is running. `BlueZ` has no version or feature flag on D-Bus, so
//! ask the bus who owns `org.bluez`, read that process's command line (world
//! readable, unlike `/proc/<pid>/exe`) and run `bluetoothd --version`.
//!
//! Used for delay reporting: a sink can set the transport's `Delay` only
//! from `BlueZ` 5.79 on (commit 6847b38). Older versions refuse it, and if the
//! endpoint offers delay reporting anyway, they report 0 ms to the phone.

use std::fmt;
use std::time::Duration;

use zbus::Connection;
use zbus::names::BusName;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
}

impl Version {
    /// First `BlueZ` that lets an A2DP sink set the transport's `Delay`.
    pub const DELAY_REPORTING: Version = Version { major: 5, minor: 79 };

    /// `bluetoothd --version` prints e.g. "5.72".
    pub fn parse(s: &str) -> Option<Self> {
        let (major, minor) = s.trim().split_once('.')?;
        let minor: String = minor.chars().take_while(char::is_ascii_digit).collect();
        Some(Self {
            major: major.parse().ok()?,
            minor: minor.parse().ok()?,
        })
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

/// How long `bluetoothd --version` may take.
const VERSION_TIMEOUT: Duration = Duration::from_secs(2);

/// The running `BlueZ`'s version. `Err` says why it could not be found.
pub async fn detect(conn: &Connection) -> Result<Version, String> {
    let dbus = zbus::fdo::DBusProxy::new(conn).await.map_err(|e| e.to_string())?;
    let name = BusName::try_from("org.bluez").map_err(|e| e.to_string())?;
    let pid = dbus
        .get_connection_unix_process_id(name)
        .await
        .map_err(|e| format!("bluetoothd's process: {e}"))?;
    let cmdline = tokio::fs::read(format!("/proc/{pid}/cmdline"))
        .await
        .map_err(|e| format!("/proc/{pid}/cmdline: {e}"))?;
    let exe = cmdline
        .split(|&b| b == 0)
        .next()
        .filter(|s| !s.is_empty())
        .ok_or("empty command line")?;
    let exe = String::from_utf8_lossy(exe).into_owned();
    // In a container the PID is the host's, so it may belong to another
    // program here. Run only bluetoothd.
    if !is_bluetoothd(&exe) {
        return Err(format!("org.bluez is owned by {exe:?}, not bluetoothd"));
    }
    let run = tokio::process::Command::new(&exe).arg("--version").kill_on_drop(true).output();
    let output = tokio::time::timeout(VERSION_TIMEOUT, run)
        .await
        .map_err(|_| format!("{exe} --version did not finish in {} s", VERSION_TIMEOUT.as_secs()))?
        .map_err(|e| format!("{exe} --version: {e}"))?;
    let text = String::from_utf8_lossy(&output.stdout);
    Version::parse(&text).ok_or_else(|| format!("{exe} --version printed {text:?}"))
}

fn is_bluetoothd(exe: &str) -> bool {
    std::path::Path::new(exe).file_name().is_some_and(|name| name == "bluetoothd")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_only_bluetoothd() {
        assert!(is_bluetoothd("/usr/libexec/bluetooth/bluetoothd"));
        assert!(is_bluetoothd("bluetoothd"));
        assert!(!is_bluetoothd("/usr/bin/rsplayer"));
        assert!(!is_bluetoothd("/usr/bin/bluetoothd-helper"));
    }

    #[test]
    fn parses_and_compares() {
        assert_eq!(Version::parse("5.72\n"), Some(Version { major: 5, minor: 72 }));
        assert_eq!(Version::parse("5.82"), Some(Version { major: 5, minor: 82 }));
        assert_eq!(Version::parse("5.85-rc1"), Some(Version { major: 5, minor: 85 }));
        assert_eq!(Version::parse("bluetoothd"), None);
        assert!(Version::parse("5.72").unwrap() < Version::DELAY_REPORTING);
        assert!(Version::parse("5.79").unwrap() >= Version::DELAY_REPORTING);
        assert!(Version::parse("6.0").unwrap() > Version::DELAY_REPORTING);
    }
}
