//! `StateChangeEvent` (internal, changes with `RSPlayer`) to `PlayerEvent`
//! (the stable plugin API). Only player events cross; UI replies, library
//! scans, VU levels and the like stay inside.

use api_models::player::Song;
use api_models::state::{PlayerState, StateChangeEvent};
use rsplayer_plugin_api::{PlaybackState, PlayerEvent, Track};

#[must_use]
pub fn translate(event: &StateChangeEvent) -> Option<PlayerEvent> {
    Some(match event {
        StateChangeEvent::CurrentSongEvent(song) => PlayerEvent::TrackChanged { track: track(song) },
        StateChangeEvent::PlaybackStateEvent(state) => {
            let (state, message) = match state {
                PlayerState::PLAYING => (PlaybackState::Playing, None),
                PlayerState::PAUSED => (PlaybackState::Paused, None),
                PlayerState::STOPPED => (PlaybackState::Stopped, None),
                PlayerState::ERROR(e) => (PlaybackState::Stopped, Some(e.clone())),
            };
            PlayerEvent::PlaybackState { state, message }
        }
        StateChangeEvent::SongTimeEvent(progress) => PlayerEvent::Position {
            position_ms: millis(progress.current_time),
            duration_ms: Some(millis(progress.total_time)).filter(|&ms| ms > 0),
        },
        StateChangeEvent::VolumeChangeEvent(volume) => PlayerEvent::Volume {
            volume: volume.current,
            min: volume.min,
            max: volume.max,
        },
        _ => return None,
    })
}

fn millis(duration: std::time::Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

fn track(song: &Song) -> Track {
    Track {
        uri: song.file.clone(),
        title: song.title.clone(),
        artist: song.artist.clone(),
        album: song.album.clone(),
        album_artist: song.album_artist.clone(),
        genre: song.genre.clone(),
        date: song.date.clone(),
        track_number: song.track.clone(),
        disc_number: song.disc.clone(),
        duration_ms: song.time.map(millis),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use api_models::common::Volume;
    use api_models::state::SongProgress;

    use super::*;

    #[test]
    fn player_events_cross_and_the_rest_stays_inside() {
        let song = Song {
            title: Some("T".into()),
            artist: Some("A".into()),
            time: Some(Duration::from_secs(2)),
            file: "music/t.flac".into(),
            ..Song::default()
        };
        assert_eq!(
            translate(&StateChangeEvent::CurrentSongEvent(song)),
            Some(PlayerEvent::TrackChanged {
                track: Track {
                    uri: "music/t.flac".into(),
                    title: Some("T".into()),
                    artist: Some("A".into()),
                    duration_ms: Some(2000),
                    ..Track::default()
                }
            })
        );
        assert_eq!(
            translate(&StateChangeEvent::PlaybackStateEvent(PlayerState::ERROR("gone".into()))),
            Some(PlayerEvent::PlaybackState {
                state: PlaybackState::Stopped,
                message: Some("gone".into())
            })
        );
        assert_eq!(
            translate(&StateChangeEvent::SongTimeEvent(SongProgress {
                total_time: Duration::ZERO,
                current_time: Duration::from_millis(1500),
            })),
            Some(PlayerEvent::Position {
                position_ms: 1500,
                duration_ms: None
            }),
            "a stream without a length has no duration"
        );
        assert_eq!(
            translate(&StateChangeEvent::VolumeChangeEvent(Volume {
                step: 1,
                min: 0,
                max: 100,
                current: 40
            })),
            Some(PlayerEvent::Volume {
                volume: 40,
                min: 0,
                max: 100
            })
        );
        assert_eq!(translate(&StateChangeEvent::VUEvent(1, 2)), None);
        assert_eq!(translate(&StateChangeEvent::NotificationSuccess("x".into())), None);
    }
}
