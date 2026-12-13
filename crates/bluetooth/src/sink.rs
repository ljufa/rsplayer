//! Where decoded audio goes. Implemented by the host.

use std::time::Duration;

/// Decoded audio is always interleaved stereo f32 in -1.0..=1.0. Mono streams
/// are duplicated. Float keeps aptX HD's 24 bits.
pub const CHANNELS: u16 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamFormat {
    pub sample_rate: u32,
}

/// Counters a sink reports for the stats event. Cumulative over the sink's
/// lifetime (a sink can outlive several pause/play sessions).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SinkStatus {
    /// Audio buffered until it is heard.
    pub buffer_ms: u32,
    /// Times the buffer ran dry.
    pub underruns: u64,
    /// Audio dropped: too much buffered, or a start burst cut back.
    pub dropped_ms: u64,
    /// Speed correction for clock drift, in parts per million.
    pub correction_ppm: i64,
}

/// An open audio output for one stream format.
///
/// Called from the stream thread. `push` may block briefly but should not
/// wait for the device. The sink owns buffering and the handling of clock
/// drift, as the phone's clock is not the DAC's.
pub trait PcmSink: Send {
    fn format(&self) -> StreamFormat;
    /// Queue interleaved stereo samples.
    fn push(&mut self, samples: &[f32]);
    /// Drop everything buffered (pause, resume, codec change).
    fn reset(&mut self);
    fn status(&self) -> SinkStatus;
    /// How late audio pushed now will be heard: buffered audio plus the
    /// output device's own delay (plus any known delay after it, e.g. an AV
    /// receiver). Reported to the phone, which can delay video by as much.
    /// `None` if unknown, and then the configured estimate stays.
    fn latency(&self) -> Option<Duration> {
        None
    }
}

/// Opens sinks. A sink is kept across pause/play while the format stays the
/// same, and dropped when the phone disconnects.
pub trait PcmSinkFactory: Send + Sync + 'static {
    fn open(&self, format: StreamFormat) -> anyhow::Result<Box<dyn PcmSink>>;
}
