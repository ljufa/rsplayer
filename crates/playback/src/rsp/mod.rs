//! Playback engine module map.
//!
//! Data flow for one track:
//! `player_service` (thread lifecycle, queue advance) → `symphonia`
//! (`play_file` decode loop) → `audio_output` (`AudioOutput`: ring buffer +
//! cpal stream, resampling, EQ, VU, software volume) → device.
//! `audio_source` resolves paths/URLs into probed readers
//! (`interruptible_source` runs network ones on a worker thread); `dsd` bypasses
//! the PCM chain entirely; `tee`/`sync_sink` are the multiroom taps
//! (documented in `docs/multiroom_architecture.md`). `live_sink` plays
//! live PCM from receiver plugins, with clock-drift correction.

mod audio_output;
pub mod audio_host;
mod audio_source;
mod device_capabilities;
mod dsd;
mod interruptible_source;
pub mod external_input;
pub mod live_sink;
mod playback_config;
mod playback_context;
pub mod player_service;
mod s24;
mod symphonia;
pub mod sync_sink;
pub mod tee;
mod vumeter;
