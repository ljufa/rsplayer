//! Service lifecycle: connect to `BlueZ`, register one A2DP sink endpoint per
//! codec and (optionally) a pairing agent, and undo it all on shutdown: the
//! registrations, the pairing settings and the adapter's name.
//!
//! One service is one registration with the `BlueZ` that runs at start. When
//! `BlueZ` restarts or the adapter goes away, the host shuts it down and
//! starts a new one (see [`crate::presence`]).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use tokio::sync::broadcast;
use zbus::Connection;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, Value};

use crate::agent::AutoAcceptAgent;
use crate::bluez::MediaTransportProxy;
use crate::bluez::{A2DP_SINK_UUID, AdapterProxy, AgentManagerProxy, MediaProxy};
use crate::codec::CodecKind;
use crate::endpoint::{Endpoint, Shared};
use crate::event::BluetoothEvent;
use crate::player::RemoteCommand;
use crate::sink::PcmSinkFactory;
use crate::volume::MAX_VOLUME;

const ENDPOINT_BASE: &str = "/rs/bluetooth/a2dp_sink";
const AGENT_PATH: &str = "/rs/bluetooth/agent";

/// Called on each stream thread before it starts reading, e.g. to raise its
/// priority or pin it to a core.
pub type ThreadStartHook = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone)]
pub struct BluetoothConfig {
    /// `BlueZ` adapter, e.g. "hci0".
    pub adapter: String,
    /// Bluetooth name to set. `None` keeps the adapter's current name.
    /// Restored when the service shuts down.
    pub alias: Option<String>,
    /// Open a pairing window at start (discoverable, accepting pairing).
    /// `None`: only already paired phones can connect until
    /// [`BluetoothService::open_pairing`] opens a window.
    pub pairing: Option<PairingConfig>,
    /// Codecs to offer, registered in this order. SBC is mandatory for A2DP
    /// and should always be included.
    pub codecs: Vec<CodecKind>,
    /// Follow the phone's track metadata and play status (AVRCP).
    pub metadata: bool,
    /// How late the host plays the audio it gets (buffer plus output
    /// latency). Reported to the phone, which can use it to keep video in
    /// sync.
    /// `None`: no delay reporting.
    ///
    /// Used only with `BlueZ` 5.79 or newer, detected at start. Older `BlueZ`
    /// cannot pass the value on: it refuses it and, if the endpoints offer
    /// delay reporting anyway, tells the phone 0 ms (with 5.72 a Pixel 10
    /// Pro's start burst then filled the buffer to 1.8 s). So there it stays
    /// off.
    pub output_delay: Option<Duration>,
    /// Run at the start of every stream thread (one per stream: socket
    /// read, decode, push to the sink). `None`: the thread keeps the
    /// process's scheduling.
    pub on_stream_thread_start: Option<ThreadStartHook>,
}

impl std::fmt::Debug for BluetoothConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BluetoothConfig")
            .field("adapter", &self.adapter)
            .field("alias", &self.alias)
            .field("pairing", &self.pairing)
            .field("codecs", &self.codecs)
            .field("metadata", &self.metadata)
            .field("output_delay", &self.output_delay)
            .field("on_stream_thread_start", &self.on_stream_thread_start.is_some())
            .finish()
    }
}

impl Default for BluetoothConfig {
    fn default() -> Self {
        Self {
            adapter: "hci0".into(),
            alias: None,
            pairing: None,
            codecs: CodecKind::defaults(),
            metadata: true,
            output_delay: None,
            on_stream_thread_start: None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PairingConfig {
    pub discoverable_secs: u32,
}

/// Adapter settings changed for the pairing window (`BlueZ` stores them),
/// restored on shutdown.
#[derive(Debug, Clone, Copy)]
struct AdapterBefore {
    pairable: bool,
    pairable_timeout: u32,
    discoverable_timeout: u32,
}

/// The adapter's name before the service set its own.
#[derive(Debug, Clone)]
struct AliasBefore {
    /// `None`: the system's name (`BlueZ` goes back to it for "").
    alias: Option<String>,
}

impl AliasBefore {
    /// `current`: the adapter's alias now, `system`: its system name, `ours`:
    /// the alias the service sets. An alias equal to ours is left over from a
    /// run that could not restore it (killed, or `BlueZ` gone): then the
    /// system's name is restored.
    fn new(current: String, system: &str, ours: &str) -> Self {
        let custom = current != system && current != ours && !current.is_empty();
        Self {
            alias: custom.then_some(current),
        }
    }

    /// The value to set on shutdown.
    fn value(&self) -> &str {
        self.alias.as_deref().unwrap_or("")
    }
}

/// How often a write `BlueZ` answers with `org.bluez.Error.Busy` is tried
/// again, and how long to wait in between.
const BUSY_RETRIES: u32 = 5;
const BUSY_RETRY_DELAY: Duration = Duration::from_millis(300);

/// `BlueZ` answers `org.bluez.Error.Busy` while a change of the same adapter
/// setting is still pending, for example one that a desktop's own Bluetooth
/// settings made at the same moment. Such a write is tried again a few
/// times. If it stays busy, the error says so.
async fn retry_busy<F, Fut>(what: &str, mut write: F) -> Result<()>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = zbus::Result<()>>,
{
    let mut tries = 0;
    loop {
        match write().await {
            Err(e) if is_busy(&e) && tries < BUSY_RETRIES => {
                tries += 1;
                log::debug!("{what}: BlueZ is busy, trying again ({tries}/{BUSY_RETRIES})");
                tokio::time::sleep(BUSY_RETRY_DELAY).await;
            }
            Err(e) if is_busy(&e) => {
                return Err(anyhow::Error::new(e).context(format!("{what}: another program changes the adapter at the same time")));
            }
            result => return Ok(result?),
        }
    }
}

/// `BlueZ`'s answer while another change of the adapter is pending.
fn is_busy(error: &zbus::Error) -> bool {
    matches!(error, zbus::Error::MethodError(name, ..) if name.as_str() == "org.bluez.Error.Busy")
}

/// Set up by the first pairing window and kept until shutdown.
struct Pairing {
    before: AdapterBefore,
    /// End of the current window, shared with the agent.
    deadline: Arc<std::sync::Mutex<std::time::Instant>>,
}

pub struct BluetoothService {
    conn: Connection,
    adapter_path: String,
    endpoints: Vec<OwnedObjectPath>,
    /// The adapter's name before [`BluetoothConfig::alias`] replaced it,
    /// restored on shutdown.
    alias_before: Option<AliasBefore>,
    /// Set once a pairing window was opened.
    pairing: tokio::sync::Mutex<Option<Pairing>>,
    events: broadcast::Sender<BluetoothEvent>,
    shared: Arc<Shared>,
    player_watch: Option<tokio::task::JoinHandle<()>>,
}

/// `delay` if the running `BlueZ` can report it to the phone, else `None`.
async fn delay_reporting(conn: &Connection, delay: Duration) -> Option<Duration> {
    use crate::bluez_version::{Version, detect};
    match detect(conn).await {
        Ok(version) if version >= Version::DELAY_REPORTING => {
            log::info!("BlueZ {version}: reporting a {} ms delay to phones", delay.as_millis());
            Some(delay)
        }
        Ok(version) => {
            log::info!("BlueZ {version}: no delay reporting (needs {})", Version::DELAY_REPORTING);
            None
        }
        Err(e) => {
            log::warn!("BlueZ version unknown ({e}): no delay reporting");
            None
        }
    }
}

/// Register the pairing agent, which accepts pairing until `deadline`.
/// Returns the adapter settings to restore on shutdown.
async fn set_up_pairing(
    conn: &Connection,
    adapter: &AdapterProxy<'_>,
    events: &broadcast::Sender<BluetoothEvent>,
    deadline: Arc<std::sync::Mutex<std::time::Instant>>,
) -> Result<AdapterBefore> {
    conn.object_server()
        .at(
            AGENT_PATH,
            AutoAcceptAgent {
                events: events.clone(),
                deadline,
            },
        )
        .await?;
    let agent_manager = AgentManagerProxy::new(conn).await?;
    let agent = ObjectPath::try_from(AGENT_PATH)?;
    agent_manager.register_agent(&agent, "NoInputNoOutput").await?;
    agent_manager.request_default_agent(&agent).await?;
    Ok(AdapterBefore {
        pairable: adapter.pairable().await?,
        pairable_timeout: adapter.pairable_timeout().await?,
        discoverable_timeout: adapter.discoverable_timeout().await?,
    })
}

impl BluetoothService {
    pub async fn start(
        config: BluetoothConfig,
        sink_factory: Arc<dyn PcmSinkFactory>,
        events: broadcast::Sender<BluetoothEvent>,
    ) -> Result<Self> {
        if config.codecs.is_empty() {
            bail!("no codecs configured");
        }
        for kind in &config.codecs {
            if let Err(e) = kind.available() {
                bail!("{} is not available: {e}", kind.name());
            }
        }
        let adapter_path = format!("/org/bluez/{}", config.adapter);
        let conn = Connection::system().await.context("connecting to the system D-Bus")?;

        // Not cached: the name is read back right after setting it.
        let adapter = AdapterProxy::builder(&conn)
            .path(adapter_path.as_str())?
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build()
            .await?;
        retry_busy("powering the adapter", || adapter.set_powered(true))
            .await
            .context("powering adapter (is bluetoothd running? are you in group 'bluetooth'? is it blocked, see rfkill?)")?;
        let address = adapter.address().await?;

        let output_delay = match config.output_delay {
            Some(delay) => delay_reporting(&conn, delay).await,
            None => None,
        };
        let shared = Arc::new(Shared::new(
            sink_factory,
            events.clone(),
            output_delay,
            config.on_stream_thread_start.clone(),
        ));
        // Another program receives Bluetooth audio too: the phone picks one
        // of the sinks, perhaps the other one. Start anyway, but say so.
        if adapter.uuids().await.unwrap_or_default().iter().any(|uuid| uuid.eq_ignore_ascii_case(A2DP_SINK_UUID)) {
            let _ = events.send(BluetoothEvent::Error {
                message: "another program already receives Bluetooth audio on this adapter (an A2DP sink, such as PipeWire, \
                          PulseAudio or BlueALSA), phones may connect to it instead. Turn it off, see the Bluetooth docs."
                    .to_string(),
            });
        }
        // The endpoints first, the name after: a start that fails here (and
        // is tried again later) leaves the adapter's name alone.
        let mut endpoints = Vec::new();
        let registered = register_endpoints(
            &conn,
            &adapter_path,
            &config.codecs,
            &shared,
            output_delay.is_some(),
            &mut endpoints,
        )
        .await;
        let alias_before = match (registered, &config.alias) {
            (Ok(()), None) => Ok(None),
            (Ok(()), Some(alias)) => {
                let before = AliasBefore::new(
                    adapter.alias().await.unwrap_or_default(),
                    &adapter.name().await.unwrap_or_default(),
                    alias,
                );
                retry_busy("setting the adapter's name", || adapter.set_alias(alias))
                    .await
                    .map(|()| Some(before))
            }
            (Err(e), _) => Err(e),
        };
        let alias_before = match alias_before {
            Ok(alias_before) => alias_before,
            Err(e) => {
                // Leave nothing behind for a start that is tried again.
                unregister_endpoints(&conn, &adapter_path, &endpoints).await;
                return Err(e);
            }
        };
        let name = adapter.alias().await.unwrap_or_default();
        log::info!("adapter {} ({address}) as {name:?}", config.adapter);

        let player_watch = config
            .metadata
            .then(|| tokio::spawn(crate::player::watch(conn.clone(), adapter_path.clone(), events.clone())));

        let _ = events.send(BluetoothEvent::Ready {
            adapter: config.adapter,
            address,
            name,
            codecs: config.codecs,
        });
        let service = Self {
            conn,
            adapter_path,
            endpoints,
            alias_before,
            pairing: tokio::sync::Mutex::new(None),
            events,
            shared,
            player_watch,
        };
        if let Some(pairing) = config.pairing
            && let Err(e) = service.open_pairing(pairing.discoverable_secs).await
        {
            service.shutdown().await;
            return Err(e);
        }
        Ok(service)
    }

    async fn adapter(&self) -> Result<AdapterProxy<'_>> {
        Ok(AdapterProxy::builder(&self.conn).path(self.adapter_path.as_str())?.build().await?)
    }

    /// Become discoverable and accept new phones for `seconds`. A window
    /// that is open already starts again. Sends
    /// [`BluetoothEvent::PairingWindow`].
    pub async fn open_pairing(&self, seconds: u32) -> Result<()> {
        let adapter = self.adapter().await?;
        let mut pairing = self.pairing.lock().await;
        let deadline = std::time::Instant::now() + Duration::from_secs(u64::from(seconds));
        if let Some(pairing) = pairing.as_ref() {
            *pairing.deadline.lock().expect("lock poisoned") = deadline;
        } else {
            let shared_deadline = Arc::new(std::sync::Mutex::new(deadline));
            let before = set_up_pairing(&self.conn, &adapter, &self.events, shared_deadline.clone()).await?;
            *pairing = Some(Pairing {
                before,
                deadline: shared_deadline,
            });
        }
        // Off first, so BlueZ starts both timeouts again. Both end with the
        // window: BlueZ turns them off by itself.
        retry_busy("discoverable off", || adapter.set_discoverable(false)).await?;
        retry_busy("pairable off", || adapter.set_pairable(false)).await?;
        retry_busy("pairable timeout", || adapter.set_pairable_timeout(seconds)).await?;
        retry_busy("pairable on", || adapter.set_pairable(true)).await?;
        retry_busy("discoverable timeout", || adapter.set_discoverable_timeout(seconds)).await?;
        retry_busy("discoverable on", || adapter.set_discoverable(true)).await?;
        log::info!("pairing window open for {seconds} s");
        let _ = self.events.send(BluetoothEvent::PairingWindow { seconds });
        Ok(())
    }

    /// End the pairing window now. Phones paired before still connect. Does
    /// nothing if the window is closed already.
    ///
    /// The first call, without a window opened before, makes sure none is
    /// open: the agent is registered (it refuses pairing and authorizes only
    /// audio) and the adapter is made not pairable and not discoverable. The
    /// adapter's settings are restored on shutdown.
    pub async fn close_pairing(&self) -> Result<()> {
        let adapter = self.adapter().await?;
        let mut pairing = self.pairing.lock().await;
        let now = std::time::Instant::now();
        let was_open = if let Some(pairing) = pairing.as_ref() {
            let mut deadline = pairing.deadline.lock().expect("lock poisoned");
            if *deadline <= now {
                return Ok(());
            }
            *deadline = now;
            true
        } else {
            let deadline = Arc::new(std::sync::Mutex::new(now));
            let before = set_up_pairing(&self.conn, &adapter, &self.events, deadline.clone()).await?;
            *pairing = Some(Pairing { before, deadline });
            false
        };
        retry_busy("discoverable off", || adapter.set_discoverable(false)).await?;
        retry_busy("pairable off", || adapter.set_pairable(false)).await?;
        if was_open {
            log::info!("pairing window closed");
            let _ = self.events.send(BluetoothEvent::PairingWindow { seconds: 0 });
        } else {
            log::info!("not accepting new pairings");
        }
        Ok(())
    }

    /// How many devices are paired with the adapter.
    pub async fn paired_devices(&self) -> Result<usize> {
        let manager = zbus::fdo::ObjectManagerProxy::builder(&self.conn)
            .destination("org.bluez")?
            .path("/")?
            .build()
            .await?;
        let prefix = format!("{}/", self.adapter_path);
        let mut paired = 0;
        for (path, interfaces) in manager.get_managed_objects().await? {
            let is_paired = interfaces
                .iter()
                .find(|(name, _)| name.as_str() == "org.bluez.Device1")
                .and_then(|(_, props)| props.get("Paired"))
                .and_then(|value| bool::try_from(value).ok())
                .unwrap_or(false);
            if path.as_str().starts_with(&prefix) && is_paired {
                paired += 1;
            }
        }
        Ok(paired)
    }

    /// Control the connected phone's player (all phones, if several).
    pub async fn control(&self, command: RemoteCommand) -> Result<()> {
        let players = crate::player::control(&self.conn, &self.adapter_path, command)
            .await
            .with_context(|| format!("sending {command:?} to the phone"))?;
        if players == 0 {
            bail!("no phone player connected (AVRCP)");
        }
        Ok(())
    }

    /// Set the absolute volume (0–[`MAX_VOLUME`]) of the connected phone(s):
    /// their volume slider follows, and a [`BluetoothEvent::VolumeChanged`]
    /// comes back. Unchanged values are not sent, so a host can forward its
    /// own volume events without bouncing values back and forth.
    pub async fn set_volume(&self, volume: u8) -> Result<()> {
        let volume = u16::from(volume.min(MAX_VOLUME));
        let mut set = 0;
        for path in self.shared.transports() {
            let transport = MediaTransportProxy::builder(&self.conn).path(path.as_str())?.build().await?;
            match transport.volume().await {
                Ok(current) if current == volume => set += 1,
                Ok(_) => {
                    transport.set_volume(volume).await.context("setting the phone's volume")?;
                    set += 1;
                }
                Err(_) => log::debug!("{path}: no absolute volume"),
            }
        }
        if set == 0 {
            bail!("no connected phone uses absolute volume");
        }
        Ok(())
    }

    /// Unregister everything and stop running sessions.
    pub async fn shutdown(self) {
        if let Some(task) = &self.player_watch {
            task.abort();
        }
        self.shared.stop_all();
        unregister_endpoints(&self.conn, &self.adapter_path, &self.endpoints).await;
        let pairing = self.pairing.lock().await.take();
        if let Some(Pairing { before, .. }) = pairing {
            if let Ok(adapter) = self.adapter().await {
                let _ = adapter.set_discoverable(false).await;
                let _ = adapter.set_discoverable_timeout(before.discoverable_timeout).await;
                let _ = adapter.set_pairable_timeout(before.pairable_timeout).await;
                let _ = adapter.set_pairable(before.pairable).await;
            }
            if let Ok(agent_manager) = AgentManagerProxy::new(&self.conn).await {
                let _ = agent_manager
                    .unregister_agent(&ObjectPath::from_static_str_unchecked(AGENT_PATH))
                    .await;
            }
        }
        if let Some(before) = &self.alias_before
            && let Ok(adapter) = self.adapter().await
        {
            let _ = adapter.set_alias(before.value()).await;
        }
        // Give watcher tasks a moment to stop their sessions and drop sinks.
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    }
}

/// Register one sink endpoint per codec. `endpoints` gets each registered
/// one, also when a later one fails.
async fn register_endpoints(
    conn: &Connection,
    adapter_path: &str,
    codecs: &[CodecKind],
    shared: &Arc<Shared>,
    delay_reporting: bool,
    endpoints: &mut Vec<OwnedObjectPath>,
) -> Result<()> {
    let media = MediaProxy::builder(conn).path(adapter_path)?.build().await?;
    for kind in codecs {
        let codec = kind.codec();
        let path = OwnedObjectPath::try_from(format!("{ENDPOINT_BASE}/{}", kind.slug()))?;
        conn.object_server()
            .at(
                path.as_str(),
                Endpoint {
                    codec: codec.clone(),
                    shared: shared.clone(),
                },
            )
            .await?;
        let mut props: HashMap<&str, Value<'_>> = HashMap::new();
        props.insert("UUID", Value::from(A2DP_SINK_UUID));
        props.insert("Codec", Value::from(kind.a2dp_id()));
        props.insert("Capabilities", Value::from(codec.capabilities()));
        if delay_reporting {
            props.insert("DelayReporting", Value::from(true));
        }
        if let Err(e) = media.register_endpoint(&path.as_ref(), props).await {
            bail!(
                "RegisterEndpoint ({}) failed: {e}\n\
                 Is another A2DP sink (BlueALSA, PipeWire or PulseAudio Bluetooth) already registered? Stop it first.",
                kind.name()
            );
        }
        log::info!("{} sink endpoint registered", kind.name());
        endpoints.push(path);
    }
    Ok(())
}

async fn unregister_endpoints(conn: &Connection, adapter_path: &str, endpoints: &[OwnedObjectPath]) {
    let media = async { MediaProxy::builder(conn).path(adapter_path)?.build().await };
    if let Ok(media) = media.await {
        for path in endpoints {
            let _ = media.unregister_endpoint(&path.as_ref()).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{AliasBefore, is_busy};

    #[test]
    fn recognizes_busy() {
        let busy = zbus::Error::MethodError(
            zbus::names::OwnedErrorName::try_from("org.bluez.Error.Busy").unwrap(),
            None,
            zbus::message::Message::method_call("/", "Get").unwrap().build(&()).unwrap(),
        );
        assert!(is_busy(&busy));
        assert!(!is_busy(&zbus::Error::InvalidReply));
    }

    /// The name to restore on shutdown.
    #[test]
    fn alias_to_restore() {
        // The system's name: restore by going back to it ("").
        assert_eq!(AliasBefore::new("raspberrypi".into(), "raspberrypi", "RSPlayer").value(), "");
        // A name the user set: restore it.
        assert_eq!(
            AliasBefore::new("Living room".into(), "raspberrypi", "RSPlayer").value(),
            "Living room"
        );
        // Ours, left over from a run that could not restore it.
        assert_eq!(AliasBefore::new("RSPlayer".into(), "raspberrypi", "RSPlayer").value(), "");
    }
}
