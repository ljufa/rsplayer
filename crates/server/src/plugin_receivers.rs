//! Receiver plugins play through the [`ExternalInputs`] arbiter: this maps
//! the plugin API's types (`Track`, `PlaybackState`, controls) onto the
//! player's (`Song`, `PlayerState`, `InputControl`).
//!
//! Volume goes both ways while a plugin is in charge, see
//! [`crate::volume_sync`].

use std::sync::Arc;
use std::time::Duration;

use api_models::player::Song;
use api_models::state::{PlayerState, SongProgress};
use log::debug;
use playback::rsp::external_input::{ExternalInputs, InputControl, InputController, StreamFormat};

use crate::volume_sync::VolumeSync;
use playback::rsp::live_sink::{ClockMode, LiveSink};
use plugin_host::receiver::{AudioOut, Controller, Receivers};
use rsplayer_plugin_api::PlaybackState;
use rsplayer_plugin_api::receiver::{Clock, ControlAction, ControlParams, NowPlaying, PositionParams};

pub struct PluginReceivers {
    pub inputs: Arc<ExternalInputs>,
    /// None when the player has no volume control.
    pub volume: Option<Arc<VolumeSync>>,
}

impl PluginReceivers {
    fn in_charge(&self, id: &str) -> bool {
        self.inputs.in_charge().is_some_and(|i| i.id == id)
    }

    /// After a successful activation: a plugin that just took charge gets
    /// the player's volume.
    fn activated(&self, id: &str, was_in_charge: bool) {
        if let Some(volume) = &self.volume {
            volume.activated(&self.inputs, id, was_in_charge);
        }
    }
}

struct PluginController(Controller);

impl InputController for PluginController {
    fn control(&self, control: InputControl) {
        let (action, position) = match control {
            InputControl::Play => (ControlAction::Play, None),
            InputControl::Pause => (ControlAction::Pause, None),
            InputControl::Next => (ControlAction::Next, None),
            InputControl::Prev => (ControlAction::Prev, None),
            InputControl::Seek(to) => (ControlAction::Seek, Some(u64::try_from(to.as_millis()).unwrap_or(u64::MAX))),
            InputControl::Volume(percent) => {
                (self.0)(ControlParams {
                    volume_percent: Some(percent),
                    ..ControlParams::new(ControlAction::Volume)
                });
                return;
            }
            InputControl::Yield => (ControlAction::Yield, None),
        };
        (self.0)(ControlParams {
            position_ms: position,
            ..ControlParams::new(action)
        });
    }
}

struct SinkOut {
    inputs: Arc<ExternalInputs>,
    id: String,
    sink: Arc<LiveSink>,
}

impl AudioOut for SinkOut {
    fn push(&self, samples: &[f32]) -> bool {
        self.sink.push(samples)
    }

    fn is_closed(&self) -> bool {
        self.sink.is_closed()
    }

    fn finish(&self) {
        self.inputs.close_stream_if(&self.id, &self.sink);
    }
}

fn song(id: &str, now: NowPlaying) -> Song {
    let track = now.track;
    Song {
        file: Song::external_file(id, &track.uri),
        title: track.title,
        artist: track.artist,
        album: track.album,
        album_artist: track.album_artist,
        genre: track.genre,
        date: track.date,
        track: track.track_number,
        disc: track.disc_number,
        time: track.duration_ms.map(Duration::from_millis),
        image_url: now.image_url,
        ..Song::default()
    }
}

impl Receivers for PluginReceivers {
    fn activate(&self, id: &str, name: &str, controller: Controller) -> Result<(), String> {
        let was_in_charge = self.in_charge(id);
        self.inputs
            .activate(id, name, Arc::new(PluginController(controller)))
            .map_err(|e| e.to_string())?;
        self.activated(id, was_in_charge);
        Ok(())
    }

    fn release(&self, id: &str) {
        self.inputs.release(id);
    }

    fn now_playing(&self, id: &str, now: NowPlaying) {
        self.inputs.now_playing(id, song(id, now));
    }

    fn set_state(&self, id: &str, state: PlaybackState) {
        let state = match state {
            PlaybackState::Playing => PlayerState::PLAYING,
            PlaybackState::Paused => PlayerState::PAUSED,
            PlaybackState::Stopped => PlayerState::STOPPED,
        };
        self.inputs.set_state(id, state);
    }

    fn set_position(&self, id: &str, position: PositionParams) {
        self.inputs.set_progress(
            id,
            SongProgress {
                total_time: Duration::from_millis(position.duration_ms.unwrap_or(0)),
                current_time: Duration::from_millis(position.position_ms),
            },
        );
    }

    fn set_volume(&self, id: &str, percent: u8) {
        match &self.volume {
            Some(volume) if self.in_charge(id) => volume.reported(percent),
            _ => debug!("Plugin {id}: volume {percent}% ignored (not in charge, or no volume control)"),
        }
    }

    fn open_stream(&self, id: &str, format: plugin_host::receiver::StreamFormat) -> Result<Arc<dyn AudioOut>, String> {
        // A new connection is a new stream: the old one (if any) ends.
        let was_in_charge = self.in_charge(id);
        self.inputs.close_stream(id);
        let mode = match format.clock {
            Clock::Paced => ClockMode::Paced,
            Clock::Realtime => ClockMode::Realtime,
        };
        let sink = self
            .inputs
            .open_stream(
                id,
                StreamFormat {
                    rate: format.rate,
                    channels: format.channels,
                    mode,
                },
            )
            .map_err(|e| e.to_string())?;
        self.activated(id, was_in_charge);
        Ok(Arc::new(SinkOut {
            inputs: self.inputs.clone(),
            id: id.to_string(),
            sink,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rsplayer_plugin_api::Track;

    #[test]
    fn tracks_become_external_songs() {
        let s = song(
            "spotify",
            NowPlaying {
                track: Track {
                    uri: "spotify:track:1".into(),
                    title: Some("T".into()),
                    duration_ms: Some(2500),
                    ..Track::default()
                },
                image_url: Some("https://i.scdn.co/x".into()),
            },
        );
        assert_eq!(s.file, "external:spotify:spotify:track:1");
        assert!(s.is_external());
        assert_eq!(s.time, Some(Duration::from_millis(2500)));
        assert_eq!(s.image_url.as_deref(), Some("https://i.scdn.co/x"));
    }

    #[test]
    fn controls_map_to_plugin_actions() {
        let sent = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = sent.clone();
        let c = PluginController(Arc::new(move |p: ControlParams| sink.lock().unwrap().push(p)));
        c.control(InputControl::Seek(Duration::from_secs(3)));
        c.control(InputControl::Yield);
        let sent = sent.lock().unwrap();
        assert_eq!(sent[0].action, ControlAction::Seek);
        assert_eq!(sent[0].position_ms, Some(3000));
        assert_eq!(sent[1].action, ControlAction::Yield);
    }

    #[test]
    fn volume_control_reaches_the_plugin() {
        let sent = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = sent.clone();
        let c = PluginController(Arc::new(move |p: ControlParams| sink.lock().unwrap().push(p)));
        c.control(InputControl::Volume(42));
        let sent = sent.lock().unwrap();
        assert_eq!(sent[0].action, ControlAction::Volume);
        assert_eq!(sent[0].volume_percent, Some(42));
        assert_eq!(sent[0].position_ms, None);
    }
}
