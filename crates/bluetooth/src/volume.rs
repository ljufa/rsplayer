//! AVRCP absolute volume (0–[`MAX_VOLUME`]) and conversion to a host's
//! volume range.
//!
//! With absolute volume the phone sends audio at full level and leaves the
//! volume to the receiver: its volume buttons only change the transport's
//! `Volume`, reported as [`BluetoothEvent::VolumeChanged`]. The host applies
//! it with its own volume control, and sends its own changes back with
//! [`BluetoothService::set_volume`] so the phone's slider follows.
//!
//! The scale is linear steps, not dB: Android maps its volume steps evenly
//! onto 0–127. A player's volume setting (e.g. 0–100, with the curve applied
//! by its own volume control) is usually the same kind of scale, so a linear
//! mapping fits.
//!
//! [`BluetoothEvent::VolumeChanged`]: crate::BluetoothEvent::VolumeChanged
//! [`BluetoothService::set_volume`]: crate::BluetoothService::set_volume

/// Highest AVRCP absolute volume.
pub const MAX_VOLUME: u8 = 127;

/// AVRCP volume (0–127) → a host range `min..=max`, rounded.
pub fn to_range(volume: u8, min: u8, max: u8) -> u8 {
    let volume = u32::from(volume.min(MAX_VOLUME));
    let span = u32::from(max.saturating_sub(min));
    // At most `span`, so it fits.
    let steps = (volume * span + u32::from(MAX_VOLUME) / 2) / u32::from(MAX_VOLUME);
    min + u8::try_from(steps).unwrap_or(u8::MAX - min)
}

/// A host volume in `min`..=`max` → AVRCP volume (0–127), rounded.
pub fn from_range(value: u8, min: u8, max: u8) -> u8 {
    let span = u32::from(max.saturating_sub(min));
    if span == 0 {
        return MAX_VOLUME;
    }
    let value = u32::from(value.clamp(min, max) - min);
    // At most MAX_VOLUME, so it fits.
    u8::try_from((value * u32::from(MAX_VOLUME) + span / 2) / span).unwrap_or(MAX_VOLUME)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ends_map_to_ends() {
        assert_eq!(to_range(0, 0, 100), 0);
        assert_eq!(to_range(MAX_VOLUME, 0, 100), 100);
        assert_eq!(to_range(MAX_VOLUME, 10, 200), 200);
        assert_eq!(from_range(0, 0, 100), 0);
        assert_eq!(from_range(100, 0, 100), MAX_VOLUME);
        assert_eq!(to_range(200, 0, 100), 100, "out of range is clamped");
    }

    #[test]
    fn values_settle_after_one_round_trip() {
        // A host forwards its volume to the phone and the phone's to the
        // host. After one round trip the values must stay put, or they would
        // bounce between the two.
        for (min, max) in [(0, 100), (0, 255), (0, 127), (10, 60)] {
            for value in min..=max {
                let phone = from_range(value, min, max);
                assert_eq!(from_range(to_range(phone, min, max), min, max), phone, "{value} in {min}..={max}");
            }
            for phone in 0..=MAX_VOLUME {
                let host = to_range(phone, min, max);
                assert_eq!(to_range(from_range(host, min, max), min, max), host, "{phone} → {min}..={max}");
            }
        }
        // Ranges up to 128 values keep every host value exactly.
        for value in 0..=100 {
            assert_eq!(to_range(from_range(value, 0, 100), 0, 100), value);
        }
    }
}
