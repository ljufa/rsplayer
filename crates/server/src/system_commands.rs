//! System commands: volume (through the hardware audio service), mute,
//! power-off/reboot (disabled in demo and desktop modes), `RSPlayer` restart
//! (exit for systemd headless, restart signal to the desktop wrapper) and
//! front-panel firmware power.

use std::process::exit;

use api_models::common::SystemCommand::{self, PowerOff, RestartRSPlayer, RestartSystem, SetVol, ToggleMute, VolDown, VolUp};
use api_models::state::StateChangeEvent;
use log::info;

use crate::command_context::SystemCommandContext;

fn system_actions_allowed(ctx: &SystemCommandContext) -> bool {
    if std::env::var("DEMO_MODE").is_ok() || std::env::var("RSPLAYER_DESKTOP").is_ok() {
        ctx.send_event(StateChangeEvent::NotificationError("Not available in this mode".to_string()));
        return false;
    }
    true
}

/// Runs `poweroff`/`reboot` and tells the user when the system refuses. The
/// service is not root, so logind asks polkit; without polkit it says no.
#[cfg(target_os = "linux")]
async fn run_power_command(ctx: &SystemCommandContext, program: &'static str, action: &str) {
    let result = tokio::task::spawn_blocking(move || std::process::Command::new(program).output()).await;
    let error = match result {
        Ok(Ok(out)) if out.status.success() => return,
        Ok(Ok(out)) => String::from_utf8_lossy(&out.stderr).trim().to_string(),
        Ok(Err(e)) => format!("{program}: {e}"),
        Err(e) => e.to_string(),
    };
    log::error!("{action} failed: {error}");
    let hint = if std::path::Path::new("/usr/share/dbus-1/system-services/org.freedesktop.PolicyKit1.service").exists() {
        "See the RSPlayer log for details."
    } else {
        "Install polkit (package \"polkitd\" on Debian) and try again."
    };
    ctx.send_event(StateChangeEvent::NotificationError(format!("{action} failed. {hint}")));
}

#[allow(clippy::too_many_lines)]
pub async fn handle_system_command(cmd: SystemCommand, ctx: &SystemCommandContext) {
    match cmd {
        SystemCommand::SetFirmwarePower(val) => {
            if let Some(service) = &ctx.usb_service {
                if let Err(e) = service.send_power_command(val) {
                    log::error!("Failed to send power command: {e}");
                }
            }
        }
        SetVol(val) => {
            let nv = ctx.audio_service.set_volume(val);
            let mut settings = ctx.config.get_settings();
            settings.volume_ctrl_settings.saved_volume = Some(val);
            ctx.config.save_settings(&settings);
            ctx.send_event(StateChangeEvent::VolumeChangeEvent(nv));
        }
        ToggleMute => {
            let current = ctx.audio_service.get_volume();
            let mut settings = ctx.config.get_settings();
            let nv = if current.current == 0 {
                let restore = settings.volume_ctrl_settings.volume_before_mute.unwrap_or(current.max / 2);
                settings.volume_ctrl_settings.volume_before_mute = None;
                settings.volume_ctrl_settings.saved_volume = Some(restore);
                ctx.audio_service.set_volume(restore)
            } else {
                settings.volume_ctrl_settings.volume_before_mute = Some(current.current);
                ctx.audio_service.set_volume(0)
            };
            ctx.config.save_settings(&settings);
            ctx.send_event(StateChangeEvent::VolumeChangeEvent(nv));
        }
        VolUp => {
            let nv = ctx.audio_service.volume_up();
            if nv.current > 0 {
                let mut settings = ctx.config.get_settings();
                settings.volume_ctrl_settings.saved_volume = Some(nv.current);
                ctx.config.save_settings(&settings);
                ctx.send_event(StateChangeEvent::VolumeChangeEvent(nv));
            }
        }
        VolDown => {
            let nv = ctx.audio_service.volume_down();
            if nv.current > 0 {
                let mut settings = ctx.config.get_settings();
                settings.volume_ctrl_settings.saved_volume = Some(nv.current);
                ctx.config.save_settings(&settings);
                ctx.send_event(StateChangeEvent::VolumeChangeEvent(nv));
            }
        }
        SystemCommand::ReportVolume(val) => {
            let mut settings = ctx.config.get_settings();
            settings.volume_ctrl_settings.saved_volume = Some(val);
            ctx.config.save_settings(&settings);
            ctx.send_event(StateChangeEvent::VolumeChangeEvent(api_models::common::Volume {
                current: val,
                ..Default::default()
            }));
        }

        PowerOff => {
            if !system_actions_allowed(ctx) {
                return;
            }
            info!("Shutting down system");
            #[cfg(target_os = "linux")]
            {
                run_power_command(ctx, "/usr/sbin/poweroff", "Shutdown").await;
            }
            #[cfg(not(target_os = "linux"))]
            {
                ctx.send_event(StateChangeEvent::NotificationError(
                    "Power control not supported on this platform".to_string(),
                ));
            }
        }
        RestartSystem => {
            if !system_actions_allowed(ctx) {
                return;
            }
            info!("Restarting system");
            #[cfg(target_os = "linux")]
            {
                run_power_command(ctx, "/usr/sbin/reboot", "Restart").await;
            }
            #[cfg(not(target_os = "linux"))]
            {
                ctx.send_event(StateChangeEvent::NotificationError(
                    "Power control not supported on this platform".to_string(),
                ));
            }
        }
        RestartRSPlayer => {
            info!("Restarting RSPlayer");
            if let Some(tx) = &ctx.restart_sender {
                // Desktop app: hand the restart over to the Tauri wrapper.
                let _ = tx.try_send(());
            } else {
                // Headless: exit non-zero so systemd restarts the service.
                exit(1);
            }
        }
        SystemCommand::QueryCurrentVolume => {
            let vol = ctx.audio_service.get_volume();
            ctx.send_event(StateChangeEvent::VolumeChangeEvent(vol));
        }
    }
}
