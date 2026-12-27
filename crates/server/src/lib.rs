//! The rsplayer binary's composition and lifetime.
//!
//! [`run_backend`] opens the shared fjall database, builds every service via
//! `composition_root`, then races the long-lived futures in one `select!`:
//! HTTP(S) servers + WebSocket fan-out, the user/system command handlers,
//! the multiroom sync service, and shutdown signals (SIGTERM/ctrl-c, or the
//! desktop app's oneshot). Whichever finishes first takes the process down;
//! the database is persisted on the signal paths, and plugins are stopped. If the audio device can't
//! be opened at startup the server comes up in *degraded* mode: settings UI
//! only, so the user can fix the device selection remotely.
//!
//! The desktop/Android wrapper (`crates/desktop`) calls [`run_backend`] as a
//! library and may have installed its own logger first (logcat on Android),
//! so the process-global setup (crypto provider, logger) is idempotent.
//! Shutdown only resolves the `select!` below — the spawned tasks are not
//! aborted — so a "Restart `RSPlayer`" must restart the whole process.

extern crate log;
pub mod bluetooth_input;
pub mod browse_api;
pub mod command_context;
pub mod command_handler;
pub mod composition_root;
mod plugin_receivers;
pub mod volume_sync;
pub mod directory_listing;
pub mod metadata_commands;
#[cfg_attr(target_os = "linux", path = "mount_service_linux.rs")]
#[cfg_attr(not(target_os = "linux"), path = "mount_service_stub.rs")]
pub mod mount_service;
pub mod player_commands;
pub mod playlist_commands;
pub mod podcast_commands;
pub mod queue_commands;
pub mod server;
pub mod sleep_timer;
pub mod source_navigator;
pub mod storage_commands;
pub mod subsonic;
pub mod system_commands;

use fjall::PersistMode;
use hardware::usb;
use log::{error, info, warn};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, mpsc};
use tokio::sync::oneshot::{Receiver, Sender};
use tokio::{select, spawn};

use crate::composition_root::{build_app_container, AppContainer, BuildOutcome};
use crate::mount_service::MountService;
use api_models::common::UserCommand;
use api_models::state::StateChangeEvent;
use config::{ArcConfiguration, Configuration};

use env_logger::Env;

// Mirrors of `desktop_settings` for the desktop wrapper, which has no access
// to the configuration store. Set before the HTTP server listens, so they
// hold the saved values once the backend port is open.
static CLOSE_TO_TRAY: AtomicBool = AtomicBool::new(true);
static CUSTOM_TITLEBAR: AtomicBool = AtomicBool::new(true);

/// Whether closing the desktop window should hide it to the tray instead of
/// quitting (see `DesktopSettings::close_to_tray`).
pub fn close_to_tray() -> bool {
    CLOSE_TO_TRAY.load(Ordering::Relaxed)
}

/// Whether the Linux desktop window uses the app's own title bar instead of
/// the OS one (see `DesktopSettings::custom_titlebar`).
pub fn custom_titlebar() -> bool {
    CUSTOM_TITLEBAR.load(Ordering::Relaxed)
}

pub(crate) fn set_desktop_settings(settings: &api_models::settings::DesktopSettings) {
    CLOSE_TO_TRAY.store(settings.close_to_tray, Ordering::Relaxed);
    CUSTOM_TITLEBAR.store(settings.custom_titlebar, Ordering::Relaxed);
}

pub async fn run_backend(
    shutdown_rx: Option<Receiver<()>>,
    command_sender_out: Option<Sender<mpsc::Sender<UserCommand>>>,
    restart_tx: Option<mpsc::Sender<()>>,
) {
    // Both steps are process-global and the wrapper may already have
    // installed its own logger (logcat).
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
    let _ = env_logger::Builder::from_env(Env::default().default_filter_or("info")).try_init();
    let version = env!("CARGO_PKG_VERSION");
    info!("Starting RSPlayer {version}.");
    info!(
        r"
        -------------------------------------------------------------------------
            ██████╗ ███████╗██████╗ ██╗      █████╗ ██╗   ██╗███████╗██████╗
            ██╔══██╗██╔════╝██╔══██╗██║     ██╔══██╗╚██╗ ██╔╝██╔════╝██╔══██╗
            ██████╔╝███████╗██████╔╝██║     ███████║ ╚████╔╝ █████╗  ██████╔╝
            ██╔══██╗╚════██║██╔═══╝ ██║     ██╔══██║  ╚██╔╝  ██╔══╝  ██╔══██╗
            ██║  ██║███████║██║     ███████╗██║  ██║   ██║   ███████╗██║  ██║
            ╚═╝  ╚═╝╚══════╝╚═╝     ╚══════╝╚═╝  ╚═╝   ╚═╝   ╚══════╝╚═╝  ╚═╝
            /  {version}   /
            by https://github.com/ljufa/rsplayer
        -------------------------------------------------------------------------
    "
    );

    let shared_db = Arc::new(
        fjall::Database::builder("rsplayer.db")
            .open()
            .expect("Failed to open fjall database"),
    );
    info!("Shared database opened.");
    config::db_maintenance::reset_bloated_keyspaces(&shared_db);
    {
        let db = shared_db.clone();
        let _ = tokio::task::spawn_blocking(move || config::db_maintenance::flush_all(&db)).await;
    }

    let platform_profile = hardware::platform::PlatformProfile::detect();
    info!("Detected platform profile: {platform_profile:?}");
    let config = Configuration::new(&shared_db, platform_profile.first_launch_settings());
    info!("Configuration successfully loaded.");
    set_desktop_settings(&config.get_settings().desktop_settings);

    let failed_mounts = MountService::mount_all(&config.get_settings().network_storage_settings);

    let container = match build_app_container(&config, &shared_db) {
        BuildOutcome::Ready(c) => c,
        BuildOutcome::Degraded(e) => {
            start_degraded(&e, &config).await;
            return;
        }
    };

    retry_mounts(failed_mounts, &config, &container.state_changes_tx);

    run(container, shutdown_rx, command_sender_out, restart_tx, &config, &shared_db).await;

    info!("RSPlayer shutdown completed.");
}

/// Keeps trying shares that could not be mounted at startup: at boot the
/// network can come up after `RSPlayer`, and a NAS can be switched on later.
/// Not in the desktop app, where every try would start `pkexec`.
fn retry_mounts(mut pending: Vec<String>, config: &ArcConfiguration, state_changes_tx: &broadcast::Sender<StateChangeEvent>) {
    const INTERVAL: Duration = Duration::from_secs(15);
    if pending.is_empty() || std::env::var("RSPLAYER_DESKTOP").is_ok() {
        return;
    }
    info!("Retrying network shares in the background: {pending:?}");
    let config = config.clone();
    let state_changes_tx = state_changes_tx.clone();
    let spawned = std::thread::Builder::new().name("mount_retry".to_string()).spawn(move || {
        while !pending.is_empty() {
            std::thread::sleep(INTERVAL);
            let settings = config.get_settings().network_storage_settings;
            let before = pending.len();
            pending = MountService::retry_failed(&settings, pending);
            if pending.len() < before {
                let _ = state_changes_tx.send(StateChangeEvent::MountStatusEvent(MountService::query_mount_status(&settings)));
            }
        }
    });
    if let Err(e) = spawned {
        error!("Failed to start the mount retry thread: {e}");
    }
}

#[allow(clippy::too_many_lines)]
async fn run(
    container: Box<AppContainer>,
    shutdown_rx: Option<Receiver<()>>,
    command_sender_out: Option<Sender<mpsc::Sender<UserCommand>>>,
    restart_tx: Option<mpsc::Sender<()>>,
    config: &ArcConfiguration,
    shared_db: &Arc<fjall::Database>,
) {
    let AppContainer {
        album_repository,
        song_repository,
        play_statistics_repository,
        loudness_repository,
        metadata_service,
        playlist_service,
        queue_service,
        player_service,
        external_inputs,
        podcast_service,
        scrobble_service,
        audio_service,
        usb_service,
        state_changes_tx,
        user_commands,
        system_commands,
        multiroom_commands,
        multiroom_follower_active,
        multiroom,
        bluetooth_input,
        bluetooth_runner,
        ..
    } = *container;

    let (player_commands_tx, player_commands_rx) = user_commands.split();
    let (system_commands_tx, system_commands_rx) = system_commands.split();
    let (multiroom_commands_tx, multiroom_commands_rx) = multiroom_commands.split();

    if let Some(out) = command_sender_out {
        let _ = out.send(player_commands_tx.clone());
    }

    // External inputs share the player's volume, when it has a volume control.
    let volume_sync = volume_sync::start(
        &config.get_settings(),
        &audio_service,
        &system_commands_tx,
        &external_inputs,
        &state_changes_tx,
    );
    // Before the HTTP server, which lists them on the settings page.
    let plugins = start_plugins(config, &state_changes_tx, &external_inputs, volume_sync.clone());
    let (http_server_future, https_server_future, websocket_future) =
        server::start(
            state_changes_tx.subscribe(),
            player_commands_tx.clone(),
            config,
            browse_api::BrowseState {
                album_repository: album_repository.clone(),
                song_repository: song_repository.clone(),
                metadata_service: metadata_service.clone(),
                playlist_service: playlist_service.clone(),
                podcast_service: podcast_service.clone(),
                queue_service: queue_service.clone(),
            },
            play_statistics_repository,
            plugins.as_ref().map(plugin_host::PluginHost::status_handle),
        );
    info!("HTTP servers started.");

    if let Some(service) = usb_service.clone() {
        usb::spawn_receiver_thread(
            service.clone(),
            player_commands_tx.clone(),
            system_commands_tx.clone(),
            state_changes_tx.clone(),
        );
        usb::spawn_sender_thread(service, &state_changes_tx);
    }
    if config.get_settings().auto_resume_playback {
        player_service.play_current();
    }
    #[cfg(feature = "lirc")]
    {
        let player_commands_tx_clone = player_commands_tx.clone();
        let system_commands_tx_clone = system_commands_tx.clone();
        tokio::spawn(async move {
            match hardware::ir_service::IrService::new(player_commands_tx_clone, system_commands_tx_clone).await {
                Ok(mut ir_service) => {
                    info!("LIRC service successfully created.");
                    ir_service.run().await;
                }
                Err(e) => {
                    error!("Failed to create LIRC service: {e}");
                }
            }
        });
    }

    let https_server_future = async {
        if let Some(fut) = https_server_future {
            fut.await;
        } else {
            std::future::pending::<()>().await;
        }
    };

    // Runs for the server's lifetime and is stopped below. It ends early
    // only if the service fails to start, which is logged and notified there.
    let bluetooth = bluetooth_runner.map(|runner| runner.spawn(volume_sync.clone()));

    let multiroom_settings = config.get_settings().multiroom_settings;
    let sync_service_future = {
        let deps = multiroom.map(|parts| sync::SyncDeps {
            settings: multiroom_settings,
            db: shared_db.clone(),
            state_changes_tx: state_changes_tx.clone(),
            commands_rx: multiroom_commands_rx,
            player_service: player_service.clone(),
            follower_active: multiroom_follower_active.clone(),
            tee_rx: parts.tee_rx,
            tee_active: parts.tee_active,
            sink_params: parts.sink_params,
        });
        async {
            if let Some(deps) = deps {
                sync::run_sync_service(deps).await;
            } else {
                std::future::pending::<()>().await;
            }
        }
    };

    let (sleep_timer, sleep_timer_rx) = sleep_timer::channel();
    let sleep_timer_future = sleep_timer::run(
        Arc::new(sleep_timer::ServerPlayerControl {
            player_service: player_service.clone(),
            external_inputs: external_inputs.clone(),
            follower_active: multiroom_follower_active.clone(),
            commands_tx: player_commands_tx.clone(),
            system_commands_tx: system_commands_tx.clone(),
            config: config.clone(),
        }),
        sleep_timer_rx,
        state_changes_tx.clone(),
    );

    let shutdown_fut = async {
        if let Some(rx) = shutdown_rx {
            rx.await.ok();
        } else {
            std::future::pending::<()>().await;
        }
    };

    select! {
        _ = spawn(command_handler::handle_user_commands(
                    player_service,
                    external_inputs,
                    metadata_service,
                    playlist_service,
                    queue_service,
                    podcast_service,
                    scrobble_service,
                    album_repository,
                    song_repository,
                    loudness_repository,
                    config.clone(),
                    player_commands_rx,
                    system_commands_tx,
                    multiroom_commands_tx,
                    multiroom_follower_active,
                    state_changes_tx.clone(),
                    sleep_timer,
                    bluetooth_input))
            => {
                error!("Exit from command handler thread.");
            }

        () = sleep_timer_future => {
            error!("Exit from sleep timer task.");
        }

        _ = spawn(sync_service_future) => {
            error!("Exit from multiroom sync service.");
        }

        _ = spawn(command_handler::handle_system_commands(
                audio_service,
                usb_service.clone(),
                config.clone(),
                system_commands_rx,
                state_changes_tx.clone(),
                restart_tx))
            => {
                error!("Exit from command handler thread.");
            }

        _ = spawn(http_server_future) => {
            error!("Exit from http_server thread.");
        }

        _ = spawn(https_server_future) => {
            error!("Exit from https_server thread.");
        }

        _ = spawn(websocket_future) => {
            error!("Exit from websocket thread.");
        }

        () = terminate_signal() => {
            info!("Terminate signal received.");
            persist_db_on_shutdown(shared_db);
        }

        _ = tokio::signal::ctrl_c() => {
            info!("CTRL-c signal received.");
            persist_db_on_shutdown(shared_db);
        }

        () = shutdown_fut => {
            info!("Shutdown channel triggered.");
            persist_db_on_shutdown(shared_db);
        }
    };

    if let Some(plugins) = plugins {
        plugins.stop().await;
    }

    // Unregister from BlueZ and give the adapter its pairing settings and name back.
    if let Some(bluetooth) = bluetooth {
        bluetooth.stop().await;
    }
}

/// Start the plugins installed in `plugins/` of the data directory (the
/// working directory). Not on Android, which only runs executables bundled
/// with the app, and not in demo mode.
fn start_plugins(
    config: &ArcConfiguration,
    changes_tx: &tokio::sync::broadcast::Sender<api_models::state::StateChangeEvent>,
    external_inputs: &Arc<playback::rsp::external_input::ExternalInputs>,
    volume: Option<Arc<volume_sync::VolumeSync>>,
) -> Option<plugin_host::PluginHost> {
    if cfg!(target_os = "android") || std::env::var("DEMO_MODE").is_ok() {
        return None;
    }
    let data_dir = match std::env::current_dir() {
        Ok(dir) => dir,
        Err(e) => {
            warn!("Plugins not started, no working directory: {e}");
            return None;
        }
    };
    let mut settings = config.get_settings();
    if plugins_off_by_env() {
        info!("Plugins are off: {PLUGINS_ENV}=off");
        settings.plugin_settings.enabled = false;
    } else if !settings.plugin_settings.enabled {
        info!("Plugins are off in the settings");
    }
    let host = plugin_host::PluginHost::start(
        &plugin_host::HostConfig {
            plugins_dirs: plugins_dirs(&data_dir),
            data_dir: data_dir.join("plugin_data"),
            host_version: env!("CARGO_PKG_VERSION").to_string(),
            settings: settings.plugin_settings,
            timing: plugin_host::Timing::default(),
            receivers: Some(Arc::new(plugin_receivers::PluginReceivers {
                inputs: external_inputs.clone(),
                volume,
            })),
        },
        changes_tx,
    );
    let count = host.statuses().len();
    if count > 0 {
        info!("{count} plugin(s) found.");
    }
    Some(host)
}

const PLUGINS_ENV: &str = "RSPLAYER_PLUGINS";

/// `RSPLAYER_PLUGINS=off` (or `0`, `false`) keeps every plugin from
/// starting, whatever the settings say: for troubleshooting, set in
/// `/opt/rsplayer/env` for the service.
pub(crate) fn plugins_off_by_env() -> bool {
    std::env::var(PLUGINS_ENV).is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "off" | "0" | "false" | "no"))
}

/// Where plugins are installed: the data directory's `plugins/` (by hand),
/// then on Linux the system directory that plugin packages (deb, rpm)
/// install into. A plugin in the data directory hides the packaged one.
fn plugins_dirs(data_dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut dirs = vec![data_dir.join("plugins")];
    if cfg!(target_os = "linux") {
        dirs.push(std::path::PathBuf::from("/usr/lib/rsplayer/plugins"));
    }
    dirs
}

fn persist_db_on_shutdown(db: &fjall::Database) {
    info!("Persisting database to WAL...");
    let _ = db.persist(PersistMode::SyncAll);
    config::db_maintenance::flush_all(db);
}

fn terminate_signal() -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
    #[cfg(unix)]
    {
        Box::pin(async {
            use tokio::signal::unix::{signal, SignalKind};
            let mut sig = signal(SignalKind::terminate()).expect("failed to create SIGTERM handler");
            sig.recv().await;
        })
    }
    #[cfg(not(unix))]
    {
        Box::pin(std::future::pending::<()>())
    }
}

#[allow(clippy::redundant_pub_crate)]
async fn start_degraded(error: &anyhow::Error, config: &Arc<Configuration>) {
    warn!("Starting server in degraded mode.");
    let http_server_future = server::start_degraded(config, error);
    select! {
        () = http_server_future => {}

        () = terminate_signal() => {
            info!("Terminate signal received.");
        }

        _ = tokio::signal::ctrl_c() => {
            info!("CTRL-c signal received.");
        }
    }
}
