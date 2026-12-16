//! 24-bit PCM sample in a 32-bit container (ALSA `S24_LE`, cpal
//! `SampleFormat::I24`), for DACs that offer 24-bit but not 32-bit output.
//! Conversions go through Symphonia's `i24`, so they match what the decoders
//! produce for 24-bit sources.

use symphonia::core::audio::conv::FromSample;
use symphonia::core::audio::sample::{i24, u24};

/// The value is kept in the low 24 bits, sign-extended.
#[repr(transparent)]
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Default)]
pub struct S24(i32);

impl S24 {
    const fn from_i24(s: i24) -> Self {
        Self(s.0)
    }

    const fn to_i24(self) -> i24 {
        i24(self.0)
    }
}

// Symphonia side: the writers convert decoded audio and apply software
// volume through these.

impl std::ops::Add for S24 {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self::from_i24(self.to_i24() + rhs.to_i24())
    }
}

impl std::ops::Sub for S24 {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        Self::from_i24(self.to_i24() - rhs.to_i24())
    }
}

impl symphonia::core::audio::sample::Sample for S24 {
    const EFF_BITS: u32 = 24;
    const MID: Self = Self(0);

    fn clamped(self) -> Self {
        Self::from_i24(symphonia::core::audio::sample::Sample::clamped(self.to_i24()))
    }
}

macro_rules! impl_from_sample_via_i24 {
    ($($t:ty),*) => {
        $(
            impl FromSample<$t> for S24 {
                fn from_sample(s: $t) -> Self {
                    Self::from_i24(i24::from_sample(s))
                }
            }
        )*
    };
}

impl_from_sample_via_i24!(i8, u8, i16, u16, i24, u24, i32, u32, f32, f64);

impl FromSample<S24> for f32 {
    fn from_sample(s: S24) -> Self {
        Self::from_sample(s.to_i24())
    }
}

// cpal side: the stream callback only needs the format and silence. The
// conversions complete cpal's `Sample` contract (Float = f32, Signed = i32).

impl cpal::Sample for S24 {
    type Float = f32;
    type Signed = i32;
    const EQUILIBRIUM: Self = Self(0);
}

impl cpal::SizedSample for S24 {
    const FORMAT: cpal::SampleFormat = cpal::SampleFormat::I24;
}

impl cpal::FromSample<f32> for S24 {
    fn from_sample_(s: f32) -> Self {
        Self::from_i24(i24::from_sample(s))
    }
}

impl cpal::FromSample<S24> for f32 {
    fn from_sample_(s: S24) -> Self {
        Self::from_sample(s.to_i24())
    }
}

impl cpal::FromSample<i32> for S24 {
    fn from_sample_(s: i32) -> Self {
        Self::from_i24(i24::from_sample(s))
    }
}

impl cpal::FromSample<S24> for i32 {
    fn from_sample_(s: S24) -> Self {
        Self::from_sample(s.to_i24())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use symphonia::core::audio::conv::IntoSample;

    #[test]
    fn converts_like_symphonia_i24() {
        assert_eq!(S24::from_sample(1.0f32), S24(8_388_607));
        assert_eq!(S24::from_sample(-1.0f32), S24(-8_388_608));
        assert_eq!(S24::from_sample(0.0f32), S24(0));
        // A 24-bit source keeps every bit.
        assert_eq!(S24::from_sample(i24(-123_457)), S24(-123_457));
        // 32-bit sources drop the low byte, 16-bit ones gain an empty one.
        assert_eq!(S24::from_sample(0x1234_5678i32), S24(0x12_3456));
        assert_eq!(S24::from_sample(0x1234i16), S24(0x12_3400));
    }

    #[test]
    fn round_trips_through_f32() {
        for v in [-8_388_608, -1, 0, 1, 4_660_000, 8_388_607] {
            let f: f32 = S24(v).into_sample();
            assert_eq!(S24::from_sample(f), S24(v), "{v}");
        }
    }

    #[test]
    fn clamps_to_24_bits() {
        let s = symphonia::core::audio::sample::Sample::clamped(S24(9_000_000));
        assert_eq!(s, S24(8_388_607));
    }
}
