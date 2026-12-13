//! Service lifecycle: connect to `BlueZ`, register one A2DP sink endpoint per
//! codec and (optionally) a pairing agent, and undo it all on shutdown.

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
    /// Bluetooth name to set. `None` keeps the adapter's current name
    /// (`BlueZ` stores it persistently, so setting it outlives this process).
    pub alias: Option<String>,
    /// Become discoverable and accept pairing. `None`: only already paired
    /// (trusted) phones can connect.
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

pub struct BluetoothService {
    conn: Connection,
    adapter_path: String,
    endpoints: Vec<OwnedObjectPath>,
    /// Set if a pairing window was opened.
    adapter_before: Option<AdapterBefore>,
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

/// Register the pairing agent and make the adapter discoverable and pairable
/// for the window. Returns the adapter settings to restore on shutdown.
async fn open_pairing_window(
    conn: &Connection,
    adapter: &AdapterProxy<'_>,
    pairing: PairingConfig,
    events: &broadcast::Sender<BluetoothEvent>,
) -> Result<AdapterBefore> {
    let window = Duration::from_secs(u64::from(pairing.discoverable_secs));
    conn.object_server()
        .at(
            AGENT_PATH,
            AutoAcceptAgent {
                events: events.clone(),
                deadline: std::time::Instant::now() + window,
            },
        )
        .await?;
    let agent_manager = AgentManagerProxy::new(conn).await?;
    let agent = ObjectPath::try_from(AGENT_PATH)?;
    agent_manager.register_agent(&agent, "NoInputNoOutput").await?;
    agent_manager.request_default_agent(&agent).await?;
    let before = AdapterBefore {
        pairable: adapter.pairable().await?,
        pairable_timeout: adapter.pairable_timeout().await?,
        discoverable_timeout: adapter.discoverable_timeout().await?,
    };
    // Both end with the window: BlueZ turns them off by itself.
    adapter.set_pairable_timeout(pairing.discoverable_secs).await?;
    adapter.set_pairable(true).await?;
    adapter.set_discoverable_timeout(pairing.discoverable_secs).await?;
    adapter.set_discoverable(true).await?;
    let _ = events.send(BluetoothEvent::PairingWindow {
        seconds: pairing.discoverable_secs,
    });
    Ok(before)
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
        adapter
            .set_powered(true)
            .await
            .context("powering adapter (is bluetoothd running? are you in group 'bluetooth'?)")?;
        if let Some(alias) = &config.alias {
            adapter.set_alias(alias).await?;
        }
        let address = adapter.address().await?;
        let name = adapter.alias().await.unwrap_or_default();
        log::info!("adapter {} ({address}) as {name:?}", config.adapter);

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
        let media = MediaProxy::builder(&conn).path(adapter_path.as_str())?.build().await?;
        let mut endpoints = Vec::new();
        for kind in &config.codecs {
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
            if output_delay.is_some() {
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

        let adapter_before = match config.pairing {
            Some(pairing) => Some(open_pairing_window(&conn, &adapter, pairing, &events).await?),
            None => None,
        };

        let player_watch = config
            .metadata
            .then(|| tokio::spawn(crate::player::watch(conn.clone(), adapter_path.clone(), events.clone())));

        let _ = events.send(BluetoothEvent::Ready {
            adapter: config.adapter,
            address,
            name,
            codecs: config.codecs,
        });
        Ok(Self {
            conn,
            adapter_path,
            endpoints,
            adapter_before,
            shared,
            player_watch,
        })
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
        let media = async { MediaProxy::builder(&self.conn).path(self.adapter_path.as_str())?.build().await };
        if let Ok(media) = media.await {
            for path in &self.endpoints {
                let _ = media.unregister_endpoint(&path.as_ref()).await;
            }
        }
        if let Some(before) = self.adapter_before {
            let adapter = async { AdapterProxy::builder(&self.conn).path(self.adapter_path.as_str())?.build().await };
            if let Ok(adapter) = adapter.await {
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
        // Give watcher tasks a moment to stop their sessions and drop sinks.
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    }
}
