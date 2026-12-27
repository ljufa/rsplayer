#[cfg(test)]
mod queue {
    use std::sync::Arc;

    use api_models::common::PlaybackMode;

    use crate::play_statistic_repository::FjallPlayStatisticsRepository;
    use crate::song_repository::FjallSongRepository;
    use crate::{
        queue_service::QueueService,
        test::test_shared::{Context, create_song, create_song_with_title},
    };
    #[test]
    fn should_replace_queue_with_new_songs() {
        let queue = create_queue();
        for ext in 0..10 {
            queue.add_song(&create_song(format!("ext{ext}").as_str()));
        }
        let all = queue.get_all_songs();
        assert_eq!(all.len(), 10);
        queue.move_current_to_next_song();
        let mut new_songs = Vec::new();
        for ext in 11..15 {
            new_songs.push(create_song(format!("2ext{ext}").as_str()));
        }

        queue.replace_all(new_songs.iter().cloned());
        let all = queue.get_all_songs();
        assert_eq!(all.len(), 4);
        assert_eq!(queue.get_current_song().unwrap().file, "assets/music.2ext11");
    }

    #[test]
    fn should_get_first_added_song_as_current() {
        let queue = create_queue();
        queue.add_song(&create_song("mp3"));
        queue.add_song(&create_song("wav"));
        queue.add_song(&create_song("flac"));
        assert_eq!(queue.get_current_song().unwrap().file, "assets/music.mp3");
    }

    #[test]
    fn should_move_current_to_next_by_one() {
        let queue = create_queue();
        queue.add_song(&create_song("mp3"));
        queue.add_song(&create_song("flac"));
        queue.add_song(&create_song("wav"));
        queue.add_song(&create_song("aac"));
        assert_eq!(queue.get_current_song().unwrap().file, "assets/music.mp3");
        assert!(queue.move_current_to_next_song());
        assert_eq!(queue.get_current_song().unwrap().file, "assets/music.flac");
        assert!(queue.move_current_to_next_song());
        assert_eq!(queue.get_current_song().unwrap().file, "assets/music.wav");
        assert!(queue.move_current_to_next_song());
        assert_eq!(queue.get_current_song().unwrap().file, "assets/music.aac");
    }

    #[test]
    fn should_move_current_to_prev_by_one() {
        let queue = create_queue();
        queue.add_song(&create_song("mp3"));
        queue.add_song(&create_song("flac"));
        queue.add_song(&create_song("wav"));
        queue.add_song(&create_song("aac"));

        assert!(queue.move_current_to_next_song());
        assert!(queue.move_current_to_next_song());
        assert!(queue.move_current_to_next_song());
        assert_eq!(queue.get_current_song().unwrap().file, "assets/music.aac");
        assert!(queue.move_current_to_previous_song());
        assert_eq!(queue.get_current_song().unwrap().file, "assets/music.wav");
        assert!(queue.move_current_to_previous_song());
        assert_eq!(queue.get_current_song().unwrap().file, "assets/music.flac");
        assert!(queue.move_current_to_previous_song());
        assert_eq!(queue.get_current_song().unwrap().file, "assets/music.mp3");
    }

    #[test]
    fn should_return_previous_when_random_mode_is_on() {
        let queue = create_queue();
        for ext in 0..150 {
            queue.add_song(&create_song(format!("{ext}_song").as_str()));
        }
        assert!(queue.cycle_playback_mode() == PlaybackMode::Random);

        queue.move_current_to_next_song();
        let first_next = queue.get_current_song().unwrap().file;

        queue.move_current_to_next_song();
        let second_next = queue.get_current_song().unwrap().file;

        queue.move_current_to_next_song();
        let third_next = queue.get_current_song().unwrap().file;

        queue.move_current_to_next_song();
        let fourth_next = queue.get_current_song().unwrap().file;

        queue.move_current_to_next_song();

        queue.move_current_to_previous_song();
        let mut prev = queue.get_current_song().unwrap().file;
        assert_eq!(fourth_next, prev);

        queue.move_current_to_previous_song();
        prev = queue.get_current_song().unwrap().file;
        assert_eq!(third_next, prev);

        queue.move_current_to_previous_song();
        prev = queue.get_current_song().unwrap().file;
        assert_eq!(second_next, prev);

        queue.move_current_to_previous_song();
        prev = queue.get_current_song().unwrap().file;
        assert_eq!(first_next, prev);
    }

    #[test]
    fn should_remove_song() {
        let queue = create_queue();
        queue.add_song(&create_song("aac"));
        queue.add_song(&create_song("flac"));
        queue.add_song(&create_song("mp3"));
        let all_songs = queue.get_all_songs();
        assert_eq!(all_songs[0].file, "assets/music.aac");
        queue.remove_song(&all_songs[0].file);
        let all_songs = queue.get_all_songs();
        assert_eq!(all_songs.len(), 2);
        assert_eq!(all_songs[0].file, "assets/music.flac");
    }

    #[test]
    fn should_move_item_to_position_of_other_song() {
        let queue = create_queue();
        queue.add_song(&create_song("mp3"));
        queue.add_song(&create_song("flac"));
        queue.add_song(&create_song("wav"));
        queue.add_song(&create_song("aac"));
        queue.move_item("assets/music.aac", "assets/music.flac");
        let files: Vec<String> = queue.get_all_songs().into_iter().map(|s| s.file).collect();
        assert_eq!(
            files,
            vec!["assets/music.mp3", "assets/music.aac", "assets/music.flac", "assets/music.wav"]
        );
        // unknown song ids are ignored
        queue.move_item("assets/music.nope", "assets/music.flac");
        queue.move_item("assets/music.flac", "assets/music.nope");
        let files: Vec<String> = queue.get_all_songs().into_iter().map(|s| s.file).collect();
        assert_eq!(
            files,
            vec!["assets/music.mp3", "assets/music.aac", "assets/music.flac", "assets/music.wav"]
        );
    }

    #[test]
    fn should_move_item_after_current_song() {
        let queue = create_queue();
        queue.add_song(&create_song("mp3"));
        queue.add_song(&create_song("flac"));
        queue.add_song(&create_song("wav"));
        queue.add_song(&create_song("aac"));
        assert_eq!(queue.get_current_song().unwrap().file, "assets/music.mp3");
        queue.move_item_after_current("assets/music.aac");
        let files: Vec<String> = queue.get_all_songs().into_iter().map(|s| s.file).collect();
        assert_eq!(
            files,
            vec!["assets/music.mp3", "assets/music.aac", "assets/music.flac", "assets/music.wav"]
        );
        assert_eq!(queue.get_current_song().unwrap().file, "assets/music.mp3");
    }

    #[test]
    fn should_return_false_move_at_the_end() {
        let queue = create_queue();
        queue.add_song(&create_song("mp3"));
        queue.add_song(&create_song("flac"));
        assert_eq!(queue.get_current_song().unwrap().file, "assets/music.mp3");
        assert!(queue.move_current_to_next_song());
        assert_eq!(queue.get_current_song().unwrap().file, "assets/music.flac");
        // return false on last
        assert!(!queue.move_current_to_next_song());
    }

    #[test]
    fn should_move_current_to_specific_song_id() {
        let queue = create_queue();
        for ext in 'a'..='z' {
            queue.add_song(&create_song(format!("{ext}").as_str()));
        }
        let all_songs = queue.get_all_songs();
        let song_10 = &all_songs[9];
        assert!(queue.move_current_to(&song_10.file));
        assert_eq!(queue.get_current_song().unwrap().file, song_10.file);

        let song_15 = &all_songs[14];
        assert!(queue.move_current_to(&song_15.file));
        assert_eq!(queue.get_current_song().unwrap().file, song_15.file);
    }

    #[test]
    fn should_return_all() {
        let queue = create_queue();
        for ext in 0..100 {
            queue.add_song(&create_song(format!("ext{ext}").as_str()));
        }
        let all = queue.get_all_songs();
        assert_eq!(all.len(), 100);
        assert_eq!(all[0].file, "assets/music.ext0");
    }

    #[test]
    fn should_return_page_no_filter() {
        let queue = create_queue();
        for ext in 'a'..='z' {
            queue.add_song(&create_song(format!("{ext}").as_str()));
        }
        let (total, songs) = queue.get_queue_page(0, 10, |_| true);
        assert_eq!(total, 26);
        assert_eq!(songs.len(), 10);
        assert_eq!(songs[0].file, "assets/music.a");
        assert_eq!(songs[9].file, "assets/music.j");
    }

    #[test]
    fn should_return_page_with_filter() {
        let queue = create_queue();
        queue.add_song(&create_song_with_title("title1"));
        queue.add_song(&create_song_with_title("title2"));
        queue.add_song(&create_song_with_title("title10"));
        queue.add_song(&create_song_with_title("bye title1"));
        queue.add_song(&create_song_with_title("bye title2"));
        let (total, songs) = queue.get_queue_page(0, 20, |song| song.get_title().contains("title1"));
        assert_eq!(total, 3);
        assert_eq!(songs.len(), 3);
        let (total, songs) = queue.get_queue_page(2, 20, |song| song.get_title().contains("title1"));
        assert_eq!(total, 3);
        assert_eq!(songs.len(), 1);
        assert_eq!(songs[0].title.as_deref(), Some("bye title1"));
    }

    #[test]
    fn should_return_page_starting_from_current_page() {
        let queue = create_queue();
        queue.add_song(&create_song_with_title("title1"));
        queue.add_song(&create_song_with_title("title2"));
        queue.add_song(&create_song_with_title("title10"));
        queue.add_song(&create_song_with_title("bye title1"));
        queue.add_song(&create_song_with_title("bye title2"));
        let page = queue.get_queue_page_starting_from_current_song(10);
        assert_eq!(page.len(), 5);
        let page = queue.get_queue_page_starting_from_current_song(3);
        assert_eq!(page.len(), 3);
        queue.move_current_to_next_song();
        let page = queue.get_queue_page_starting_from_current_song(10);
        assert_eq!(page.len(), 4);
    }

    #[test]
    fn should_persist_current_song_after_drop() {
        let ctx = Context::default();
        let queue = create_queue_with_ctx(&ctx);
        queue.add_song(&create_song("mp3"));
        queue.add_song(&create_song("flac"));
        queue.add_song(&create_song("wav"));
        queue.add_song(&create_song("ape"));
        assert!(queue.move_current_to_next_song());
        assert_eq!(queue.get_current_song().unwrap().file, "assets/music.flac");
        drop(queue);
        let queue = create_queue_with_ctx(&ctx);
        assert_eq!(queue.get_current_song().unwrap().file, "assets/music.flac");
    }

    #[test]
    fn should_not_return_next_song_when_random_next() {
        let ctx = Context::default();
        let queue = create_queue_with_ctx(&ctx);
        for ext in 0..5000 {
            queue.add_song(&create_song(format!("{ext}").as_str()));
        }
        queue.cycle_playback_mode();
        queue.move_current_to_next_song();
        assert_ne!(queue.get_current_song().unwrap().file, "assets/music.1");
    }

    #[test]
    fn should_not_return_song_when_random_next_and_only_one_song() {
        let queue = create_queue();
        queue.cycle_playback_mode();
        queue.add_song(&create_song("mp3"));
        assert!(!queue.move_current_to_next_song());
        assert!(!queue.move_current_to_previous_song());
    }

    #[test]
    fn should_clear_queue() {
        let ctx = Context::default();
        let queue = create_queue_with_ctx(&ctx);
        for ext in 'a'..='z' {
            queue.add_song(&create_song(format!("{ext}").as_str()));
        }
        assert_eq!(queue.get_all_songs().len(), 26);
        queue.clear();
        assert_eq!(queue.get_all_songs().len(), 0);
        assert_eq!(queue.get_current_song(), None);
        drop(queue);
        let queue = create_queue_with_ctx(&ctx);
        assert_eq!(queue.get_all_songs().len(), 0);
        assert_eq!(queue.get_current_song(), None);
    }

    #[test]
    fn should_keep_current_song_when_loop_single_mode_is_on() {
        let queue = create_queue();
        queue.add_song(&create_song("mp3"));
        queue.add_song(&create_song("flac"));
        assert_eq!(queue.get_current_song().unwrap().file, "assets/music.mp3");

        while queue.get_playback_mode() != PlaybackMode::LoopSingle {
            queue.cycle_playback_mode();
        }

        assert!(queue.move_current_to_next_song());
        assert_eq!(queue.get_current_song().unwrap().file, "assets/music.mp3");
        assert!(queue.move_current_to_next_song());
        assert_eq!(queue.get_current_song().unwrap().file, "assets/music.mp3");
    }

    #[test]
    fn should_loop_queue_when_loop_queue_mode_is_on_next() {
        let queue = create_queue();
        queue.add_song(&create_song("mp3"));
        queue.add_song(&create_song("flac"));
        assert_eq!(queue.get_current_song().unwrap().file, "assets/music.mp3");

        while queue.get_playback_mode() != PlaybackMode::LoopQueue {
            queue.cycle_playback_mode();
        }

        assert!(queue.move_current_to_next_song());
        assert_eq!(queue.get_current_song().unwrap().file, "assets/music.flac");
        assert!(queue.move_current_to_next_song());
        assert_eq!(queue.get_current_song().unwrap().file, "assets/music.mp3");
        assert!(queue.move_current_to_next_song());
        assert_eq!(queue.get_current_song().unwrap().file, "assets/music.flac");
    }

    #[test]
    fn should_loop_queue_when_loop_queue_mode_is_on_prev() {
        let queue = create_queue();
        queue.add_song(&create_song("mp3"));
        queue.add_song(&create_song("flac"));
        assert_eq!(queue.get_current_song().unwrap().file, "assets/music.mp3");

        while queue.get_playback_mode() != PlaybackMode::LoopQueue {
            queue.cycle_playback_mode();
        }

        assert!(queue.move_current_to_previous_song());
        assert_eq!(queue.get_current_song().unwrap().file, "assets/music.flac");
        assert!(queue.move_current_to_previous_song());
        assert_eq!(queue.get_current_song().unwrap().file, "assets/music.mp3");
    }

    fn create_queue() -> Arc<QueueService> {
        // Leak the context so its Drop impl doesn't delete the DB directory
        // while the returned service still has it open.
        let ctx = Box::leak(Box::new(Context::default()));
        create_queue_with_ctx(ctx)
    }

    fn create_queue_with_ctx(ctx: &Context) -> Arc<QueueService> {
        let db = fjall::Database::builder(&ctx.db_dir).open().expect("Failed to open test db");
        let song_repo = Arc::new(FjallSongRepository::new(&db));
        let stat_repo = Arc::new(FjallPlayStatisticsRepository::new(&db));
        QueueService::new(&db, song_repo, stat_repo)
    }
}

#[cfg(test)]
mod metadata {
    use std::{fs, process::Command, vec};

    use api_models::{radio::RadioStation, settings::MetadataStoreSettings, state::{ScanPhase, ScanProgress, StateChangeEvent}};

    use crate::test::test_shared::TestContext;

    #[test]
    fn should_scan_music_dir_first_time() {
        let ctx = TestContext::new();
        ctx.metadata_service.scan_music_dir(true, &ctx.sender);
        assert_eq!(ctx.song_repository.find_all().len(), 6);
        let result = ctx.song_repository.find_by_id("aa/aaa/music.flac");
        if let Some(saved_song) = result {
            assert_eq!(saved_song.artist, Some("Artist 1".to_owned()));
            assert_eq!(saved_song.title, Some("FlacTitle".to_owned()));
            assert_eq!(saved_song.album, Some("Album Two".to_owned()));
            assert_eq!(saved_song.genre, Some("Country".to_owned()));

            assert!(saved_song.time.is_some());
        } else {
            panic!("Assertion failed");
        }
    }

    #[test]
    fn an_unreadable_file_is_named_but_does_not_make_the_scan_incomplete() {
        let context = TestContext::new();
        let music_dir = format!("{}/music", context.db_dir);
        std::fs::create_dir_all(format!("{music_dir}/album")).expect("failed to create dir");
        fs::copy("assets/aa/music.flac", format!("{music_dir}/album/good.flac")).expect("Failed to copy file");
        fs::write(format!("{music_dir}/album/broken.flac"), b"not audio at all").expect("Failed to write file");
        context.metadata_service.update_settings(MetadataStoreSettings {
            music_directory: music_dir,
            ..Default::default()
        });

        context.metadata_service.scan_music_dir(false, &context.sender);
        let summary = context.metadata_service.last_scan_summary().expect("summary saved");
        assert!(summary.complete, "a rescan cannot fix a broken file: {summary:?}");
        assert!(summary.text.contains("1 new, 0 removed, 1 unreadable"), "{}", summary.text);
        assert!(summary.text.ends_with(". Unreadable: album/broken.flac"), "{}", summary.text);
    }

    /// A music dir with two songs in `album/`, already scanned.
    fn scanned_two_song_library(context: &TestContext) -> String {
        let music_dir = format!("{}/music", context.db_dir);
        std::fs::create_dir_all(format!("{music_dir}/album")).expect("failed to create dir");
        fs::copy("assets/aa/music.flac", format!("{music_dir}/album/one.flac")).expect("Failed to copy file");
        fs::copy("assets/aa/music.flac", format!("{music_dir}/album/two.flac")).expect("Failed to copy file");
        context.metadata_service.update_settings(MetadataStoreSettings {
            music_directory: music_dir.clone(),
            ..Default::default()
        });
        context.metadata_service.scan_music_dir(false, &context.sender);
        assert_eq!(context.song_repository.find_all().len(), 2);
        music_dir
    }

    #[test]
    fn an_unreachable_music_dir_keeps_its_songs() {
        let context = TestContext::new();
        let music_dir = scanned_two_song_library(&context);
        fs::remove_dir_all(&music_dir).expect("failed to remove dir");

        context.metadata_service.scan_music_dir(false, &context.sender);
        assert_eq!(context.song_repository.find_all().len(), 2);
        let summary = context.metadata_service.last_scan_summary().expect("summary saved");
        assert!(!summary.complete, "{summary:?}");
        assert!(summary.text.contains("0 removed"), "{}", summary.text);
        assert!(
            summary.text.contains(&format!("{music_dir} could not be reached")),
            "{}",
            summary.text
        );
    }

    #[test]
    fn a_full_scan_of_an_unreachable_music_dir_keeps_its_songs() {
        let context = TestContext::new();
        let music_dir = scanned_two_song_library(&context);
        fs::remove_dir_all(&music_dir).expect("failed to remove dir");

        context.metadata_service.scan_music_dir(true, &context.sender);
        assert_eq!(context.song_repository.find_all().len(), 2);
        assert!(!context.metadata_service.last_scan_summary().expect("summary saved").complete);
    }

    #[test]
    fn an_empty_music_dir_is_treated_as_not_mounted() {
        let context = TestContext::new();
        let music_dir = scanned_two_song_library(&context);
        fs::remove_dir_all(format!("{music_dir}/album")).expect("failed to remove dir");

        context.metadata_service.scan_music_dir(false, &context.sender);
        assert_eq!(context.song_repository.find_all().len(), 2);
        let summary = context.metadata_service.last_scan_summary().expect("summary saved");
        assert!(!summary.complete, "{summary:?}");
        assert!(summary.text.contains("is empty (not mounted?)"), "{}", summary.text);
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_subfolder_keeps_its_songs_and_others_are_still_removed() {
        use std::os::unix::fs::PermissionsExt;

        let context = TestContext::new();
        let music_dir = scanned_two_song_library(&context);
        std::fs::create_dir_all(format!("{music_dir}/locked")).expect("failed to create dir");
        fs::copy("assets/aa/music.flac", format!("{music_dir}/locked/three.flac")).expect("Failed to copy file");
        context.metadata_service.scan_music_dir(false, &context.sender);
        assert_eq!(context.song_repository.find_all().len(), 3);

        fs::remove_file(format!("{music_dir}/album/two.flac")).expect("Failed to delete file");
        let locked = format!("{music_dir}/locked");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).expect("chmod");
        if fs::read_dir(&locked).is_ok() {
            // Running as root: permissions don't lock anything.
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).expect("chmod");
            return;
        }
        context.metadata_service.scan_music_dir(false, &context.sender);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).expect("chmod");

        let mut keys: Vec<String> = context.song_repository.find_all().into_iter().map(|s| s.file).collect();
        keys.sort();
        assert_eq!(keys, vec!["album/one.flac", "locked/three.flac"]);
        let summary = context.metadata_service.last_scan_summary().expect("summary saved");
        assert!(!summary.complete, "{summary:?}");
        assert!(summary.text.contains("1 removed"), "{}", summary.text);
        assert!(summary.text.contains("1 folder(s) in"), "{}", summary.text);
    }

    #[test]
    fn should_incrementally_scan_music_dir_add_2_new_files() {
        let mut context = TestContext::new();
        std::fs::create_dir_all(&context.db_dir).expect("failed to create dir");
        context.music_dir.clone_from(&context.db_dir);
        context.metadata_service.update_settings(MetadataStoreSettings {
            music_directory: context.db_dir.clone(),
            ..Default::default()
        });
        std::fs::create_dir_all(&context.music_dir).expect("failed to create dir");

        // copy content of assets into /tmp
        Command::new("cp")
            .arg("-r")
            .arg("assets")
            .arg(&context.music_dir)
            .spawn()
            .expect("failed to execute process")
            .wait()
            .expect("failed to wait");
        context.metadata_service.scan_music_dir(true, &context.sender);
        assert_eq!(context.song_repository.find_all().len(), 6);

        fs::copy(
            format!("{}/assets/music.wav", &context.music_dir),
            format!("{}/assets/aa/music_new.wav", &context.music_dir),
        )
        .expect("Failed to copy file");
        fs::copy(
            format!("{}/assets/aa/music.flac", &context.music_dir),
            format!("{}/assets/ab/music_new.flac", &context.music_dir),
        )
        .expect("Failed to copy file");
        fs::remove_file(format!("{}/assets/aa/aaa/music.flac", &context.music_dir)).expect("Failed to delete file");
        while context.receiver.try_recv().is_ok() {}
        context.metadata_service.scan_music_dir(false, &context.sender);
        assert_eq!(context.song_repository.find_all().len(), 7);

        let mut events = vec![];
        while let Ok(ev) = context.receiver.try_recv() {
            events.push(ev);
        }
        assert_eq!(events.first(), Some(&StateChangeEvent::MetadataSongScanStarted));
        let progress: Vec<&ScanProgress> = events
            .iter()
            .filter_map(|ev| match ev {
                StateChangeEvent::MetadataScanProgress(p) => Some(p),
                _ => None,
            })
            .collect();
        // Every phase change is reported, whatever the throttling.
        let phases: Vec<ScanPhase> = progress.iter().map(|p| p.phase).collect();
        assert!(phases.contains(&ScanPhase::Listing), "{phases:?}");
        let reading = progress.iter().find(|p| p.phase == ScanPhase::Reading).expect("reading phase");
        assert_eq!(reading.total, 2);
        assert!(reading.current.contains("music_new"), "{}", reading.current);
        let removing = progress.iter().find(|p| p.phase == ScanPhase::Removing).expect("removing phase");
        assert_eq!((removing.total, removing.current.as_str()), (1, "assets/aa/aaa/music.flac"));
        match events.last() {
            Some(StateChangeEvent::MetadataSongScanFinished(summary)) => {
                assert!(summary.starts_with("Library updated: 2 new, 1 removed ("), "{summary}");
            }
            other => panic!("expected the scan summary last, got {other:?}"),
        }
        assert_eq!(context.metadata_service.scan_progress(), None);
        let summary = context.metadata_service.last_scan_summary().expect("summary saved");
        assert!(summary.complete, "{summary:?}");
        assert!(summary.text.starts_with("Library updated: 2 new, 1 removed ("), "{}", summary.text);
        assert!(
            events.iter().any(|ev| matches!(ev, StateChangeEvent::MetadataScanSummary(s) if s == &summary)),
            "summary event sent"
        );
    }

    #[test]
    fn should_get_song() {
        let ctx = TestContext::new();
        ctx.metadata_service.scan_music_dir(true, &ctx.sender);
        let song = ctx.song_repository.find_by_id("aa/music.m4a");
        assert!(song.is_some());
        assert_eq!(song.unwrap().file, "aa/music.m4a");
    }

    #[test]
    fn test_mp3_metadata_tags() {
        let ctx = TestContext::new();
        ctx.metadata_service.scan_music_dir(true, &ctx.sender);
        if let Some(song) = ctx.song_repository.find_by_id("ab/music.mp3") {
            debug_assert_eq!(song.album, Some("Album One".to_string()));
            debug_assert_eq!(song.title, Some("Corelli Trio Sonata 11, m1".to_string()));
            debug_assert_eq!(song.date, Some("2000".to_string()));
            debug_assert_eq!(song.genre, Some("(32)".to_string()));
        } else {
            panic!("Assert failed");
        }
    }

    #[test]
    fn test_like_media_item() {
        let ctx = TestContext::new();
        ctx.metadata_service.scan_music_dir(true, &ctx.sender);
        ctx.metadata_service.like_media_item("aa/music.m4a");
        let stat = ctx.stat_repository.find_by_id("aa/music.m4a").unwrap();
        assert_eq!(stat.liked_count, 1);
        ctx.metadata_service.like_media_item("aa/music.m4a");
        let stat = ctx.stat_repository.find_by_id("aa/music.m4a").unwrap();
        assert_eq!(stat.liked_count, 2);
    }

    #[test]
    fn test_dislike_media_item() {
        let ctx = TestContext::new();
        ctx.metadata_service.scan_music_dir(true, &ctx.sender);
        ctx.metadata_service.dislike_media_item("aa/music.m4a");
        ctx.metadata_service.dislike_media_item("aa/music.m4a");
        let stat = ctx.stat_repository.find_by_id("aa/music.m4a").unwrap();
        assert_eq!(stat.liked_count, -2);
    }

    #[test]
    fn test_favorite_radio_station() {
        let ctx = TestContext::new();
        ctx.metadata_service.like_media_item("radio_uuid_http://radioaparat.com");
        let favs = ctx.metadata_service.get_favorite_radio_stations();
        assert_eq!(favs.len(), 1);
        assert_eq!(favs.first().unwrap(), "http://radioaparat.com");
    }

    #[test]
    fn test_favorite_radio_station_records_and_zap_list() {
        let ctx = TestContext::new();
        let fav = RadioStation {
            name: "Zeta FM".to_string(),
            url: "http://zeta.example/stream".to_string(),
            radio_browser_uuid: Some("u-zeta".to_string()),
            ..Default::default()
        };
        ctx.metadata_service.like_radio_station(&fav).expect("like failed");
        // Liking again must not double the like count or the record.
        ctx.metadata_service.like_radio_station(&fav).expect("like failed");
        assert_eq!(ctx.metadata_service.get_favorite_radio_stations(), vec!["u-zeta".to_string()]);
        assert_eq!(ctx.metadata_service.get_favorite_radio_station_records().len(), 1);
        assert!(
            ctx.metadata_service.get_custom_radio_stations().is_empty(),
            "favorites are not custom stations"
        );

        let custom = RadioStation {
            name: "Alpha".to_string(),
            url: "http://alpha.example/stream".to_string(),
            ..Default::default()
        };
        ctx.metadata_service.save_custom_radio_station(&custom).expect("save failed");
        let dup = RadioStation {
            name: "Zeta again".to_string(),
            url: "http://zeta.example/stream".to_string(),
            ..Default::default()
        };
        ctx.metadata_service.save_custom_radio_station(&dup).expect("save failed");

        let zap: Vec<String> = ctx.metadata_service.get_zap_stations().into_iter().map(|s| s.name).collect();
        assert_eq!(zap, vec!["Zeta FM".to_string(), "Alpha".to_string()], "favorites first, urls deduped");

        ctx.metadata_service.dislike_media_item("radio_uuid_u-zeta");
        assert!(ctx.metadata_service.get_favorite_radio_station_records().is_empty());
    }

    #[test]
    fn test_custom_radio_station_crud() {
        let ctx = TestContext::new();
        let station = RadioStation {
            name: "  Radio Aparat  ".to_string(),
            url: " http://radioaparat.com/stream ".to_string(),
            ..Default::default()
        };
        let saved = ctx.metadata_service.save_custom_radio_station(&station).expect("save failed");
        assert!(!saved.id.is_empty(), "a new station must get an id");
        assert_eq!(saved.name, "Radio Aparat", "name must be trimmed");
        assert_eq!(saved.url, "http://radioaparat.com/stream");
        assert!(saved.added_at.is_some());

        let stored = ctx.metadata_service.get_custom_radio_stations();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored.first().unwrap(), &saved);

        // Same id updates in place and keeps the original added_at.
        let renamed = RadioStation {
            name: "Aparat".to_string(),
            ..saved.clone()
        };
        let updated = ctx.metadata_service.save_custom_radio_station(&renamed).expect("update failed");
        let stored = ctx.metadata_service.get_custom_radio_stations();
        assert_eq!(stored.len(), 1, "update must not create a second station");
        assert_eq!(updated.name, "Aparat");
        assert_eq!(updated.added_at, saved.added_at);

        ctx.metadata_service
            .delete_custom_radio_station(&saved.id)
            .expect("delete failed");
        assert!(ctx.metadata_service.get_custom_radio_stations().is_empty());
    }

    #[test]
    fn test_custom_radio_station_rejects_invalid_and_duplicates() {
        let ctx = TestContext::new();
        let no_name = RadioStation {
            url: "http://radioaparat.com/stream".to_string(),
            ..Default::default()
        };
        assert!(ctx.metadata_service.save_custom_radio_station(&no_name).is_err());

        let bad_url = RadioStation {
            name: "Aparat".to_string(),
            url: "radioaparat.com/stream".to_string(),
            ..Default::default()
        };
        assert!(ctx.metadata_service.save_custom_radio_station(&bad_url).is_err());

        let station = RadioStation {
            name: "Aparat".to_string(),
            url: "http://radioaparat.com/stream".to_string(),
            ..Default::default()
        };
        ctx.metadata_service.save_custom_radio_station(&station).expect("save failed");
        assert!(
            ctx.metadata_service.save_custom_radio_station(&station).is_err(),
            "the same stream URL must not be stored twice"
        );
        assert_eq!(ctx.metadata_service.get_custom_radio_stations().len(), 1);
    }

    fn search(songs: &[api_models::player::Song], term: &str, limit: usize) -> Vec<String> {
        let ctx = TestContext::new();
        for song in songs {
            ctx.song_repository.save(song).unwrap();
        }
        ctx.metadata_service
            .search_local_files(term, limit)
            .into_iter()
            .map(|item| match item {
                api_models::common::MetadataLibraryItem::Directory { name } => format!("dir {name}"),
                api_models::common::MetadataLibraryItem::SongItem(song) => format!("song {}", song.file),
                other => panic!("unexpected item {other:?}"),
            })
            .collect()
    }

    fn tagged(file: &str, album: &str, artist: &str, title: &str) -> api_models::player::Song {
        api_models::player::Song {
            file: file.to_string(),
            album: Some(album.to_string()),
            artist: Some(artist.to_string()),
            title: Some(title.to_string()),
            ..Default::default()
        }
    }

    #[test]
    fn search_limit_counts_albums_not_their_tracks() {
        let songs: Vec<api_models::player::Song> = (1..=7)
            .flat_map(|a| (1..=32).map(move |t| tagged(&format!("bach/goldberg {a}/{t:02}.flac"), "Goldberg", "Bach", "Aria")))
            .collect();
        let found = search(&songs, "goldberg", 100);
        assert_eq!(found.len(), 7, "{found:?}");
        assert_eq!(search(&songs, "goldberg", 3).len(), 3);
    }

    #[test]
    fn search_finds_tags_in_any_word_order_without_accents() {
        let songs = [
            tagged("disc 0042/01.flac", "Variations Goldberg", "Pierre Hantaï", "Aria"),
            tagged("mixed/01.flac", "Other", "Someone", "Prelude"),
            tagged("mixed/02.flac", "Other", "Pierre Hantaï", "Gigue"),
        ];
        assert_eq!(search(&songs, "Goldberg variations", 100), ["dir disc 0042"]);
        assert_eq!(search(&songs, "hantai", 100), ["song disc 0042/01.flac", "song mixed/02.flac"]);
        assert_eq!(search(&songs, "MIXED", 100), ["dir mixed"]);
        assert!(search(&songs, "goldberg prelude", 100).is_empty());
        assert!(search(&songs, "  ", 100).is_empty());
    }

    /// aa/music.flac has REPLAYGAIN_TRACK_GAIN=+3.14 dB, REPLAYGAIN_ALBUM_GAIN=-1.50 dB
    #[test]
    fn test_flac_replaygain_tags_stored_in_song() {
        let ctx = TestContext::new();
        ctx.metadata_service.scan_music_dir(true, &ctx.sender);
        let song = ctx.song_repository.find_by_id("aa/music.flac").expect("song not found");
        assert_eq!(song.tags.get("REPLAYGAIN_TRACK_GAIN").map(String::as_str), Some("+3.14 dB"));
        assert_eq!(song.tags.get("REPLAYGAIN_ALBUM_GAIN").map(String::as_str), Some("-1.50 dB"));
    }

    /// aa/aaa/music.flac has R128_TRACK_GAIN=512 (+2.0 dB), R128_ALBUM_GAIN=-256 (-1.0 dB)
    #[test]
    fn test_flac_r128_tags_stored_in_song() {
        let ctx = TestContext::new();
        ctx.metadata_service.scan_music_dir(true, &ctx.sender);
        let song = ctx.song_repository.find_by_id("aa/aaa/music.flac").expect("song not found");
        assert_eq!(song.tags.get("R128_TRACK_GAIN").map(String::as_str), Some("512"));
        assert_eq!(song.tags.get("R128_ALBUM_GAIN").map(String::as_str), Some("-256"));
    }

    #[test]
    fn test_file_tag_track_gain_replaygain() {
        let ctx = TestContext::new();
        ctx.metadata_service.scan_music_dir(true, &ctx.sender);
        let song = ctx.song_repository.find_by_id("aa/music.flac").expect("song not found");
        let gain = song.file_tag_track_gain().expect("track gain should be present");
        assert!((gain - 3.14).abs() < 0.001, "expected +3.14 dB, got {gain}");
    }

    #[test]
    fn test_file_tag_album_gain_replaygain() {
        let ctx = TestContext::new();
        ctx.metadata_service.scan_music_dir(true, &ctx.sender);
        let song = ctx.song_repository.find_by_id("aa/music.flac").expect("song not found");
        let gain = song.file_tag_album_gain().expect("album gain should be present");
        assert!((gain - (-1.50)).abs() < 0.001, "expected -1.50 dB, got {gain}");
    }

    #[test]
    fn test_file_tag_track_gain_r128() {
        let ctx = TestContext::new();
        ctx.metadata_service.scan_music_dir(true, &ctx.sender);
        let song = ctx.song_repository.find_by_id("aa/aaa/music.flac").expect("song not found");
        // R128_TRACK_GAIN=512 → 512/256 = +2.0 dB at -23 LUFS, +7.0 dB at -18 LUFS
        let gain = song.file_tag_track_gain().expect("track gain should be present");
        assert!((gain - 7.0).abs() < 0.001, "expected +7.0 dB, got {gain}");
    }

    #[test]
    fn test_file_tag_album_gain_r128() {
        let ctx = TestContext::new();
        ctx.metadata_service.scan_music_dir(true, &ctx.sender);
        let song = ctx.song_repository.find_by_id("aa/aaa/music.flac").expect("song not found");
        // R128_ALBUM_GAIN=-256 → -256/256 = -1.0 dB at -23 LUFS, +4.0 dB at -18 LUFS
        let gain = song.file_tag_album_gain().expect("album gain should be present");
        assert!((gain - 4.0).abs() < 0.001, "expected +4.0 dB, got {gain}");
    }

    #[test]
    fn test_mp3_gain_tags_from_txxx_frames() {
        // ID3 stores ReplayGain in TXXX frames, which all share the frame id.
        let ctx = TestContext::new();
        ctx.metadata_service.scan_music_dir(true, &ctx.sender);
        let song = ctx.song_repository.find_by_id("ab/music.mp3").expect("song not found");
        assert_eq!(song.file_tag_track_gain(), Some(2.63));
        assert_eq!(song.file_tag_album_gain(), Some(2.63));
    }

    #[test]
    fn test_increase_play_count() {
        let ctx = TestContext::new();
        ctx.metadata_service.scan_music_dir(true, &ctx.sender);
        ctx.metadata_service.increase_play_count("aa/music.m4a");
        ctx.metadata_service.increase_play_count("aa/music.m4a");
        let stat = ctx.stat_repository.find_by_id("aa/music.m4a").unwrap();
        assert_eq!(stat.play_count, 2);
    }
}

#[cfg(test)]
mod playlist {
    use std::{sync::Arc, vec};

    use api_models::player::Song;

    use crate::playlist_service::PlaylistService;

    use super::test_shared::{Context, create_song};

    #[test]
    fn should_save_new_playlist() {
        let svc = create_pl_service();
        svc.save_new_playlist("plista1", &create_songs(10));
        let plists = svc.get_playlists().items;
        assert_eq!(plists.len(), 1);
        if let api_models::playlist::PlaylistType::Saved(pl) = &plists[0] {
            assert_eq!(pl.name, "plista1");
        } else {
            panic!("Plist name is wrong");
        }
    }

    #[test]
    fn should_get_playlist_page_by_name() {
        let svc = create_pl_service();
        let playlist_name1 = "plist1";
        let playlist_name2 = "plist2";
        svc.save_new_playlist(playlist_name1, &create_songs(200));
        svc.save_new_playlist(playlist_name2, &create_songs(100));
        let pl1_page_2 = svc.get_playlist_page_by_name(playlist_name1, 10, 20);
        assert_eq!(pl1_page_2.total, 200);
        assert_eq!(pl1_page_2.items.len(), 20);
        let pl2_page_2 = svc.get_playlist_page_by_name(playlist_name2, 10, 10);
        assert_eq!(pl2_page_2.total, 100);
        assert_eq!(pl2_page_2.items.len(), 10);
    }

    #[test]
    fn should_delete_only_the_named_playlist() {
        let svc = create_pl_service();
        svc.save_new_playlist("rock", &create_songs(3));
        svc.save_new_playlist("rock_classics", &create_songs(2));
        svc.delete_playlist("rock");
        assert_eq!(svc.get_playlists().items.len(), 1);
        assert_eq!(svc.get_playlist_page_by_name("rock_classics", 0, 10).total, 2);
        assert_eq!(svc.get_playlist_page_by_name("rock_", 0, 10).total, 2);
    }

    fn create_songs(number_of_songs: usize) -> Vec<Song> {
        let mut songs = vec![];
        for ext in 0..number_of_songs {
            songs.push(create_song(format!("{ext}").as_str()));
        }
        songs
    }

    fn create_pl_service() -> Arc<PlaylistService> {
        let ctx = Context::default();
        let db = fjall::Database::builder(&ctx.db_dir).open().expect("Failed to open test db");
        PlaylistService::new(&db)
    }
}

pub mod test_shared {
    use std::{path::Path, sync::Arc};

    use api_models::{player::Song, settings::MetadataStoreSettings, state::StateChangeEvent};
    use tokio::sync::broadcast::{Receiver, Sender};

    use crate::{
        album_repository::{AlbumRepository, FjallAlbumRepository},
        metadata_service::MetadataService,
        play_statistic_repository::{FjallPlayStatisticsRepository, PlayStatisticsRepository},
        song_repository::{FjallSongRepository, SongRepository},
    };

    pub fn create_song(ext: &str) -> Song {
        Song {
            file: format!("assets/music.{ext}"),
            ..Default::default()
        }
    }

    pub fn create_song_with_title(title: &str) -> Song {
        let mut song = create_song(random_string::generate(3, "asdlkjhpoiuwergglmjh").as_str());
        song.title = Some(title.to_string());
        song
    }

    pub struct Context {
        pub db_dir: String,
        pub _music_dir: String,
    }

    impl Default for Context {
        fn default() -> Self {
            let rnd = random_string::generate(12, "utf8");

            Self {
                db_dir: format!("/tmp/rsptest_{rnd}"),
                _music_dir: "assets".to_owned(),
            }
        }
    }

    impl Drop for Context {
        fn drop(&mut self) {
            let path = &self.db_dir;
            if Path::new(path).exists() {
                _ = std::fs::remove_dir_all(path);
            }
        }
    }

    pub struct TestContext {
        pub metadata_service: Arc<MetadataService>,
        pub sender: Sender<StateChangeEvent>,
        pub receiver: Receiver<StateChangeEvent>,
        pub song_repository: Arc<dyn SongRepository>,
        pub _album_repository: Arc<dyn AlbumRepository>,
        pub stat_repository: Arc<dyn PlayStatisticsRepository>,
        pub music_dir: String,
        pub db_dir: String,
    }
    impl TestContext {
        pub fn new() -> Self {
            let rnd = random_string::generate(25, "utf8");
            let db_dir = format!("/tmp/rsptest_{rnd}");
            let mdir = env!("CARGO_MANIFEST_DIR");
            let music_dir = format!("{mdir}/assets");
            let path = &format!("{db_dir}_ams");
            if Path::new(path).exists() {
                _ = std::fs::remove_dir_all(path);
            }
            let settings = MetadataStoreSettings {
                db_path: path.to_owned(),
                music_directory: music_dir.clone(),
                ..Default::default()
            };
            let db = fjall::Database::builder(format!("{db_dir}_shared"))
                .open()
                .expect("Failed to open test db");
            let album_repository: Arc<dyn AlbumRepository> = Arc::new(FjallAlbumRepository::new(&db));
            let song_repository: Arc<dyn SongRepository> = Arc::new(FjallSongRepository::new(&db));
            let stat_repository: Arc<dyn PlayStatisticsRepository> = Arc::new(FjallPlayStatisticsRepository::new(&db));
            let sender = tokio::sync::broadcast::channel(20).0;
            let receiver = sender.subscribe();

            Self {
                metadata_service: MetadataService::new(
                    Arc::new(db),
                    &settings,
                    song_repository.clone(),
                    album_repository.clone(),
                    stat_repository.clone(),
                )
                .expect("Failed to create service"),
                sender,
                receiver,
                song_repository,
                _album_repository: album_repository,
                stat_repository,
                music_dir,
                db_dir,
            }
        }
    }
    impl Drop for TestContext {
        fn drop(&mut self) {
            let path = &self.db_dir;
            if Path::new(path).exists() {
                _ = std::fs::remove_dir_all(path);
            }
        }
    }
}
