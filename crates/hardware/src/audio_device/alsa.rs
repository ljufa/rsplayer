//! ALSA card/mixer enumeration and mixer-based volume control (Linux,
//! feature `alsa`). Card and PCM-device listing here feeds the settings
//! UI's device picker.

use std::ffi::CString;

use alsa::{Mixer, card};

use alsa::device_name::HintIter;
use alsa::mixer::{Selem, SelemChannelId, SelemId};
use alsa::pcm::State;

use anyhow::Result;
use api_models::common::{AudioCard, CardMixer, PcmOutputDevice, Volume};
use api_models::num_traits::ToPrimitive;
use log::{debug, warn};

use super::VolumeControlDevice;

#[allow(dead_code)]
const WAIT_TIME_MS: u64 = 10000;
#[allow(dead_code)]
const DELAY_MS: u64 = 100;

pub struct AlsaMixer {
    pub card_name: String,
    pub mixer_idx: u32,
    pub mixer_name: String,
}

pub struct AlsaPcmCard {
    device_name: String,
}

pub fn get_all_cards() -> Vec<AudioCard> {
    let mut result = vec![];
    for card in card::Iter::new().map(std::result::Result::unwrap) {
        let it = HintIter::new(Some(&card), &CString::new("pcm").unwrap()).unwrap();
        let mut pcm_devices = vec![];
        let card_name = card.get_name().unwrap_or_default();
        let card_index = card.get_index();
        for hint in it {
            let name = hint.name.unwrap_or_default();
            let raw_desc = hint.desc.map_or(String::new(), |dsc| dsc.replace('\n', " "));
            let description = if name.starts_with("hw:") {
                format!("{raw_desc} (hw, recommended)")
            } else {
                raw_desc
            };
            pcm_devices.push(PcmOutputDevice {
                name,
                description,
                card_id: card_name.clone(),
            });
        }
        // Sort hw: devices first so they appear at the top of the list.
        pcm_devices.sort_by_key(|d| i32::from(!d.name.starts_with("hw:")));
        result.push(AudioCard {
            id: card_name.clone(),
            index: card_index,
            description: card.get_longname().unwrap_or_default(),
            pcm_devices,
            mixers: get_card_mixers(&card_name, card.get_index()),
            name: card_name,
        });
    }

    // Add Pipewire as a virtual card if wpctl is available, or when running
    // sandboxed where playback still reaches PipeWire without wpctl.
    if super::pipewire::is_wpctl_available() || crate::platform::is_sandboxed_pipewire_available() {
        result.push(AudioCard {
            id: "pipewire".to_string(),
            index: 999,
            name: "Pipewire".to_string(),
            description: "Pipewire Sound Server".to_string(),
            pcm_devices: vec![PcmOutputDevice {
                name: "default".to_string(),
                description: "Default Pipewire Device".to_string(),
                card_id: "pipewire".to_string(),
            }],
            mixers: vec![],
        });
    }

    result
}

fn get_card_mixers(card_id: &str, card_idx: i32) -> Vec<CardMixer> {
    let mixer_card_name = format!("hw:{card_idx}");
    let mut result = vec![];
    let Ok(mixer) = Mixer::new(&mixer_card_name, false) else {
        return result;
    };
    for selem in mixer.iter().filter_map(Selem::new) {
        let sid = selem.get_id();
        if selem.has_volume() && selem.has_playback_volume() {
            result.push(CardMixer {
                index: sid.get_index(),
                name: sid.get_name().unwrap_or("").to_owned(),
                card_id: card_id.to_string(),
            });
        }
    }
    result
}

impl AlsaPcmCard {
    #[allow(dead_code)]
    pub const fn new(device_name: String) -> Self {
        AlsaPcmCard { device_name }
    }
    #[allow(dead_code)]
    pub fn wait_unlock_audio_dev(&self) -> Result<()> {
        let mut elapsed_time: u64 = 0;
        while elapsed_time < WAIT_TIME_MS {
            if let Ok(dev) = alsa::PCM::new(self.device_name.as_str(), alsa::Direction::Playback, false) {
                let status = dev.status().unwrap();
                debug!("Device status {:?} after elapsed time {}", status.get_state(), elapsed_time);
                if status.get_state() != State::Running {
                    return Ok(());
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(DELAY_MS));
            elapsed_time += DELAY_MS;
        }
        Err(anyhow::format_err!(
            "Audio device [{}] remains locked after [{}]ms",
            self.device_name,
            elapsed_time
        ))
    }

    #[allow(dead_code)]
    pub fn is_device_in_use(&self) -> bool {
        alsa::PCM::new(self.device_name.as_str(), alsa::Direction::Playback, false).is_err()
    }
}
const ALSA_MIXER_STEP: u8 = 1;

/// Top of the scale shown to clients when the mixer's own range does not fit
/// a `u8` (some USB DACs have thousands of steps, or negative values).
const SCALED_MAX: i64 = 100;

/// The mixer's raw range as clients see it: unchanged if it fits, else 0-100.
fn client_range(rmin: i64, rmax: i64) -> (u8, u8) {
    match (u8::try_from(rmin), u8::try_from(rmax)) {
        (Ok(min), Ok(max)) => (min, max),
        _ => (0, SCALED_MAX as u8),
    }
}

fn is_scaled(rmin: i64, rmax: i64) -> bool {
    u8::try_from(rmin).is_err() || u8::try_from(rmax).is_err()
}

fn raw_to_client(raw: i64, rmin: i64, rmax: i64) -> u8 {
    let raw = raw.clamp(rmin, rmax);
    let level = if is_scaled(rmin, rmax) {
        let range = (rmax - rmin).max(1);
        ((raw - rmin) * SCALED_MAX + range / 2) / range
    } else {
        raw
    };
    level.to_u8().unwrap_or(0)
}

/// Levels above the range (a volume saved with another device) end at its top.
fn client_to_raw(level: u8, rmin: i64, rmax: i64) -> i64 {
    let level = i64::from(level);
    if is_scaled(rmin, rmax) {
        rmin + level.min(SCALED_MAX) * (rmax - rmin) / SCALED_MAX
    } else {
        level.clamp(rmin, rmax)
    }
}

/// The mixer to control on the output device's card: the saved one, or the
/// card's first mixer when none is saved or the saved one belongs to another
/// card. The settings page shows that first mixer as selected, and with a
/// single mixer (most USB DACs) the user has no way to pick it.
pub fn select_mixer(card: Option<&AudioCard>, saved_name: Option<&str>) -> Option<CardMixer> {
    let mixers = &card?.mixers;
    mixers
        .iter()
        .find(|m| Some(m.name.as_str()) == saved_name)
        .or_else(|| mixers.first())
        .cloned()
}

impl AlsaMixer {
    pub fn new(card_idx: i32, mixer: Option<CardMixer>) -> Box<Self> {
        if mixer.is_none() {
            warn!("ALSA volume control: the output device (hw:{card_idx}) has no volume mixer, volume changes do nothing");
        }
        let m = mixer.unwrap_or_default();
        Box::new(AlsaMixer {
            card_name: format!("hw:{card_idx}"),
            mixer_idx: m.index,
            mixer_name: m.name,
        })
    }
}

impl VolumeControlDevice for AlsaMixer {
    fn vol_up(&mut self) -> Volume {
        let ev = self.get_vol();
        if let Some(nv) = ev.current.checked_add(ev.step)
            && nv <= ev.max
        {
            self.set_vol(nv);
        }
        ev
    }

    fn vol_down(&mut self) -> Volume {
        let ev = self.get_vol();
        if let Some(nv) = ev.current.checked_sub(ev.step)
            && nv >= ev.min
        {
            self.set_vol(nv);
        }
        ev
    }

    fn get_vol(&mut self) -> Volume {
        if let Ok(mixer) = Mixer::new(self.card_name.as_str(), false)
            && let Some(selem) = mixer.find_selem(&SelemId::new(&self.mixer_name, self.mixer_idx))
        {
            let (rmin, rmax) = selem.get_playback_volume_range();
            let mut channel = SelemChannelId::mono();
            for c in SelemChannelId::all() {
                if selem.has_playback_channel(*c) {
                    channel = *c;
                    break;
                }
            }
            let raw = selem.get_playback_volume(channel).unwrap_or(rmin);
            let (min, max) = client_range(rmin, rmax);
            return Volume {
                step: ALSA_MIXER_STEP,
                min,
                max,
                current: raw_to_client(raw, rmin, rmax),
            };
        }
        Volume::default()
    }

    fn set_vol(&mut self, level: u8) -> Volume {
        if let Ok(mixer) = Mixer::new(self.card_name.as_str(), false)
            && let Some(selem) = mixer.find_selem(&SelemId::new(&self.mixer_name, self.mixer_idx))
        {
            let (rmin, rmax) = selem.get_playback_volume_range();
            let raw = client_to_raw(level, rmin, rmax);
            for c in SelemChannelId::all() {
                if selem.has_playback_channel(*c)
                    && let Err(e) = selem.set_playback_volume(*c, raw)
                {
                    warn!("Failed to set ALSA mixer '{}' to {raw}: {e}", self.mixer_name);
                }
            }
            let (min, max) = client_range(rmin, rmax);
            return Volume {
                step: ALSA_MIXER_STEP,
                min,
                max,
                current: raw_to_client(raw, rmin, rmax),
            };
        }
        Volume::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(mixers: &[&str]) -> AudioCard {
        AudioCard {
            id: "DAC".to_string(),
            index: 1,
            name: "DAC".to_string(),
            description: String::new(),
            pcm_devices: vec![],
            mixers: mixers
                .iter()
                .map(|name| CardMixer {
                    index: 0,
                    name: (*name).to_string(),
                    card_id: "DAC".to_string(),
                })
                .collect(),
        }
    }

    fn selected(mixers: &[&str], saved: Option<&str>) -> Option<String> {
        select_mixer(Some(&card(mixers)), saved).map(|m| m.name)
    }

    #[test]
    fn a_single_mixer_is_used_without_being_saved() {
        assert_eq!(selected(&["PCM"], None).as_deref(), Some("PCM"));
    }

    #[test]
    fn the_saved_mixer_wins_unless_it_is_from_another_card() {
        assert_eq!(selected(&["Master", "PCM"], Some("PCM")).as_deref(), Some("PCM"));
        assert_eq!(selected(&["PCM"], Some("Headphone")).as_deref(), Some("PCM"));
    }

    #[test]
    fn small_ranges_are_passed_through_and_clamped() {
        assert_eq!(client_range(0, 87), (0, 87));
        assert_eq!(client_to_raw(50, 0, 87), 50);
        assert_eq!(client_to_raw(255, 0, 87), 87);
        assert_eq!(raw_to_client(50, 0, 87), 50);
    }

    #[test]
    fn ranges_beyond_u8_are_scaled_to_percent() {
        for (min, max) in [(0, 32_512), (-10_239, 400), (0, 256)] {
            assert_eq!(client_range(min, max), (0, 100));
            assert_eq!((client_to_raw(0, min, max), client_to_raw(100, min, max)), (min, max));
            for level in 0..=100 {
                assert_eq!(raw_to_client(client_to_raw(level, min, max), min, max), level);
            }
        }
    }

    #[test]
    fn no_mixer_without_a_card_or_mixers() {
        assert_eq!(selected(&[], Some("PCM")), None);
        assert!(select_mixer(None, Some("PCM")).is_none());
    }
}
