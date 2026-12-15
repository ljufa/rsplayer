//! Transport commands (play/pause/seek/next…) → `PlayerService`. Rejected
//! with a notification while this instance is a grouped multiroom follower.
//! While a receiver plugin is in charge, play/pause/next/prev/seek go to it;
//! commands that start something local (a queue item, a station, Return to
//! queue) make it yield.

use api_models::state::StateChangeEvent;

use crate::command_context::CommandContext;

pub fn handle_player_command(cmd: api_models::common::PlayerCommand, ctx: &CommandContext) {
    use api_models::common::PlayerCommand::{
        CyclePlaybackMode, Next, Pause, Play, PlayItem, PlayRadioStation, Prev, QueryCurrentPlayerInfo, QueryPlaybackSource,
        QuerySleepTimer, ReturnToQueue, Seek, SeekBackward, SeekForward, SetSleepTimer, Stop, TogglePlay,
    };
    use api_models::playback_source::PlaybackSource;

    // A grouped multiroom follower plays what the leader streams; local
    // transport commands would fight over the audio device.
    // The sleep timer checks the follower state itself (turning it off is always allowed).
    let is_transport = !matches!(
        cmd,
        QueryCurrentPlayerInfo | QueryPlaybackSource | CyclePlaybackMode | SetSleepTimer(_) | QuerySleepTimer
    );
    if is_transport && ctx.multiroom_follower_active.load(std::sync::atomic::Ordering::SeqCst) {
        ctx.send_error("Playback is controlled by the multiroom group leader. Leave the group to control it locally.");
        return;
    }
    if matches!(cmd, QueryCurrentPlayerInfo) {
        if let Some(bluetooth) = ctx.bluetooth_input.state() {
            ctx.send_event(StateChangeEvent::BluetoothStateEvent(bluetooth));
        }
        // An external input's format is not the player's: the phone's codec.
        if let Some(info) = ctx.bluetooth_input.player_info() {
            ctx.send_event(StateChangeEvent::PlayerInfoEvent(info));
        }
    }
    if external_input_command(&cmd, ctx) {
        return;
    }

    match cmd {
        Play => {
            ctx.player_service.stop_current_song();
            ctx.player_service.play_current();
        }
        PlayItem(id) => {
            ctx.player_service.play_song(&id);
        }
        Pause | Stop => {
            ctx.player_service.stop_current_song();
        }
        TogglePlay => {
            ctx.player_service.toggle_play_pause();
        }
        Next => {
            ctx.player_service.play_next_song();
        }
        Prev => {
            ctx.player_service.play_prev_song();
        }
        Seek(sec) => {
            ctx.player_service.seek_current_song(sec);
        }
        SeekForward => {
            ctx.player_service.seek_relative(10);
        }
        SeekBackward => {
            ctx.player_service.seek_relative(-10);
        }
        PlayRadioStation(station) => match station.validated() {
            Ok(station) => {
                ctx.send_notification(&format!("Playing {}", station.name));
                ctx.player_service.play_source(PlaybackSource::Radio(station));
            }
            Err(e) => ctx.send_error(&e),
        },
        ReturnToQueue => {
            ctx.player_service.return_to_queue();
        }
        QueryPlaybackSource => {
            ctx.send_event(StateChangeEvent::PlaybackSourceEvent(ctx.player_service.playback_source()));
        }
        SetSleepTimer(request) => ctx.sleep_timer.set(request),
        QuerySleepTimer => ctx.sleep_timer.query(),
        CyclePlaybackMode => {
            ctx.send_event(StateChangeEvent::PlaybackModeChangedEvent(ctx.queue_service.cycle_playback_mode()));
        }
        QueryCurrentPlayerInfo => {
            let mode = ctx.queue_service.get_playback_mode();
            ctx.send_event(StateChangeEvent::PlaybackModeChangedEvent(mode));
            let settings = ctx.config_store.get_settings();
            ctx.send_event(StateChangeEvent::VuMeterEnabledEvent(settings.rs_player_settings.vu_meter_enabled));
            if let Some(info) = ctx.player_service.get_current_player_info() {
                ctx.send_event(StateChangeEvent::PlayerInfoEvent(info));
            }
            // A follower's state comes from the group leader, and browser
            // playback's from the <audio> element, not the playback thread.
            let follower = ctx.multiroom_follower_active.load(std::sync::atomic::Ordering::SeqCst);
            if !follower && !settings.local_browser_playback {
                ctx.send_event(StateChangeEvent::PlaybackStateEvent(ctx.player_service.get_player_state()));
            }
        }
    }
}

/// Handles `cmd` for the receiver plugin in charge, if there is one and the
/// command is meant for it. `false`: handle it locally (which makes the
/// receiver yield if it starts playback).
fn external_input_command(cmd: &api_models::common::PlayerCommand, ctx: &CommandContext) -> bool {
    use api_models::common::PlayerCommand::{
        Next, Pause, Play, Prev, QueryCurrentPlayerInfo, QueryPlaybackSource, Seek, SeekBackward, SeekForward, Stop,
        TogglePlay,
    };
    use api_models::state::PlayerState;
    use playback::rsp::external_input::InputControl;

    let Some(input) = ctx.external_inputs.in_charge() else {
        return false;
    };
    let inputs = &ctx.external_inputs;
    match cmd {
        Play => _ = inputs.control(InputControl::Play),
        Pause | Stop => _ = inputs.control(InputControl::Pause),
        TogglePlay => {
            let control = if input.state == PlayerState::PLAYING {
                InputControl::Pause
            } else {
                InputControl::Play
            };
            inputs.control(control);
        }
        Next => _ = inputs.control(InputControl::Next),
        Prev => _ = inputs.control(InputControl::Prev),
        Seek(secs) => _ = inputs.control(InputControl::Seek(std::time::Duration::from_secs(u64::from(*secs)))),
        SeekForward => _ = inputs.seek_relative(10),
        SeekBackward => _ = inputs.seek_relative(-10),
        QueryPlaybackSource => ctx.send_event(StateChangeEvent::PlaybackSourceEvent(input.source())),
        QueryCurrentPlayerInfo => {
            ctx.send_event(StateChangeEvent::PlaybackModeChangedEvent(ctx.queue_service.get_playback_mode()));
            let settings = ctx.config_store.get_settings();
            ctx.send_event(StateChangeEvent::VuMeterEnabledEvent(settings.rs_player_settings.vu_meter_enabled));
            ctx.send_event(StateChangeEvent::PlaybackSourceEvent(input.source()));
            if let Some(song) = input.song {
                ctx.send_event(StateChangeEvent::CurrentSongEvent(song));
            }
            if let Some(progress) = input.progress {
                ctx.send_event(StateChangeEvent::SongTimeEvent(progress));
            }
            ctx.send_event(StateChangeEvent::PlaybackStateEvent(input.state));
        }
        // PlayItem, PlayRadioStation, ReturnToQueue start local playback;
        // the sleep timer and playback mode are the player's own.
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use api_models::common::PlayerCommand;
    use api_models::playback_source::PlaybackSource;
    use api_models::state::PlayerState;
    use playback::rsp::external_input::{InputControl, InputController};

    use super::*;
    use crate::composition_root::{BuildOutcome, build_app_container};

    #[derive(Default)]
    struct Recorder(Mutex<Vec<InputControl>>);

    impl InputController for Recorder {
        fn control(&self, control: InputControl) {
            self.0.lock().unwrap().push(control);
        }
    }

    /// The real wiring: commands reach the receiver in charge, and starting
    /// local playback through the real `PlayerService` makes it yield.
    #[tokio::test(flavor = "multi_thread")]
    async fn receiver_in_charge_gets_transport_and_yields_to_local_play() {
        let tmp = tempfile::TempDir::new().unwrap();
        let db = Arc::new(fjall::Database::builder(tmp.path().join("test.db")).open().unwrap());
        let config = config::Configuration::new(&db, api_models::settings::Settings::default());
        let BuildOutcome::Ready(c) = build_app_container(&config, &db) else {
            panic!("container not ready");
        };
        let (sleep_timer, _sleep_rx) = crate::sleep_timer::channel();
        let ctx = CommandContext::new(
            c.player_service.clone(),
            c.external_inputs.clone(),
            c.metadata_service.clone(),
            c.playlist_service.clone(),
            c.queue_service.clone(),
            c.podcast_service.clone(),
            c.album_repository.clone(),
            c.song_repository.clone(),
            c.loudness_repository.clone(),
            config.clone(),
            c.multiroom_follower_active.clone(),
            c.state_changes_tx.clone(),
            sleep_timer,
            crate::bluetooth_input::BluetoothInput::default(),
        );
        let mut events = c.state_changes_tx.subscribe();

        let spotify = Arc::new(Recorder::default());
        ctx.external_inputs.activate("spotify", "Spotify", spotify.clone()).unwrap();
        ctx.external_inputs.set_state("spotify", PlayerState::PLAYING);
        handle_player_command(PlayerCommand::TogglePlay, &ctx);
        handle_player_command(PlayerCommand::Next, &ctx);
        handle_player_command(PlayerCommand::Seek(42), &ctx);
        assert_eq!(
            std::mem::take(&mut *spotify.0.lock().unwrap()),
            vec![
                InputControl::Pause,
                InputControl::Next,
                InputControl::Seek(std::time::Duration::from_secs(42))
            ]
        );

        // Back to queue starts local playback: the receiver yields first.
        handle_player_command(PlayerCommand::ReturnToQueue, &ctx);
        assert_eq!(*spotify.0.lock().unwrap(), vec![InputControl::Yield]);
        assert!(ctx.external_inputs.in_charge().is_none());
        let seen: Vec<_> = std::iter::from_fn(|| events.try_recv().ok()).collect();
        assert!(seen.contains(&StateChangeEvent::PlaybackSourceEvent(PlaybackSource::External {
            id: "spotify".into(),
            name: "Spotify".into()
        })));
        assert!(seen.contains(&StateChangeEvent::PlaybackSourceEvent(PlaybackSource::Queue)));
        ctx.player_service.stop_current_song();

        // A grouped follower refuses receivers, and joining a group makes
        // the one in charge yield.
        ctx.external_inputs.activate("spotify", "Spotify", spotify.clone()).unwrap();
        c.multiroom_follower_active.store(true, std::sync::atomic::Ordering::SeqCst);
        ctx.player_service.claim_output();
        assert!(ctx.external_inputs.in_charge().is_none());
        assert!(ctx.external_inputs.activate("spotify", "Spotify", spotify).is_err());
    }
}
