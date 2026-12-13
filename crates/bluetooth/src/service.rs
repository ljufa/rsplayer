//! Service lifecycle: connect to `BlueZ`, register one A2DP sink endpoint per
//! codec, and undo it all on shutdown.

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use tokio::sync::broadcast;
use zbus::Connection;
use zbus::zvariant::{OwnedObjectPath, Value};

use crate::bluez::{A2DP_SINK_UUID, AdapterProxy, MediaProxy};
use crate::codec::CodecKind;
use crate::endpoint::{Endpoint, Shared};
use crate::event::BluetoothEvent;
use crate::sink::PcmSinkFactory;

const ENDPOINT_BASE: &str = "/rs/bluetooth/a2dp_sink";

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
    /// Codecs to offer, registered in this order. SBC is mandatory for A2DP
    /// and should always be included.
    pub codecs: Vec<CodecKind>,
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
            .field("codecs", &self.codecs)
            .field("on_stream_thread_start", &self.on_stream_thread_start.is_some())
            .finish()
    }
}

impl Default for BluetoothConfig {
    fn default() -> Self {
        Self {
            adapter: "hci0".into(),
            alias: None,
            codecs: CodecKind::defaults(),
            on_stream_thread_start: None,
        }
    }
}

pub struct BluetoothService {
    conn: Connection,
    adapter_path: String,
    endpoints: Vec<OwnedObjectPath>,
    shared: Arc<Shared>,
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

        let shared = Arc::new(Shared::new(sink_factory, events.clone(), config.on_stream_thread_start.clone()));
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
            shared,
        })
    }

    /// Unregister everything and stop running sessions.
    pub async fn shutdown(self) {
        self.shared.stop_all();
        let media = async { MediaProxy::builder(&self.conn).path(self.adapter_path.as_str())?.build().await };
        if let Ok(media) = media.await {
            for path in &self.endpoints {
                let _ = media.unregister_endpoint(&path.as_ref()).await;
            }
        }
        // Give watcher tasks a moment to stop their sessions and drop sinks.
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    }
}
