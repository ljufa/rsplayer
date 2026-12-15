//! The volume shared by the player and the external input in charge (a
//! receiver plugin, or a phone over Bluetooth).
//!
//! Volume goes both ways while an input is in charge: its reports set the
//! player's volume (as `SetVol` system commands, so they are saved and
//! shown like any other change), and the player's volume changes reach the
//! input as [`InputControl::Volume`], also once when it takes charge. Both
//! sides speak percent of the player's range.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use api_models::common::{SystemCommand, Volume, VolumeCrtlType};
use api_models::settings::Settings;
use api_models::state::StateChangeEvent;
use hardware::audio_device::audio_service::ArcAudioInterfaceSvc;
use log::debug;
use playback::rsp::external_input::{ExternalInputs, InputControl};
use tokio::sync::{broadcast, mpsc, watch};

/// Starts the volume sync between the player and the input in charge.
/// `None` when the player has no volume control.
pub fn start(
    settings: &Settings,
    audio_service: &ArcAudioInterfaceSvc,
    system_tx: &mpsc::Sender<SystemCommand>,
    inputs: &Arc<ExternalInputs>,
    changes_tx: &broadcast::Sender<StateChangeEvent>,
) -> Option<Arc<VolumeSync>> {
    if settings.volume_ctrl_settings.ctrl_device == VolumeCrtlType::Off {
        return None;
    }
    let (sync, requested) = VolumeSync::new(audio_service.get_volume(), system_tx.clone());
    tokio::spawn(run_volume_sync(sync.clone(), inputs.clone(), changes_tx.subscribe(), requested));
    Some(sync)
}

/// After an input's volume report, the player's own volume events are not
/// sent back to it for this long: they are the echoes of its report (or of
/// an earlier one, while the listener drags a slider).
const ECHO_WINDOW: Duration = Duration::from_secs(1);

/// The volume shared by the player and the input in charge.
pub struct VolumeSync {
    state: Mutex<VolumeState>,
    /// The player volume an input asked for; only the latest matters.
    requested: watch::Sender<Option<u8>>,
    system_tx: mpsc::Sender<SystemCommand>,
}

struct VolumeState {
    device: Volume,
    /// What the input in charge was last told, or reported.
    shown: Option<u8>,
    reported_at: Option<Instant>,
}

impl VolumeSync {
    pub fn new(device: Volume, system_tx: mpsc::Sender<SystemCommand>) -> (Arc<Self>, watch::Receiver<Option<u8>>) {
        let (requested, rx) = watch::channel(None);
        let sync = Self {
            state: Mutex::new(VolumeState {
                device,
                shown: None,
                reported_at: None,
            }),
            requested,
            system_tx,
        };
        (Arc::new(sync), rx)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, VolumeState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The input in charge reported `percent`. The value it was told
    /// changes nothing (an input may echo it; setting it again could move
    /// the player by a rounding step).
    pub fn reported(&self, percent: u8) {
        let mut state = self.lock();
        if state.shown == Some(percent) {
            return;
        }
        state.shown = Some(percent);
        state.reported_at = Some(Instant::now());
        self.requested.send_replace(Some(to_device(state.device, percent)));
    }

    /// An input took charge. The volume may have changed outside the
    /// player (`PipeWire`'s is the desktop's), so it asks the player for
    /// the current one, which reaches the input as a volume event. What to
    /// tell it now, only when asking failed.
    fn taken_charge(&self) -> Option<u8> {
        let mut state = self.lock();
        state.reported_at = None;
        if self.system_tx.try_send(SystemCommand::QueryCurrentVolume).is_ok() {
            state.shown = None;
            return None;
        }
        let percent = to_percent(state.device);
        state.shown = Some(percent);
        Some(percent)
    }

    /// After a successful activation of input `id`: if it just took
    /// charge, it gets the player's volume.
    pub fn activated(&self, inputs: &ExternalInputs, id: &str, was_in_charge: bool) {
        if was_in_charge || inputs.in_charge().is_none_or(|i| i.id != id) {
            return;
        }
        if let Some(percent) = self.taken_charge() {
            inputs.control(InputControl::Volume(percent));
        }
    }

    /// The player's volume changed: what to tell the input in charge, if
    /// anything.
    fn device_changed(&self, device: Volume) -> Option<u8> {
        let mut state = self.lock();
        state.device = device;
        if state.reported_at.is_some_and(|at| at.elapsed() < ECHO_WINDOW) {
            return None;
        }
        let percent = to_percent(device);
        (state.shown != Some(percent)).then(|| {
            state.shown = Some(percent);
            percent
        })
    }
}

fn span(v: Volume) -> u32 {
    u32::from(v.max.saturating_sub(v.min))
}

fn to_percent(v: Volume) -> u8 {
    let span = span(v);
    if span == 0 {
        return 0;
    }
    let above = u32::from(v.current.clamp(v.min, v.max) - v.min);
    u8::try_from((above * 100 + span / 2) / span).unwrap_or(100)
}

fn to_device(v: Volume, percent: u8) -> u8 {
    let above = (u32::from(percent.min(100)) * span(v) + 50) / 100;
    u8::try_from(u32::from(v.min) + above).unwrap_or(v.max)
}

/// Carries volume changes between the player and the input in charge
/// until the channels close.
pub async fn run_volume_sync(
    sync: Arc<VolumeSync>,
    inputs: Arc<ExternalInputs>,
    mut changes_rx: broadcast::Receiver<StateChangeEvent>,
    mut requested: watch::Receiver<Option<u8>>,
) {
    loop {
        tokio::select! {
            event = changes_rx.recv() => match event {
                Ok(StateChangeEvent::VolumeChangeEvent(volume)) => {
                    if let Some(percent) = sync.device_changed(volume) {
                        inputs.control(InputControl::Volume(percent));
                    }
                }
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => break,
            },
            changed = requested.changed() => {
                if changed.is_err() {
                    break;
                }
                let value = *requested.borrow_and_update();
                if let Some(value) = value {
                    if sync.system_tx.send(SystemCommand::SetVol(value)).await.is_err() {
                        break;
                    }
                }
            }
        }
    }
    debug!("External input volume sync ended");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn volume(min: u8, max: u8, current: u8) -> Volume {
        Volume { step: 1, min, max, current }
    }

    #[test]
    fn percent_covers_the_player_range() {
        assert_eq!(to_percent(volume(0, 255, 255)), 100);
        assert_eq!(to_percent(volume(0, 255, 102)), 40);
        assert_eq!(to_percent(volume(20, 120, 70)), 50);
        assert_eq!(to_percent(volume(20, 120, 5)), 0);
        assert_eq!(to_percent(volume(0, 0, 0)), 0);
        assert_eq!(to_device(volume(0, 255, 0), 40), 102);
        assert_eq!(to_device(volume(20, 120, 0), 100), 120);
        assert_eq!(to_device(volume(20, 120, 0), 0), 20);
        for p in 0..=100 {
            assert_eq!(to_percent(volume(0, 255, to_device(volume(0, 255, 0), p))), p);
        }
    }

    #[test]
    fn volume_goes_both_ways_without_echoes() {
        let (system_tx, mut system_rx) = mpsc::channel(1);
        let (sync, mut requested) = VolumeSync::new(volume(0, 100, 30), system_tx);
        // Taking charge asks the player for its volume, and the answer
        // reaches the input.
        assert_eq!(sync.taken_charge(), None);
        assert_eq!(system_rx.try_recv().ok(), Some(SystemCommand::QueryCurrentVolume));
        assert_eq!(sync.device_changed(volume(0, 100, 30)), Some(30));
        // The player's own change reaches the input once.
        assert_eq!(sync.device_changed(volume(0, 100, 35)), Some(35));
        assert_eq!(sync.device_changed(volume(0, 100, 35)), None);
        // An input echoing what it was told changes nothing.
        sync.reported(35);
        assert!(!requested.has_changed().unwrap());
        // The input's change is requested, and its echo is not sent back.
        sync.reported(60);
        assert!(requested.has_changed().unwrap());
        assert_eq!(*requested.borrow_and_update(), Some(60));
        assert_eq!(sync.device_changed(volume(0, 100, 60)), None);
        // Neither is an earlier value arriving late while a slider moves.
        assert_eq!(sync.device_changed(volume(0, 100, 55)), None);
        // When the player cannot be asked, the input gets the last known.
        drop(system_rx);
        assert_eq!(sync.taken_charge(), Some(55));
    }
}
