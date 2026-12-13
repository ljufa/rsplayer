//! `org.bluez.MediaEndpoint1`, one object per codec, plus the per-transport
//! watcher that acquires the audio socket when the phone starts streaming.
//!
//! Flow:
//! 1. Phone connects → `BlueZ` calls `SetConfiguration(transport, props)` on the
//!    endpoint of the codec the phone chose.
//! 2. Phone presses play → transport `State` becomes "pending".
//! 3. We call `TryAcquire` → get the L2CAP socket → stream on its own thread.
//! 4. Phone pauses (for a while) → `State` becomes "idle" → stop, `Release`.
//! 5. Phone disconnects or switches codec → `BlueZ` calls `ClearConfiguration(transport)`.

// The D-Bus interfaces below: zbus calls their methods as async (also the ones
// that never await), and underscore parameters are part of BlueZ's signatures.
#![allow(clippy::unused_async, clippy::unused_async_trait_impl, clippy::used_underscore_binding)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use futures_util::StreamExt;
use tokio::sync::{broadcast, oneshot};
use tokio::task::JoinHandle;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};
use zbus::{Connection, fdo};

use crate::bluez::{DeviceProxy, MediaTransportProxy};
use crate::codec::A2dpCodec;
use crate::event::{BluetoothEvent, CodecInfo};
use crate::service::ThreadStartHook;
use crate::session::{self, Session};
use crate::sink::{PcmSink, PcmSinkFactory};

/// State shared by all endpoints of one service.
pub struct Shared {
    pub sink_factory: Arc<dyn PcmSinkFactory>,
    pub events: broadcast::Sender<BluetoothEvent>,
    /// Run at the start of every stream thread.
    pub on_stream_thread_start: Option<ThreadStartHook>,
    /// Transport path → its watcher task.
    watchers: Mutex<HashMap<String, Watcher>>,
    /// Watchers told to stop, possibly still sending their last events.
    closing: Mutex<Vec<JoinHandle<()>>>,
}

struct Watcher {
    shutdown: oneshot::Sender<()>,
    task: JoinHandle<()>,
}

impl Shared {
    pub fn new(
        sink_factory: Arc<dyn PcmSinkFactory>,
        events: broadcast::Sender<BluetoothEvent>,
        on_stream_thread_start: Option<ThreadStartHook>,
    ) -> Self {
        Self {
            sink_factory,
            events,
            on_stream_thread_start,
            watchers: Mutex::new(HashMap::new()),
            closing: Mutex::new(Vec::new()),
        }
    }

    /// Our configured transports (one per connected phone).
    pub fn transports(&self) -> Vec<String> {
        self.watchers.lock().unwrap().keys().cloned().collect()
    }

    fn stop_watcher(&self, transport: &str) {
        let watcher = self.watchers.lock().unwrap().remove(transport);
        if let Some(watcher) = watcher {
            self.stop(watcher);
        }
    }

    pub fn stop_all(&self) {
        let watchers: Vec<_> = self.watchers.lock().unwrap().drain().map(|(_, w)| w).collect();
        for watcher in watchers {
            self.stop(watcher);
        }
    }

    fn stop(&self, watcher: Watcher) {
        let _ = watcher.shutdown.send(());
        let mut closing = self.closing.lock().unwrap();
        closing.retain(|task| !task.is_finished());
        closing.push(watcher.task);
    }
}

pub struct Endpoint {
    pub codec: Arc<dyn A2dpCodec>,
    pub shared: Arc<Shared>,
}

#[zbus::interface(name = "org.bluez.MediaEndpoint1")]
impl Endpoint {
    async fn set_configuration(
        &self,
        #[zbus(connection)] conn: &Connection,
        transport: OwnedObjectPath,
        _properties: HashMap<String, OwnedValue>,
    ) -> fdo::Result<()> {
        log::info!("{} SetConfiguration: {}", self.codec.kind().name(), transport.as_str());
        self.shared.stop_watcher(transport.as_str());
        // A phone switching codec closes one transport and configures the
        // next. The closed one's last events (`StreamStopped`,
        // `TransportClosed`) must come before the new one's `Connected`.
        let closing = std::mem::take(&mut *self.shared.closing.lock().unwrap());
        let (tx, rx) = oneshot::channel();
        let path = transport.to_string();
        let task = tokio::spawn({
            let watch = watch_transport(conn.clone(), transport, self.codec.clone(), self.shared.clone(), rx);
            async move {
                for task in closing {
                    let _ = task.await;
                }
                watch.await;
            }
        });
        self.shared.watchers.lock().unwrap().insert(path, Watcher { shutdown: tx, task });
        Ok(())
    }

    async fn select_configuration(&self, capabilities: Vec<u8>) -> fdo::Result<Vec<u8>> {
        let name = self.codec.kind().name();
        let config = self
            .codec
            .select_configuration(&capabilities)
            .ok_or_else(|| fdo::Error::InvalidArgs(format!("unusable {name} capabilities {capabilities:02x?}")))?;
        log::info!("SelectConfiguration → {}", self.codec.describe(&config));
        Ok(config)
    }

    async fn clear_configuration(&self, transport: OwnedObjectPath) -> fdo::Result<()> {
        log::info!("ClearConfiguration: {}", transport.as_str());
        self.shared.stop_watcher(transport.as_str());
        Ok(())
    }

    async fn release(&self) -> fdo::Result<()> {
        log::info!("{} endpoint released by BlueZ", self.codec.kind().name());
        self.shared.stop_all();
        Ok(())
    }
}

/// A stream thread. It hands the sink back when it ends.
struct Active {
    stop: Arc<AtomicBool>,
    done: oneshot::Receiver<Option<Box<dyn PcmSink>>>,
    events: broadcast::Sender<BluetoothEvent>,
}

impl Active {
    /// Stop the session and get the sink back for the next one.
    async fn finish(mut self) -> Option<Box<dyn PcmSink>> {
        self.stop.store(true, Ordering::Relaxed);
        let done = (&mut self.done).await;
        self.ended(done)
    }

    /// The sink back from a session that ended, whether stopped or on its
    /// own.
    fn ended(self, done: Result<Option<Box<dyn PcmSink>>, oneshot::error::RecvError>) -> Option<Box<dyn PcmSink>> {
        if let Ok(sink) = done {
            return sink;
        }
        // The thread dropped the sender without sending: it panicked (the
        // panic message went to stderr). The sink went with it.
        log::error!("stream session panicked");
        let _ = self.events.send(BluetoothEvent::Error {
            message: "stream: the stream thread panicked".into(),
        });
        None
    }
}

async fn watch_transport(
    conn: Connection,
    path: OwnedObjectPath,
    codec: Arc<dyn A2dpCodec>,
    shared: Arc<Shared>,
    mut shutdown: oneshot::Receiver<()>,
) {
    if let Err(e) = watch_transport_inner(&conn, &path, codec, &shared, &mut shutdown).await {
        log::warn!("transport {}: {e}", path.as_str());
        let _ = shared.events.send(BluetoothEvent::Error {
            message: format!("transport: {e}"),
        });
    }
}

#[allow(clippy::too_many_lines)] // one state machine, easier to follow in one piece
async fn watch_transport_inner(
    conn: &Connection,
    path: &OwnedObjectPath,
    codec: Arc<dyn A2dpCodec>,
    shared: &Arc<Shared>,
    shutdown: &mut oneshot::Receiver<()>,
) -> anyhow::Result<()> {
    let transport = MediaTransportProxy::builder(conn).path(path.clone())?.build().await?;
    let config = transport.configuration().await?;
    let device = match transport.device().await {
        Ok(dev) => async { DeviceProxy::builder(conn).path(dev)?.build().await?.alias().await }
            .await
            .unwrap_or_default(),
        Err(_) => String::new(),
    };
    let format = codec
        .stream_format(&config)
        .ok_or_else(|| anyhow::anyhow!("unusable configuration {config:02x?}"))?;
    let codec_info = CodecInfo {
        kind: codec.kind(),
        description: codec.describe(&config),
        format,
    };
    log::info!("connected: {device:?}, {}", codec_info.description);
    let _ = shared.events.send(BluetoothEvent::Connected {
        device: device.clone(),
        codec: codec_info,
    });

    // Absent when the phone does not use absolute volume.
    let mut volume_changes = transport.receive_volume_changed().await;
    match transport.volume().await {
        Ok(volume) => {
            let _ = shared.events.send(BluetoothEvent::VolumeChanged {
                device: device.clone(),
                volume: avrcp_volume(volume),
            });
        }
        Err(e) => log::debug!("no absolute volume: {e}"),
    }

    let mut changes = transport.receive_state_changed().await;
    // From here on, errors end the loop instead of returning, so the session
    // stops and `TransportClosed` follows the `Connected` sent above.
    let mut state = transport.state().await.unwrap_or_else(|e| {
        log::warn!("transport state: {e}");
        String::new()
    });
    let mut active: Option<Active> = None;
    // Other property changes (volume) also wake the state stream.
    let mut logged_state = String::new();
    // Kept open across pause and play, dropped when the phone disconnects.
    let mut sink: Option<Box<dyn PcmSink>> = None;

    loop {
        if state != logged_state {
            log::debug!("transport state: {state}");
            logged_state.clone_from(&state);
        }
        match state.as_str() {
            "pending" if active.is_none() => match transport.try_acquire().await {
                Ok((fd, read_mtu, _write_mtu)) => {
                    let stop = Arc::new(AtomicBool::new(false));
                    let session = Session {
                        fd: fd.into(),
                        read_mtu,
                        codec: codec.clone(),
                        config: config.clone(),
                        device: device.clone(),
                        stop: stop.clone(),
                        events: shared.events.clone(),
                    };
                    match spawn_stream(session, sink.take(), shared) {
                        Ok((_thread, done)) => {
                            active = Some(Active {
                                stop,
                                done,
                                events: shared.events.clone(),
                            });
                            let _ = shared.events.send(BluetoothEvent::StreamStarted { device: device.clone() });
                        }
                        Err(e) => {
                            log::error!("could not start the stream thread: {e}");
                            let _ = transport.release().await;
                        }
                    }
                }
                Err(e) => log::warn!("TryAcquire failed: {e}"),
            },
            "idle" => {
                if let Some(a) = active.take() {
                    sink = a.finish().await;
                    // Fails harmlessly if BlueZ already released it.
                    let _ = transport.release().await;
                    let _ = shared.events.send(BluetoothEvent::StreamStopped { device: device.clone() });
                }
            }
            _ => {}
        }

        tokio::select! {
            change = changes.next() => match change {
                Some(change) => match change.get().await {
                    Ok(new_state) => state = new_state,
                    Err(e) => {
                        log::warn!("transport state: {e}");
                        break;
                    }
                },
                None => break,
            },
            Some(change) = volume_changes.next() => {
                if let Ok(volume) = change.get().await {
                    let _ = shared.events.send(BluetoothEvent::VolumeChanged { device: device.clone(), volume: avrcp_volume(volume) });
                }
                // The streaming state did not change: the state match above
                // is a no-op for an unchanged state.
            }
            // A session can also end on its own: the socket closed or
            // failed, or the decoder could not start. Released, so the
            // phone stops sending into nothing, and it can start again.
            done = async { (&mut active.as_mut().expect("only polled when set").done).await }, if active.is_some() => {
                sink = active.take().expect("set").ended(done);
                let _ = transport.release().await;
                let _ = shared.events.send(BluetoothEvent::StreamStopped { device: device.clone() });
            }
            _ = &mut *shutdown => break,
        }
    }

    if let Some(a) = active.take() {
        sink = a.finish().await;
        let _ = shared.events.send(BluetoothEvent::StreamStopped { device: device.clone() });
    }
    // Closing a sink can wait for the host's audio output, so not on an
    // async worker. Awaited, so the output is free before `TransportClosed`
    // and before the next connection opens its sink.
    if let Some(sink) = sink {
        let _ = tokio::task::spawn_blocking(move || drop(sink)).await;
    }
    let _ = shared.events.send(BluetoothEvent::TransportClosed { device });
    Ok(())
}

/// Run a session on its own thread. The sink comes back through `done`
/// (nothing arrives if the thread panics).
#[allow(clippy::type_complexity)]
fn spawn_stream(
    session: Session,
    previous: Option<Box<dyn PcmSink>>,
    shared: &Shared,
) -> std::io::Result<(std::thread::JoinHandle<()>, oneshot::Receiver<Option<Box<dyn PcmSink>>>)> {
    let (done_tx, done) = oneshot::channel();
    let factory = shared.sink_factory.clone();
    let events = shared.events.clone();
    let on_start = shared.on_stream_thread_start.clone();
    let thread = std::thread::Builder::new().name("bt-stream".into()).spawn(move || {
        if let Some(on_start) = on_start {
            on_start();
        }
        let (result, sink) = session::run(session, previous, factory.as_ref());
        if let Err(e) = result {
            log::error!("stream session failed: {e:#}");
            let _ = events.send(BluetoothEvent::Error {
                message: format!("stream: {e:#}"),
            });
        }
        let _ = done_tx.send(sink);
    })?;
    Ok((thread, done))
}

fn avrcp_volume(volume: u16) -> u8 {
    u8::try_from(volume).map_or(crate::volume::MAX_VOLUME, |v| v.min(crate::volume::MAX_VOLUME))
}
