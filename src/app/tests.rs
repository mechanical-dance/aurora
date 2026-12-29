//! Unit tests for App helpers.
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static SEQ: AtomicUsize = AtomicUsize::new(0);

    #[test]
    fn wrapped_line_count_counts_wraps() {
        // 10-col line wraps to 1 at width 10, 2 at width 5, 3 at width 4
        assert_eq!(wrapped_line_count("0123456789", 10), 1);
        assert_eq!(wrapped_line_count("0123456789", 5), 2);
        assert_eq!(wrapped_line_count("0123456789", 4), 3);
        // Empty line counts as 1; multiple lines sum
        assert_eq!(wrapped_line_count("\n\n", 10), 2);
        assert_eq!(wrapped_line_count("aaaa\nbbbb", 4), 2);
        assert_eq!(wrapped_line_count("aaaa\nbbbb", 3), 4);
        // Zero width: one per line
        assert_eq!(wrapped_line_count("a\nb\nc", 0), 3);
        // Wide chars: 2 cols each, width 5 → line of 3 chars = 6 cols → 2 lines
        assert_eq!(wrapped_line_count("漢字漢", 5), 2);
    }

    #[test]
    fn truncate_by_screen_columns_not_chars() {
        // '漢' at 2 columns each; width 5 → fit 2 chars (4 cols) + ellipsis
        let out = truncate_to_width("漢字漢字漢", 5);
        assert_eq!(unicode_width::UnicodeWidthStr::width(out.as_str()), 5);
        assert!(out.ends_with('…'));
        // ASCII unaffected
        assert_eq!(truncate_to_width("hello", 5), "hello");
        assert_eq!(truncate_to_width("hello world", 5), "hell…");
    }

    #[test]
    fn truncate_chars_counts_width() {
        assert_eq!(truncate_chars("ab", 10), "ab");
        assert_eq!(unicode_width::UnicodeWidthStr::width(truncate_chars("漢字ab", 5).as_str()), 5);
    }

    #[test]
    fn compact_formats_counts() {
        assert_eq!(compact(0), "0");
        assert_eq!(compact(999), "999");
        assert_eq!(compact(1000), "1.0k");
        assert_eq!(compact(2149), "2.1k");
        assert_eq!(compact(9999), "9.9k");
        assert_eq!(compact(10000), "10k");
        assert_eq!(compact(23271), "23k");
        assert_eq!(compact(999999), "999k");
        assert_eq!(compact(1200000), "1.2M");
    }

    #[test]
    fn table_cols_always_fits_screen() {
        for width in [30u16, 34, 40, 44, 60, 80, 120, 200] {
            let cols = TableCols::from_width(width);
            if cols.artist > 0 && cols.album > 0 {
                // Normal layout: total after truncation + gaps is within the frame.
                let total = cols.title as u32 + cols.artist as u32 + cols.album as u32 + 9;
                assert!(total <= width as u32, "width {width} too wide");
            } else if cols.artist > 0 {
                // Narrow layout (title ~60% + artist rest): marker + space + gaps fit.
                let total = cols.title as u32 + cols.artist as u32 + 4;
                assert!(total <= width as u32, "narrow layout too wide at width {width}");
            } else {
                // Title-only mode: marker + title fits the screen.
                let total = cols.title as u32 + 9;
                assert!(total <= width as u32, "title-only too wide at width {width}");
            }
        }
        // Wider than the fixed-only minimum must produce full columns.
        let cols = TableCols::from_width(120);
        assert!(cols.artist > 0 && cols.album > 0 && cols.artist >= 12 && cols.album >= 30, "{:?}", cols);
        // Width 80 must also produce full columns.
        let cols = TableCols::from_width(80);
        assert!(cols.artist > 0 && cols.album > 0, "{:?}", cols);
    }

    fn test_db() -> (Db, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "aurora-app-test-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::SeqCst)));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.db");
        let _ = std::fs::remove_file(&path);
        (Db::open(&path).unwrap(), path)
    }

    fn apple_item() -> MediaItem {
        let mut it = MediaItem::new(
            "t".to_string(), "a".to_string(), "b".to_string(), 180,
            SourceType::AppleMusic, None,
        );
        it.music_id = Some("5818CD3F0E2640D4".to_string());
        it
    }

    fn local_item(title: &str, dur: i64) -> MediaItem {
        MediaItem::new(
            title.to_string(), "a".to_string(), "b".to_string(), dur,
            SourceType::Local, None,
        )
    }

    fn test_app(db: Db, db_path: std::path::PathBuf, item: MediaItem) -> App {
        App::new(db, vec![item], db_path, None, None)
    }

    #[test]
    fn rebuild_view_only_recomputes_counts_when_dirty() {
        let (db, dbf) = test_db();
        let items = vec![
            MediaItem::new("one".to_string(), "Artist A".to_string(), "al".to_string(), 10, SourceType::Local, None),
        ];
        let mut app = App::new(db, items, dbf, None, None);
        app.rebuild_view();
        assert_eq!(app.cached_artist_count, 1);
        // A plain rebuild (search keystroke, cursor move) must NOT touch counts.
        app.cached_artist_count = 999;
        app.counts_dirty = false;
        app.rebuild_view();
        assert_eq!(app.cached_artist_count, 999, "search-only rebuild must not recompute counts");
        // Dirty flag re-arms the count (mirrors refresh_list / restore_session).
        let two = vec![
            MediaItem::new("one".to_string(), "Artist A".to_string(), "al".to_string(), 10, SourceType::Local, None),
            MediaItem::new("two".to_string(), "Artist B".to_string(), "al".to_string(), 10, SourceType::Local, None),
        ];
        app.items = two;
        app.counts_dirty = true;
        app.rebuild_view();
        assert_eq!(app.cached_artist_count, 2);
    }

    #[test]
    fn album_count_distinguishes_same_named_albums_across_artists() {
        let (db, dbf) = test_db();
        let items = vec![
            MediaItem::new("a".to_string(), "Ada Artist".to_string(), "Live".to_string(), 10, SourceType::Local, None),
            MediaItem::new("b".to_string(), "Bo Band".to_string(), "Live".to_string(), 10, SourceType::Local, None),
        ];
        let mut app = App::new(db, items, dbf, None, None);
        app.rebuild_view();
        assert_eq!(app.cached_album_count, 2, "same album name under two artists is two albums");
    }

    #[test]
    fn cached_artist_count_uses_album_artist_grouping_key() {
        let (db, dbf) = test_db();
        let mk = |t: &str, artist: &str, aa: Option<&str>| {
            let mut it = MediaItem::new(
                t.to_string(), artist.to_string(), "al".to_string(), 10, SourceType::Local, None,
            );
            it.album_artist = aa.map(|s| s.to_string());
            it
        };
        let items = vec![
            mk("a", "Artist A", Some("Queen")),
            mk("b", "Artist B", Some("queen")),
            mk("c", "Artist C", Some("Various Artists")),
            mk("d", "Artist D", None),
        ];
        let mut app = App::new(db, items, dbf, None, None);
        app.recompute_counts();
        assert_eq!(app.cached_artist_count, 3, "expected 3 artist groups, got {}", app.cached_artist_count);
    }

    #[test]
    fn apple_confirm_sends_no_volume_mute() {
        let item = apple_item();
        let (db, dbf) = test_db();
        let mut app = test_app(db, dbf, item.clone());
        // Even with mute on, a confirm must not push volume/mute into Music.app.
        app.muted = true;
        app.volume = 42;
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (_evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        app.pending_load = Some(item.clone());
        app.handle_apple_state(2.0, 180.0, "playing".to_string(), false, "5818CD3F0E2640D4".to_string());
        assert!(app.current.is_some(), "expected a confirmed Apple load");
        let mut cmds = Vec::new();
        while let Ok(cmd) = cmd_rx.try_recv() { cmds.push(cmd); }
        for cmd in cmds {
            assert!(!matches!(cmd, crate::player::Command::SetVolume(_) | crate::player::Command::SetMute(_)), "confirm sent {:?}; expected no SetVolume/SetMute", cmd);
        }
    }

    #[test]
    fn play_selected_on_current_queue_row_does_nothing() {
        let item = apple_item();
        let (db, dbf) = test_db();
        let mut app = test_app(db, dbf, item.clone());
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (_evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        app.queue = Some(crate::queue::Queue::new(vec![item.clone()], 0));
        app.current = Some(CurrentPlay { item: item.clone(), paused: false, resume_from: None });
        app.nav.section = Section::Queue;
        app.rebuild_view();
        assert_eq!(app.view[app.selected].queue_idx, Some(0));
        app.play_selected();
        let mut cmds = Vec::new();
        while let Ok(cmd) = cmd_rx.try_recv() { cmds.push(cmd); }
        assert!(cmds.is_empty(), "expected no commands, sent: {:?}", cmds);
        assert_eq!(app.current.as_ref().unwrap().item.id, item.id);
    }

    #[test]
    fn sub_second_local_file_advances_queue_after_loaded_both_orders() {
        for order in [0usize, 1usize] {
            let item = local_item("short", 1);
            let next = local_item("next", 180);
            let (db, dbf) = test_db();
            let mut app = test_app(db, dbf, item.clone());
            let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
            let (evt_tx, evt_rx) = std::sync::mpsc::channel();
            app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
            app.queue = Some(crate::queue::Queue::new(vec![item.clone(), next.clone()], 0));
            app.pending_load = Some(item.clone());
            app.pending_load_seq = Some(1);
            app.pending_eof = None;
            let loaded = crate::player::Event::Loaded { seq: 1, item: item.clone(), position: 0.0, duration: 0.1, mirror: None };
            let eof = crate::player::Event::TrackEnd { reason: "eof".to_string(), seq: 1 };
            if order == 0 {
                // end-file before Loaded
                let _ = evt_tx.send(eof);
                let _ = evt_tx.send(loaded);
            } else {
                // Loaded before end-file
                let _ = evt_tx.send(loaded);
                let _ = evt_tx.send(eof);
            }
            app.poll_player_events();
            let cmds: Vec<_> = cmd_rx.try_iter().collect();
            assert!(
                cmds.iter().any(|c| matches!(c, crate::player::Command::LoadAndPlay(..))),
                "order {}: expected LoadAndPlay for the next track, sent: {:?}", order, cmds
            );
            assert_eq!(app.queue.as_ref().unwrap().pos, 1, "order {}: expected queue to advance", order);
        }
    }

    #[test]
    fn apple_first_tick_confirms_load_on_matching_id() {
        let item = apple_item();
        let (db, dbf) = test_db();
        let mut app = test_app(db, dbf, item.clone());
        app.pending_load = Some(item.clone());
        // case-insensitive match
        app.handle_apple_state(2.0, 180.0, "playing".to_string(), false, "5818cd3f0e2640d4".to_string());
        assert!(app.pending_load.is_none());
        assert!(app.current.is_some());
        assert!(!app.current.as_ref().unwrap().paused);
        assert_eq!(app.current.as_ref().unwrap().item.title, "t");
        assert!(app.status.contains("playing:"));
    }

    #[test]
    fn apple_confirm_sends_no_command_mirror_is_verified_via_loaded_report() {
        let current = apple_item();
        let mut next_item = apple_item();
        next_item.id = "next-id".to_string();
        next_item.title = "next".to_string();
        next_item.music_id = Some("NEXT-PID".to_string());
        let (db, dbf) = test_db();
        let mut app = test_app(db, dbf, current.clone());
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (_evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        app.queue = Some(crate::queue::Queue::new(vec![current.clone(), next_item.clone()], 0));
        app.pending_load = Some(current.clone());
        app.handle_apple_state(2.0, 180.0, "playing".to_string(), false, "5818CD3F0E2640D4".to_string());
        assert!(app.current.is_some(), "expected a confirmed Apple load");
        let cmds: Vec<_> = cmd_rx.try_iter().collect();
        // The mirror is written by the LoadInQueue path and verified from
        // the Loaded event's report — the confirm path sends nothing.
        assert!(cmds.is_empty(), "expected no commands, sent: {:?}", cmds);
    }

    #[test]
    fn apple_pause_intent_ignores_stale_state_and_resends() {
        let item = apple_item();

        let fresh_app = || {
            let (db, dbf) = test_db();
            let mut app = test_app(db, dbf, item.clone());
            let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
            let (_evt_tx, evt_rx) = std::sync::mpsc::channel();
            app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
            app.current = Some(CurrentPlay { item: item.clone(), paused: false, resume_from: None });
            (app, cmd_rx)
        };

        // 1) Fresh intent (< 1 s): a stale paused:false must not flip it back.
        let (mut app, cmd_rx) = fresh_app();
        app.toggle_pause();
        assert!(app.current.as_ref().unwrap().paused, "toggle should pause");
        assert!(app.pause_intent.is_some(), "intent should be set after the toggle");
        while cmd_rx.try_recv().is_ok() {}
        app.handle_apple_state(2.0, 180.0, "playing".to_string(), false, "5818CD3F0E2640D4".to_string());
        assert!(app.current.as_ref().unwrap().paused, "fresh intent must ignore Music.app's stale paused");
        assert!(app.pause_intent.is_some(), "intent should remain while Music.app disagrees");

        // 2) Music.app agrees → the intent clears.
        let (mut app, _cmd_rx) = fresh_app();
        app.toggle_pause();
        app.handle_apple_state(2.0, 180.0, "paused".to_string(), true, "5818CD3F0E2640D4".to_string());
        assert!(app.pause_intent.is_none(), "intent should clear when Music.app agrees");
        assert!(app.current.as_ref().unwrap().paused, "paused stays true when Music.app agrees");

        // 3) Stale past 1 s → exactly one Command::Pause is resent.
        let (mut app, cmd_rx) = fresh_app();
        app.toggle_pause();
        while cmd_rx.try_recv().is_ok() {}
        std::thread::sleep(std::time::Duration::from_millis(1200));
        app.handle_apple_state(3.0, 180.0, "playing".to_string(), false, "5818CD3F0E2640D4".to_string());
        let mut resent = 0;
        while let Ok(cmd) = cmd_rx.try_recv() {
            if matches!(cmd, crate::player::Command::Pause) { resent += 1; }
        }
        assert_eq!(resent, 1, "expected exactly one resent Pause, got {resent}");
        assert!(app.current.as_ref().unwrap().paused, "paused must stay true during the resend window");
    }

    #[test]
    fn stale_pause_intent_clears_when_new_track_plays() {
        let item = apple_item();
        let (db, dbf) = test_db();
        let mut app = test_app(db, dbf, item.clone());
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (_evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        app.current = Some(CurrentPlay { item: item.clone(), paused: false, resume_from: None });
        // Stage a fresh intent while the current track is playing.
        app.toggle_pause();
        assert!(app.pause_intent.is_some(), "toggle should record a pause intent");
        // Start a new track — the intent must not survive.
        app.play_item(&item, None);
        assert!(app.pause_intent.is_none(), "pause intent must clear when a new track plays");
        // Drain the load commands, then confirm the load with "playing".
        while cmd_rx.try_recv().is_ok() {}
        app.handle_apple_state(2.0, 180.0, "playing".to_string(), false, item.music_id.clone().unwrap());
        assert!(!app.current.as_ref().unwrap().paused, "new track must not be stuck paused");
        let mut sent_pause = false;
        while let Ok(cmd) = cmd_rx.try_recv() {
            if matches!(cmd, crate::player::Command::Pause) { sent_pause = true; }
        }
        assert!(!sent_pause, "stale intent must not resend Pause for the new track");
    }

    #[test]
    fn apple_second_tick_updates_pause_state() {
        let item = apple_item();
        let (db, dbf) = test_db();
        let mut app = test_app(db, dbf, item.clone());
        app.pending_load = Some(item.clone());
        app.handle_apple_state(2.0, 180.0, "playing".to_string(), false, "5818CD3F0E2640D4".to_string());
        app.handle_apple_state(3.0, 180.0, "paused".to_string(), true, "5818CD3F0E2640D4".to_string());
        assert!(app.current.as_ref().unwrap().paused);
    }

    #[test]
    fn apple_mismatched_id_does_not_confirm() {
        let item = apple_item();
        let (db, dbf) = test_db();
        let mut app = test_app(db, dbf, item.clone());
        app.pending_load = Some(item.clone());
        app.handle_apple_state(2.0, 180.0, "playing".to_string(), false, "DEADBEEF1234".to_string());
        assert!(app.current.is_none());
        // pending load still waiting
        assert!(app.pending_load.is_some());
        assert_eq!(app.pending_confirm_attempts, 1);
    }

    #[test]
    fn apple_no_match_after_3_ticks_shows_different_track_error() {
        let item = apple_item();
        let (db, dbf) = test_db();
        let mut app = test_app(db, dbf, item.clone());
        app.pending_load = Some(item.clone());
        for _ in 0..3 {
            app.handle_apple_state(0.0, 0.0, "playing".to_string(), true, "DEADBEEF1234".to_string());
        }
        assert!(app.pending_load.is_none());
        assert!(app.current.is_none());
        assert!(app.error.as_deref().unwrap_or("").contains("different track"));
    }

    #[test]
    fn apple_changed_track_after_confirm_clears_current() {
        let item = apple_item();
        let (db, dbf) = test_db();
        let mut app = test_app(db, dbf, item.clone());
        app.pending_load = Some(item.clone());
        app.handle_apple_state(2.0, 180.0, "playing".to_string(), false, "5818CD3F0E2640D4".to_string());
        assert!(app.current.is_some());
        // later tick reports a different ID — Music moved on by itself
        app.handle_apple_state(3.0, 180.0, "playing".to_string(), false, "DEADBEEF1234".to_string());
        assert!(app.current.is_none());
        assert!(app.error.as_deref().unwrap_or("").contains("changed track outside aurora"));
    }

    #[test]
    fn player_disconnect_sets_error_and_stops_sending() {
        let item = apple_item();
        let (db, dbf) = test_db();
        let mut app = test_app(db, dbf, item.clone());
        app.current = Some(CurrentPlay { item: item.clone(), paused: false, resume_from: None });
        app.players.tx.send(crate::player::Command::Shutdown).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while std::time::Instant::now() < deadline && !app.player_dead {
            app.poll_player_events();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(app.player_dead, "player_dead should be set after Shutdown");
        assert!(app.error.as_deref().unwrap_or("").contains("player thread stopped"));
        // sends are suppressed while the thread is dead
        app.play_item(&item, None);
        assert_eq!(app.status, "player thread stopped");
    }

    #[test]
    fn apple_end_of_track_waits_for_music_app_advance() {
        let current = apple_item();
        let mut next_item = apple_item();
        next_item.id = "next-id".to_string();
        next_item.title = "next".to_string();
        next_item.music_id = Some("NEXT-PID".to_string());
        let (db, dbf) = test_db();
        let mut app = test_app(db, dbf, current.clone());
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (_evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        app.queue = Some(crate::queue::Queue::new(vec![current.clone(), next_item.clone()], 0));
        app.current = Some(CurrentPlay { item: current.clone(), paused: false, resume_from: None });
        app.clock.hard_sync(179.9, 180.0);
        // Verified mirror window from pos 0 forward, as poll_player_events sets it.
        app.mirror_sync_key = Some(vec!["5818CD3F0E2640D4".to_string(), "NEXT-PID".to_string()]);
        // Apple current at its end, Apple next in the verified mirrored
        // window: no commands — Music.app advances on its own.
        app.auto_advance_if_needed();
        let cmds: Vec<_> = cmd_rx.try_iter().collect();
        assert!(cmds.is_empty(), "expected no commands, sent: {:?}", cmds);
        // Watcher reports stopped: aurora must play the next track.
        app.last_watcher_state = Some("stopped".to_string());
        app.auto_advance_if_needed();
        let cmds: Vec<_> = cmd_rx.try_iter().collect();
        assert!(cmds.iter().any(|c| matches!(c, crate::player::Command::LoadInQueue(..))),
            "expected LoadInQueue, sent: {:?}", cmds);
        assert!(!cmds.iter().any(|c| matches!(c, crate::player::Command::QueueSync(_, _))),
            "expected no QueueSync before the load confirms, sent: {:?}", cmds);
    }

    #[test]
    fn apple_end_of_track_stuck_plays_after_3s() {
        let current = apple_item();
        let mut next_item = apple_item();
        next_item.id = "next-id".to_string();
        next_item.title = "next".to_string();
        next_item.music_id = Some("NEXT-PID".to_string());
        let (db, dbf) = test_db();
        let mut app = test_app(db, dbf, current.clone());
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (_evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        app.queue = Some(crate::queue::Queue::new(vec![current.clone(), next_item.clone()], 0));
        app.current = Some(CurrentPlay { item: current.clone(), paused: false, resume_from: None });
        app.clock.hard_sync(179.9, 180.0);
        app.apple_end_since = Some(std::time::Instant::now() - std::time::Duration::from_secs(3));
        app.auto_advance_if_needed();
        let cmds: Vec<_> = cmd_rx.try_iter().collect();
        assert!(cmds.iter().any(|c| matches!(c, crate::player::Command::LoadInQueue(..))),
            "expected LoadInQueue, sent: {:?}", cmds);
    }

    /// Playing an Apple item must start the aurora queue playlist (M3): the
    /// forward window from the target is synced inline and the playlist is
    /// played; no QueueSync is sent before the load confirms.
    #[test]
    fn apple_play_item_starts_playlist_with_forward_window() {
        let current = apple_item();
        let mut next_item = apple_item();
        next_item.id = "next-id".to_string();
        next_item.title = "next".to_string();
        next_item.music_id = Some("NEXT-PID".to_string());
        let mut third_item = apple_item();
        third_item.id = "third-id".to_string();
        third_item.title = "third".to_string();
        third_item.music_id = Some("THIRD-PID".to_string());
        let (db, dbf) = test_db();
        let mut app = test_app(db, dbf, current.clone());
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (_evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        app.queue = Some(crate::queue::Queue::new(vec![current.clone(), next_item.clone(), third_item.clone()], 0));
        app.current = Some(CurrentPlay { item: current.clone(), paused: false, resume_from: None });
        app.play_item(&next_item, None);
        let cmds: Vec<_> = cmd_rx.try_iter().collect();
        assert_eq!(cmds.len(), 1, "expected a single LoadInQueue, sent: {:?}", cmds);
        match &cmds[0] {
            crate::player::Command::LoadInQueue(item, window, _seq) => {
                assert_eq!(item.id, "next-id");
                assert_eq!(window, &vec!["NEXT-PID".to_string(), "THIRD-PID".to_string()]);
            }
            _ => panic!("expected LoadInQueue, sent: {:?}", cmds),
        }
        assert!(!cmds.iter().any(|c| matches!(c, crate::player::Command::QueueSync(_, _))),
            "expected no QueueSync before the load confirms, sent: {:?}", cmds);
        assert_eq!(app.pending_load.as_ref().map(|i| i.id.as_str()), Some("next-id"));
    }

    /// Playing an Apple item via play_item already mirrors the window in the
    /// LoadInQueue command; the confirm must not send a second QueueSync.
    #[test]
    fn apple_play_item_confirm_sends_no_queue_sync() {
        let current = apple_item();
        let mut next_item = apple_item();
        next_item.id = "next-id".to_string();
        next_item.title = "next".to_string();
        next_item.music_id = Some("NEXT-PID".to_string());
        let mut third_item = apple_item();
        third_item.id = "third-id".to_string();
        third_item.title = "third".to_string();
        third_item.music_id = Some("THIRD-PID".to_string());
        let (db, dbf) = test_db();
        let mut app = test_app(db, dbf, current.clone());
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (_evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        app.queue = Some(crate::queue::Queue::new(vec![current.clone(), next_item.clone(), third_item.clone()], 0));
        app.current = Some(CurrentPlay { item: current.clone(), paused: false, resume_from: None });
        app.play_item(&next_item, None);
        app.handle_apple_state(2.0, 180.0, "playing".to_string(), false, "NEXT-PID".to_string());
        assert!(app.current.is_some(), "expected a confirmed Apple load");
        let cmds: Vec<_> = cmd_rx.try_iter().collect();
        assert!(!cmds.iter().any(|c| matches!(c, crate::player::Command::QueueSync(_, _))),
            "expected no QueueSync after LoadInQueue + confirm, sent: {:?}", cmds);
    }

    #[test]
    fn unknown_watcher_tick_does_not_freeze_the_clock() {
        // An `unknown` Apple watcher tick carries no play state (Music.app
        // busy/unreachable) — it must not freeze the clock, clear the
        // current track, or overwrite the status.
        let (db, dbf) = test_db();
        let current = apple_item();
        let mut app = test_app(db, dbf, current.clone());
        app.clock.set_running(true);
        app.current = Some(CurrentPlay { item: current.clone(), paused: false, resume_from: None });
        let status_before = app.status.clone();
        app.handle_apple_state(10.0, 100.0, "unknown".to_string(), true, "PID_X".to_string());
        assert!(app.clock.is_running(), "the clock must stay running on an unknown tick");
        assert!(app.last_watcher_tick_at.is_some(), "the unknown tick must still be counted as a liveness tick");
        assert!(app.current.is_some(), "an unknown tick must not clear the current track");
        assert_eq!(app.status, status_before, "the unknown tick must not overwrite the status");
    }

    #[test]
    fn apple_end_timer_resets_when_leaving_end_zone() {
        let current = apple_item();
        let mut next_item = apple_item();
        next_item.id = "next-id".to_string();
        next_item.title = "next".to_string();
        next_item.music_id = Some("NEXT-PID".to_string());
        let (db, dbf) = test_db();
        let mut app = test_app(db, dbf, current.clone());
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (_evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        app.queue = Some(crate::queue::Queue::new(vec![current.clone(), next_item.clone()], 0));
        app.current = Some(CurrentPlay { item: current.clone(), paused: false, resume_from: None });
        app.apple_end_since = Some(std::time::Instant::now() - std::time::Duration::from_secs(5));
        app.clock.hard_sync(10.0, 180.0);
        app.mirror_sync_key = Some(vec!["5818CD3F0E2640D4".to_string(), "NEXT-PID".to_string()]);
        app.auto_advance_if_needed();
        assert!(app.apple_end_since.is_none(), "expected timer reset outside end zone");
        let cmds: Vec<_> = cmd_rx.try_iter().collect();
        assert!(cmds.is_empty(), "expected no commands, sent: {:?}", cmds);
        app.clock.hard_sync(179.9, 180.0);
        app.auto_advance_if_needed();
        let cmds: Vec<_> = cmd_rx.try_iter().collect();
        assert!(cmds.is_empty(), "expected no commands (timer restarted, not stuck), sent: {:?}", cmds);
    }

    #[test]
    fn truncates_to_exact_width() {
        assert_eq!(truncate_to_width("hello", 10), "hello");
        assert_eq!(truncate_to_width("0123456789012345", 5), "0123…");
        assert_eq!(truncate_to_width("12345", 5), "12345");
        assert_eq!(truncate_to_width("anything", 0), "");
    }

#[test]
fn volume_key_starts_fading_overlay() {
    let (db, path) = test_db();
    let item = local_item("song", 100);
    let mut app = test_app(db, path, item);
    assert!(app.fade_overlay.is_none());
    app.adjust_volume(10);
    let started_1 = app.fade_overlay.as_ref().map(|o| o.started);
    assert!(started_1.is_some(), "volume key should start the fade overlay");
    let text = app.fade_overlay.as_ref().unwrap().text.clone();
    assert!(text.starts_with("vol "), "expected vol overlay, got: {text:?}");
    // Each key press restarts the overlay.
    std::thread::sleep(std::time::Duration::from_millis(10));
    app.adjust_volume(10);
    let started_2 = app.fade_overlay.as_ref().map(|o| o.started).unwrap();
    assert!(started_2 > started_1.unwrap(), "a second key press restarts the fade");
}

#[test]
fn unmute_is_always_followed_by_set_volume() {
    let (db, path) = test_db();
    let item = apple_item();
    let mut app = test_app(db, path, item);
    let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
    let (_evt_tx, evt_rx) = std::sync::mpsc::channel();
    app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
    app.volume = 73;

    // Mute: only SetMute(true) is sent.
    app.toggle_mute();
    assert!(app.muted);
    let cmds: Vec<_> = cmd_rx.try_iter().collect();
    assert_eq!(cmds.len(), 1, "expected a single SetMute(true), got {:?}", cmds);
    assert!(matches!(cmds[0], crate::player::Command::SetMute(true)), "got {:?}", cmds[0]);

    // Unmute: SetMute(false) is always followed by SetVolume(current volume).
    app.toggle_mute();
    assert!(!app.muted);
    let cmds: Vec<_> = cmd_rx.try_iter().collect();
    assert_eq!(cmds.len(), 2, "expected SetMute(false) + SetVolume, got {:?}", cmds);
    assert!(matches!(cmds[0], crate::player::Command::SetMute(false)), "got {:?}", cmds[0]);
    assert!(matches!(cmds[1], crate::player::Command::SetVolume(73)), "got {:?}", cmds[1]);

    // Mute again and restore: same pattern.
    app.toggle_mute();
    app.toggle_mute();
    let cmds: Vec<_> = cmd_rx.try_iter().collect();
    assert_eq!(cmds.len(), 3, "expected SetMute(true) + SetMute(false) + SetVolume, got {:?}", cmds);
    assert!(matches!(cmds[0], crate::player::Command::SetMute(true)));
    assert!(matches!(cmds[1], crate::player::Command::SetMute(false)));
    assert!(matches!(cmds[2], crate::player::Command::SetVolume(73)));
}

#[test]
fn mute_key_shows_muted_overlay() {
    let (db, path) = test_db();
    let item = local_item("song", 100);
    let mut app = test_app(db, path, item);
    app.toggle_mute();
    let text = app.fade_overlay.as_ref().map(|o| o.text.clone()).unwrap();
    assert_eq!(text, "muted");
}

#[test]
fn fade_overlay_disappears_after_its_window() {
    let (db, path) = test_db();
    let item = local_item("song", 100);
    let mut app = test_app(db, path, item);
    app.show_fade("vol 50".to_string());
    // Force the overlay into its decayed state.
    if let Some(overlay) = app.fade_overlay.as_mut() {
        overlay.started = std::time::Instant::now() - std::time::Duration::from_secs(2);
    }
    assert!(!app.fade_overlay_active(), "overlay past its window should expire");
    assert!(app.fade_overlay.is_none(), "expired overlay is cleared");
}

#[test]
fn context_menu_keeps_the_cover_visible_while_modals_hide_it() {
    // The context menu must not hide the cover art; the modal overlays do.
    let (db, path) = test_db();
    let item = local_item("song", 100);
    let mut app = test_app(db, path, item);
    app.overlay = crate::overlay::Overlay::Menu {
        item_id: "k".to_string(),
        level: crate::overlay::MenuLevel::Root,
        selected: 0,
        parent_selected: 0,
        batch: None,
    };
    assert!(!app.overlay_hides_art(), "the context menu must not hide the cover: {:?}", app.overlay);
    for overlay in [
        crate::overlay::Overlay::Help { scroll: 0, cursor: 0 },
        crate::overlay::Overlay::Palette { query: String::new(), selected: 0 },
        crate::overlay::Overlay::Quit,
        crate::overlay::Overlay::ClearQueueConfirm,
        crate::overlay::Overlay::TrackInfo { scroll: 0 },
        crate::overlay::Overlay::AuthGate { apple: true, ytm: true },
    ] {
        app.overlay = overlay.clone();
        assert!(app.overlay_hides_art(), "modal {:?} must hide the cover", overlay);
    }
    app.overlay = crate::overlay::Overlay::None;
    assert!(!app.overlay_hides_art(), "no overlay must not hide the cover");
}

#[test]
fn auth_gate_dismisses_on_any_key() {
    let (db, path) = test_db();
    let item = local_item("song", 100);
    let mut app = test_app(db, path, item);
    app.overlay = crate::overlay::Overlay::AuthGate { apple: true, ytm: true };
    // Any key dismisses the gate; the key is consumed by the overlay and
    // does not also dispatch an action.
    app.handle_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Char('x'),
        crossterm::event::KeyModifiers::NONE,
    ));
    assert!(matches!(app.overlay, crate::overlay::Overlay::None), "auth gate must dismiss on any key");
    assert_eq!(app.status, "", "the dismiss key must not dispatch an action");
}

#[test]
fn auth_gate_popup_renders_missing_sides_and_any_key_hint() {
    use ratatui::{backend::TestBackend, Terminal};
    let (db, path) = test_db();
    let item = local_item("song", 100);
    let mut app = test_app(db, path, item);
    app.overlay = crate::overlay::Overlay::AuthGate { apple: true, ytm: true };
    let mut term = Terminal::new(TestBackend::new(120, 24)).unwrap();
    term.draw(|f| app.draw(f, "")).unwrap();
    let buf = term.backend().buffer().clone();
    let mut text = String::new();
    for row in buf.content().chunks(120) {
        text.push_str(&row.iter().map(|c| c.symbol()).collect::<String>());
        text.push('\n');
    }
    assert!(text.contains("auth needed"), "popup title must render:\n{text}");
    assert!(text.contains("apple music"), "missing apple side must render:\n{text}");
    assert!(text.contains("youtube music"), "missing ytm side must render:\n{text}");
    assert!(text.contains("set-apple-token"), "apple fix must render:\n{text}");
    assert!(text.contains("ytm_auth"), "ytm fix must render:\n{text}");
    assert!(text.contains("any key"), "dismiss hint must render:\n{text}");
}

#[test]
fn auth_probe_dead_apple_shows_gate_and_clears_hint() {
    let (db, path) = test_db();
    let item = local_item("song", 100);
    let mut app = test_app(db, path, item);
    app.has_apple_token = true;
    app.overlay = crate::overlay::Overlay::None;
    app.apply_auth_probe(crate::auth_probe::AuthProbeMsg {
        apple: Some(crate::auth_probe::Verdict::Dead),
        ytm: Some(crate::auth_probe::Verdict::Alive),
    });
    assert!(!app.has_apple_token, "dead apple token must clear the lyrics hint");
    assert!(
        matches!(app.overlay, crate::overlay::Overlay::AuthGate { apple: true, ytm: false }),
        "gate must re-show with the dead side, got {:?}", app.overlay
    );
}

#[test]
fn auth_probe_all_alive_changes_nothing() {
    let (db, path) = test_db();
    let item = local_item("song", 100);
    let mut app = test_app(db, path, item);
    app.has_apple_token = true;
    app.overlay = crate::overlay::Overlay::None;
    app.apply_auth_probe(crate::auth_probe::AuthProbeMsg {
        apple: Some(crate::auth_probe::Verdict::Alive),
        ytm: Some(crate::auth_probe::Verdict::Alive),
    });
    assert!(app.has_apple_token, "alive probe must not clear the hint");
    assert!(matches!(app.overlay, crate::overlay::Overlay::None), "nothing to show");
}

#[test]
fn auth_probe_dead_side_never_stomps_an_open_menu() {
    let (db, path) = test_db();
    let item = local_item("song", 100);
    let mut app = test_app(db, path, item);
    app.overlay = crate::overlay::Overlay::Help { scroll: 0, cursor: 0 };
    app.apply_auth_probe(crate::auth_probe::AuthProbeMsg {
        apple: Some(crate::auth_probe::Verdict::Dead),
        ytm: None,
    });
    assert!(
        matches!(app.overlay, crate::overlay::Overlay::Help { .. }),
        "an open menu is never replaced by the auth modal"
    );
    assert!(app.status.contains("apple"), "status line must carry the finding: {:?}", app.status);
}

#[test]
fn auth_probe_missing_side_stays_missing_even_if_unprobed() {
    // The instant gate flags a missing side; the probe never runs against a
    // missing side, so it must not get cleared by the probe.
    let (db, path) = test_db();
    let item = local_item("song", 100);
    let mut app = test_app(db, path, item);
    app.auth_missing_apple = true;
    app.auth_missing_ytm = false;
    app.has_apple_token = false;
    app.overlay = crate::overlay::Overlay::AuthGate { apple: true, ytm: false };
    app.apply_auth_probe(crate::auth_probe::AuthProbeMsg {
        apple: None, // never probed — no token
        ytm: Some(crate::auth_probe::Verdict::Alive),
    });
    assert!(
        matches!(app.overlay, crate::overlay::Overlay::AuthGate { apple: true, ytm: false }),
        "missing apple side must keep the gate: {:?}", app.overlay
    );
}

#[test]
fn auth_probe_dead_ytm_shows_gate_with_ytm_side() {
    let (db, path) = test_db();
    let item = local_item("song", 100);
    let mut app = test_app(db, path, item);
    app.has_apple_token = true;
    app.overlay = crate::overlay::Overlay::None;
    app.apply_auth_probe(crate::auth_probe::AuthProbeMsg {
        apple: Some(crate::auth_probe::Verdict::Alive),
        ytm: Some(crate::auth_probe::Verdict::Dead),
    });
    assert!(
        matches!(app.overlay, crate::overlay::Overlay::AuthGate { apple: false, ytm: true }),
        "gate must show the dead ytm side, got {:?}", app.overlay
    );
}

#[test]
fn art_hidden_while_fade_overlay_is_up() {
    use crate::app::ArtBackend;
    let (db, path) = test_db();
    let item = local_item("song", 100);
    let mut app = test_app(db, path, item);
    app.art_backend = ArtBackend::KittyClassic;
    // Overlay box (stored by draw_fade_overlay) covering the art rect.
    app.kitty_want = Some(Rect::new(12, 10, 40, 20));
    app.kitty_placed = Some(Rect::new(12, 10, 40, 20));
    app.fade_overlay_rect = Some(Rect::new(0, 6, 100, 13));
    app.show_fade("vol 50".to_string());
    let mut out = Vec::new();
    app.flush_kitty(&mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("\x1b_Ga=d,d=i"), "overlay up should emit the kitty hide escape:\n{text:?}");
    assert!(!text.contains("\x1b_Ga=p"), "overlay up must not re-place the image:\n{text:?}");
    assert!(app.kitty_placed.is_none(), "placed image is dropped while the overlay is up");
}

#[test]
fn art_kept_placed_when_overlay_box_misses_it() {
    use crate::app::ArtBackend;
    let (db, path) = test_db();
    let item = local_item("song", 100);
    let mut app = test_app(db, path, item);
    app.art_backend = ArtBackend::KittyClassic;
    // Overlay box in a corner that does not intersect the art rect.
    app.kitty_want = Some(Rect::new(40, 12, 40, 16));
    app.kitty_placed = Some(Rect::new(40, 12, 40, 16));
    app.fade_overlay_rect = Some(Rect::new(0, 0, 20, 3));
    app.show_fade("lyrics unavailable".to_string());
    let mut out = Vec::new();
    app.flush_kitty(&mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(!text.contains("\x1b_Ga=d,d=i"), "overlay box missing the art must not hide it:\n{text:?}");
    assert!(app.kitty_placed.is_some(), "placed art stays placed when the overlay misses it");
}

#[test]
fn art_placement_moves_and_leaves_one_placement() {
    use crate::app::ArtBackend;
    let (db, path) = test_db();
    let item = local_item("song", 100);
    let mut app = test_app(db, path, item);
    app.art_backend = ArtBackend::KittyClassic;
    app.art_image = Some(image::DynamicImage::ImageRgba8(image::RgbaImage::new(10, 10)));
    app.art_key = Some("k".to_string());
    app.kitty_sent_key = Some("k".to_string()); // skip the re-transmit path
    let rect_a = Rect::new(0, 0, 20, 8);
    let rect_b = Rect::new(30, 10, 20, 8);

    app.kitty_want = Some(rect_a);
    let mut out = Vec::new();
    app.flush_kitty(&mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert_eq!(text.matches("a=p").count(), 1, "first flush must place one copy: {:?}", &text[..text.len().min(120)]);
    assert!(!text.contains("\x1b_Ga=d,d=i"), "first flush must not hide (nothing placed yet): {:?}", &text[..text.len().min(120)]);

    // Move: the old placement is hidden and exactly one copy remains at the
    // new position.
    app.kitty_want = Some(rect_b);
    let mut out = Vec::new();
    app.flush_kitty(&mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert_eq!(text.matches("\x1b_Ga=d,d=i").count(), 1, "move must hide the old copy: {:?}", &text[..text.len().min(120)]);
    assert_eq!(text.matches("a=p").count(), 1, "move must place exactly one copy: {:?}", &text[..text.len().min(120)]);
    assert!(text.contains("11;31H"), "placement must target the new rect: {:?}", &text[..text.len().min(120)]);
    assert!(!text.contains("1;1H"), "old placement must not be re-placed: {:?}", &text[..text.len().min(120)]);
    assert_eq!(app.kitty_placed, Some(rect_b));

    // Repeated moves must not accumulate copies.
    for (i, x) in [(0, 40), (1, 50), (2, 60)].iter() {
        let rect = Rect::new((*x) as u16, 10, 20, 8);
        app.kitty_want = Some(rect);
        let mut out = Vec::new();
        app.flush_kitty(&mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert_eq!(text.matches("\x1b_Ga=d,d=i").count(), 1, "move {} must hide the old copy", i);
        assert_eq!(text.matches("a=p").count(), 1, "move {} must place exactly one copy", i);
        assert!(text.contains(&format!("11;{}H", *x + 1)), "move {} must target the new rect: {:?}", i, &text[..text.len().min(120)]);
        assert_eq!(app.kitty_placed, Some(rect), "placed rect must track the newest target");
    }

    // Hiding the panel leaves no placement.
    app.kitty_want = None;
    let mut out = Vec::new();
    app.flush_kitty(&mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert_eq!(text.matches("\x1b_Ga=d,d=i").count(), 1, "hiding must hide the old placement");
    assert_eq!(text.matches("a=p").count(), 0, "hiding must not place");
    assert_eq!(app.kitty_placed, None);
}

#[test]
fn art_placement_hidden_then_shown_leaves_one_copy() {
    use crate::app::ArtBackend;
    let (db, path) = test_db();
    let item = local_item("song", 100);
    let mut app = test_app(db, path, item);
    app.art_backend = ArtBackend::KittyClassic;
    app.art_image = Some(image::DynamicImage::ImageRgba8(image::RgbaImage::new(10, 10)));
    app.art_key = Some("k".to_string());
    app.kitty_sent_key = Some("k".to_string());

    app.kitty_want = Some(Rect::new(0, 0, 20, 8));
    let mut out = Vec::new();
    app.flush_kitty(&mut out).unwrap();
    assert_eq!(app.kitty_placed, Some(Rect::new(0, 0, 20, 8)));

    // Hide the panel.
    app.kitty_want = None;
    let mut out = Vec::new();
    app.flush_kitty(&mut out).unwrap();
    assert!(String::from_utf8(out).unwrap().contains("\x1b_Ga=d,d=i"), "hide must run before leaving None");
    assert_eq!(app.kitty_placed, None);

    // Show it again — exactly one placement, no lingering hide.
    app.kitty_want = Some(Rect::new(0, 0, 20, 8));
    let mut out = Vec::new();
    app.flush_kitty(&mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert_eq!(text.matches("a=p").count(), 1, "re-show must place exactly one copy: {:?}", &text[..text.len().min(120)]);
    assert!(!text.contains("\x1b_Ga=d,d=i"), "re-show after a hide must not hide (nothing placed yet): {:?}", &text[..text.len().min(120)]);
    assert_eq!(app.kitty_placed, Some(Rect::new(0, 0, 20, 8)));
}

#[test]
fn album_done_lands_in_items_and_db() {
    use crate::catalog::CatalogMsg;
    let (mut db, path) = test_db();
    let item = apple_item();
    let id = item.id.clone();
    db.upsert_media(&item).unwrap();
    let mut app = test_app(db, path.clone(), item);
    let (tx, rx) = std::sync::mpsc::channel::<CatalogMsg>();
    app.catalog_rx = Some(rx);
    let _ = tx.send(CatalogMsg::AlbumDone {
        catalog_id: "album-1".to_string(),
        assignments: vec![(id.clone(), "song-1".to_string())],
    });
    app.poll_messages();
    app.drain_writer();

    let it = app.items.iter().find(|i| i.id == id).unwrap();
    assert_eq!(it.catalog_id.as_deref(), Some("song-1"));

    // Db::open dedupes apple rows by music_id (legacy id "apple:t|a" becomes "apple:<music_id>"),
    // so read back by music_id, not id.
    let db2 = Db::open(&path).unwrap();
    let row = db2.list("").unwrap();
    let item_in_db = row.iter().find(|i| i.music_id.as_deref() == Some("5818CD3F0E2640D4")).unwrap();
    assert_eq!(item_in_db.catalog_id.as_deref(), Some("song-1"));
}

    #[test]
    fn spawn_catalog_pass_keeps_inflight_receiver() {
        use crate::catalog::CatalogMsg;
        let (mut db, path) = test_db();
        let item = apple_item();
        db.upsert_media(&item).unwrap();
        let mut app = test_app(db, path, item);
        let (tx, rx) = std::sync::mpsc::channel::<CatalogMsg>();
        app.catalog_rx = Some(rx);
        app.spawn_catalog_pass();
        assert!(app.catalog_rx.is_some(), "in-flight receiver must not be replaced");
        let _ = tx.send(CatalogMsg::Status("catalog ids: still working".to_string()));
        app.poll_messages();
        assert_eq!(app.index_status, "catalog ids: still working");
    }

    #[test]
    fn lyrics_non_token_status_does_not_use_token_slot() {
        let (db, path) = test_db();
        let item = local_item("song", 100);
        let id = item.id.clone();
        let mut app = test_app(db, path, item.clone());
        app.current = Some(CurrentPlay { item: item.clone(), paused: true, resume_from: None });
        let (tx, rx) = std::sync::mpsc::channel();
        app.lyrics_rx = Some(rx);
        let status_before = app.status.clone();
        let _ = tx.send((id.clone(), None, Some("no lyrics for this song".to_string())));
        app.poll_messages();
        assert_eq!(app.lyrics_status.get(&id).map(String::as_str), Some("no lyrics for this song"));
        assert!(!app.apple_token_hint_shown);
        assert_eq!(app.status, status_before);
        let (tx2, rx2) = std::sync::mpsc::channel();
        app.lyrics_rx = Some(rx2);
        let _ = tx2.send((id.clone(), None, Some("apple token expired — : set-apple-token".to_string())));
        app.poll_messages();
        assert_eq!(app.status, "apple token expired — : set-apple-token");
        assert!(app.apple_token_hint_shown);
    }

    #[test]
    fn drop_token_lyrics_status_removes_only_token_entries() {
        let (db, path) = test_db();
        let item = apple_item();
        let mut app = test_app(db, path, item);
        app.lyrics_cache.insert("a".to_string(), None);
        app.lyrics_cache.insert("b".to_string(), None);
        app.lyrics_status.insert("a".to_string(), ": set-apple-token".to_string());
        app.lyrics_status.insert("b".to_string(), "no lyrics for this song".to_string());
        app.drop_token_lyrics_status();
        assert!(!app.lyrics_cache.contains_key("a"));
        assert!(!app.lyrics_status.contains_key("a"));
        assert!(app.lyrics_cache.contains_key("b"));
        assert_eq!(app.lyrics_status.get("b").map(String::as_str), Some("no lyrics for this song"));
    }

    #[test]
    fn collapsed_toggle_hide_both_switches_panes() {
        let item = local_item("t", 180);
        let (db, dbf) = test_db();
        let mut app = test_app(db, dbf, item);
        // Normal two-pane: hiding the library sends Now Playing fullscreen.
        app.toggle_collapsed(Action::ToggleLibrary);
        assert!(app.collapsed.library);
        assert!(!app.collapsed.now_playing);
        // Hiding Now Playing from that state shows the library instead of
        // entering a both-hidden state.
        app.toggle_collapsed(Action::ToggleNowPlaying);
        assert!(app.collapsed.now_playing, "now playing stays hidden after the switch");
        assert!(!app.collapsed.library, "library switches back on");
        // Toggling the library again from the library-shown state leaves
        // Now Playing fullscreen again.
        app.toggle_collapsed(Action::ToggleLibrary);
        assert!(app.collapsed.library);
        assert!(!app.collapsed.now_playing);
    }

    #[test]
    fn collapsed_sidebar_persists_across_restart() {
        let item = local_item("t", 180);
        let (db, dbf) = test_db();
        {
            let mut app = test_app(db, dbf.clone(), item.clone());
            app.toggle_collapsed(Action::ToggleSidebar);
            assert!(app.collapsed.sidebar);
        }
        // Same db file, reopened: the collapsed state persists.
        let db3 = Db::open(&dbf).unwrap();
        let app = App::new(db3, vec![item], dbf, None, None);
        assert!(app.collapsed.sidebar, "collapsed sidebar should survive a restart");
    }

    #[test]
    fn collapsed_from_meta_library_and_now_playing() {
        let c = Collapsed::from_meta("library,now-playing");
        assert!(!c.library, "library must be dropped when both are present");
        assert!(c.now_playing);
        let c2 = Collapsed::from_meta("sidebar,now-playing");
        assert!(c2.sidebar && c2.now_playing && !c2.library);
    }

    #[test]
    fn fit_segments_drops_lowest_priority_first() {
        let segs = [(10, 4), (20, 3), (5, 1), (7, 2), (12, 5), (9, 6)];
        let keep = fit_segments(&segs, 3, 100);
        assert!(keep.iter().all(|k| *k));
        let keep = fit_segments(&segs, 3, 70);
        assert!(!keep[2], "lowest priority dropped first");
        assert!(keep.iter().filter(|k| **k).count() == 5);
        let keep = fit_segments(&segs, 3, 50);
        assert_eq!(keep, vec![true, false, false, false, true, true]);
        let keep = fit_segments(&segs, 3, 20);
        assert!(keep[5]);
        assert!(keep.iter().filter(|k| **k).count() == 1);
    }

    #[test]
    fn switching_sections_clears_drill() {
        let item = local_item("t", 60);
        let (db, dbf) = test_db();
        let mut app = test_app(db, dbf, item);
        app.nav.section = Section::Artists;
        app.sidebar_cursor = crate::nav::SidebarCursor::Section(Section::Artists);
        app.nav.drill = Some(Drill::Artist("ada artist".to_string()));
        app.rebuild_view();
        app.dispatch(Action::Right);
        assert!(app.nav.drill.is_none(), "section change must clear the drill");
        assert!(
            matches!(app.sidebar_cursor, crate::nav::SidebarCursor::Section(Section::Albums)),
            "cursor should walk to the next visible row: {:?}",
            app.sidebar_cursor
        );
        assert_eq!(app.nav.section, Section::Albums, "pane follows the cursor");
    }

    #[test]
    fn back_out_of_drill_via_left_keeps_section_and_clears_drill() {
        let item = local_item("t", 60);
        let (db, dbf) = test_db();
        let mut app = test_app(db, dbf, item);
        app.nav.section = Section::Artists;
        app.nav.drill = Some(Drill::Artist("ada artist".to_string()));
        app.rebuild_view();
        app.dispatch(Action::Left);
        assert!(app.nav.drill.is_none(), "backing out of drill must clear it");
        assert_eq!(app.nav.section, Section::Artists, "backing out stays in the section");
    }

    #[test]
    fn fit_hints_drops_from_the_end_never_the_kept_one() {
        let parts = vec!["j move".to_string(), "enter play".to_string(), "? help".to_string(), "q quit".to_string()];
        let out = fit_hints(parts.clone(), Some(2), " · ", 15);
        assert_eq!(out, vec!["j move".to_string(), "? help".to_string()]);
        let out = fit_hints(parts, Some(2), " · ", 100);
        assert_eq!(out.len(), 4);
    }

    fn multi_app(items: Vec<MediaItem>) -> App {
        let dir = std::env::temp_dir().join(format!(
            "aurora-app-test-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::SeqCst)));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.db");
        let _ = std::fs::remove_file(&path);
        let db = Db::open(&path).unwrap();
        let mut app = App::new(db, items, path, None, None);
        let (cmd_tx, _cmd_rx) = std::sync::mpsc::channel();
        let (_evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        app
    }

    #[test]
    fn library_filter_hides_excluded_sources() {
        let mut its = alpha_items();
        // one apple item so the filter has something to exclude
        let mut apple = MediaItem::new(
            "Apple Song".to_string(), "Apple Artist".to_string(), "Apple Album".to_string(),
            60, SourceType::AppleMusic, None,
        );
        apple.music_id = Some("5818CD3F0E2640D4".to_string());
        its.push(apple);
        let mut app = multi_app(its);
        app.library_sources.local = false;
        app.rebuild_view();
        assert_eq!(app.view.iter().filter(|r| r.kind == RowKind::Song).count(), 1,
            "only the apple track must remain, got: {:?}", app.view.iter().map(|r| &r.label).collect::<Vec<_>>());
        assert_eq!(app.filtered_items().len(), 1);
    }

    #[test]
    fn library_filter_all_off_shows_hint() {
        let mut app = multi_app(alpha_items());
        app.library_sources = crate::source_set::SourceSet::EMPTY;
        app.rebuild_view();
        assert_eq!(app.view.len(), 1, "all-off must show exactly the hint row");
        assert!(app.view[0].label.contains("no sources selected"),
            "all-off must show the hint: {:?}", app.view[0].label);
    }

    #[test]
    fn library_filter_leaves_queue_untouched() {
        let mut app = multi_app(alpha_items());
        app.queue = Some(crate::queue::Queue::new(app.items.clone(), 0));
        let q_before = app.queue.as_ref().unwrap().items.len();
        let q_pos_before = app.queue.as_ref().unwrap().pos;
        app.library_sources.local = false;
        app.rebuild_view();
        app.apply_library_filter_change();
        let q = app.queue.as_ref().unwrap();
        assert_eq!(q.items.len(), q_before, "queue length must survive a library filter change");
        assert_eq!(q.pos, q_pos_before, "queue cursor must survive a library filter change");
    }

    #[test]
    fn library_filter_session_persists() {
        let items = alpha_items();
        let mut app = multi_app(items.clone());
        app.library_sources.local = false;
        app.queue = Some(crate::queue::Queue::from_parts(
            items.clone(), None, 0, false, crate::queue::RepeatMode::Off));
        app.current = Some(CurrentPlay { item: items[0].clone(), paused: true, resume_from: None });
        app.save_session("test");
        let state = crate::session::load(&app.db).expect("session must be saved");
        assert!(!state.library_sources.local, "local must be excluded in the saved session");
        assert!(state.library_sources.apple && state.library_sources.youtube_music);
    }

    #[test]
    fn restore_session_applies_library_filter() {
        let items = alpha_items();
        let mut app = multi_app(items.clone());
        let state = crate::session::SessionState {
            item_id: items[0].id.clone(),
            position: 10.0,
            duration: 100.0,
            queue_ids: items.iter().map(|i| i.id.clone()).collect(),
            original_ids: None,
            pos: 0,
            shuffle: false,
            repeat: "off".to_string(),
            volume: 70,
            muted: false,
            locked: false,
            paused: true,
            library_sources: crate::source_set::SourceSet { apple: true, local: false, youtube_music: true },
            selected_item_id: None,
        };
        crate::session::save(&mut app.db, &state).unwrap();
        app.restore_session();
        assert!(!app.library_sources.local, "restore must apply the saved filter");
        assert!(app.library_sources.apple && app.library_sources.youtube_music);
    }

    #[test]
    fn queue_filter_hides_excluded_sources() {
        let mut its = alpha_items();
        its.push(apple_item());
        let mut app = multi_app(its);
        app.queue = Some(crate::queue::Queue::new(app.items.clone(), 0));
        app.nav.section = Section::Queue;
        app.library_sources.local = false;
        app.rebuild_view();
        let rows: Vec<&RowKind> = app.view.iter().filter(|r| r.kind == RowKind::Song).map(|_| &RowKind::Song).collect();
        assert_eq!(rows.len(), 1, "only the apple track must remain, got: {:?}",
            app.view.iter().map(|r| &r.label).collect::<Vec<_>>());
        assert_eq!(app.filtered_queue_items().len(), 1);
    }

    #[test]
    fn queue_filter_all_excluded_shows_hint() {
        let mut app = multi_app(alpha_items());
        app.queue = Some(crate::queue::Queue::new(app.items.clone(), 0));
        app.nav.section = Section::Queue;
        app.library_sources = crate::source_set::SourceSet::EMPTY;
        app.rebuild_view();
        assert_eq!(app.view.len(), 1, "all-excluded must show exactly the hint row");
        assert!(app.view[0].label.contains("no queued sources selected"),
            "all-excluded must show the hint: {:?}", app.view[0].label);
    }

    #[test]
    fn queue_filter_skips_excluded_on_advance() {
        let mut its = alpha_items();
        its.push(apple_item());
        let mut app = multi_app(its);
        app.queue = Some(crate::queue::Queue::from_parts(
            app.items.clone(), None, 0, false, crate::queue::RepeatMode::Off));
        app.current = Some(CurrentPlay { item: app.items[0].clone(), paused: false, resume_from: None });
        app.library_sources.local = false;
        app.auto_next();
        let pending = app.pending_load.as_ref().expect("advance must dispatch a load");
        assert_eq!(pending.id, app.items[3].id, "advance must skip excluded local tracks");
        assert!(matches!(pending.source_type, SourceType::AppleMusic));
        assert_eq!(app.queue.as_ref().unwrap().pos, 3);
    }

    #[test]
    fn queue_extension_appends_fetched_songs() {
        // N3: the queue grows from the fetched radio songs when low. The
        // fetch itself is the caller's job — here the fake player handle
        // (multi_app) stands in for the driver and the fetch returns a
        // known set.
        let mut app = multi_app(alpha_items());
        let mut q = crate::queue::Queue::new(app.items.clone(), 2);
        q.pos = 2; // only 1 remaining entry (index 2 is current)
        app.queue = Some(q);
        assert_eq!(app.queue_remaining(), 0, "nothing remaining must read 0");
        assert!(app.queue_remaining() < 3, "queue must read as low");
        let mk = |t: &str| MediaItem::new(
            t.to_string(), "a".to_string(), "al".to_string(), 10, SourceType::Local, None);
        let fetched = vec![mk("radio one"), mk("radio two"), mk("radio three")];
        let n = app.extend_queue(fetched);
        assert_eq!(n, 3);
        let q = app.queue.as_ref().unwrap();
        assert_eq!(q.items.len(), 6, "queue must grow by the three fetched songs");
        assert_eq!(q.pos, 2, "playing position must not move");
        assert_eq!(q.items[3].title, "radio one");
        assert_eq!(q.items[5].title, "radio three");
        assert_eq!(app.queue_remaining(), 3, "remaining counts the fresh tail");
    }

    #[test]
    fn radio_trigger_fires_at_low_queue_and_auto_advances() {
        // N3: when the queue runs low (0 remaining), the auto-advance
        // trigger fires the radio seam once, the fetched songs extend the
        // queue, and the advance plays the first of them.
        let mut app = multi_app(alpha_items());
        app.radio_autoplay = true;
        let mut q = crate::queue::Queue::new(app.items.clone(), 2);
        q.pos = 2; // current is the last entry — 0 remaining
        app.queue = Some(q);
        app.current = Some(CurrentPlay { item: app.items[2].clone(), paused: false, resume_from: None });
        let mk = |t: &str| MediaItem::new(
            t.to_string(), "a".to_string(), "al".to_string(), 10, SourceType::Local, None);
        app.radio_stub = Some(vec![mk("radio one"), mk("radio two")]);
        app.auto_next();
        assert!(app.radio_stub.is_none(), "the stub is one-shot — consumed by the trigger");
        let q = app.queue.as_ref().unwrap();
        assert_eq!(q.items.len(), app.items.len() + 2, "the fetched songs extend the queue");
        let pending = app.pending_load.as_ref().expect("the radio song must be dispatched");
        assert_eq!(pending.title, "radio one");
        assert_eq!(q.pos, 3, "advance must move past the old last entry");
    }

    #[test]
    fn radio_trigger_stays_inert_when_queue_is_not_low() {
        // N3: the trigger must not fire (nor consume the seam) when the
        // queue reads as not-low.
        let mk = |t: &str| MediaItem::new(
            t.to_string(), "a".to_string(), "al".to_string(), 10, SourceType::Local, None);
        let mut items = alpha_items();
        items.extend(["D", "E", "F"].iter().map(|t| mk(&format!("Song {}", t))));
        let mut app = multi_app(items);
        app.radio_autoplay = true;
        let mut q = crate::queue::Queue::new(app.items.clone(), 0);
        q.pos = 0; // 6 entries remain ahead of index 0
        app.queue = Some(q);
        assert!(app.queue_remaining() >= 4, "fixture must be above threshold: {}", app.queue_remaining());
        app.current = Some(CurrentPlay { item: app.items[0].clone(), paused: false, resume_from: None });
        let mk = |t: &str| MediaItem::new(
            t.to_string(), "a".to_string(), "al".to_string(), 10, SourceType::Local, None);
        app.radio_stub = Some(vec![mk("radio one")]);
        // not low, so the trigger must not consume the stub
        let fired = app.extend_radio_queue();
        assert_eq!(fired, 0);
        assert!(app.radio_stub.is_some(), "the seam must not be consumed when idle");
    }

    #[test]
    fn radio_trigger_is_inert_when_no_seam_is_wired() {
        // N3: the production seam — no stub set, the trigger does nothing,
        // and the queue still ends at the end.
        let mut app = multi_app(alpha_items());
        app.radio_autoplay = true;
        let mut q = crate::queue::Queue::new(app.items.clone(), 0);
        q.pos = 2;
        app.queue = Some(q);
        app.current = Some(CurrentPlay { item: app.items[2].clone(), paused: false, resume_from: None });
        assert!(app.radio_stub.is_none(), "production path has no seam");
        app.auto_next();
        assert_eq!(app.status, "end of queue", "a seamless trigger falls back to the end");
    }

    #[test]
    fn radio_trigger_is_inert_when_disabled() {
        // N3: with `radio_autoplay` off (the default), the trigger must
        // stay silent — the seam is not consumed and the queue ends.
        let mut app = multi_app(alpha_items());
        assert!(!app.radio_autoplay, "the default must be off");
        app.radio_stub = Some(vec![MediaItem::new(
            "radio one".to_string(), "a".to_string(), "al".to_string(), 10, SourceType::Local, None)]);
        let mut q = crate::queue::Queue::new(app.items.clone(), 0);
        q.pos = 2;
        app.queue = Some(q);
        app.current = Some(CurrentPlay { item: app.items[2].clone(), paused: false, resume_from: None });
        let fired = app.extend_radio_queue();
        assert_eq!(fired, 0, "a disabled trigger must not append songs");
        assert!(app.radio_stub.is_some(), "the seam must not be consumed when disabled");
        app.auto_next();
        assert_eq!(app.status, "end of queue", "a disabled radio must end the queue");
    }

    #[test]
    fn radio_production_path_fetches_and_filters_current() {
        // N3 — production path: no stub set; the fetch is driven by a fake
        // transport and the current track is excluded from the suffix.
        struct FakeTransport {
            page: std::sync::Mutex<Option<Result<serde_json::Value, crate::ytm::YtmError>>>,
        }
        impl crate::ytm::client::Transport for FakeTransport {
            fn post(&self, _endpoint: &str, _body: &serde_json::Value, _params: Option<&str>) -> Result<serde_json::Value, crate::ytm::YtmError> {
                let mut page = self.page.lock().unwrap();
                page.take().unwrap_or_else(|| Err(crate::ytm::YtmError::Transport("no page".into())))
            }
        }
        let page = serde_json::json!({
            "contents": {
                "singleColumnMusicWatchNextResultsRenderer": {
                    "tabbedRenderer": {
                        "watchNextTabbedResultsRenderer": {
                            "tabs": [
                                {"tabRenderer": {"content": {
                                    "musicQueueRenderer": {
                                        "content": {
                                            "playlistPanelRenderer": {
                                                "contents": [
                                                    {"playlistPanelVideoRenderer": {
                                                        "videoId": "vid1",
                                                        "title": {"runs": [{"text": "Current Song"}]},
                                                    }},
                                                    {"playlistPanelVideoRenderer": {
                                                        "videoId": "vid2",
                                                        "title": {"runs": [{"text": "Radio One"}]},
                                                    }},
                                                    {"playlistPanelVideoRenderer": {
                                                        "videoId": "vid3",
                                                        "title": {"runs": [{"text": "Radio Two"}]},
                                                    }},
                                                ]
                                            }
                                        }
                                    }
                                }}},
                                {"tabRenderer": {"content": {}}}
                            ]
                        }
                    }
                }
            }
        });
        let transport = FakeTransport { page: std::sync::Mutex::new(Some(Ok(page))) };
        let client = crate::ytm::client::YtmClient::with_transport(Box::new(transport));
        let mut app = multi_app(alpha_items());
        let mut current = MediaItem::new(
            "Current Song".to_string(), "Artist".to_string(), "Album".to_string(),
            60, SourceType::YouTubeMusic, None,
        );
        current.id = "yt:vid1".to_string();
        current.yt_video_id = Some("vid1".to_string());
        app.current = Some(CurrentPlay { item: current, paused: false, resume_from: None });
        let items = app.fetch_radio_with(&client, "vid1");
        assert_eq!(items.len(), 2, "current track is excluded");
        assert_eq!(items[0].id, "yt:vid2");
        assert_eq!(items[0].title, "Radio One");
        assert_eq!(items[1].id, "yt:vid3");
    }

    #[test]
    fn queue_extension_empty_fetch_is_a_noop() {
        let mut app = multi_app(alpha_items());
        app.queue = Some(crate::queue::Queue::new(app.items.clone(), 0));
        let before = app.queue.as_ref().unwrap().items.len();
        assert_eq!(app.extend_queue(Vec::new()), 0);
        assert_eq!(app.queue.as_ref().unwrap().items.len(), before);
    }

    #[test]
    /// The library row shows a loaded-library tag (n/N) and the disclosure marker.
    fn library_row_shows_loaded_tag_and_collapse_marker() {
        use ratatui::{backend::TestBackend, Terminal};
        let mut app = multi_app(alpha_items());
        app.sidebar_cursor = crate::nav::SidebarCursor::Library;
        let mut term = Terminal::new(TestBackend::new(120, 24)).unwrap();
        term.draw(|f| app.draw(f, "")).unwrap();
        let buf = term.backend().buffer().clone();
        let mut library_line = String::new();
        for row in buf.content().chunks(120) {
            let line: String = row.iter().map(|c| c.symbol()).collect();
            if line.contains("/3") { library_line = line; break; }
        }
        assert!(!library_line.is_empty() && library_line.contains("1/3"),
            "library row must show sources-with-items over total:\n{library_line}");
        assert!(library_line.contains("▸") || library_line.contains("▾"),
            "library row must show the disclosure marker:\n{library_line}");
        // All three sources present and ticked — every one of them counts.
        let mut its = alpha_items();
        its.push(apple_item());
        let mut ytm = MediaItem::new(
            "YT Song".to_string(), "YT Artist".to_string(), "YT Album".to_string(),
            60, SourceType::YouTubeMusic, None,
        );
        ytm.id = "yt:vid1".to_string();
        its.push(ytm);
        let mut app2 = multi_app(its);
        app2.sidebar_cursor = crate::nav::SidebarCursor::Library;
        let mut term2 = Terminal::new(TestBackend::new(120, 24)).unwrap();
        term2.draw(|f| app2.draw(f, "")).unwrap();
        let buf2 = term2.backend().buffer().clone();
        let mut line2 = String::new();
        for row in buf2.content().chunks(120) {
            let line: String = row.iter().map(|c| c.symbol()).collect();
            if line.contains("/3") { line2 = line; break; }
        }
        assert!(!line2.is_empty() && line2.contains("3/3"),
            "library row must show all ticked sources with items:\n{line2}");
    }

    #[test]
    /// A source that is unselected must not count towards the numerator.
    fn library_tag_counts_only_ticked_sources() {
        use ratatui::{backend::TestBackend, Terminal};
        let mut its = alpha_items();
        its.push(apple_item());
        let mut ytm = MediaItem::new(
            "YT Song".to_string(), "YT Artist".to_string(), "YT Album".to_string(),
            60, SourceType::YouTubeMusic, None,
        );
        ytm.id = "yt:vid1".to_string();
        its.push(ytm);
        let mut app = multi_app(its);
        app.library_sources.apple = false;
        app.sidebar_cursor = crate::nav::SidebarCursor::Library;
        let mut term = Terminal::new(TestBackend::new(120, 24)).unwrap();
        term.draw(|f| app.draw(f, "")).unwrap();
        let buf = term.backend().buffer().clone();
        let mut library_line = String::new();
        for row in buf.content().chunks(120) {
            let line: String = row.iter().map(|c| c.symbol()).collect();
            if line.contains("/3") { library_line = line; break; }
        }
        assert!(!library_line.is_empty() && library_line.contains("2/3"),
            "unselected sources must not count:\n{library_line}");
    }

    #[test]
    fn tab_toggles_child_and_expands_library() {
        let mut app = multi_app(alpha_items());
        app.sidebar_cursor = crate::nav::SidebarCursor::Library;
        let expanded_before = app.library_expanded;
        app.dispatch(Action::Tab);
        assert_eq!(app.library_expanded, !expanded_before, "Tab on the library row must toggle expansion");
        app.library_expanded = true;
        app.sidebar_cursor = crate::nav::SidebarCursor::LibraryChild(crate::source_set::SourceId::Local);
        let local_before = app.library_sources.local;
        app.dispatch(Action::Tab);
        assert_eq!(app.library_sources.local, !local_before, "Tab on a child must toggle its include");
        assert!(app.library_sources.apple, "apple must be untouched");
        assert!(app.library_sources.youtube_music, "youtube music must be untouched");
    }

    /// Render the sidebar into a buffer and return, for each line containing
    /// a known source label, the foreground color of its first non-space cell.
    fn child_fgs(app: &mut App) -> Vec<(String, ratatui::style::Color)> {
        use ratatui::{backend::TestBackend, Terminal};
        let mut term = Terminal::new(TestBackend::new(120, 24)).unwrap();
        term.draw(|f| app.draw(f, "")).unwrap();
        let buf = term.backend().buffer().clone();
        let mut out = Vec::new();
        for row in buf.content().chunks(120) {
            let line: String = row.iter().map(|c| c.symbol()).collect();
            for label in ["apple music", "local", "youtube music"] {
                if let Some(pos) = line.find(label) {
                    // `pos` is a byte offset into the concatenated line; walk
                    // the cells to find the cell whose symbol straddles it.
                    let mut bytes = 0usize;
                    for cell in row {
                        let w = cell.symbol().chars().map(|c| c.len_utf8()).sum::<usize>();
                        if bytes <= pos && pos < bytes + w {
                            out.push((label.to_string(), cell.fg));
                            break;
                        }
                        bytes += w;
                    }
                }
            }
        }
        out
    }

    #[test]
    fn unavailable_apple_source_is_dimmed_not_untoggled() {
        let mut app = multi_app(alpha_items());
        app.library_expanded = true;
        app.apple_unavailable = true;
        let fgs: std::collections::HashMap<String, ratatui::style::Color> = child_fgs(&mut app).into_iter().collect();
        let panel_fg = crate::theme::color(app.theme.panel_fg);
        let dim = crate::theme::color(app.theme.dim);
        assert_eq!(fgs.get("local").copied(), Some(panel_fg), "local child must render at panel_fg");
        assert_eq!(fgs.get("apple music").copied(), Some(dim), "unavailable apple child must render dimmed");
        assert!(app.library_sources.apple, "unavailability must not change the stored filter state");
    }

    /// Upsert the app's items into the DB so playlist inserts satisfy the
    /// foreign key, then create a local playlist over the first track.
    fn seed_playlist(app: &mut App) -> String {
        for item in app.items.clone() { app.db.upsert_media(&item).unwrap(); }
        let id = app.db.create_playlist("Mix", &[app.items[0].id.clone()]).unwrap();
        app.reload_playlists();
        id
    }

    #[test]
    fn tab_toggles_playlists_row_and_expands_children() {
        let mut app = multi_app(alpha_items());
        let _id = seed_playlist(&mut app);
        app.reload_playlists();
        assert!(!app.playlists_expanded, "playlist children hidden by default");
        assert!(app.sidebar_visible_rows().iter().all(|r| !matches!(r, crate::nav::SidebarCursor::PlaylistChild(_))),
            "no playlist children while the playlists row is collapsed");
        app.sidebar_cursor = crate::nav::SidebarCursor::Section(Section::Playlists);
        app.dispatch(Action::Tab);
        assert!(matches!(app.overlay, Overlay::Menu { level: crate::overlay::MenuLevel::Shuffle, .. }),
            "Tab on the playlists row must open the shuffle menu, got {:?}", app.overlay);
        app.overlay = Overlay::None;
    }

    #[test]
    fn tab_on_playlist_child_is_a_no_op() {
        let mut app = multi_app(alpha_items());
        let id = seed_playlist(&mut app);
        app.playlists_expanded = true;
        app.sidebar_cursor = crate::nav::SidebarCursor::PlaylistChild(id);
        let expanded_before = app.playlists_expanded;
        app.dispatch(Action::Tab);
        assert_eq!(app.playlists_expanded, expanded_before, "a playlist child has no action — Tab must be a no-op");
        assert!(matches!(app.sidebar_cursor, crate::nav::SidebarCursor::PlaylistChild(_)),
            "cursor must stay on the child row");
    }

    #[test]
    fn playlist_children_follow_the_library_filter() {
        let mut app = multi_app(alpha_items());
        let local_id = seed_playlist(&mut app);
        // An Apple-sourced playlist: hidden when the apple filter is off.
        let mut apple_import = crate::db::ApplePlaylistImport {
            pid: "p1".to_string(),
            name: "Apple Mix".to_string(),
            track_pids: vec![],
        };
        // track pids are matched by music_id; the test app has no apple items,
        // so nothing matches — the playlist row itself still appears.
        let _ = &mut apple_import;
        app.db.replace_apple_playlists(&[apple_import]).unwrap();
        app.reload_playlists();
        // children are hidden while collapsed — expand first.
        assert!(app.sidebar_visible_rows().iter().all(|r| !matches!(r, crate::nav::SidebarCursor::PlaylistChild(_))),
            "children hidden until expanded");
        app.playlists_expanded = true;
        let child_ids: Vec<String> = app.sidebar_visible_rows().iter().filter_map(|r| match r {
            crate::nav::SidebarCursor::PlaylistChild(id) => Some(id.clone()),
            _ => None,
        }).collect();
        let mut sorted = child_ids.clone();
        sorted.sort();
        let mut expected = vec![local_id.clone(), "apple:p1".to_string()];
        expected.sort();
        assert_eq!(sorted, expected, "both playlists are visible with everything included");
        app.library_sources.apple = false;
        let child_ids: Vec<String> = app.sidebar_visible_rows().iter().filter_map(|r| match r {
            crate::nav::SidebarCursor::PlaylistChild(id) => Some(id.clone()),
            _ => None,
        }).collect();
        assert_eq!(child_ids, vec![local_id], "apple-sourced playlist must be hidden when its source is excluded");
    }

    #[test]
    fn sidebar_cursor_walks_all_rows_and_wraps() {
        let mut app = multi_app(alpha_items());
        app.library_expanded = true;
        app.sidebar_cursor = crate::nav::SidebarCursor::Section(Section::Songs);
        app.dispatch(Action::Right);
        assert!(matches!(app.sidebar_cursor, crate::nav::SidebarCursor::Section(Section::Artists)),
            "Right must walk to the next visible row: {:?}", app.sidebar_cursor);
        // wrap backward around the edges
        app.sidebar_cursor = crate::nav::SidebarCursor::Library;
        app.dispatch(Action::Left);
        assert!(matches!(app.sidebar_cursor, crate::nav::SidebarCursor::Section(Section::Queue)),
            "Left past the library row must wrap to the last row: {:?}", app.sidebar_cursor);
    }

    #[test]
    fn sidebar_children_counts_match_filtered_items() {
        let mut its = alpha_items();
        its.push(apple_item());
        let app = multi_app(its);
        let mut counts = Vec::new();
        for id in crate::source_set::SourceId::ALL {
            counts.push((id, app.source_count(id)));
        }
        let apple = counts.iter().find(|(id, _)| *id == crate::source_set::SourceId::Apple).unwrap().1;
        let local = counts.iter().find(|(id, _)| *id == crate::source_set::SourceId::Local).unwrap().1;
        assert_eq!(apple, 1, "apple child must count the apple track");
        assert_eq!(local, 3, "local child must count the local tracks");
    }

    fn alpha_items() -> Vec<MediaItem> {
        let mk = |t: &str, a: &str, al: &str, d: i64| MediaItem::new(
            t.to_string(), a.to_string(), al.to_string(), d, SourceType::Local, None);
        vec![mk("Alpha Song", "Ada Artist", "Album A", 100), mk("Bravo Tune", "Bo Band", "Album B", 200), mk("Charlie Track", "Ada Artist", "Album A", 300)]
    }

    #[test]
    fn fresh_start_has_empty_queue_and_empty_view() {
        let mut app = multi_app(alpha_items());
        assert!(app.queue.is_none(), "fresh start must start with an empty queue");
        app.restore_session();
        assert!(app.queue.is_none(), "restore with no saved session must not invent a queue");
        app.nav.section = Section::Queue;
        app.rebuild_view();
        assert_eq!(app.view.len(), 1);
        assert!(app.view[0].label.contains("queue is empty"), "queue view must show the empty state, got {:?}", app.view[0].label);
    }

    #[test]
    fn restore_session_preserves_saved_queue() {
        let items = alpha_items();
        let (db, dbf) = test_db();
        let mut app = App::new(db, items.clone(), dbf, None, None);
        let state = crate::session::SessionState {
            item_id: items[1].id.clone(),
            position: 42.0,
            duration: 200.0,
            queue_ids: vec![items[0].id.clone(), items[1].id.clone(), items[2].id.clone()],
            original_ids: None,
            pos: 1,
            shuffle: false,
            repeat: "off".to_string(),
            volume: 70,
            muted: false,
            locked: false,
            paused: true,
            library_sources: crate::source_set::SourceSet::ALL,
            selected_item_id: None,
        };
        crate::session::save(&mut app.db, &state).unwrap();
        app.restore_session();
        let q = app.queue.as_ref().expect("queue must be restored from the session");
        let ids: Vec<&str> = q.items.iter().map(|i| i.id.as_str()).collect();
        let saved_ids: Vec<&str> = vec![items[0].id.as_str(), items[1].id.as_str(), items[2].id.as_str()];
        assert_eq!(ids, saved_ids, "restore must keep the saved queue");
        assert_eq!(q.pos, 1, "restore must keep the saved position");
    }

    #[test]
    fn restore_session_maps_saved_occurrence_through_missing_entries() {
        // [A, B, A, C] — second A playing — with B vanished from the library.
        let items = alpha_items();
        let (db, dbf) = test_db();
        let mut app = App::new(db, items.clone(), dbf, None, None);
        let state = crate::session::SessionState {
            item_id: items[0].id.clone(),
            position: 42.0,
            duration: 100.0,
            queue_ids: vec![
                items[0].id.clone(), items[1].id.clone(),
                items[0].id.clone(), items[2].id.clone(),
            ],
            original_ids: None,
            pos: 2,
            shuffle: false,
            repeat: "off".to_string(),
            volume: 70,
            muted: false,
            locked: false,
            paused: true,
            library_sources: crate::source_set::SourceSet::ALL,
            selected_item_id: None,
        };
        crate::session::save(&mut app.db, &state).unwrap();
        app.items.retain(|i| i.id != items[1].id);
        app.restore_session();
        let q = app.queue.as_ref().expect("queue must be restored");
        let ids: Vec<&str> = q.items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, vec![
            items[0].id.as_str(), items[2].id.as_str(),
        ], "restore must dedupe and keep the saved order");
        assert_eq!(q.pos, 0, "the playing A must land at live pos 0");
        assert_eq!(q.current().unwrap().id, items[0].id);
    }

    #[test]
    fn restore_session_remaps_raw_ids_saved_before_the_linking_pass() {
        // A session saved before the cross-source song grouping (raw
        // per-source occurrence ids, e.g. `apple:<music_id>`) must restore
        // the queue against the grouped display ids instead of dropping
        // every entry.
        let dir = std::env::temp_dir().join(format!(
            "aurora-app-test-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::SeqCst)));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.db");
        let _ = std::fs::remove_file(&path);
        let mut db = Db::open(&path).unwrap();
        // Two raw rows = one song in two sources.
        let mut apple = MediaItem::new(
            "Same Song".into(), "Same Artist".into(), "Same Album".into(), 180,
            SourceType::AppleMusic, None,
        );
        apple.music_id = Some("ABCDEF1234567890".to_string());
        apple.id = format!("apple:{}", apple.music_id.as_ref().unwrap());
        let mut local = MediaItem::new(
            "Same Song".into(), "Same Artist".into(), "Same Album".into(), 180,
            SourceType::Local, Some(std::path::PathBuf::from("/tmp/fake/same-song.mp3")),
        );
        local.duration_secs = 180;
        db.upsert_media(&apple).unwrap();
        db.upsert_media(&local).unwrap();
        db.relink().unwrap();
        let raw_apple_id = apple.id.clone();
        let raw_local_id = local.id.clone();
        let display = db.list_songs("").unwrap();
        assert_eq!(display.len(), 1, "two rows for one song must group to one display item");
        let display_id = display[0].id.clone();
        assert_ne!(display_id, raw_apple_id, "the display item must not be the raw apple id");
        // A saved session carries the raw occurrence ids (pre-change format).
        let state = crate::session::SessionState {
            item_id: raw_local_id.clone(),
            position: 30.0,
            duration: 180.0,
            queue_ids: vec![raw_apple_id, raw_local_id],
            original_ids: None,
            pos: 1,
            shuffle: false,
            repeat: "off".to_string(),
            volume: 70,
            muted: false,
            locked: false,
            paused: true,
            library_sources: crate::source_set::SourceSet::ALL,
            selected_item_id: None,
        };
        crate::session::save(&mut db, &state).unwrap();
        let mut app = App::new(db, display, path, None, None);
        let (cmd_tx, _cmd_rx) = std::sync::mpsc::channel();
        let (_evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        app.restore_session();
        let q = app.queue.as_ref().expect("queue must be restored from the session");
        let ids: Vec<&str> = q.items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, vec![display_id.as_str()],
            "both saved raw occurrences must remap onto the grouped display item (deduped)");
        assert_eq!(q.pos, 0, "the saved position must survive the remap");
        assert_eq!(q.current().unwrap().id, display_id);
    }

    #[test]
    fn restore_session_shuffle_off_keeps_duplicate_occurrence() {
        // Saved session: shuffled live order [charlie, A, bravo, A], the
        // playing occurrence is the 2nd A (live pos 3); original pre-shuffle
        // order is [A, bravo, A, charlie].
        let items = alpha_items();
        let (db, dbf) = test_db();
        let mut app = App::new(db, items.clone(), dbf, None, None);
        let state = crate::session::SessionState {
            item_id: items[0].id.clone(),
            position: 42.0,
            duration: 100.0,
            queue_ids: vec![
                items[2].id.clone(), items[0].id.clone(),
                items[1].id.clone(), items[0].id.clone(),
            ],
            original_ids: Some(vec![
                items[0].id.clone(), items[1].id.clone(),
                items[0].id.clone(), items[2].id.clone(),
            ]),
            pos: 3,
            shuffle: true,
            repeat: "off".to_string(),
            volume: 70,
            muted: false,
            locked: false,
            paused: true,
            library_sources: crate::source_set::SourceSet::ALL,
            selected_item_id: None,
        };
        crate::session::save(&mut app.db, &state).unwrap();
        app.restore_session();
        {
            let q = app.queue.as_ref().expect("queue must be restored");
            assert!(q.shuffle, "restore must keep the saved shuffle state");
            assert_eq!(q.pos, 1, "the playing A must land at its live position");
        }
        app.toggle_shuffle();
        let q = app.queue.as_ref().unwrap();
        assert!(!q.shuffle);
        let ids: Vec<&str> = q.items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, vec![
            items[0].id.as_str(), items[1].id.as_str(), items[2].id.as_str(),
        ], "shuffle-off must restore the original order (deduped)");
        assert_eq!(q.pos, 0, "the playing A must land on its original position");
    }

    #[test]
    fn play_item_with_occurrence_index_lands_on_the_occurrence() {
        let items = alpha_items();
        let mut app = multi_app(items.clone());
        let queue = crate::queue::Queue::new(
            vec![items[0].clone(), items[1].clone(), items[0].clone(), items[2].clone()],
            0,
        );
        app.queue = Some(queue);
        app.play_item(&items[0].clone(), Some(2));
        let q = app.queue.as_ref().unwrap();
        assert_eq!(q.pos, 2, "the 2nd A occurrence must be selected");
    }

    #[test]
    fn duplicate_queue_next_item_excludes_other_a() {
        let items = alpha_items();
        let mut app = multi_app(items.clone());
        let mut queue = crate::queue::Queue::new(
            vec![items[0].clone(), items[1].clone(), items[0].clone(), items[2].clone()],
            2,
        );
        queue.shuffle = false;
        app.queue = Some(queue);
        app.current = Some(crate::app::CurrentPlay {
            item: items[0].clone(),
            paused: true,
            resume_from: None,
        });
        app.next_item();
        let q = app.queue.as_ref().unwrap();
        assert_eq!(q.pos, 3);
        assert_eq!(q.current().unwrap().id, items[2].id, "only the C tracks the second A");
    }

    #[test]
    fn fresh_start_does_not_build_whole_library_queue() {
        // A fresh start whose user plays a song from the songs view must
        // not leave a stale whole-library queue behind — building happens
        // only at play time from the visible rows.
        let app = multi_app(alpha_items());
        assert!(app.queue.is_none());
    }

    #[test]
    fn play_selected_from_filtered_search_replaces_queue_with_filtered_rows() {
        let items = alpha_items();
        let mut app = multi_app(items);
        app.current = None;
        // A whole-library/stale queue already sits in the app: playing a
        // song from the filtered search must replace it.
        app.queue = Some(crate::queue::Queue::new(alpha_items(), 0));
        app.nav.search = "ada".to_string();
        app.rebuild_view();
        let idx = app.view.iter().position(|r| r.kind == RowKind::Song && r.label == "Charlie Track").expect("filtered song row");
        app.selected = idx;
        let filtered_ids: Vec<String> = app.view.iter()
            .filter(|r| r.kind == RowKind::Song)
            .filter_map(|r| r.item_idx.map(|i| app.items[i].id.clone()))
            .collect();
        assert!(!filtered_ids.is_empty(), "search view must show song rows");
        let chosen_id = app.items[app.view[idx].item_idx.unwrap()].id.clone();
        app.play_selected();
        let q = app.queue.as_ref().expect("queue must be rebuilt from the filtered rows");
        let ids: Vec<String> = q.items.iter().map(|i| i.id.clone()).collect();
        assert_eq!(ids, filtered_ids, "queue must hold the filtered rows, got {ids:?}");
        let pos = ids.iter().position(|id| id == &chosen_id).unwrap();
        assert_eq!(pos, q.pos, "queue must start at the chosen song");
    }

    fn tracked(items: Vec<MediaItem>) -> Vec<MediaItem> {
        let mut items = items;
        // Give the album's two tracks disc/track numbers.
        if let Some(i) = items.iter_mut().find(|i| i.title == "Alpha Song") {
            i.disc_no = Some(1); i.track_no = Some(1);
        }
        if let Some(i) = items.iter_mut().find(|i| i.title == "Charlie Track") {
            i.disc_no = Some(1); i.track_no = Some(2);
        }
        items
    }

    #[test]
    fn entering_album_drill_enters_track_order() {
        let items = tracked(alpha_items());
        let mut app = multi_app(items);
        app.nav.section = Section::Albums;
        app.rebuild_view();
        let idx = app.view.iter().position(|r| r.kind == RowKind::Album && r.label == "Album A").expect("album row");
        app.selected = idx;
        app.dispatch(Action::Play);
        assert_eq!(app.nav.drill, Some(Drill::Album("album a\u{1f}ada artist".to_string())));
        assert_eq!(app.nav.song_sort, crate::nav::SongSort::Track, "entering an album drill defaults to track order");
        // The view sorts by disc then track (Alpha then Charlie).
        let labels: Vec<&str> = app.view.iter().filter(|r| r.kind == RowKind::Song).map(|r| r.label.as_str()).collect();
        assert_eq!(labels, vec!["Alpha Song", "Charlie Track"]);
    }

    #[test]
    fn entering_artist_drill_enters_track_order_and_groups_by_album() {
        let items = tracked(alpha_items());
        let mut app = multi_app(items);
        app.nav.section = Section::Artists;
        app.rebuild_view();
        let idx = app.view.iter().position(|r| r.kind == RowKind::Artist && r.label == "Ada Artist").expect("artist row");
        app.selected = idx;
        app.dispatch(Action::Play);
        assert_eq!(app.nav.drill, Some(Drill::Artist("ada artist".to_string())));
        assert_eq!(app.nav.song_sort, crate::nav::SongSort::Track, "entering an artist drill defaults to track order");
        // The view groups by album (back header, album header, two songs).
        assert_eq!(app.view[0].kind, RowKind::Header, "back header first");
        assert_eq!(app.view[1].kind, RowKind::Header, "album header");
        assert_eq!(app.view[1].label, "Album A");
        let labels: Vec<&str> = app.view.iter().filter(|r| r.kind == RowKind::Song).map(|r| r.label.as_str()).collect();
        assert_eq!(labels, vec!["Alpha Song", "Charlie Track"], "track order within the album");
    }

    #[test]
    fn enter_on_album_header_toggles_collapse_and_keeps_cursor_on_header() {
        let items = tracked(alpha_items());
        let mut app = multi_app(items);
        app.nav.section = Section::Artists;
        app.nav.drill = Some(Drill::Artist("ada artist".to_string()));
        app.rebuild_view();
        let header_idx = app.view.iter().position(|r| r.kind == RowKind::Header && r.label == "Album A").expect("album header");
        app.selected = header_idx;
        let before = app.view.iter().filter(|r| r.kind == RowKind::Song).count();
        assert_eq!(before, 2, "two songs in the one album");

        app.dispatch(Action::Play);
        assert!(app.nav.collapsed_albums.contains("Album A"), "collapse set records the header label");
        let after_collapse = app.view.iter().filter(|r| r.kind == RowKind::Song).count();
        assert_eq!(after_collapse, 0, "collapsed album hides its songs");
        assert_eq!(app.view[app.selected].kind, RowKind::Header);
        assert_eq!(app.view[app.selected].label, "Album A", "cursor stays on the album header");

        app.dispatch(Action::Play);
        assert!(!app.nav.collapsed_albums.contains("Album A"), "second Enter re-expands");
        let restored = app.view.iter().filter(|r| r.kind == RowKind::Song).count();
        assert_eq!(restored, 2, "re-expanded album shows its songs again");
    }

    #[test]
    fn enter_on_album_header_collapses_only_that_album() {
        let mut items = alpha_items();
        items.get_mut(2).unwrap().year = Some(1984);
        let mut app = multi_app(items);
        app.nav.section = Section::Artists;
        app.nav.drill = Some(Drill::Artist("ada artist".to_string()));
        app.rebuild_view();
        // Second album ("Album A" holds both items) — this album is dated,
        // so its header label carries the year.
        let header_idx = app.view.iter().position(|r| r.kind == RowKind::Header && r.label.starts_with("Album A")).expect("album header");
        app.selected = header_idx;
        app.dispatch(Action::Play);
        let labels: Vec<&str> = app.view.iter().filter(|r| r.kind == RowKind::Song).map(|r| r.label.as_str()).collect();
        assert!(labels.is_empty(), "collapse hides the whole album: {labels:?}");
    }

    #[test]
    fn s_cycles_track_title_artist_duration_inside_album_drill() {
        let items = tracked(alpha_items());
        let mut app = multi_app(items);
        app.nav.section = Section::Albums;
        app.nav.drill = Some(Drill::Album("album a\u{1f}ada artist".to_string()));
        app.nav.song_sort = crate::nav::SongSort::Track;
        app.rebuild_view();
        let order = [crate::nav::SongSort::Title, crate::nav::SongSort::Artist, crate::nav::SongSort::Duration, crate::nav::SongSort::Track];
        for expected in order {
            app.dispatch(Action::CycleSort);
            assert_eq!(app.nav.song_sort, expected);
        }
    }

    #[test]
    fn s_is_not_track_order_outside_album_drills() {
        let items = tracked(alpha_items());
        let mut app = multi_app(items);
        app.nav.section = Section::Songs;
        app.rebuild_view();
        app.dispatch(Action::CycleSort);
        assert_eq!(app.nav.song_sort, crate::nav::SongSort::Artist, "outside a drill, s cycles the usual order");
    }

    #[test]
    fn leaving_album_drill_restores_title_order() {
        let items = tracked(alpha_items());
        let mut app = multi_app(items);
        app.nav.section = Section::Albums;
        app.nav.drill = Some(Drill::Album("album a\u{1f}ada artist".to_string()));
        app.nav.song_sort = crate::nav::SongSort::Track;
        app.rebuild_view();
        app.dispatch(Action::Left);
        assert!(app.nav.drill.is_none());
        assert_eq!(app.nav.song_sort, crate::nav::SongSort::Title);
    }

    #[test]
    fn start_reindex_rereads_existing_files_without_skipping() {
        // Scratch library: an "audio" file that can't parse (a skip), plus a
        // pre-existing item in the app's items list. A full re-read must run
        // to completion and drop the stale item — the migrated rows get
        // re-read from disk rather than trusted from the cache.
        let dir = std::env::temp_dir().join(format!(
            "aurora-reindex-test-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("fake.mp3");
        std::fs::write(&file, b"not an audio file").unwrap();
        let cache = dir.join("art");
        let stale = MediaItem::new("stale".into(), "a".into(), "b".into(), 0, SourceType::Local, Some(file.clone()));
        let mut app = multi_app(vec![stale]);
        app.start_reindex(vec![dir.clone()], vec![], false, cache.clone());
        assert!(app.index_rx.is_some(), "reindex must start");
        for _ in 0..200 {
            app.poll_messages();
            if app.index_rx.is_none() { break; }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(app.index_rx.is_none(), "reindex must complete");
        assert_eq!(app.items.len(), 0, "unparseable file must not appear as an item; the stale item must be dropped by the re-read");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn index_run_writes_via_writer_thread_only() {
        // Scratch library: an unparseable file plus a pre-existing stale item.
        // A full re-read must complete through the DB writer thread; the UI
        // connection (app.db) must perform no write operations.
        let dir = std::env::temp_dir().join(format!(
            "aurora-writer-test-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("fake.mp3");
        std::fs::write(&file, b"not an audio file").unwrap();
        let cache = dir.join("art");
        let stale = MediaItem::new("stale".into(), "a".into(), "b".into(), 0, SourceType::Local, Some(file.clone()));
        let mut app = multi_app(vec![stale]);
        app.start_reindex(vec![dir.clone()], vec![], false, cache.clone());
        assert!(app.index_rx.is_some(), "reindex must start");
        for _ in 0..200 {
            app.poll_messages();
            if app.index_rx.is_none() { break; }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(app.index_rx.is_none(), "reindex must complete");
        assert_eq!(app.db.write_op_count(), 0, "UI thread must not write to the DB during a run");
        assert_eq!(app.items.len(), 0, "stale item must be dropped");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_apple_source_does_not_stop_local_job() {
        // Drive the message flow directly: local source done, then the
        // Apple source fails. The run must still complete.
        let dir = std::env::temp_dir().join(format!(
            "aurora-failed-apple-test-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cache = dir.join("art");
        let mut app = multi_app(Vec::new());
        app.index_config = Some((vec![dir.clone()], vec![], true, cache.clone()));
        app.start_index(vec![dir.clone()], vec![], true, cache.clone(), false);
        assert!(app.index_rx.is_some(), "reindex must start");
        app.handle_index_msg(IndexMsg::Done {
            source: crate::indexer::IndexSource::Local,
            live_paths: std::collections::HashSet::new(),
            apple_ok: false,
            apple_ids: None,
            ytm_ids: None,
        });
        app.handle_index_msg(IndexMsg::Failed {
            source: crate::indexer::IndexSource::Apple,
            error: "music unavailable (test)".into(),
        });
        for _ in 0..200 {
            app.poll_messages();
            if app.index_rx.is_none() { break; }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(app.index_rx.is_none(), "run must complete despite the apple failure");
        assert!(app.index_status.contains("apple"), "index status must record the apple failure, got: {}", app.index_status);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn index_run_completes_after_jobs_disconnect_with_writes_in_flight() {
        // Regression: the per-source index jobs can exit (and the channel
        // disconnect) while the writer is still applying earlier writes.
        // The drain loop must not treat that disconnect as "run over" —
        // clearing index_rx early silently skips the index-done record and
        // the YouTube Music playlists import. The run must complete once
        // the writer drains.
        let mut app = multi_app(Vec::new());
        app.expected_sources = 1;
        app.sources_done = 1;
        let (tx, rx) = std::sync::mpsc::channel::<IndexMsg>();
        app.index_rx = Some(rx);
        drop(tx);
        app.pending_writer = 3;
        app.poll_messages();
        assert!(app.index_rx.is_some(), "channel disconnect must not clear index_rx while writes are in flight");
        assert!(!app.index_status.contains("indexed"), "run must not complete while writes are in flight, got: {}", app.index_status);
        app.handle_writer_ack("upsert", Ok(()));
        app.handle_writer_ack("upsert", Ok(()));
        app.handle_writer_ack("upsert", Ok(()));
        assert!(app.index_rx.is_none(), "run must complete once the writer drains");
        assert!(app.index_status.contains("indexed"), "run must report completion, got: {}", app.index_status);
    }

    #[test]
    fn play_selected_from_drilled_album_replaces_queue() {
        let items = alpha_items();
        let mut app = multi_app(items);
        app.queue = Some(crate::queue::Queue::new(alpha_items(), 0));
        app.nav.drill = Some(Drill::Album("album a\u{1f}ada artist".to_string()));
        app.rebuild_view();
        let filtered_ids: Vec<String> = app.view.iter()
            .filter(|r| r.kind == RowKind::Song)
            .filter_map(|r| r.item_idx.map(|i| app.items[i].id.clone()))
            .collect();
        assert_eq!(filtered_ids.len(), 2, "drill must filter the view to the album: {filtered_ids:?}");
        let idx = app.view.iter().position(|r| r.kind == RowKind::Song && r.label == "Charlie Track").expect("drilled song row");
        app.selected = idx;
        let chosen_id = app.items[app.view[idx].item_idx.unwrap()].id.clone();
        app.play_selected();
        let q = app.queue.as_ref().expect("queue must be rebuilt from the drilled rows");
        let ids: Vec<String> = q.items.iter().map(|i| i.id.clone()).collect();
        assert_eq!(ids, filtered_ids, "queue must hold the drilled rows, got {ids:?}");
        let pos = ids.iter().position(|id| id == &chosen_id).unwrap();
        assert_eq!(pos, q.pos, "queue must start at the chosen song");
    }

    #[test]
    fn play_selected_with_duplicate_song_in_view_starts_at_pressed_row() {
        let mk = |t: &str, d: i64| MediaItem::new(t.to_string(), "Ada Artist".to_string(), "Album A".to_string(), d, SourceType::Local, None);
        // Two rows reference items with the same id ("Song" appears twice).
        let items = vec![mk("Song", 100), mk("Other", 100), mk("Song", 100)];
        assert_eq!(items[0].id, items[2].id, "fixture must have the same song twice");
        let mut app = multi_app(items);
        app.view = vec![
            nav::ViewRow { kind: RowKind::Song, label: "Song".to_string(), detail: String::new(), item_idx: Some(0), queue_idx: None, drill: None },
            nav::ViewRow { kind: RowKind::Song, label: "Other".to_string(), detail: String::new(), item_idx: Some(1), queue_idx: None, drill: None },
            nav::ViewRow { kind: RowKind::Song, label: "Song".to_string(), detail: String::new(), item_idx: Some(2), queue_idx: None, drill: None },
        ];
        app.selected = 0;
        app.play_selected();
        let q = app.queue.as_ref().expect("queue must be rebuilt");
        assert_eq!(q.pos, 0, "queue must start at the pressed (first) row, got pos {}", q.pos);
    }

    // --- C1: session persistence on every exit path ---

    #[test]
    fn quit_with_pending_load_saves_session() {
        // Quit lands while the load is still in flight: the queue and the
        // pending item must survive in the session, not vanish.
        let items = alpha_items();
        let mut app = multi_app(items.clone());
        app.queue = Some(crate::queue::Queue::new(items.clone(), 0));
        app.pending_load = Some(items[1].clone());
        app.pending_load_seq = Some(1);
        app.shutdown("quit");
        let saved = crate::session::load(&app.db).expect("session must be saved during a pending load");
        assert_eq!(saved.queue_ids, items.iter().map(|i| i.id.clone()).collect::<Vec<_>>());
        assert_eq!(saved.item_id, items[1].id, "the pending load's item must be the saved item");
        assert_eq!(saved.pos, 0);
    }

    #[test]
    fn quit_after_apple_stopped_detach_saves_queue() {
        // Quit after an Apple `stopped` detach (current is None): the queue
        // is still saved; the cursor's item is the saved session item.
        let items = alpha_items();
        let mut app = multi_app(items.clone());
        app.queue = Some(crate::queue::Queue::new(items.clone(), 1));
        app.current = None;
        app.shutdown("quit");
        let saved = crate::session::load(&app.db).expect("session must be saved after a stopped detach");
        assert_eq!(saved.queue_ids.len(), 3, "the queue must survive the quit");
        assert_eq!(saved.pos, 1, "the cursor's position must survive");
        assert_eq!(saved.item_id, items[1].id, "the queue cursor's item must be the saved item");
    }

    #[test]
    fn quit_during_music_app_closed_saves_queue() {
        // Music.app closed: the app freezes the clock and keeps `current`
        // with the resume point. Quit must still save the session.
        let item = apple_item();
        let mut app = multi_app(vec![item.clone()]);
        app.queue = Some(crate::queue::Queue::new(vec![item.clone()], 0));
        app.current = Some(CurrentPlay { item: item.clone(), paused: true, resume_from: Some(30.0) });
        app.shutdown("quit");
        let saved = crate::session::load(&app.db).expect("session must save while Music.app is closed");
        assert_eq!(saved.item_id, item.id);
        assert_eq!(saved.queue_ids, vec![item.id]);
    }

    #[test]
    fn autosave_after_queue_edit_survives_app_drop() {
        // A queue change with no quit at all must persist the session — a
        // kill or terminal close loses at most seconds.
        let items = alpha_items();
        let mut app = multi_app(items.clone());
        app.queue = Some(crate::queue::Queue::new(items.clone(), 0));
        app.current = Some(CurrentPlay { item: items[0].clone(), paused: false, resume_from: None });
        let extra = MediaItem::new("Delta Song".to_string(), "Ada Artist".to_string(), "Album A".to_string(), 400, SourceType::Local, None);
        app.add_to_queue_item(&extra);
        let saved = crate::session::load(&app.db).expect("session must survive a kill without quit");
        assert_eq!(saved.queue_ids.len(), 4, "the appended track must survive the app without quit");
    }

    #[test]
    fn autosave_after_track_change_survives_app_drop() {
        // A track change (load dispatched) must persist the session with the
        // new queue/position, even if the app is dropped mid-load.
        let items = alpha_items();
        let mut app = multi_app(items.clone());
        app.current = Some(CurrentPlay { item: items[0].clone(), paused: false, resume_from: None });
        app.play_item(&items[1], None);
        let saved = crate::session::load(&app.db).expect("session must survive a kill during a load");
        assert_eq!(saved.item_id, items[1].id, "the new track must be the saved item");
    }

    #[test]
    fn clear_queue_then_quit_deletes_session() {
        // The cleared queue must stay cleared across a quit — the saved
        // session is deleted, not resurrected.
        let items = alpha_items();
        let mut app = multi_app(items.clone());
        app.queue = Some(crate::queue::Queue::new(items.clone(), 0));
        app.current = Some(CurrentPlay { item: items[0].clone(), paused: false, resume_from: None });
        app.confirm_clear_queue();
        app.shutdown("quit");
        assert!(crate::session::load(&app.db).is_none(), "a cleared queue must delete the saved session");
    }

    #[test]
    fn clear_queue_opens_confirm_then_empties_keeping_current_track() {
        let items = alpha_items();
        let mut app = multi_app(items);
        app.queue = Some(crate::queue::Queue::new(alpha_items(), 1));
        app.current = Some(CurrentPlay { item: alpha_items()[1].clone(), paused: false, resume_from: None });
        let (cmd_tx, _cmd_rx) = std::sync::mpsc::channel();
        let (_evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        app.dispatch(Action::ClearQueue);
        assert!(matches!(app.overlay, crate::overlay::Overlay::ClearQueueConfirm), "clear-queue must open a confirmation");
        app.confirm_clear_queue();
        assert!(app.queue.is_none(), "queue must be empty after the confirm");
        assert!(app.current.is_some(), "current track must keep playing");
        assert_eq!(app.status, "queue cleared");
    }

    #[test]
    fn clear_queue_sends_empty_mirror_sync_once_playback_started() {
        let item = apple_item();
        let (db, dbf) = test_db();
        let mut app = App::new(db, vec![item.clone()], dbf, None, None);
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (_evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        app.queue = Some(crate::queue::Queue::new(vec![item.clone()], 0));
        app.current = Some(CurrentPlay { item, paused: false, resume_from: None });
        app.dispatch(Action::ClearQueue);
        app.confirm_clear_queue();
        assert!(app.queue.is_none());
        let mut syncs = Vec::new();
        while let Ok(cmd) = cmd_rx.try_recv() {
            if let crate::player::Command::QueueSync(pids, _) = cmd { syncs.push(pids); }
        }
        assert_eq!(syncs, vec![Vec::<String>::new()], "clear-queue must empty the Music.app mirror playlist");
    }

    #[test]
    fn clear_queue_noop_when_already_empty() {
        let mut app = multi_app(alpha_items());
        app.dispatch(Action::ClearQueue);
        assert!(matches!(app.overlay, crate::overlay::Overlay::None), "no confirmation when the queue is empty");
        assert_eq!(app.status, "queue is empty");
    }

    #[test]
    fn clear_queue_is_palette_only_with_no_key_binding() {
        assert!(crate::action::key_labels(&default_keymap_for_test(), crate::action::Action::ClearQueue).is_empty(),
            "clear-queue must never be bound to a single keypress");
    }

    fn default_keymap_for_test() -> crate::action::Keymap {
        crate::action::default_keymap()
    }


    // --- Q2: verified mirror windows ---

    fn q_app() -> (App, std::sync::mpsc::Sender<crate::player::Event>, std::sync::mpsc::Receiver<crate::player::Command>) {
        let item = apple_item();
        let (db, dbf) = test_db();
        let mut app = test_app(db, dbf, item.clone());
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        (app, evt_tx, cmd_rx)
    }

    #[test]
    fn mirror_sync_ok_verified_sets_verified_key() {
        let (mut app, evt_tx, _cmd_rx) = q_app();
        let epoch = app.bump_mirror_epoch();
        let pids = vec!["5818CD3F0E2640D4".to_string(), "NEXT-PID".to_string()];
        let _ = evt_tx.send(crate::player::Event::QueueSyncOk { epoch, pids: pids.clone(), actual: pids.clone(), missing: Vec::new() });
        app.poll_player_events();
        assert_eq!(app.mirror_sync_key, Some(pids), "verified mirror must set the key");
    }

    #[test]
    fn mirror_sync_ok_stale_epoch_is_discarded() {
        let (mut app, evt_tx, _cmd_rx) = q_app();
        let stale = app.bump_mirror_epoch();
        let _ = evt_tx.send(crate::player::Event::QueueSyncOk { epoch: stale, pids: vec!["A".to_string()], actual: vec!["A".to_string()], missing: Vec::new() });
        app.bump_mirror_epoch(); // UI moved on — the old event is now stale
        let current = vec!["CURRENT".to_string()];
        app.mirror_sync_key = Some(current.clone());
        app.poll_player_events();
        assert_eq!(app.mirror_sync_key, Some(current), "a superseded sync must never set or clear the key");
    }

    #[test]
    fn mirror_sync_ok_partial_clears_key_and_reports() {
        let (mut app, evt_tx, _cmd_rx) = q_app();
        app.mirror_sync_key = Some(vec!["OLD".to_string()]);
        let epoch = 1;
        app.mirror_epoch = epoch;
        let pids = vec!["A".to_string(), "B".to_string(), "C".to_string()];
        let _ = evt_tx.send(crate::player::Event::QueueSyncOk { epoch, pids, actual: vec!["A".to_string(), "C".to_string()], missing: vec!["B".to_string()] });
        app.poll_player_events();
        assert_eq!(app.mirror_sync_key, None);
        assert!(app.status.contains("queue mirror incomplete"), "status: {}", app.status);
        assert!(app.status.contains("B"), "missing entry must be surfaced, status: {}", app.status);
    }

    #[test]
    fn missing_first_entry_never_sets_verified_key() {
        let (mut app, evt_tx, _cmd_rx) = q_app();
        app.queue = Some(crate::queue::Queue::new(vec![apple_item(), apple_item()], 0));
        let epoch = 1;
        app.mirror_epoch = epoch;
        let pids = vec!["PID-A".to_string(), "PID-B".to_string()];
        let _ = evt_tx.send(crate::player::Event::QueueSyncOk { epoch, pids, actual: vec!["PID-B".to_string()], missing: vec!["PID-A".to_string()] });
        app.poll_player_events();
        assert_eq!(app.mirror_sync_key, None);
        assert!(app.status.contains("PID-A"), "missing first entry must be surfaced, status: {}", app.status);
        // The cursor must not silently skip ahead to the unavailable track.
        let pos = app.queue.as_ref().map(|q| q.pos);
        assert_eq!(pos, Some(0), "cursor must not move past the unavailable track");
    }

    #[test]
    fn missing_middle_entry_never_sets_verified_key() {
        let (mut app, evt_tx, _cmd_rx) = q_app();
        let epoch = 1;
        app.mirror_epoch = epoch;
        let pids = vec!["PID-A".to_string(), "PID-B".to_string(), "PID-C".to_string()];
        let _ = evt_tx.send(crate::player::Event::QueueSyncOk { epoch, pids, actual: vec!["PID-A".to_string(), "PID-C".to_string()], missing: vec!["PID-B".to_string()] });
        app.poll_player_events();
        assert_eq!(app.mirror_sync_key, None);
        assert!(app.status.contains("PID-B"), "missing middle entry must be surfaced, status: {}", app.status);
    }

    #[test]
    fn mirror_sync_failed_clears_key_and_reports() {
        let (mut app, evt_tx, _cmd_rx) = q_app();
        app.mirror_sync_key = Some(vec!["OLD".to_string()]);
        let epoch = 1;
        app.mirror_epoch = epoch;
        let _ = evt_tx.send(crate::player::Event::QueueSyncFailed { epoch, pids: vec!["A".to_string()], message: "Music.app exploded".to_string() });
        app.poll_player_events();
        assert_eq!(app.mirror_sync_key, None);
        assert!(app.status.contains("queue mirror failed"), "status: {}", app.status);
    }

    #[test]
    fn loaded_mirror_verified_sets_key_and_partial_clears() {
        let item = apple_item();
        let item2 = apple_item();
        let pids = vec!["5818CD3F0E2640D4".to_string(), "NEXT-PID".to_string()];

        // Verified load mirror.
        let (mut app, evt_tx, _cmd_rx) = q_app();
        app.pending_load_seq = Some(1);
        let report = crate::driver::QueueSyncReport { actual: pids.clone(), missing: Vec::new() };
        let _ = evt_tx.send(crate::player::Event::Loaded { seq: 1, item: item.clone(), position: 0.0, duration: 10.0, mirror: Some((pids.clone(), report)) });
        app.poll_player_events();
        assert_eq!(app.mirror_sync_key, Some(pids.clone()));

        // Partial load mirror — never trusted.
        let (mut app, evt_tx, _cmd_rx) = q_app();
        app.pending_load_seq = Some(1);
        let report = crate::driver::QueueSyncReport { actual: pids[..1].to_vec(), missing: vec![pids[1].clone()] };
        let _ = evt_tx.send(crate::player::Event::Loaded { seq: 1, item: item2.clone(), position: 0.0, duration: 10.0, mirror: Some((pids.clone(), report)) });
        app.poll_player_events();
        assert_eq!(app.mirror_sync_key, None);
        assert!(app.status.contains("queue mirror incomplete"), "status: {}", app.status);
    }

    #[test]
    fn ambiguous_follow_is_not_applied() {
        let current = apple_item();
        let mut dup_a = apple_item(); dup_a.music_id = Some("DUP-PID".to_string()); dup_a.id = "dup-a".to_string(); dup_a.title = "dup a".to_string();
        let mut dup_b = apple_item(); dup_b.music_id = Some("DUP-PID".to_string()); dup_b.id = "dup-b".to_string(); dup_b.title = "dup b".to_string();
        let (db, dbf) = test_db();
        let mut app = test_app(db, dbf, current.clone());
        app.queue = Some(crate::queue::Queue::new(vec![current.clone(), dup_a, dup_b], 0));
        app.current = Some(CurrentPlay { item: current.clone(), paused: false, resume_from: None });
        app.handle_apple_state(3.0, 180.0, "playing".to_string(), false, "DUP-PID".to_string());
        assert!(app.current.as_ref().unwrap().item.id == current.id, "ambiguous occurrence must not be adopted");
        assert!(app.status.contains("2 occurrences"), "status: {}", app.status);
    }

    #[test]
    fn ambiguous_adopt_is_not_applied() {
        let mut dup_a = apple_item(); dup_a.music_id = Some("DUP-PID".to_string()); dup_a.id = "dup-a".to_string(); dup_a.title = "dup a".to_string();
        let mut dup_b = apple_item(); dup_b.music_id = Some("DUP-PID".to_string()); dup_b.id = "dup-b".to_string(); dup_b.title = "dup b".to_string();
        let (db, dbf) = test_db();
        let mut app = test_app(db, dbf, dup_a.clone());
        app.queue = Some(crate::queue::Queue::new(vec![dup_a, dup_b], 0));
        app.current = None;
        app.handle_apple_state(3.0, 180.0, "playing".to_string(), false, "DUP-PID".to_string());
        assert!(app.current.is_none(), "ambiguous adoption must not set current");
        assert!(app.status.contains("2 occurrences"), "status: {}", app.status);
    }

    // --- Q2: per-edit sync windows ---

    fn apple_multi_app(n: usize) -> (App, std::sync::mpsc::Receiver<crate::player::Command>) {
        let items: Vec<MediaItem> = (0..n).map(|i| {
            let mut it = apple_item();
            it.id = format!("a-{i}");
            it.title = format!("track {i}");
            it.music_id = Some(format!("PID-{i}"));
            it
        }).collect();
        let (db, dbf) = test_db();
        let mut app = App::new(db, items.clone(), dbf, None, None);
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (_evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        app.queue = Some(crate::queue::Queue::new(items.clone(), 0));
        app.current = Some(CurrentPlay { item: items[0].clone(), paused: false, resume_from: None });
        (app, cmd_rx)
    }

    fn drain_syncs(cmd_rx: &std::sync::mpsc::Receiver<crate::player::Command>) -> Vec<Vec<String>> {
        let mut out = Vec::new();
        while let Ok(cmd) = cmd_rx.try_recv() {
            if let crate::player::Command::QueueSync(pids, _) = cmd { out.push(pids); }
        }
        out
    }

    #[test]
    fn shuffle_toggle_sends_sync_with_same_pid_set() {
        let (mut app, cmd_rx) = apple_multi_app(3);
        app.toggle_shuffle();
        let syncs = drain_syncs(&cmd_rx);
        assert_eq!(syncs.len(), 1, "shuffle must emit exactly one sync");
        let mut got = syncs[0].clone();
        got.sort();
        assert_eq!(got, vec!["PID-0".to_string(), "PID-1".to_string(), "PID-2".to_string()],
            "shuffle must mirror the same window in the new order: {got:?}");
    }

    #[test]
    fn queue_move_sends_sync_with_reordered_window() {
        let (mut app, cmd_rx) = apple_multi_app(3);
        app.nav.section = Section::Queue;
        app.rebuild_view();
        let idx = app.view.iter().position(|r| r.kind == RowKind::Song && r.queue_idx == Some(2)).expect("queue row for 3rd item");
        app.selected = idx;
        app.queue_move(-1);
        let syncs = drain_syncs(&cmd_rx);
        assert_eq!(syncs.len(), 1);
        assert_eq!(syncs[0], vec!["PID-0", "PID-2", "PID-1"], "window must follow the reordered queue");
    }

    #[test]
    fn queue_remove_sends_sync_with_remaining_window() {
        let (mut app, cmd_rx) = apple_multi_app(3);
        app.nav.section = Section::Queue;
        app.rebuild_view();
        let idx = app.view.iter().position(|r| r.kind == RowKind::Song && r.queue_idx == Some(1)).expect("queue row for 2nd item");
        app.selected = idx;
        app.queue_remove();
        let syncs = drain_syncs(&cmd_rx);
        assert_eq!(syncs.len(), 1);
        assert_eq!(syncs[0], vec!["PID-0", "PID-2"], "removed entry must not be mirrored, got {:?}", syncs[0]);
    }

    #[test]
    fn play_next_item_sends_sync_with_inserted_window() {
        let (mut app, cmd_rx) = apple_multi_app(3);
        let mut item = apple_item();
        item.id = "d".to_string();
        item.title = "D".to_string();
        item.music_id = Some("PID-3".to_string());
        app.play_next_item(&item);
        let syncs = drain_syncs(&cmd_rx);
        assert_eq!(syncs.len(), 1);
        assert_eq!(syncs[0], vec!["PID-0", "PID-3", "PID-1", "PID-2"],
            "inserted item must lead the mirrored window, got {:?}", syncs[0]);
    }

    #[test]
    fn verified_adopt_adopts_unique_queued_track() {
        let mut second = apple_item(); second.music_id = Some("B-PID".to_string()); second.id = "b-id".to_string(); second.title = "b".to_string();
        let current = apple_item();
        let (db, dbf) = test_db();
        let mut app = test_app(db, dbf, current.clone());
        app.queue = Some(crate::queue::Queue::new(vec![current.clone(), second.clone()], 0));
        app.current = None;
        app.mirror_sync_key = Some(vec!["B-PID".to_string()]);
        app.handle_apple_state(3.0, 180.0, "playing".to_string(), false, "B-PID".to_string());
        assert_eq!(app.current.as_ref().map(|c| c.item.id.as_str()), Some("b-id"),
            "verified unique adopt must adopt the queue track");
    }

    #[test]
    fn unverified_adopt_is_not_applied() {
        let mut second = apple_item(); second.music_id = Some("B-PID".to_string()); second.id = "b-id".to_string(); second.title = "b".to_string();
        let current = apple_item();
        let (db, dbf) = test_db();
        let mut app = test_app(db, dbf, current.clone());
        app.queue = Some(crate::queue::Queue::new(vec![current.clone(), second.clone()], 0));
        app.current = None;
        // No verified mirror: the active order is unproven.
        app.handle_apple_state(3.0, 180.0, "playing".to_string(), false, "B-PID".to_string());
        assert!(app.current.is_none(), "unverified adopt must not stand in for the queue");
        assert!(app.status.contains("B-PID") || app.status.contains("unverified"), "status: {}", app.status);
    }

    // --- Q3: one next-track decision; stale loads/EOFs are discarded ---

    #[test]
    fn stale_loaded_and_eof_are_discarded_after_final_control() {
        let first = local_item("first", 60);
        let second = local_item("second", 120);
        let third = local_item("third", 90);
        let (db, dbf) = test_db();
        let mut app = test_app(db, dbf, first.clone());
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        app.queue = Some(crate::queue::Queue::new(vec![first.clone(), second.clone(), third.clone()], 0));

        // Two fast dispatches — the second supersedes the first load.
        app.play_item(&first, None);
        app.play_item(&second, None);
        let pending = app.pending_load.as_ref().map(|i| i.id.clone());
        assert_eq!(pending.as_deref(), Some(second.id.as_str()));
        assert_eq!(app.pending_load_seq, Some(2));

        // A stale Loaded from the superseded first load must be discarded.
        let seq1_loaded = crate::player::Event::Loaded { seq: 1, item: first.clone(), position: 0.0, duration: 60.0, mirror: None };
        let _ = evt_tx.send(seq1_loaded);
        app.poll_player_events();
        assert!(app.current.is_none(), "stale Loaded must not set current");
        assert_eq!(app.pending_load.as_ref().map(|i| i.id.as_str()), Some(second.id.as_str()));

        // A stale TrackEnd from the superseded load must not arms pending_eof.
        let stale_eof = crate::player::Event::TrackEnd { reason: "eof".to_string(), seq: 1 };
        let _ = evt_tx.send(stale_eof);
        app.poll_player_events();
        assert!(app.pending_eof.is_none(), "stale TrackEnd must not arm pending_eof");

        // The real load lands — current is set.
        let real_loaded = crate::player::Event::Loaded { seq: 2, item: second.clone(), position: 0.0, duration: 120.0, mirror: None };
        let _ = evt_tx.send(real_loaded);
        app.poll_player_events();
        assert_eq!(app.current.as_ref().map(|c| c.item.id.as_str()), Some(second.id.as_str()));
        assert!(app.pending_load.is_none(), "pending_load must clear on the real Loaded");

        // A late TrackEnd from the superseded first load must never advance.
        let late_eof = crate::player::Event::TrackEnd { reason: "eof".to_string(), seq: 1 };
        let _ = evt_tx.send(late_eof);
        app.poll_player_events();
        assert_eq!(app.current.as_ref().map(|c| c.item.id.as_str()), Some(second.id.as_str()));
        assert_eq!(app.queue.as_ref().unwrap().pos, 1, "stale TrackEnd must not advance the queue");
        let _ = cmd_rx.try_iter().collect::<Vec<_>>();
    }

    #[test]
    fn apple_stopped_tick_advances_once_and_ignores_stale_tick() {
        let current = apple_item();
        let mut next = apple_item();
        next.id = "next-id".to_string();
        next.title = "next".to_string();
        next.music_id = Some("NEXT-PID".to_string());
        let (db, dbf) = test_db();
        let mut app = test_app(db, dbf, current.clone());
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (_evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        app.queue = Some(crate::queue::Queue::new(vec![current.clone(), next.clone()], 0));
        app.current = Some(CurrentPlay { item: current.clone(), paused: false, resume_from: None });
        app.current_load_seq = Some(1);

        // A stopped tick from a superseded load (old/mismatched id) must be dropped.
        app.handle_apple_state(0.0, 180.0, "stopped".to_string(), false, "OLD-PID".to_string());
        assert!(app.current.is_some(), "stale stopped tick must not advance the queue");
        let mut cmds: Vec<_> = cmd_rx.try_iter().collect();
        assert!(cmds.iter().all(|c| !matches!(c, crate::player::Command::LoadInQueue(..) | crate::player::Command::LoadAndPlay(..))),
            "stale stopped tick must not dispatch a load: {:?}", cmds);

        // The real stopped tick advances the queue exactly once.
        app.last_watcher_state = Some("stopped".to_string());
        app.auto_advance_if_needed();
        cmds.clear();
        cmds = cmd_rx.try_iter().collect();
        assert!(cmds.iter().any(|c| matches!(c, crate::player::Command::LoadInQueue(..))),
            "expected a LoadInQueue for the next track, sent: {:?}", cmds);

        // A repeat/late stopped tick must not re-arm the advance.
        app.last_watcher_state = Some("stopped".to_string());
        app.auto_advance_if_needed();
        let cmds: Vec<_> = cmd_rx.try_iter().collect();
        assert!(!cmds.iter().any(|c| matches!(c, crate::player::Command::LoadInQueue(..) | crate::player::Command::LoadAndPlay(..))),
            "repeat/late stopped tick must not re-arm: {:?}", cmds);
    }

    #[test]
    fn apple_50th_to_51st_entry_is_not_dropped_by_the_window() {
        // 52 Apple items; position at the 50th — the window must still
        // carry the 51st when the natural end dispatches the next load.
        let items: Vec<MediaItem> = (0..52).map(|i| {
            let mut it = apple_item();
            it.id = format!("a-{i}");
            it.title = format!("track {i}");
            it.music_id = Some(format!("PID-{i}"));
            it
        }).collect();
        let (db, dbf) = test_db();
        let mut app = App::new(db, items.clone(), dbf, None, None);
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (_evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        app.queue = Some(crate::queue::Queue::new(items.clone(), 49));
        app.current = Some(CurrentPlay { item: items[49].clone(), paused: false, resume_from: None });
        let next = &items[50];
        app.play_item(next, Some(50));
        let cmds: Vec<_> = cmd_rx.try_iter().collect();
        let load = cmds.iter().find_map(|c| match c {
            crate::player::Command::LoadInQueue(item, window, _seq) => Some((item.id.clone(), window.clone())),
            _ => None,
        }).unwrap_or_else(|| panic!("expected a LoadInQueue command, sent: {:?}", cmds));
        assert_eq!(load.0, "a-50");
        assert!(load.1.contains(&"PID-50".to_string()) && load.1.contains(&"PID-51".to_string()),
            "the window from the 50th must carry the 51st entry, got {:?}", load.1);
    }

    #[test]
    fn superseded_load_tick_is_discarded_entirely() {
        // Two dispatches: load A, then load B (A superseded). A tick carrying
        // A's identity must be dropped entirely — it must not count toward
        // B's pending confirmation, never be followed and never advance the
        // queue. B must still confirm from its own tick.
        let first = apple_item();   // music_id 5818CD3F...
        let mut second = apple_item();
        second.id = "second-id".to_string();
        second.title = "second".to_string();
        second.music_id = Some("SECOND-PID".to_string());
        let (db, dbf) = test_db();
        let mut app = test_app(db, dbf, first.clone());
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (_evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        app.queue = Some(crate::queue::Queue::new(vec![first.clone(), second.clone()], 0));

        // First dispatch: load the first item.
        app.play_item(&first, Some(0));
        let _ = cmd_rx.try_iter().count();
        // Second dispatch: load the second item — the first becomes dead.
        app.play_item(&second, Some(1));
        let _ = cmd_rx.try_iter().count();

        // A tick from the superseded first load is dropped entirely.
        app.handle_apple_state(10.0, 180.0, "playing".to_string(), false, "5818CD3F0E2640D4".to_string());
        assert!(app.current.is_none(), "superseded tick must not set current");
        assert!(app.pending_load.is_some(), "superseded tick must not clear the pending load");
        assert!(app.pending_load_seq.is_some(), "superseded tick must not clear the pending seq");
        let cmds: Vec<_> = cmd_rx.try_iter().collect();
        assert!(cmds.is_empty(), "superseded tick must dispatch nothing: {:?}", cmds);

        // B confirms from its own tick.
        app.handle_apple_state(10.0, 180.0, "playing".to_string(), false, "SECOND-PID".to_string());
        let confirmed = app.current.as_ref().map(|c| c.item.id.clone());
        assert_eq!(confirmed.as_deref(), Some("second-id"), "pending load must confirm");
    }

    #[test]
    fn apple_to_local_handoff_discards_apple_ticks_and_local_loaded() {
        // Apple load dispatched → superseded by a local load. The Apple
        // watcher must not confirm or advance the local load; the local
        // Loaded event must win.
        let apple = apple_item();
        let local = local_item("local-third", 90);
        let (db, dbf) = test_db();
        let mut app = test_app(db, dbf, apple.clone());
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        app.queue = Some(crate::queue::Queue::new(vec![apple.clone(), local.clone()], 0));

        // Dispatch Apple.
        app.play_item(&apple, Some(0));
        let _ = cmd_rx.try_iter().count();
        // Dispatch local — supersedes the Apple load.
        app.play_item(&local, Some(1));
        let _ = cmd_rx.try_iter().count();

        // A tick from the dead Apple load is dropped entirely.
        app.handle_apple_state(10.0, 180.0, "playing".to_string(), false, "5818CD3F0E2640D4".to_string());
        assert!(app.pending_load.as_ref().map(|i| i.id.as_str()) == Some(local.id.as_str()),
            "superseded Apple tick must not disturb the local pending load");
        assert!(app.current.is_none(), "superseded Apple tick must not confirm");

        // The local Loaded event wins.
        let loaded = crate::player::Event::Loaded { seq: 2, item: local.clone(), position: 0.0, duration: 90.0, mirror: None };
        let _ = evt_tx.send(loaded);
        app.poll_player_events();
        assert_eq!(app.current.as_ref().map(|c| c.item.id.as_str()), Some(local.id.as_str()),
            "local Loaded must set current after the handoff");
    }

    #[test]
    fn local_to_apple_handoff_discards_stale_local_loaded() {
        // Local load dispatched → superseded by an Apple load. The stale
        // local Loaded must be discarded; the Apple confirm must win.
        let local = local_item("local-first", 60);
        let apple = apple_item();
        let (db, dbf) = test_db();
        let mut app = test_app(db, dbf, local.clone());
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        app.queue = Some(crate::queue::Queue::new(vec![local.clone(), apple.clone()], 0));

        // Dispatch local.
        app.play_item(&local, Some(0));
        let _ = cmd_rx.try_iter().count();
        // Dispatch Apple — supersedes the local load (superseded id is None).
        app.play_item(&apple, Some(1));
        let _ = cmd_rx.try_iter().count();

        // The stale local Loaded (seq 1) is discarded.
        let stale_loaded = crate::player::Event::Loaded { seq: 1, item: local.clone(), position: 0.0, duration: 60.0, mirror: None };
        let _ = evt_tx.send(stale_loaded);
        app.poll_player_events();
        assert!(app.current.is_none(), "stale local Loaded must be discarded");
        assert!(app.pending_load.as_ref().map(|i| i.id.as_str()) == Some(apple.id.as_str()),
            "Apple pending load must survive a stale local Loaded");

        // The Apple confirm sets current.
        app.handle_apple_state(10.0, 180.0, "playing".to_string(), false, "5818CD3F0E2640D4".to_string());
        let confirmed = app.current.as_ref().map(|c| c.item.id.clone());
        assert_eq!(confirmed.as_deref(), Some(apple.id.as_str()), "Apple confirm must set current");
    }

    #[test]
    fn paused_tick_does_not_trigger_track_change() {
        // A paused tick for the current track must not trigger a follow,
        // an advance, or a track change.
        let current = apple_item();
        let mut next = apple_item();
        next.id = "next-id".to_string();
        next.music_id = Some("NEXT-PID".to_string());
        let (db, dbf) = test_db();
        let mut app = test_app(db, dbf, current.clone());
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (_evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        app.queue = Some(crate::queue::Queue::new(vec![current.clone(), next.clone()], 0));
        app.current = Some(CurrentPlay { item: current.clone(), paused: false, resume_from: None });
        app.current_load_seq = Some(1);

        app.handle_apple_state(179.9, 180.0, "paused".to_string(), true, "5818CD3F0E2640D4".to_string());
        let cmds: Vec<_> = cmd_rx.try_iter().collect();
        assert!(cmds.is_empty(), "paused tick must not dispatch a load: {:?}", cmds);
        assert!(app.current.is_some(), "paused tick must not clear the current track");
        assert_eq!(app.queue.as_ref().unwrap().pos, 0, "paused tick must not advance the queue");
        assert!(app.current.as_ref().map(|c| c.paused).unwrap_or(false),
            "paused state must be preserved on the current track");
    }

    // --- Q4: Clear Queue sticks ---

    fn q4_app(items: Vec<MediaItem>, pos: usize) -> (App, std::sync::mpsc::Sender<crate::player::Event>, std::sync::mpsc::Receiver<crate::player::Command>) {
        let (db, dbf) = test_db();
        let mut app = App::new(db, items.clone(), dbf, None, None);
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        app.queue = Some(crate::queue::Queue::new(items.clone(), pos));
        app.current = Some(CurrentPlay { item: items[pos].clone(), paused: false, resume_from: None });
        (app, evt_tx, cmd_rx)
    }

    #[test]
    fn clear_queue_then_next_does_not_resurrect_library_fallback() {
        let items = alpha_items();
        let (mut app, _evt_tx, cmd_rx) = q4_app(items.clone(), 0);
        app.confirm_clear_queue();
        // Next after the clear must not fall back to the library.
        app.next_item();
        let cmds: Vec<_> = cmd_rx.try_iter().collect();
        assert!(!cmds.iter().any(|c| matches!(c, crate::player::Command::LoadInQueue(..) | crate::player::Command::LoadAndPlay(..))),
            "Next after a clear must not dispatch a load (library fallback must not resurrect): {:?}", cmds);
        assert!(app.current.is_some(), "current track must be preserved");
        assert!(app.queue.is_none(), "queue must stay cleared");
    }

    #[test]
    fn clear_queue_then_natural_end_stops_and_does_not_resurrect() {
        let items = alpha_items();
        let (mut app, _evt_tx, cmd_rx) = q4_app(items.clone(), 0);
        app.queue = Some(crate::queue::Queue::new(items.clone(), 0));
        app.current = Some(CurrentPlay { item: items[0].clone(), paused: false, resume_from: None });
        app.confirm_clear_queue();
        // Natural end after the clear: the current track finishes and stops.
        let _ = cmd_rx.try_iter().count();
        app.auto_advance_if_needed();
        let cmds: Vec<_> = cmd_rx.try_iter().collect();
        assert!(!cmds.iter().any(|c| matches!(c, crate::player::Command::LoadInQueue(..) | crate::player::Command::LoadAndPlay(..))),
            "natural end after a clear must not dispatch a load: {:?}", cmds);
        assert!(app.queue.is_none(), "queue must stay cleared");
    }

    #[test]
    fn clear_queue_during_pending_load_cancels_pending_and_keeps_current() {
        let items = alpha_items();
        let (db, dbf) = test_db();
        let mut app = App::new(db, items.clone(), dbf, None, None);
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (_evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        app.queue = Some(crate::queue::Queue::new(items.clone(), 0));
        app.current = Some(CurrentPlay { item: items[0].clone(), paused: false, resume_from: None });
        // Start a pending load (loading the second item).
        app.play_item(&items[1], Some(1));
        assert!(app.pending_load.is_some(), "a pending load must be in flight");
        // The current belief is cleared by the load; the confirm path must
        // keep the cleared state without resurrecting anything.
        app.confirm_clear_queue();
        assert!(app.queue.is_none(), "queue must be cleared");
        assert!(app.pending_load.is_none(), "clear during a pending load must cancel the pending load");
        assert!(app.pending_load_seq.is_none(), "clear must cancel the pending load seq");
        assert!(app.queue_cleared, "clear must tombstone the queue");
        let _ = cmd_rx.try_iter().count();
    }

    #[test]
    fn clear_queue_then_quit_restore_does_not_resurrect() {
        let items = alpha_items();
        let (db, dbf) = test_db();
        let mut app = App::new(db, items.clone(), dbf, None, None);
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (_evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        app.queue = Some(crate::queue::Queue::new(items.clone(), 0));
        app.current = Some(CurrentPlay { item: items[0].clone(), paused: false, resume_from: None });
        app.confirm_clear_queue();
        let _ = cmd_rx.try_iter().count();
        app.save_session("test");
        // Restore — the cleared queue must not be resurrected.
        app.queue = None;
        app.current = None;
        app.restore_session();
        assert!(app.queue.is_none() || app.queue.as_ref().map(|q| q.items.is_empty()).unwrap_or(true),
            "restore after a clear must not resurrect old entries: {:?}", app.queue);
    }

    #[test]
    fn add_to_queue_after_clear_starts_new_queue() {
        let items = alpha_items();
        let (db, dbf) = test_db();
        let mut app = App::new(db, items.clone(), dbf, None, None);
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (_evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        app.queue = Some(crate::queue::Queue::new(items.clone(), 0));
        app.current = Some(CurrentPlay { item: items[0].clone(), paused: false, resume_from: None });
        app.confirm_clear_queue();
        let _ = cmd_rx.try_iter().count();
        // Add a new track after the clear.
        app.add_to_queue_item(&items[1]);
        let q = app.queue.as_ref().expect("adding after a clear must start a new queue");
        assert!(!q.items.is_empty(), "new queue must contain the added track");
        let lines: Vec<&str> = q.items.iter().map(|i| i.title.as_str()).collect();
        assert!(lines.contains(&"Bravo Tune"), "new queue must contain the added track: {:?}", lines);
    }

    #[test]
    fn add_to_queue_dedupes_existing_track() {
        let items = alpha_items();
        let (db, dbf) = test_db();
        let mut app = App::new(db, items.clone(), dbf, None, None);
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (_evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        app.queue = Some(crate::queue::Queue::new(items.clone(), 0));
        app.current = Some(CurrentPlay { item: items[0].clone(), paused: false, resume_from: None });
        let _ = cmd_rx.try_iter().count();
        let before = app.queue.as_ref().unwrap().items.len();
        app.add_to_queue_item(&items[1]); // already in queue
        assert_eq!(app.queue.as_ref().unwrap().items.len(), before);
        assert!(app.status.contains("already in queue"));
        let _ = cmd_rx.try_iter().count();
        app.add_to_queue_item(&items[0]); // current track, also in queue
        assert_eq!(app.queue.as_ref().unwrap().items.len(), before);
    }

    #[test]
    fn clear_queue_then_apple_watcher_tick_does_not_resurrect_or_follow() {
        // After a clear, an Apple watcher tick carrying a foreign id must not
        // follow or adopt anything — the queue is gone, the current track keeps
        // its belief as-is, and nothing is resurrected.
        let item = apple_item();
        let items = vec![item.clone()];
        let (db, dbf) = test_db();
        let mut app = App::new(db, items.clone(), dbf, None, None);
        let (cmd_tx, _cmd_rx) = std::sync::mpsc::channel();
        let (_evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        app.queue = Some(crate::queue::Queue::new(items.clone(), 0));
        app.current = Some(CurrentPlay { item: item.clone(), paused: false, resume_from: None });
        app.mirror_sync_key = Some(vec!["5818CD3F0E2640D4".to_string()]);
        app.confirm_clear_queue();
        assert!(app.queue.is_none());
        // A watcher tick for a foreign id must not follow/adopt.
        app.handle_apple_state(10.0, 180.0, "playing".to_string(), false, "FOREIGN-ID-123".to_string());
        assert!(app.queue.is_none(), "watcher tick after a clear must not resurrect the queue");
        // The current belief is preserved as-is (the track keeps playing) or
        // cleared via the existing error path — never re-built from the queue.
        assert!(app.queue.is_none());
    }

    #[test]
    fn clear_queue_cancels_pending_load_and_stale_tick_drops() {
        let mut item = apple_item();
        item.music_id = Some("5818CD3F0E2640D4".to_string());
        let items = vec![item.clone()];
        let (db, dbf) = test_db();
        let mut app = App::new(db, items.clone(), dbf, None, None);
        let (cmd_tx, _cmd_rx) = std::sync::mpsc::channel();
        let (_evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        app.queue = Some(crate::queue::Queue::new(items.clone(), 0));
        // Start a pending load for the same item.
        app.play_item(&item, Some(0));
        assert!(app.pending_load.is_some());
        app.confirm_clear_queue();
        assert!(app.pending_load.is_none(), "clear must cancel the pending load");
        // A late tick from the cancelled load must be discarded entirely.
        app.handle_apple_state(10.0, 180.0, "playing".to_string(), false, "5818CD3F0E2640D4".to_string());
        assert!(app.queue.is_none(), "queue must stay cleared");
    }

    // -- C2: startup restore re-attaches or takes control -------------------

    fn mk_apple_item(title: &str, music_id: &str, dur: i64) -> MediaItem {
        let mut it = MediaItem::new(
            title.to_string(), "a".to_string(), "b".to_string(), dur,
            SourceType::AppleMusic, None,
        );
        it.music_id = Some(music_id.to_string());
        it
    }

    #[test]
    fn session_save_persists_selected_row_id() {
        let items = alpha_items();
        let mut app = multi_app(items.clone());
        app.queue = Some(crate::queue::Queue::new(items.clone(), 0));
        app.current = Some(CurrentPlay { item: items[0].clone(), paused: true, resume_from: None });
        app.nav.section = Section::Queue;
        app.rebuild_view();
        // Move the cursor off the current row (it is at position 0 in the queue).
        app.selected = 2;
        app.save_session("test");
        let state = crate::session::load(&app.db).expect("session must be saved");
        assert_eq!(state.selected_item_id.as_deref(), Some(items[2].id.as_str()),
            "the saved session must record the row selected at save time");
    }

    #[test]
    fn restore_session_puts_cursor_back_on_saved_row() {
        let items = alpha_items();
        let (db, dbf) = test_db();
        let mut app = App::new(db, items.clone(), dbf, None, None);
        let (cmd_tx, _cmd_rx) = std::sync::mpsc::channel();
        let (_evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        let mut state = session_for(&items, 0, 10.0, true);
        state.selected_item_id = Some(items[2].id.clone());
        crate::session::save(&mut app.db, &state).unwrap();
        app.restore_session();
        let row = app.view.get(app.selected).expect("selected row must exist");
        assert_eq!(app.row_item_id(row), Some(items[2].id.as_str()),
            "cursor must return to the saved row (queue pos 0 would land on the first row): {:?}", row);
    }

    fn session_for(items: &[MediaItem], cursor: usize, position: f64, paused: bool) -> crate::session::SessionState {
        crate::session::SessionState {
            item_id: items[cursor].id.clone(),
            position,
            duration: 180.0,
            queue_ids: items.iter().map(|i| i.id.clone()).collect(),
            original_ids: None,
            pos: cursor,
            shuffle: false,
            repeat: "off".to_string(),
            volume: 70,
            muted: false,
            locked: false,
            paused,
            library_sources: crate::source_set::SourceSet::ALL,
            selected_item_id: None,
        }
    }

    fn cmd_app(items: Vec<MediaItem>) -> (App, std::sync::mpsc::Receiver<crate::player::Command>) {
        let dir = std::env::temp_dir().join(format!(
            "aurora-app-test-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::SeqCst)));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.db");
        let _ = std::fs::remove_file(&path);
        let db = Db::open(&path).unwrap();
        let mut app = App::new(db, items, path, None, None);
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (_evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        (app, cmd_rx)
    }

    #[test]
    fn restore_reattaches_native_track_at_or_after_saved_cursor() {
        // Music advanced natively past B: it is on C. Re-attach at that
        // occurrence instead of rewinding the cursor to the saved position.
        let items = vec![
            mk_apple_item("A", "PID_A", 180),
            mk_apple_item("B", "PID_B", 180),
            mk_apple_item("C", "PID_C", 180),
        ];
        let state = session_for(&items, 1, 42.0, true);
        let (mut app, cmd_rx) = cmd_app(items.clone());
        app.restore_session_with(Some(state), true, Some("PID_C".to_string()), false);
        let q = app.queue.as_ref().expect("queue must be restored");
        assert_eq!(q.pos, 2, "cursor must move to the native track occurrence");
        assert_eq!(q.items[2].id, items[2].id);
        let cur = app.current.as_ref().expect("current must be set");
        assert_eq!(cur.item.music_id.as_deref(), Some("PID_C"), "the native track must be current");
        let cmds: Vec<_> = cmd_rx.try_iter().collect();
        assert_eq!(cmds.len(), 1, "exactly Attach must be sent");
        assert!(matches!(cmds[0], crate::player::Command::Attach(_)), "Attach sent: {:?}", cmds[0]);
    }

    #[test]
    fn restore_reattach_marks_the_window_verified() {
        // A re-attached session must not leave mirror_sync_key unset —
        // otherwise the loss ladder mistakes a live, verified mirror for
        // an unverified one and reloads the cursor track.
        let items = vec![
            mk_apple_item("A", "PID_A", 180),
            mk_apple_item("B", "PID_B", 180),
            mk_apple_item("C", "PID_C", 180),
        ];
        let state = session_for(&items, 1, 42.0, true);
        let (mut app, _cmd_rx) = cmd_app(items.clone());
        app.restore_session_with(Some(state), true, Some("PID_C".to_string()), false);
        assert!(app.mirror_sync_key.is_some(), "reattach must mark the mirror verified");
        let key = app.mirror_sync_key.as_ref().unwrap();
        assert!(key.contains(&"PID_C".to_string()), "verified key must cover the playing track");
    }

    #[test]
    fn restore_takes_control_when_music_on_foreign_track() {
        // Music.app is playing something not in the queue (foreign track):
        // stop it, restore the saved queue paused.
        let items = vec![
            mk_apple_item("A", "PID_A", 180),
            mk_apple_item("B", "PID_B", 180),
            mk_apple_item("C", "PID_C", 180),
        ];
        let state = session_for(&items, 1, 42.0, true);
        let (mut app, cmd_rx) = cmd_app(items.clone());
        app.restore_session_with(Some(state), true, Some("FOREIGN_PID".to_string()), false);
        let q = app.queue.as_ref().expect("queue must be restored");
        assert_eq!(q.pos, 1, "cursor must stay at the saved position");
        let cur = app.current.as_ref().expect("current must be set");
        assert_eq!(cur.item.music_id.as_deref(), Some("PID_B"), "saved playing track restored");
        let cmds: Vec<_> = cmd_rx.try_iter().collect();
        assert_eq!(cmds.len(), 2, "Pause + Detach sent");
        assert!(matches!(cmds[0], crate::player::Command::Pause));
        assert!(matches!(cmds[1], crate::player::Command::Detach));
    }

    #[test]
    fn restore_with_playing_saved_state_reloads_at_cursor() {
        // Saved state was playing and Music.app is closed: stop nothing,
        // but reload the cursor item (local-item driver so no Music.app is
        // used), keeping the saved queue.
        let items = vec![
            local_item("A", 180),
            local_item("B", 180),
            local_item("C", 180),
        ];
        let state = session_for(&items, 1, 42.0, false);
        let (mut app, cmd_rx) = cmd_app(items.clone());
        app.restore_session_with(Some(state), false, None, false);
        let q = app.queue.as_ref().expect("queue must be restored");
        assert_eq!(q.pos, 1, "cursor must stay at the saved position");
        assert_eq!(app.pending_seek, Some(42.0), "saved position must seed the seek");
        let cmds: Vec<_> = cmd_rx.try_iter().collect();
        assert_eq!(cmds.len(), 1, "one load must be dispatched");
        assert!(matches!(cmds[0], crate::player::Command::LoadAndPlay(_, _)), "LoadAndPlay sent: {:?}", cmds[0]);
        // Local sessions never own Music.app — no Pause/Detach.
        assert!(!cmds.iter().any(|c| matches!(c, crate::player::Command::Pause | crate::player::Command::Detach)));
    }

    #[test]
    fn restore_with_no_session_and_mirror_playlist_plays_stops_music() {
        // No saved session and Music.app's current playlist is the mirror:
        // take control instead of leaving it running.
        let (mut app, cmd_rx) = cmd_app(alpha_items());
        app.restore_session_with(None, true, None, true);
        assert!(app.queue.is_none(), "no queue invented without a session");
        let cmds: Vec<_> = cmd_rx.try_iter().collect();
        assert_eq!(cmds.len(), 2);
        assert!(matches!(cmds[0], crate::player::Command::Pause));
        assert!(matches!(cmds[1], crate::player::Command::Detach));
    }

    #[test]
    fn restore_local_session_with_foreign_music_playing_leaves_music_alone() {
        // A local-item session must never take control of Music.app, even
        // when Music.app is running a foreign track.
        let items = vec![
            local_item("A", 180),
            local_item("B", 180),
            local_item("C", 180),
        ];
        let state = session_for(&items, 1, 42.0, true);
        let (mut app, cmd_rx) = cmd_app(items.clone());
        app.restore_session_with(Some(state), true, Some("FOREIGN_PID".to_string()), false);
        assert!(app.queue.is_some(), "queue must be restored");
        let cmds: Vec<_> = cmd_rx.try_iter().collect();
        assert!(cmds.is_empty(), "local sessions never touch Music.app: {:?}", cmds);
        let cur = app.current.as_ref().unwrap();
        assert_eq!(cur.item.id, items[1].id, "saved playing track restored");
    }

    #[test]
    fn restore_reattaches_to_first_occurrence_at_or_after_cursor() {
        // Saved queue [A, A, B] with the second A playing; Music is on PID_A.
        // Two occurrences match at/after the cursor — the rule is the first
        // at/after the cursor, never an id-based guess.
        let items = vec![
            mk_apple_item("A", "PID_A", 180),
            mk_apple_item("A", "PID_A", 180),
            mk_apple_item("B", "PID_B", 180),
        ];
        // queue_ids: both A occurrences plus B — two duplicates by pid.
        let mut state = session_for(&items, 0, 42.0, true);
        state.item_id = items[0].id.clone();
        state.pos = 0;
        state.queue_ids = vec![
            items[0].id.clone(), items[1].id.clone(), items[2].id.clone(),
        ];
        let (mut app, cmd_rx) = cmd_app(items.clone());
        app.restore_session_with(Some(state), true, Some("PID_A".to_string()), false);
        let q = app.queue.as_ref().expect("queue must be restored");
        assert_eq!(q.pos, 0, "first occurrence at/after the cursor wins");
        let cur = app.current.as_ref().expect("current must be set");
        assert_eq!(cur.item.id, items[0].id, "first A occurrence is current");
        let cmds: Vec<_> = cmd_rx.try_iter().collect();
        assert!(cmds.iter().any(|c| matches!(c, crate::player::Command::Attach(_))),
            "reattach must send Attach: {:?}", cmds);
    }

// -- C3: loss-of-control ladder -------------------------------------------

use std::sync::{Arc, Mutex};

struct FakeProcess {
    calls: Arc<Mutex<Vec<&'static str>>>,
    /// Running flag the fake simulates.
    running: Arc<std::sync::atomic::AtomicBool>,
    responsive: Arc<std::sync::atomic::AtomicBool>,
    quit_stops: Arc<std::sync::atomic::AtomicBool>,
    terminate_stops: Arc<std::sync::atomic::AtomicBool>,
    kill_stops: Arc<std::sync::atomic::AtomicBool>,
    launch_ok: Arc<std::sync::atomic::AtomicBool>,
}

impl FakeProcess {
    fn always_responsive() -> Self {
        let running = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let responsive = Arc::new(std::sync::atomic::AtomicBool::new(false));
        FakeProcess {
            calls: Arc::new(Mutex::new(Vec::new())),
            running: running.clone(),
            responsive: responsive.clone(),
            quit_stops: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            terminate_stops: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            kill_stops: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            launch_ok: Arc::new(std::sync::atomic::AtomicBool::new(true)),
        }
    }

    fn no_stop_sequence() -> Self {
        let mut p = Self::always_responsive();
        p.quit_stops = Arc::new(std::sync::atomic::AtomicBool::new(false));
        p.terminate_stops = Arc::new(std::sync::atomic::AtomicBool::new(true));
        p
    }

    fn kill_order() -> Self {
        let mut p = Self::always_responsive();
        p.quit_stops = Arc::new(std::sync::atomic::AtomicBool::new(false));
        p.terminate_stops = Arc::new(std::sync::atomic::AtomicBool::new(false));
        p.kill_stops = Arc::new(std::sync::atomic::AtomicBool::new(true));
        p
    }

    fn launch_fails() -> Self {
        let mut p = Self::always_responsive();
        p.launch_ok = Arc::new(std::sync::atomic::AtomicBool::new(false));
        p
    }

    fn calls(&self) -> Vec<&'static str> {
        self.calls.lock().unwrap().clone()
    }

    fn as_trait(&self) -> Arc<dyn crate::music_process::MusicProcess + Send + Sync> {
        Arc::new(self.clone())
    }
}

impl Clone for FakeProcess {
    fn clone(&self) -> Self {
        FakeProcess {
            calls: self.calls.clone(),
            running: self.running.clone(),
            responsive: self.responsive.clone(),
            quit_stops: self.quit_stops.clone(),
            terminate_stops: self.terminate_stops.clone(),
            kill_stops: self.kill_stops.clone(),
            launch_ok: self.launch_ok.clone(),
        }
    }
}

impl crate::music_process::MusicProcess for FakeProcess {
    fn running(&self) -> bool { self.running.load(std::sync::atomic::Ordering::Relaxed) }
    fn responsive(&self) -> bool { self.responsive.load(std::sync::atomic::Ordering::Relaxed) }
    fn quit(&self) -> std::io::Result<()> {
        self.calls.lock().unwrap().push("quit");
        if self.quit_stops.load(std::sync::atomic::Ordering::Relaxed) {
            self.running.store(false, std::sync::atomic::Ordering::Relaxed);
        }
        Ok(())
    }
    fn terminate(&self) -> std::io::Result<()> {
        self.calls.lock().unwrap().push("terminate");
        if self.terminate_stops.load(std::sync::atomic::Ordering::Relaxed) {
            self.running.store(false, std::sync::atomic::Ordering::Relaxed);
        }
        Ok(())
    }
    fn kill(&self) -> std::io::Result<()> {
        self.calls.lock().unwrap().push("kill");
        if self.kill_stops.load(std::sync::atomic::Ordering::Relaxed) {
            self.running.store(false, std::sync::atomic::Ordering::Relaxed);
        }
        Ok(())
    }
    fn launch_hidden(&self) -> std::io::Result<()> {
        self.calls.lock().unwrap().push("launch_hidden");
        if self.launch_ok.load(std::sync::atomic::Ordering::Relaxed) {
            self.responsive.store(true, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        } else {
            Err(std::io::Error::other("launch failed"))
        }
    }
}

fn apple_queue_app() -> (App, std::sync::mpsc::Receiver<crate::player::Command>) {
    let items = vec![
        mk_apple_item("A", "PID_A", 180),
        mk_apple_item("B", "PID_B", 190),
        mk_apple_item("C", "PID_C", 200),
    ];
    let (mut app, cmd_rx) = cmd_app(items.clone());
    app.queue = Some(crate::queue::Queue::from_parts(
        items.clone(),
        None,
        0,
        false,
        crate::queue::RepeatMode::Off,
    ));
    app.current = Some(CurrentPlay { item: items[0].clone(), paused: false, resume_from: None });
    app.volume = 42;
    (app, cmd_rx)
}

fn held_episode(since_secs: u64, last_rung: u8, since_rung_secs: Option<u64>) -> crate::app::recovery::LossState {
    use std::time::{Duration, Instant};
    crate::app::recovery::LossState {
        since: Instant::now() - Duration::from_secs(since_secs),
        primary_reason: Some("mirror failed"),
        playlist_mismatch: false,
        last_rung,
        last_rung_at: since_rung_secs.map(|s| Instant::now() - Duration::from_secs(s)),
    }
}

#[test]
fn rung_1_remirrors_and_plays_on_lost_mirror() {
    let (mut app, cmd_rx) = apple_queue_app();
    app.mirror_failure = Some("no answer".to_string());
    app.loss = Some(held_episode(10, 0, None));
    app.maybe_check_loss();
    let cmds: Vec<_> = cmd_rx.try_iter().collect();
    assert!(cmds.iter().any(|c| matches!(c, crate::player::Command::LoadInQueue(..))),
        "rung 1 must reload the cursor: {:?}", cmds);
    assert!(app.pending_load.is_some());
}

#[test]
fn rung_1_seeks_in_place_when_same_track_has_a_position() {
    let (mut app, cmd_rx) = apple_queue_app();
    app.mirror_failure = Some("no answer".to_string());
    app.loss = Some(held_episode(10, 0, None));
    app.confirmed_position = Some(42.0);
    app.maybe_check_loss();
    let cmds: Vec<_> = cmd_rx.try_iter().collect();
    assert!(cmds.iter().any(|c| matches!(c, crate::player::Command::QueueSync(..))),
        "rung 1 must re-mirror without reloading: {:?}", cmds);
    assert!(cmds.iter().any(|c| matches!(c, crate::player::Command::Seek(p) if (*p - 42.0).abs() < 0.1)),
        "rung 1 must seek to the confirmed position: {:?}", cmds);
    assert!(!cmds.iter().any(|c| matches!(c, crate::player::Command::LoadInQueue(..))),
        "same-track rung 1 must not reload the song: {:?}", cmds);
    assert!(app.pending_load.is_none());
}

#[test]
fn watcher_silent_freezes_the_clock_and_status() {
    let (mut app, _cmd_rx) = apple_queue_app();
    app.clock.on_load(10.0, 180.0);
    app.last_watcher_tick_at = Some(std::time::Instant::now() - std::time::Duration::from_secs(7));
    app.loss = Some(held_episode(1, 0, None)); // 1 s held — freeze only, no rung
    let before = app.clock.estimated_position();
    app.maybe_check_loss();
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(app.clock.estimated_position() - before < 0.2, "clock must freeze on silence");
    assert_eq!(app.status, "watcher silent — re-requesting play…");
}

#[test]
fn watcher_silent_engages_rung_1_replay() {
    let (mut app, cmd_rx) = apple_queue_app();
    app.last_watcher_tick_at = Some(std::time::Instant::now() - std::time::Duration::from_secs(7));
    app.loss = Some(held_episode(10, 0, None));
    app.maybe_check_loss();
    let cmds: Vec<_> = cmd_rx.try_iter().collect();
    assert!(cmds.iter().any(|c| matches!(c, crate::player::Command::LoadInQueue(..))),
        "rung 1 must re-issue the play for the cursor: {:?}", cmds);
    assert!(app.pending_load.is_some());
}

#[test]
fn end_loss_episode_resumes_the_clock_and_restores_status() {
    // Ending a loss episode must resume the clock when control is regained
    // and an Apple track is intended to play, and clear the stale watcher
    // status back to the playing line (errors/other statuses untouched).
    let (mut app, _cmd_rx) = apple_queue_app();
    app.controlled_mode = true;
    app.mirror_sync_key = Some(vec!["PID_A".to_string()]);
    app.status = "watcher silent — re-requesting play…".to_string();
    app.end_loss_episode();
    assert!(app.clock.is_running(), "the clock must resume on control regain");
    assert_eq!(
        app.status,
        format!("playing: {}", app.items[0].title),
        "the stale watcher status must be restored to the playing line"
    );
}

#[test]
fn watcher_silent_during_pending_load_engages_rung_1() {
    let (mut app, cmd_rx) = apple_queue_app();
    app.current = None;
    app.pending_load = Some(app.items[0].clone());
    app.pending_since = Some(std::time::Instant::now() - std::time::Duration::from_secs(7));
    app.loss = Some(held_episode(10, 0, None));
    app.maybe_check_loss();
    let cmds: Vec<_> = cmd_rx.try_iter().collect();
    assert!(cmds.iter().any(|c| matches!(c, crate::player::Command::LoadInQueue(..))),
        "rung 1 must re-issue the play for the cursor: {:?}", cmds);
}

#[test]
fn rung_1_respects_the_hold() {
    let (mut app, cmd_rx) = apple_queue_app();
    app.mirror_failure = Some("no answer".to_string());
    app.loss = Some(held_episode(1, 0, None)); // only 1 s held < 10 s hold
    app.maybe_check_loss();
    assert!(cmd_rx.try_iter().collect::<Vec<_>>().is_empty());
    assert!(!app.pending_load.is_some());
}

#[test]
fn rung_2_enters_controlled_playback_after_backoff() {
    let (mut app, _cmd_rx) = apple_queue_app();
    app.mirror_failure = Some("no answer".to_string());
    app.loss = Some(held_episode(30, 1, Some(20))); // rung 1, 20 s ago (>= 20 s backoff)
    app.maybe_check_loss();
    assert!(app.controlled_mode, "rung 2 must enter controlled playback");
    assert_eq!(app.status, "controlled playback — mirror unavailable");
}

#[test]
fn controlled_mode_plays_without_mirror() {
    let (mut app, cmd_rx) = apple_queue_app();
    app.controlled_mode = true;
    app.play_item(&app.items[1].clone(), Some(1));
    let cmds: Vec<_> = cmd_rx.try_iter().collect();
    assert!(cmds.iter().any(|c| matches!(c, crate::player::Command::LoadAndPlay(..))),
        "controlled mode must load without a mirror: {:?}", cmds);
    assert!(!cmds.iter().any(|c| matches!(c, crate::player::Command::LoadInQueue(..))));
}

fn apple_queue_app_with_events() -> (App, std::sync::mpsc::Sender<crate::player::Event>, std::sync::mpsc::Receiver<crate::player::Command>) {
    let items = vec![
        mk_apple_item("A", "PID_A", 180),
        mk_apple_item("B", "PID_B", 190),
        mk_apple_item("C", "PID_C", 200),
    ];
    let dir = std::env::temp_dir().join(format!(
        "aurora-app-test-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::SeqCst)));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.db");
    let _ = std::fs::remove_file(&path);
    let db = Db::open(&path).unwrap();
    let mut app = App::new(db, items.clone(), path, None, None);
    let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
    let (evt_tx, evt_rx) = std::sync::mpsc::channel();
    app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
    app.queue = Some(crate::queue::Queue::from_parts(
        items.clone(),
        None,
        0,
        false,
        crate::queue::RepeatMode::Off,
    ));
    app.current = Some(CurrentPlay { item: items[0].clone(), paused: false, resume_from: None });
    app.volume = 42;
    (app, evt_tx, cmd_rx)
}

#[test]
fn rung_1_respawns_the_helper_on_timeout() {
    let (mut app, cmd_rx) = apple_queue_app();
    app.consecutive_timeouts = 2;
    app.loss = Some(crate::app::recovery::LossState {
        since: std::time::Instant::now() - std::time::Duration::from_secs(10),
        primary_reason: Some("2+ JXA timeouts"),
        playlist_mismatch: false,
        last_rung: 0,
        last_rung_at: None,
    });
    app.maybe_check_loss();
    let cmds: Vec<_> = cmd_rx.try_iter().collect();
    assert!(cmds.iter().any(|c| matches!(c, crate::player::Command::Respawn)),
        "rung 1 must respawn the JXA helper on a timeout: {:?}", cmds);
}

#[test]
fn dead_helper_re_mirror_is_verified_by_a_fresh_reply() {
    let (mut app, evt_tx, cmd_rx) = apple_queue_app_with_events();
    app.mirror_failure = Some("dead helper".to_string());
    app.loss = Some(held_episode(10, 0, None));
    app.maybe_check_loss();
    let cmds: Vec<_> = cmd_rx.try_iter().collect();
    assert!(cmds.iter().any(|c| matches!(c, crate::player::Command::LoadInQueue(..))),
        "rung 1 must re-mirror on a dead helper: {:?}", cmds);
    // The driver answers the re-mirror with a verified reply — the mirror
    // is re-verified, never silently unverified.
    let epoch = app.mirror_epoch;
    let pids = vec!["PID_A".to_string(), "PID_B".to_string(), "PID_C".to_string()];
    let _ = evt_tx.send(crate::player::Event::QueueSyncOk { epoch, pids: pids.clone(), actual: pids.clone(), missing: Vec::new() });
    app.poll_player_events();
    assert_eq!(app.mirror_sync_key, Some(pids), "a verified re-mirror must set the verified key");
    assert_eq!(app.mirror_failure, None, "a verified re-mirror must clear the mirror failure");
}

#[test]
fn rung_3_dispatches_restart_and_restores_on_success() {
    let (mut app, cmd_rx) = apple_queue_app();
    let fake = FakeProcess::always_responsive();
    app.music_process = fake.as_trait();
    app.restart_timing = crate::app::recovery::RestartTiming {
        quit_wait: std::time::Duration::from_millis(20),
        term_wait: std::time::Duration::from_millis(20),
        kill_wait: std::time::Duration::from_millis(20),
        launch_wait: std::time::Duration::from_millis(50),
    };
    app.mirror_failure = Some("no answer".to_string());
    app.loss = Some(held_episode(40, 2, Some(30)));
    app.maybe_check_loss();
    assert!(app.restart_in_flight, "rung 3 must dispatch a background restart");
    // Wait for the background thread to send the outcome and the app to apply it.
    for _ in 0..80 {
        if !app.restart_in_flight { break; }
        app.end_of_update();
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(!app.restart_in_flight, "restart must be applied");
    assert_eq!(fake.calls(), vec!["quit", "launch_hidden"]);
    let cmds: Vec<_> = cmd_rx.try_iter().collect();
    assert!(cmds.iter().any(|c| matches!(c, crate::player::Command::SetVolume(42))),
        "restore must re-send the captured volume: {:?}", cmds);
    assert!(cmds.iter().any(|c| matches!(c, crate::player::Command::SetMute(false))));
    assert!(app.pending_load.is_some(), "restore must re-load the cursor item");
    assert!(!app.controlled_mode, "controlled mode must be cleared after a successful restart");
}

#[test]
fn rung_3_retries_with_terminate_then_kill_when_quit_fails() {
    let (mut app, _cmd_rx) = apple_queue_app();
    let fake = FakeProcess::no_stop_sequence();
    app.music_process = fake.as_trait();
    app.restart_timing = crate::app::recovery::RestartTiming {
        quit_wait: std::time::Duration::from_millis(20),
        term_wait: std::time::Duration::from_millis(20),
        kill_wait: std::time::Duration::from_millis(20),
        launch_wait: std::time::Duration::from_millis(50),
    };
    app.mirror_failure = Some("no answer".to_string());
    app.loss = Some(held_episode(40, 2, Some(30)));
    app.maybe_check_loss();
    for _ in 0..80 {
        if !app.restart_in_flight { break; }
        app.end_of_update();
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert_eq!(fake.calls().join(" "), "quit terminate launch_hidden");
}

#[test]
fn rung_3_kill_when_terminate_also_fails() {
    let (mut app, _cmd_rx) = apple_queue_app();
    let fake = FakeProcess::kill_order();
    app.music_process = fake.as_trait();
    app.restart_timing = crate::app::recovery::RestartTiming {
        quit_wait: std::time::Duration::from_millis(20),
        term_wait: std::time::Duration::from_millis(20),
        kill_wait: std::time::Duration::from_millis(20),
        launch_wait: std::time::Duration::from_millis(50),
    };
    app.mirror_failure = Some("no answer".to_string());
    app.loss = Some(held_episode(40, 2, Some(30)));
    app.maybe_check_loss();
    for _ in 0..80 {
        if !app.restart_in_flight { break; }
        app.end_of_update();
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(fake.calls().contains(&"kill"), "SIGKILL must be used when quit and TERM fail");
}

#[test]
fn rung_3_failure_is_reported_and_does_not_restore() {
    let (mut app, _cmd_rx) = apple_queue_app();
    let fake = FakeProcess::launch_fails();
    app.music_process = fake.as_trait();
    app.restart_timing = crate::app::recovery::RestartTiming {
        quit_wait: std::time::Duration::from_millis(20),
        term_wait: std::time::Duration::from_millis(20),
        kill_wait: std::time::Duration::from_millis(20),
        launch_wait: std::time::Duration::from_millis(50),
    };
    app.mirror_failure = Some("no answer".to_string());
    app.loss = Some(held_episode(40, 2, Some(30)));
    app.maybe_check_loss();
    for _ in 0..80 {
        if !app.restart_in_flight { break; }
        app.end_of_update();
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(!app.restart_in_flight);
    assert_eq!(app.status, "Music.app restart failed");
    assert!(app.pending_load.is_none(), "failure must not reload the cursor");
}

#[test]
fn manual_mode_never_restarts_and_offers_palette_command() {
    let (mut app, _cmd_rx) = apple_queue_app();
    app.reclaim_auto = false;
    app.run_restart("manual", false);
    assert!(!app.restart_in_flight);
    assert!(app.status.contains("palette apple-restart"));
}

#[test]
fn rate_limited_restart_does_not_fire() {
    let (mut app, _cmd_rx) = apple_queue_app();
    app.rung3_last = Some(std::time::Instant::now() - std::time::Duration::from_secs(60));
    app.run_restart("x", false);
    assert!(!app.restart_in_flight);
    assert!(app.status.contains("rate-limited"));
}

#[test]
fn no_rungs_during_user_pause() {
    let (mut app, _cmd_rx) = apple_queue_app();
    if let Some(c) = app.current.as_mut() { c.paused = true; }
    app.mirror_failure = Some("no answer".to_string());
    app.loss = Some(held_episode(10, 2, Some(15)));
    app.maybe_check_loss();
    assert!(app.loss.is_none(), "paused intent must clear the episode");
    assert!(!app.controlled_mode);
    assert!(!app.restart_in_flight);
}

#[test]
fn verified_mirror_clears_controlled_mode_and_episode() {
    let (mut app, _cmd_rx) = apple_queue_app();
    app.controlled_mode = true;
    app.mirror_sync_key = Some(vec!["PID_A".to_string(), "PID_B".to_string()]);
    app.loss = Some(held_episode(10, 1, Some(15)));
    app.maybe_check_loss();
    assert!(app.loss.is_none(), "verified mirror must close the episode");
    assert!(!app.controlled_mode, "verified mirror must resume mirrored playback");
}

#[test]
fn palette_apple_restart_parses() {
    assert_eq!(overlay::palette_command("apple-restart"), Some(("apple-restart", "")));
    assert_eq!(overlay::palette_command("apple-restart oops"), Some(("apple-restart", "oops")));
    assert_eq!(overlay::palette_command("apple-restartx"), None);
    assert_eq!(overlay::palette_command("theme"), Some(("theme", "")));
    assert_eq!(overlay::palette_command("theme nord"), Some(("theme", "nord")));
}

#[test]
fn apple_restart_palette_command_runs_without_rate_limit() {
    let (mut app, _cmd_rx) = apple_queue_app();
    app.music_process = FakeProcess::always_responsive().as_trait();
    app.rung3_last = Some(std::time::Instant::now() - std::time::Duration::from_secs(30));
    app.run_restart("oops", true);
    assert!(app.restart_in_flight, "palette restart must ignore the rate limit");
}

#[test]
fn hourly_cap_blocks_the_restart() {
    let (mut app, _cmd_rx) = apple_queue_app();
    app.rung3_history = vec![
        std::time::Instant::now() - std::time::Duration::from_secs(10),
        std::time::Instant::now() - std::time::Duration::from_secs(20),
        std::time::Instant::now() - std::time::Duration::from_secs(30),
    ];
    app.run_restart("x", false);
    assert!(!app.restart_in_flight);
    assert!(app.status.contains("capped"));
}

#[test]
fn pause_state_is_restored_after_restart() {
    // Paused session + explicit palette restart: the restart restores the
    // paused state (pause intent) for the reloaded session.
    let (mut app, _cmd_rx) = apple_queue_app();
    if let Some(c) = app.current.as_mut() { c.paused = true; }
    app.pause_intent = None;
    app.music_process = FakeProcess::always_responsive().as_trait();
    app.restart_timing = crate::app::recovery::RestartTiming {
        quit_wait: std::time::Duration::from_millis(20),
        term_wait: std::time::Duration::from_millis(20),
        kill_wait: std::time::Duration::from_millis(20),
        launch_wait: std::time::Duration::from_millis(50),
    };
    app.run_restart("manual", true);
    assert!(app.restart_in_flight, "the palette restart must dispatch");
    for _ in 0..80 {
        if !app.restart_in_flight { break; }
        app.end_of_update();
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(app.pause_intent.is_some(), "was-paused state must be restored");
}

#[test]
fn playlist_mismatch_starts_a_loss_episode() {
    let (mut app, _cmd_rx) = apple_queue_app();
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let calls2 = calls.clone();
    app.playlist_probe = std::sync::Arc::new(move || {
        calls2.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Some("Something Else".to_string())
    });
    app.loss = None; // ensure no episode at start
    app.mirror_failure = None;
    app.mirror_sync_key = Some(vec!["PID_A".to_string(), "PID_B".to_string()]); // verified mirror
    // The primary loss conditions are clear (verified mirror, track inside it):
    // only the playlist condition can start an episode.
    app.maybe_check_loss(); // spawns the off-thread probe
    for _ in 0..160 {
        if calls.load(std::sync::atomic::Ordering::Relaxed) > 0 { break; }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    std::thread::sleep(std::time::Duration::from_millis(25)); // let the result land
    app.maybe_check_loss(); // worker result stored -> the episode starts
    assert!(app.loss.is_some(), "playlist mismatch alone must start a loss episode");
    assert!(app.loss.as_ref().map(|l| l.playlist_mismatch).unwrap_or(false));
}

#[test]
fn paused_start_never_starts_a_loss_episode() {
    let (mut app, _cmd_rx) = apple_queue_app();
    app.playlist_probe = std::sync::Arc::new(|| Some("Something Else".to_string()));
    app.mirror_failure = None;
    app.mirror_sync_key = Some(vec!["PID_A".to_string(), "PID_B".to_string()]);
    if let Some(c) = app.current.as_mut() { c.paused = true; }
    app.loss = None;
    app.maybe_check_loss();
    assert!(app.loss.is_none(), "paused intent must not start a playlist-mismatch episode");
}

#[test]
fn local_current_never_starts_a_loss_episode() {
    let (mut app, _cmd_rx) = apple_queue_app();
    app.playlist_probe = std::sync::Arc::new(|| Some("Library".to_string()));
    app.mirror_failure = None;
    app.mirror_sync_key = Some(vec!["PID_A".to_string(), "PID_B".to_string()]);
    if let Some(c) = app.current.as_mut() { c.item.source_type = SourceType::Local; }
    app.loss = None;
    app.maybe_check_loss();
    assert!(app.loss.is_none(), "local current must not start a playlist-mismatch episode");
}

#[test]
fn seeded_paused_episode_never_fires_a_rung() {
    let (mut app, _cmd_rx) = apple_queue_app();
    app.playlist_probe = std::sync::Arc::new(|| Some("Something Else".to_string()));
    app.mirror_failure = None;
    app.mirror_sync_key = Some(vec!["PID_A".to_string(), "PID_B".to_string()]);
    if let Some(c) = app.current.as_mut() { c.paused = true; }
    app.loss = Some(crate::app::recovery::LossState {
        since: std::time::Instant::now() - std::time::Duration::from_secs(10),
        primary_reason: None,
        playlist_mismatch: false,
        last_rung: 0,
        last_rung_at: None,
    });
    app.music_process = FakeProcess::always_responsive().as_trait();
    app.maybe_check_loss();
    assert!(app.loss.is_none(), "a paused episode must be closed, not carried");
    assert!(!app.restart_in_flight, "no rung may fire while paused");
}

#[test]
fn failed_play_with_cleared_belief_starts_a_loss_episode() {
    let (mut app, _cmd_rx) = apple_queue_app();
    app.current = None;
    app.pending_load = None;
    app.play_failed = true;
    app.mirror_failure = None;
    app.mirror_sync_key = Some(vec!["PID_A".to_string()]); // verified mirror
    app.loss = None;
    app.maybe_check_loss();
    assert!(app.loss.is_some(), "a failed play must start a loss episode");
    assert_eq!(app.loss.as_ref().unwrap().primary_reason, Some("play failed"));
}

#[test]
fn rung3_skip_stamps_backoff_without_advancing_the_rung() {
    let (mut app, _cmd_rx) = apple_queue_app();
    app.queue.as_mut().unwrap().items[0].source_type = SourceType::Local;
    app.playlist_probe = std::sync::Arc::new(|| Some("aurora queue".to_string()));
    app.mirror_sync_key = Some(vec!["PID_A".to_string(), "PID_B".to_string()]);
    app.mirror_failure = Some("no answer".to_string());
    app.music_process = FakeProcess::always_responsive().as_trait();
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let telemetry = std::env::temp_dir().join(format!("aurora-rung3-skip-{}-{}.log", std::process::id(), seq));
    app.telemetry_path = telemetry.clone();
    app.loss = Some(crate::app::recovery::LossState {
        since: std::time::Instant::now() - std::time::Duration::from_secs(10),
        primary_reason: Some("mirror failed"),
        playlist_mismatch: false,
        last_rung: 2,
        last_rung_at: Some(std::time::Instant::now() - std::time::Duration::from_secs(30)),
    });
    let count_rung3 = || {
        std::fs::read_to_string(&telemetry).map(|c| c.matches("rung 3: no Apple cursor").count()).unwrap_or(0)
    };
    app.maybe_check_loss();
    let last_rung_at = app.loss.as_ref().unwrap().last_rung_at.unwrap();
    assert!(last_rung_at.elapsed() < std::time::Duration::from_secs(1), "skip branch must stamp the backoff");
    assert_eq!(app.loss.as_ref().unwrap().last_rung, 2, "last_rung must stay 2");
    assert!(!app.restart_in_flight, "skip branch must not start a restart");
    let entries = count_rung3();
    assert_eq!(entries, 1, "exactly one skip telemetry entry, got {entries}");
    app.maybe_check_loss();
    assert_eq!(app.loss.as_ref().unwrap().last_rung_at, Some(last_rung_at), "backoff must suppress a second entry");
    assert_eq!(count_rung3(), entries, "no new skip telemetry entry on the second tick");
    let _ = std::fs::remove_file(&telemetry);
}

#[test]
fn verified_mirror_and_playlist_clear_the_episode() {
    let (mut app, _cmd_rx) = apple_queue_app();
    app.playlist_probe = std::sync::Arc::new(|| Some("aurora queue".to_string()));
    app.mirror_failure = None;
    app.mirror_sync_key = Some(vec!["PID_A".to_string(), "PID_B".to_string()]);
    app.playlist_name = Some("aurora queue".to_string());
    app.playlist_checked_at = Some(std::time::Instant::now());
    app.loss = Some(held_episode(10, 0, None));
    app.maybe_check_loss();
    assert!(app.loss.is_none(), "verified mirror and aurora-queue playlist must end the episode");
}

#[test]
fn mismatch_episode_ends_when_probe_reports_aurora_queue() {
    let (mut app, cmd_rx) = apple_queue_app();
    let state = std::sync::Arc::new(std::sync::Mutex::new("Something Else".to_string()));
    let state2 = state.clone();
    app.playlist_probe = std::sync::Arc::new(move || Some(state2.lock().unwrap().clone()));
    app.mirror_failure = None;
    app.mirror_sync_key = Some(vec!["PID_A".to_string(), "PID_B".to_string()]);
    // A landed probe result, exactly as cached_playlist would store it.
    app.playlist_name = Some("Something Else".to_string());
    app.playlist_checked_at = Some(std::time::Instant::now());
    app.maybe_check_loss();
    assert!(app.loss.is_some(), "mismatch must start an episode");
    assert!(app.loss.as_ref().map(|l| l.playlist_mismatch).unwrap_or(false));
    // The probe now reports aurora queue; age the cache past 5 s.
    *state.lock().unwrap() = "aurora queue".to_string();
    app.playlist_name = Some("aurora queue".to_string());
    app.playlist_rx = None;
    app.playlist_checked_at = Some(std::time::Instant::now() - std::time::Duration::from_secs(10));
    if let Some(l) = app.loss.as_mut() {
        l.since = std::time::Instant::now() - std::time::Duration::from_secs(10);
    }
    app.maybe_check_loss();
    assert!(app.loss.is_none(), "aurora-queue probe must end the mismatch episode");
    let cmds: Vec<_> = cmd_rx.try_iter().collect();
    assert!(cmds.is_empty(), "no rung may fire while the mismatch clears: {:?}", cmds);
}

#[test]
fn playlist_probe_runs_at_most_once_per_five_seconds() {
    let (mut app, _cmd_rx) = apple_queue_app();
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let calls2 = calls.clone();
    app.playlist_probe = std::sync::Arc::new(move || {
        calls2.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Some("aurora queue".to_string())
    });
    app.mirror_failure = None;
    app.mirror_sync_key = Some(vec!["PID_A".to_string(), "PID_B".to_string()]);
    for _ in 0..3 { app.maybe_check_loss(); }
    for _ in 0..80 {
        if calls.load(std::sync::atomic::Ordering::Relaxed) > 0 { break; }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 1,
        "three ticks within 5 s must spawn one probe");
}

#[test]
fn draw_path_does_not_block_on_the_mirror_lock() {
    let (mut app, _cmd_rx) = apple_queue_app();
    let dir = std::env::temp_dir().join(format!(
        "aurora-art-test-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::SeqCst)));
    std::fs::create_dir_all(&dir).unwrap();
    app.art_cache_dir = dir.clone(); // album file absent — no cover on disk
    let lock_thread = std::thread::spawn(|| {
        let _guard = crate::art::JXA_LOCK.lock().unwrap();
        std::thread::sleep(std::time::Duration::from_secs(2));
    });
    std::thread::sleep(std::time::Duration::from_millis(100));
    let start = std::time::Instant::now();
    app.ensure_art();
    assert!(start.elapsed() < std::time::Duration::from_millis(100),
        "draw path must never block on the mirror lock");
    assert!(app.art_key.is_none(),
        "art_key must not move to the pending key while the lock is held: {:?}", app.art_key);
    lock_thread.join().unwrap();
    // A concurrent restore_session may briefly hold the lock (real osascript);
    // keep retrying until the draw path can start the fetch.
    let album_key = crate::art::album_art_key(&app.items[0].artist, &app.items[0].album);
    let pending = format!("apple-album-pending:{album_key}");
    let mut fetch_started = false;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while std::time::Instant::now() < deadline {
        app.ensure_art();
        if app.art_rx.is_some() { fetch_started = true; break; }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(fetch_started, "after release, ensure_art must start the fetch");
    assert_eq!(app.art_key.as_deref(), Some(pending.as_str()));
}

#[test]
fn paused_app_makes_zero_probe_calls() {
    let (mut app, _cmd_rx) = apple_queue_app();
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let calls2 = calls.clone();
    app.playlist_probe = std::sync::Arc::new(move || {
        calls2.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Some("Something Else".to_string())
    });
    app.mirror_failure = None;
    app.mirror_sync_key = Some(vec!["PID_A".to_string(), "PID_B".to_string()]);
    if let Some(c) = app.current.as_mut() { c.paused = true; }
    for _ in 0..3 { app.maybe_check_loss(); }
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 0,
        "a paused app must never probe");
}

#[test]
fn palette_restart_runs_in_manual_mode_without_rate_limit() {
    let (mut app, _cmd_rx) = apple_queue_app();
    app.music_process = FakeProcess::always_responsive().as_trait();
    app.reclaim_auto = false;
    app.rung3_last = Some(std::time::Instant::now() - std::time::Duration::from_secs(30));
    app.run_restart("oops", true);
    assert!(app.restart_in_flight, "palette restart must run in manual mode even with a recent rung");
}

    #[test]
    fn throttled_save_is_retried_by_end_of_update() {
        let items = alpha_items();
        let mut app = multi_app(items.clone());
        app.queue = Some(crate::queue::Queue::new(items.clone(), 0));
        app.current = Some(CurrentPlay { item: items[0].clone(), paused: true, resume_from: None });
        app.last_session_save = Some(std::time::Instant::now());
        let extra = MediaItem::new("Delta Song".to_string(), "Ada Artist".to_string(), "Album A".to_string(), 400, SourceType::Local, None);
        app.add_to_queue_item(&extra);
        assert!(app.session_save_pending, "a save dropped by the throttle must be pending");
        app.last_session_save = Some(std::time::Instant::now() - std::time::Duration::from_secs(6));
        app.end_of_update();
        let saved = crate::session::load(&app.db).expect("session must be saved by the deferred autosave");
        assert!(saved.queue_ids.contains(&extra.id), "the throttled queue edit must be saved");
    }

    #[test]
    fn queue_sync_failure_sets_failure_and_rung1_respawns() {
        let (mut app, evt_tx, cmd_rx) = apple_queue_app_with_events();
        let epoch = app.bump_mirror_epoch();
        let _ = evt_tx.send(crate::player::Event::QueueSyncFailed { epoch, pids: vec!["PID_A".to_string()], message: "Music.app exploded".to_string() });
        app.poll_player_events();
        assert!(app.mirror_failure.is_some(), "QueueSyncFailed must set mirror_failure");
        app.loss = Some(held_episode(10, 0, None));
        app.maybe_check_loss();
        let cmds: Vec<_> = cmd_rx.try_iter().collect();
        assert!(cmds.iter().any(|c| matches!(c, crate::player::Command::Respawn)),
            "rung 1 for a mirror failure must respawn the JXA helper: {:?}", cmds);
    }

#[cfg(test)]
mod song_art_fallback_tests {
    use super::*;

    fn song_test_app(catalog_id: Option<&str>) -> (App, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "aurora-songart-app-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut app, _cmd_rx) = apple_queue_app();
        let mut item = app.items[0].clone();
        item.catalog_id = catalog_id.map(String::from);
        app.current = Some(CurrentPlay { item: item.clone(), paused: false, resume_from: None });
        app.items[0] = item.clone();
        app.art_cache_dir = dir.clone();
        (app, dir)
    }

    #[test]
    fn uses_cached_song_art_on_apple_miss() {
        let (mut app, dir) = song_test_app(Some("song-1"));
        // The album fetch already failed — the song cache file is the
        // fallback and must be picked up without any request.
        let album_key = crate::art::album_art_key(&app.items[0].artist, &app.items[0].album);
        app.art_key = Some(format!("apple-album-none:{album_key}"));
        std::fs::write(dir.join("apple-song-song-1.img"), b"x").unwrap();
        // Retry until the draw path is not blocked by another test's JXA_LOCK.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while std::time::Instant::now() < deadline {
            app.ensure_art();
            if app.art_key.as_deref().unwrap_or("").contains("apple-song-song-1.img") { break; }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(
            app.art_key.as_deref().unwrap_or("").contains("apple-song-song-1.img"),
            "song cache file must be reused on the Apple miss: {:?}",
            app.art_key
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn no_catalog_id_leaves_visualizer_fallback() {
        let (mut app, dir) = song_test_app(None);
        let album_key = crate::art::album_art_key(&app.items[0].artist, &app.items[0].album);
        app.art_key = Some(format!("apple-album-none:{album_key}"));
        app.ensure_art();
        app.ensure_art();
        assert_eq!(
            app.art_key.as_deref(),
            Some(format!("apple-album-none:{album_key}").as_str()),
            "no catalog id must keep the album-none key: {:?}",
            app.art_key
        );
        assert!(app.art_rx.is_none(), "no request may start for a track with no catalog id");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn failed_song_fetch_marks_visualizer_fallback() {
        let (mut app, _dir) = song_test_app(Some("song-1"));
        // Keep a fake player's event sender alive: dropping it would make
        // poll_messages report a disconnect and clear current belief.
        let (evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players.rx = evt_rx;
        // Healthy mirror so the loss ladder stays out of the way.
        app.mirror_sync_key = Some(vec!["PID_A".to_string(), "PID_B".to_string(), "PID_C".to_string()]);
        let cid = "song-1";
        let pending = format!("apple-song-pending:{cid}");
        app.art_key = Some(pending.clone());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send((pending, Err(anyhow::anyhow!("fetch failed")))).ok());
        app.art_rx = Some(rx);
        let mut seen_none = false;
        for _ in 0..100 {
            app.poll_messages();
            if app.art_key.as_deref() == Some(format!("apple-song-none:{cid}").as_str()) { seen_none = true; break; }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(seen_none, "failed song fetch must mark the song art-less so ensure_art doesn't respawn; got key {:?}", app.art_key);
        assert!(app.current.is_some(), "a failed art fetch must not clear the current track");
        // evt_tx must live until the end of the test so poll_messages never
        // reports a disconnect.
        let _evt = evt_tx;
    }

    #[test]
    fn pending_song_fetch_is_not_re_requested() {
        let (mut app, dir) = song_test_app(Some("song-1"));
        let song_pending = "apple-song-pending:song-1";
        app.art_key = Some(song_pending.to_string());
        app.ensure_art();
        assert!(app.art_rx.is_none(), "an in-flight song fetch must not be re-spawned");
        assert_eq!(app.art_key.as_deref(), Some(song_pending), "art_key must stay on the pending fetch");
        std::fs::remove_dir_all(&dir).ok();
    }
}

    // ── fullscreen lyrics: detach / manual scroll / scrollbar ──────────────
    use ratatui::{backend::TestBackend, Terminal};

    #[test]
    fn track_change_detaches_lyrics_pane() {
        let (db, path) = test_db();
        let a = local_item("alpha", 100);
        let b = local_item("beta", 100);
        let items = vec![a.clone(), b.clone()];
        let mut app = App::new(db, items, path, None, None);
        app.current = Some(CurrentPlay { item: a.clone(), paused: true, resume_from: None });
        app.lyrics = Some(crate::lyrics::Lyrics::Synced(vec![(0.0, "line a".to_string())]));
        app.lyrics_last_id = Some(a.id.clone());
        app.lyrics_mode = crate::app::LyricsMode::Full;
        // Move to the next track: lyrics must drop and the pane must detach.
        app.current = Some(CurrentPlay { item: b.clone(), paused: true, resume_from: None });
        app.ensure_lyrics();
        assert!(app.lyrics.is_none(), "track change drops stale lyrics");
        assert!(app.lyrics_detached, "pane must detach on track change");
        assert_eq!(app.lyrics_view(), crate::app::LyricsMode::Off);
    }

    #[test]
    fn track_change_reattaches_from_cache() {
        let (db, path) = test_db();
        let a = local_item("alpha", 100);
        let b = local_item("beta", 100);
        let items = vec![a.clone(), b.clone()];
        let mut app = App::new(db, items, path, None, None);
        app.lyrics_cache.insert(b.id.clone(), Some(crate::lyrics::Lyrics::Synced(vec![(0.0, "line b".to_string())])));
        app.current = Some(CurrentPlay { item: a.clone(), paused: true, resume_from: None });
        app.lyrics_last_id = Some(a.id.clone());
        app.lyrics = Some(crate::lyrics::Lyrics::Synced(vec![(0.0, "line a".to_string())]));
        app.lyrics_mode = crate::app::LyricsMode::Full;
        app.current = Some(CurrentPlay { item: b.clone(), paused: true, resume_from: None });
        app.ensure_lyrics();
        assert!(app.lyrics.is_some(), "cached lyrics must be restored");
        assert!(!app.lyrics_detached, "cached lyrics reattach the pane");
        assert_eq!(app.lyrics_view(), crate::app::LyricsMode::Full);
    }

    #[test]
    fn manual_scroll_marks_manual_and_disables_auto_center() {
        let (db, path) = test_db();
        let item = local_item("song", 100);
        let mut app = App::new(db, vec![item.clone()], path, None, None);
        let lines: Vec<(f64, String)> = (0..80).map(|i| (i as f64, format!("line {i}"))).collect();
        app.lyrics = Some(crate::lyrics::Lyrics::Synced(lines));
        app.lyrics_last_id = Some(item.id.clone());
        app.lyrics_mode = crate::app::LyricsMode::Full;
        app.current = Some(CurrentPlay { item: item.clone(), paused: true, resume_from: None });
        app.clock.on_load(40.0, 100.0);
        app.clock.set_running(false);
        app.lyrics_scroll = 0;
        app.lyrics_scroll_max = 0;
        let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
        let _ = term.draw(|f| app.draw(f, ""));
        let auto_scroll = app.lyrics_scroll;
        assert!(auto_scroll > 0, "pane should auto-center the current line");
        // Manual scroll: mark manual, then scroll down by 3.
        app.lyrics_manual_scroll = true;
        app.lyrics_scroll_by(3);
        assert!(app.lyrics_manual_scroll);
        assert_eq!(app.lyrics_scroll as i32, auto_scroll as i32 + 3);
    }

    #[test]
    fn full_lyrics_pane_draws_scrollbar_when_content_overflows() {
        let (db, path) = test_db();
        let item = local_item("song", 100);
        let mut app = App::new(db, vec![item.clone()], path, None, None);
        let lines: Vec<(f64, String)> = (0..200).map(|i| (i as f64, format!("line {i}"))).collect();
        app.lyrics = Some(crate::lyrics::Lyrics::Synced(lines));
        app.lyrics_last_id = Some(item.id.clone());
        app.lyrics_mode = crate::app::LyricsMode::Full;
        app.current = Some(CurrentPlay { item: item.clone(), paused: true, resume_from: None });
        app.clock.on_load(100.0, 200.0);
        app.clock.set_running(false);
        let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
        let _ = term.draw(|f| app.draw(f, ""));
        let buf = term.backend().buffer().clone();
        let mut text = String::new();
        for row in buf.content().chunks(100) {
            let line: String = row.iter().map(|c| c.symbol()).collect();
            text.push_str(&line);
            text.push('\n');
        }
        assert!(text.contains('█'), "scrollbar thumb should appear:\n{text}");
    }

    #[test]
    fn no_lyrics_result_keeps_detached() {
        let (db, path) = test_db();
        let item = local_item("song", 100);
        let id = item.id.clone();
        let mut app = App::new(db, vec![item.clone()], path, None, None);
        app.current = Some(CurrentPlay { item: item.clone(), paused: true, resume_from: None });
        app.lyrics_mode = crate::app::LyricsMode::Full;
        app.lyrics_detached = true;
        let (tx, rx) = std::sync::mpsc::channel();
        app.lyrics_rx = Some(rx);
        let _ = tx.send((id.clone(), None, None));
        app.poll_messages();
        assert!(app.lyrics.is_none(), "no lyrics result");
        assert!(app.lyrics_detached, "pane must stay detached when no lyrics arrive");
    }

#[cfg(test)]
mod shuffle_menu_tests {
    use super::*;

    fn plain_key(code: crossterm::event::KeyCode) -> crossterm::event::KeyEvent {
        crossterm::event::KeyEvent::new(code, crossterm::event::KeyModifiers::NONE)
    }

    /// Tab on the songs row opens the shuffle menu; Enter replaces the
    /// queue with a shuffled order and plays a random entry.
    #[test]
    fn tab_on_songs_row_opens_shuffle_menu_and_enter_replaces_queue() {
        let mut app = multi_app(alpha_items());
        app.sidebar_cursor = crate::nav::SidebarCursor::Section(Section::Songs);
        app.handle_key(plain_key(crossterm::event::KeyCode::Tab));
        assert!(matches!(app.overlay, Overlay::Menu { level: crate::overlay::MenuLevel::Shuffle, .. }),
            "Tab on the songs row must open the shuffle menu, got {:?}", app.overlay);
        // Enter dispatches the entry: the menu closes and the queue is replaced.
        app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
        assert!(matches!(app.overlay, Overlay::None), "Enter must close the shuffle menu");
        let q = app.queue.as_ref().expect("queue must be replaced by the shuffle");
        assert!(q.shuffle, "queue must be in shuffle mode");
        let mut titles: Vec<&str> = q.items.iter().map(|i| i.title.as_str()).collect();
        titles.sort();
        let alpha = alpha_items();
        let mut expected: Vec<&str> = alpha.iter().map(|i| i.title.as_str()).collect();
        expected.sort();
        assert_eq!(titles, expected, "shuffle must keep every item");
    }

    /// Tab on the queue row is a no-op (no expansion toggle, no shuffle menu).
    #[test]
    fn tab_on_queue_row_opens_the_queue_menu() {
        let mut app = multi_app(alpha_items());
        app.queue = Some(crate::queue::Queue::new(alpha_items(), 0));
        app.sidebar_cursor = crate::nav::SidebarCursor::Section(Section::Queue);
        app.handle_key(plain_key(crossterm::event::KeyCode::Tab));
        match &app.overlay {
            Overlay::Menu { level, item_id, .. } => {
                assert!(matches!(level, crate::overlay::MenuLevel::Queue), "queue row must open the queue menu");
                assert!(item_id.is_empty());
            }
            other => panic!("queue row must open the queue menu, got {other:?}"),
        }
    }

    #[test]
    fn queue_menu_shows_only_clear_queue_and_runs_it() {
        let mut app = multi_app(alpha_items());
        app.queue = Some(crate::queue::Queue::new(alpha_items(), 0));
        app.sidebar_cursor = crate::nav::SidebarCursor::Section(Section::Queue);
        app.handle_key(plain_key(crossterm::event::KeyCode::Tab));
        let entries = crate::overlay::menu_entries(&app, "", crate::overlay::MenuLevel::Queue);
        assert_eq!(entries.len(), 1);
        assert!(matches!(entries[0].0, crate::overlay::MenuEntry::ClearQueue));
        app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
        assert!(matches!(app.overlay, Overlay::ClearQueueConfirm), "clear queue must open the confirmation");
    }

    #[test]
    fn root_menu_has_favorite_not_clear_queue() {
        let mut app = multi_app(alpha_items());
        let items = alpha_items();
        let it = &items[0];
        app.sidebar_cursor = crate::nav::SidebarCursor::Section(Section::Songs);
        let entries = crate::overlay::menu_entries(&app, &it.id, crate::overlay::MenuLevel::Root);
        assert!(entries.iter().any(|(e, _)| matches!(e, crate::overlay::MenuEntry::Favorite)), "root menu must offer favorite");
        assert!(!entries.iter().any(|(e, _)| matches!(e, crate::overlay::MenuEntry::ClearQueue)), "clear queue must not be in the root menu");
    }

    #[test]
    fn root_menu_favorite_toggles_the_song() {
        let mut app = multi_app(alpha_items());
        let items = alpha_items();
        let it = &items[0];
        for item in &app.items.clone() { app.db.upsert_media(item).unwrap(); }
        app.selected = 0;
        let entries = crate::overlay::menu_entries(&app, &it.id, crate::overlay::MenuLevel::Root);
        let idx = entries.iter().position(|(e, _)| matches!(e, crate::overlay::MenuEntry::Favorite)).unwrap();
        app.overlay = Overlay::Menu {
            item_id: it.id.clone(),
            level: crate::overlay::MenuLevel::Root,
            selected: idx,
            parent_selected: 0,
            batch: None,
        };
        app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
        assert!(app.favorites.contains(&it.id), "menu favorite must toggle the song");
    }

    /// Tab on a playlist child row is a no-op (no shuffle menu from children).
    #[test]
    fn tab_on_playlist_child_row_is_a_noop() {
        let mut app = multi_app(alpha_items());
        let id = seed_playlist(&mut app);
        app.playlists_expanded = true;
        app.sidebar_cursor = crate::nav::SidebarCursor::PlaylistChild(id);
        app.handle_key(plain_key(crossterm::event::KeyCode::Tab));
        assert!(matches!(app.overlay, Overlay::None), "playlist child must not open the menu");
        assert!(app.playlists_expanded, "child must not toggle expansion either");
    }
}

#[cfg(test)]
mod index_top_line_tests {
    use super::*;

    fn indexing_app() -> App {
        let mut app = multi_app(Vec::new());
        let (_tx, rx) = std::sync::mpsc::channel::<crate::app::IndexMsg>();
        app.index_rx = Some(rx);
        app
    }

    #[test]
    fn no_index_running_returns_none() {
        let mut app = multi_app(Vec::new());
        assert!(app.index_top_line().is_none(), "no index in flight must return None");
    }

    #[test]
    fn summarizes_total_done_and_cycles_active_sources() {
        let mut app = indexing_app();
        app.index_active = vec![
            crate::source_set::SourceId::Local,
            crate::source_set::SourceId::YouTubeMusic,
        ];
        app.index_progress.insert(crate::source_set::SourceId::Local, (1500, 8100));
        app.index_progress.insert(crate::source_set::SourceId::YouTubeMusic, (0, 0));
        app.index_cycle_at = Some(std::time::Instant::now());
        let line = app.index_top_line().unwrap();
        assert_eq!(line, "indexing songs · 1,500/8,100 · local", "line: {line}");
        assert_eq!(app.index_cycle_index, 0, "cycle stays put before 3 seconds elapse");
    }

    #[test]
    fn cycle_advances_every_three_seconds() {
        let mut app = indexing_app();
        app.index_active = vec![
            crate::source_set::SourceId::Local,
            crate::source_set::SourceId::YouTubeMusic,
        ];
        app.index_progress.insert(crate::source_set::SourceId::Local, (1500, 8100));
        app.index_cycle_at = Some(std::time::Instant::now() - std::time::Duration::from_secs(4));
        let line = app.index_top_line().unwrap();
        assert!(line.contains("youtube music"), "cycle must rotate to the next source: {line}");
        assert_eq!(app.index_cycle_index, 1);
        let line2 = app.index_top_line().unwrap();
        assert!(line2.contains("youtube music"), "cycle must hold for 3 seconds: {line2}");
        assert_eq!(app.index_cycle_index, 1, "cycle must not advance without 3 seconds elapsing");
    }

    #[test]
    fn unknown_total_shows_loading_without_number() {
        let mut app = indexing_app();
        app.index_active = vec![crate::source_set::SourceId::Apple];
        app.index_progress.insert(crate::source_set::SourceId::Apple, (0, 0));
        app.index_cycle_at = Some(std::time::Instant::now());
        let line = app.index_top_line().unwrap();
        assert_eq!(line, "indexing · apple music", "line: {line}");
    }

    #[test]
    fn no_active_sources_shows_generic_indexing() {
        let mut app = indexing_app();
        app.index_active = vec![];
        app.index_progress.insert(crate::source_set::SourceId::Local, (0, 0));
        app.index_cycle_at = Some(std::time::Instant::now());
        let line = app.index_top_line().unwrap();
        assert_eq!(line, "indexing · indexing", "line: {line}");
    }
}

#[cfg(test)]
mod catalog_search_tests {
    use super::*;
    use crate::catalog_search::{CatalogHit, HitKind};

    fn ytm_song_hit(video_id: &str, title: &str) -> CatalogHit {
        CatalogHit {
            source: SourceType::YouTubeMusic,
            kind: HitKind::Song,
            id: video_id.to_string(),
            title: title.to_string(),
            artist: Some("Artist A".to_string()),
            album: Some("Album X".to_string()),
            duration_secs: 180,
            artwork_url: None,
            track_count: None,
            year: None,
            album_id: None,
            in_library: false,
        }
    }

    fn catalog_search_app(item: MediaItem, hits: Vec<CatalogHit>) -> App {
        let (db, dbf) = test_db();
        let mut app = App::new(db, vec![item], dbf, None, None);
        app.overlay = Overlay::CatalogSearch {
            query: "test".to_string(),
            hits,
            selected: 0,
            searching: false,
            notes: vec![],
            filter: None,
        };
        app
    }

    fn ytm_item(video_id: &str) -> MediaItem {
        let mut it = MediaItem::new(
            "Existing".to_string(), "a".to_string(), "b".to_string(), 100,
            SourceType::YouTubeMusic, None,
        );
        it.yt_video_id = Some(video_id.to_string());
        it.id = format!("yt:{}", video_id);
        it
    }

    fn apple_song_hit(id: &str, title: &str, artist: &str) -> CatalogHit {
        CatalogHit {
            source: SourceType::AppleMusic,
            kind: HitKind::Song,
            id: id.to_string(),
            title: title.to_string(),
            artist: Some(artist.to_string()),
            album: Some("Album X".to_string()),
            duration_secs: 180,
            artwork_url: None,
            track_count: None,
            year: None,
            album_id: None,
            in_library: false,
        }
    }

    fn apple_item(catalog_id: &str, title: &str, artist: &str, album: &str) -> MediaItem {
        let mut it = MediaItem::new(
            title.to_string(),
            artist.to_string(),
            album.to_string(),
            180,
            SourceType::AppleMusic,
            None,
        );
        it.catalog_id = Some(catalog_id.to_string());
        it
    }

    fn apple_lookup_in_flight(app: &App) -> bool {
        app.apple_lookup.is_some()
    }

    #[test]
    fn catalog_add_song_appends_item_and_status() {
        let mut app = catalog_search_app(local_item("existing", 10), vec![ytm_song_hit("vid-9", "Nite Song")]);
        let before = app.items.len();
        app.add_catalog_hit();
        assert_eq!(app.items.len(), before + 1);
        let last = app.items.last().unwrap();
        assert_eq!(last.id, "yt:vid-9");
        assert_eq!(last.yt_video_id.as_deref(), Some("vid-9"));
        assert!(app.status.contains("added 1 track"), "status: {}", app.status);
    }

    #[test]
    fn catalog_add_song_already_in_library_is_a_noop() {
        let mut app = catalog_search_app(ytm_item("vid-9"), vec![ytm_song_hit("vid-9", "Nite Song")]);
        let before = app.items.len();
        app.add_catalog_hit();
        assert_eq!(app.items.len(), before);
        if let Overlay::CatalogSearch { notes, .. } = &app.overlay {
            assert!(notes.iter().any(|n| n.contains("already in library")), "notes: {:?}", notes);
        } else {
            panic!("expected catalog search overlay");
        }
    }

    #[test]
    fn catalog_add_artist_hit_opens_the_explore_view() {
        let artist_hit = CatalogHit {
            source: SourceType::YouTubeMusic,
            kind: HitKind::Artist,
            id: "UC-1".to_string(),
            title: "Artist One".to_string(),
            artist: None,
            album: None,
            duration_secs: 0,
            artwork_url: None,
            track_count: None,
            year: None,
            album_id: None,
            in_library: false,
        };
        let mut app = catalog_search_app(local_item("existing", 10), vec![artist_hit]);
        let before = app.items.len();
        app.add_catalog_hit();
        assert_eq!(app.items.len(), before, "artist hit must not add items");
        assert!(matches!(app.overlay, Overlay::None), "search overlay must close, got {:?}", app.overlay);
        assert_eq!(app.nav.section, crate::nav::Section::Artists);
        assert_eq!(
            app.nav.drill,
            Some(crate::nav::Drill::Artist("artist one".to_string())),
            "drill must land on the artist's normalized key"
        );
        let view = app.catalog_artist.as_ref().expect("explore view must be set");
        assert_eq!(view.artist, "Artist One");
        assert!(view.loading, "view must start loading");
        assert!(view.rx.is_none(), "tests never spawn the worker");
    }

    #[test]
    fn catalog_artist_poll_applies_items_and_recanonicalizes_drill() {
        let mut app = catalog_search_app(local_item("existing", 10), vec![]);
        app.set_catalog_artist_view("Artist One".to_string());
        let (tx, rx) = std::sync::mpsc::channel();
        app.catalog_artist.as_mut().unwrap().rx = Some(rx);
        let mut fetched = ytm_item("vid-9");
        fetched.artist = "Artist One".to_string();
        fetched.album = "Alumba".to_string();
        tx.send(crate::catalog_search::ArtistExploreMsg::Ready {
            items: vec![fetched],
            notes: vec!["1 track · 1 album".to_string()],
        }).unwrap();
        app.poll_catalog_artist();
        let view = app.catalog_artist.as_ref().unwrap();
        assert!(!view.loading);
        assert_eq!(view.items.len(), 1);
        assert!(view.rx.is_none(), "rx must be drained after the worker completes");
        // The drill key is re-canonicalized from the fetched items.
        assert_eq!(
            app.nav.drill,
            Some(crate::nav::Drill::Artist("artist one".to_string()))
        );
        assert!(app.status.contains("1 track"), "status: {}", app.status);
    }

    #[test]
    fn view_hit_artist_falls_back_to_the_hit_title_for_artist_hits() {
        // Artist hits carry no artist field; the title is the artist.
        let mut it = ytm_item("vid-keep");
        it.artist = "Artist One".to_string();
        it.id = "yt:keep-1".to_string();
        let mut app = catalog_search_app(it, vec![]);
        let artist_hit = CatalogHit {
            source: SourceType::YouTubeMusic,
            kind: HitKind::Artist,
            id: "UC-1".to_string(),
            title: "Artist One".to_string(),
            artist: None,
            album: None,
            duration_secs: 0,
            artwork_url: None,
            track_count: None,
            year: None,
            album_id: None,
            in_library: false,
        };
        app.view_hit_artist(&artist_hit);
        assert!(matches!(app.overlay, Overlay::None), "overlay must close, got {:?}", app.overlay);
        assert_eq!(app.nav.section, crate::nav::Section::Artists);
        assert_eq!(app.nav.drill, Some(crate::nav::Drill::Artist("artist one".to_string())));
    }

    #[test]
    fn album_already_in_library_opens_it_in_the_library() {
        // When every album track is already in the library, the add lands
        // as a no-op and the album is opened in the library instead.
        let mut existing = ytm_item("vid-a");
        existing.album = "Diamond Life".to_string();
        existing.artist = "Artist A".to_string();
        let mut app = catalog_search_app(existing, vec![]);
        let (tx, rx) = std::sync::mpsc::channel();
        app.catalog_add_rx = Some(rx);
        let mut fetched = ytm_item("vid-a");
        fetched.album = "Diamond Life".to_string();
        fetched.artist = "Artist A".to_string();
        tx.send(crate::catalog_search::CatalogAddMsg::Items {
            label: "Diamond Life".to_string(),
            items: vec![fetched],
            notes: vec![],
            album_id: None,
            album_source: None,
        }).unwrap();
        app.poll_catalog_add();
        assert_eq!(app.items.len(), 1, "album already in the library must not gain items");
        assert_eq!(app.nav.section, crate::nav::Section::Albums);
        match &app.nav.drill {
            Some(crate::nav::Drill::Album(key)) => {
                assert!(key.contains("diamond life"), "drill key: {key}");
            }
            other => panic!("expected album drill, got {other:?}"),
        }
    }

    #[test]
    fn catalog_add_song_resolution_keys_item_by_persistent_id() {
        // When a catalog song resolves against Music.app, the added item is
        // keyed by the same persistent id the index scan uses, so it dedups
        // against the scan row instead of doubling up.
        let mut app = catalog_search_app(local_item("existing", 10), vec![apple_song_hit("song-1", "Nite Song", "Artist A")]);
        app.apple_lookup_stub = Some(Ok(vec![Some("PID-1".to_string())]));
        app.add_catalog_hit();
        app.poll_apple_lookup();
        let new = app.items.iter().find(|i| i.catalog_id.as_deref() == Some("song-1"))
            .expect("resolved track must be added");
        assert_eq!(new.id, "apple:PID-1", "id must match the index scan's key");
        assert_eq!(new.music_id.as_deref(), Some("PID-1"));
    }

    #[test]
    fn catalog_add_album_resolution_keys_items_by_persistent_id() {
        let mut app = catalog_search_app(local_item("existing", 10), vec![]);
        app.apple_lookup_stub = Some(Ok(vec![Some("PID-A".to_string()), None]));
        let (tx, rx) = std::sync::mpsc::channel();
        app.catalog_add_rx = Some(rx);
        tx.send(crate::catalog_search::CatalogAddMsg::Items {
            label: "Album A".to_string(),
            items: vec![
                apple_item("song-1", "Song A", "Artist A", "Album A"),
                apple_item("song-2", "Song B", "Artist A", "Album A"),
            ],
            notes: vec![],
            album_id: None,
            album_source: None,
        }).unwrap();
        app.poll_catalog_add();
        app.poll_apple_lookup();
        let new = app.items.iter().find(|i| i.catalog_id.as_deref() == Some("song-1"))
            .expect("resolved track must be added");
        assert_eq!(new.id, "apple:PID-A", "id must match the index scan's key");
        assert!(app.items.iter().all(|i| i.catalog_id.as_deref() != Some("song-2")),
            "unresolved track must not be added");
    }

    #[test]
    fn catalog_add_worker_items_are_applied() {
        let (db, dbf) = test_db();
        let mut app = App::new(db, vec![local_item("existing", 10)], dbf, None, None);
        app.overlay = Overlay::CatalogSearch {
            query: "album".to_string(),
            hits: vec![],
            selected: 0,
            searching: false,
            notes: vec![],
            filter: None,
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let items = vec![ytm_item("vid-7")];
        app.catalog_add_rx = Some(rx);
        tx.send(crate::catalog_search::CatalogAddMsg::Items {
            label: "Album X".to_string(),
            items,
            notes: vec![],
            album_id: None,
            album_source: None,
        }).unwrap();
        app.poll_catalog_add();
        assert!(app.items.iter().any(|i| i.id == "yt:vid-7"));
        assert!(app.status.contains("added 1 track"), "status: {}", app.status);
    }

    #[test]
    fn stale_catalog_search_result_is_dropped() {
        let (db, dbf) = test_db();
        let mut app = App::new(db, vec![], dbf, None, None);
        app.catalog_search_seq = 5;
        app.overlay = Overlay::CatalogSearch {
            query: "test".to_string(),
            hits: vec![],
            selected: 0,
            searching: true,
            notes: vec![],
            filter: None,
        };
        let (tx, rx) = std::sync::mpsc::channel();
        app.catalog_search_rx = Some(rx);
        // Message with a stale sequence number (older search).
        tx.send(crate::catalog_search::CatalogSearchMsg::Hits {
            seq: 3,
            hits: vec![ytm_song_hit("vid-stale", "Stale")],
            notes: vec![],
        }).unwrap();
        app.poll_catalog_search();
        // Not applied: overlay still searching, no hits.
        if let Overlay::CatalogSearch { hits, searching, .. } = &app.overlay {
            assert!(hits.is_empty());
            assert!(searching);
        } else {
            panic!("expected catalog search overlay");
        }
    }

    #[test]
    fn current_search_result_is_applied_and_marked_in_library() {
        let (db, dbf) = test_db();
        let mut items = vec![ytm_item("vid-keep")];
        let mut app = App::new(db, items.clone(), dbf, None, None);
        app.catalog_search_seq = 5;
        app.overlay = Overlay::CatalogSearch {
            query: "test".to_string(),
            hits: vec![],
            selected: 0,
            searching: true,
            notes: vec![],
            filter: None,
        };
        let (tx, rx) = std::sync::mpsc::channel();
        app.catalog_search_rx = Some(rx);
        tx.send(crate::catalog_search::CatalogSearchMsg::Hits {
            seq: 5,
            hits: vec![
                ytm_song_hit("vid-keep", "Kept"),
                ytm_song_hit("vid-new", "New Track"),
            ],
            notes: vec!["note".to_string()],
        }).unwrap();
        app.poll_catalog_search();
        if let Overlay::CatalogSearch { hits, searching, notes, .. } = &app.overlay {
            assert!(!searching);
            assert_eq!(hits.len(), 2);
            assert!(hits[0].in_library, "first hit should be marked in-library");
            assert!(!hits[1].in_library, "second hit should be new");
            assert_eq!(notes.as_slice(), ["note"]);
        } else {
            panic!("expected catalog search overlay");
        }
        // Items were not modified by a search result.
        assert_eq!(app.items.len(), items.len());
        items.clear();
        assert!(app.status.is_empty() || !app.status.contains("added"));
    }

    fn album_hit(id: &str, title: &str) -> CatalogHit {
        CatalogHit {
            source: SourceType::YouTubeMusic,
            kind: HitKind::Album,
            id: id.to_string(),
            title: title.to_string(),
            artist: Some("Artist A".to_string()),
            album: None,
            duration_secs: 0,
            artwork_url: None,
            track_count: Some(3),
            year: None,
            album_id: None,
            in_library: false,
        }
    }

    #[test]
    fn search_results_are_filtered_by_the_kind_flag() {
        let (db, dbf) = test_db();
        let mut app = App::new(db, vec![], dbf, None, None);
        app.catalog_search_seq = 5;
        app.overlay = Overlay::CatalogSearch {
            query: "iron".to_string(),
            hits: vec![],
            selected: 0,
            searching: true,
            notes: vec![],
            filter: Some(HitKind::Album),
        };
        let (tx, rx) = std::sync::mpsc::channel();
        app.catalog_search_rx = Some(rx);
        tx.send(crate::catalog_search::CatalogSearchMsg::Hits {
            seq: 5,
            hits: vec![
                ytm_song_hit("vid-1", "Song One"),
                album_hit("ALB-1", "Album One"),
                album_hit("ALB-2", "Album Two"),
            ],
            notes: vec![],
        }).unwrap();
        app.poll_catalog_search();
        if let Overlay::CatalogSearch { hits, filter, searching, .. } = &app.overlay {
            assert!(!searching);
            assert_eq!(*filter, Some(HitKind::Album), "filter must survive the update");
            assert_eq!(hits.len(), 2, "song hits must be dropped by the -album filter: {hits:?}");
            assert!(hits.iter().all(|h| h.kind == HitKind::Album));
        } else {
            panic!("expected catalog search overlay");
        }
    }

    #[test]
    fn esc_closes_the_overlay() {
        let mut app = catalog_search_app(local_item("existing", 10), vec![ytm_song_hit("vid-1", "T")]);
        let key = crossterm::event::KeyEvent::new(crossterm::event::KeyCode::Esc, crossterm::event::KeyModifiers::NONE);
        app.handle_catalog_search_key(key);
        assert!(matches!(app.overlay, Overlay::None));
    }

    #[test]
    fn shift_enter_opens_the_hit_menu() {
        let mut app = catalog_search_app(local_item("existing", 10), vec![ytm_song_hit("vid-1", "T")]);
        let key = crossterm::event::KeyEvent::new(crossterm::event::KeyCode::Enter, crossterm::event::KeyModifiers::SHIFT);
        app.handle_catalog_search_key(key);
        let Overlay::HitMenu { search, selected } = &app.overlay else {
            panic!("expected hit menu, got {:?}", app.overlay);
        };
        assert_eq!(search.query, "test");
        assert_eq!(search.hits.len(), 1);
        assert_eq!(search.selected, 0);
        assert_eq!(*selected, 0, "menu starts on the first entry");
    }

    #[test]
    fn hit_menu_esc_restores_the_search_overlay() {
        let mut app = catalog_search_app(local_item("existing", 10), vec![ytm_song_hit("vid-1", "T")]);
        let shift_enter = crossterm::event::KeyEvent::new(crossterm::event::KeyCode::Enter, crossterm::event::KeyModifiers::SHIFT);
        app.handle_catalog_search_key(shift_enter);
        let esc = crossterm::event::KeyEvent::new(crossterm::event::KeyCode::Esc, crossterm::event::KeyModifiers::NONE);
        app.handle_hit_menu_key(esc);
        match &app.overlay {
            Overlay::CatalogSearch { query, hits, selected, .. } => {
                assert_eq!(query, "test");
                assert_eq!(hits.len(), 1);
                assert_eq!(*selected, 0);
            }
            _ => panic!("expected search overlay after esc"),
        }
    }

    #[test]
    fn hit_menu_enter_on_add_closes_menu_and_adds_the_hit() {
        let mut app = catalog_search_app(local_item("existing", 10), vec![ytm_song_hit("vid-9", "Nite Song")]);
        let shift_enter = crossterm::event::KeyEvent::new(crossterm::event::KeyCode::Enter, crossterm::event::KeyModifiers::SHIFT);
        app.handle_catalog_search_key(shift_enter);
        assert!(matches!(app.overlay, Overlay::HitMenu { .. }));
        let plain_enter = crossterm::event::KeyEvent::new(crossterm::event::KeyCode::Enter, crossterm::event::KeyModifiers::NONE);
        app.handle_hit_menu_key(plain_enter);
        // Menu closed, search restored, item added.
        assert!(app.items.iter().any(|i| i.id == "yt:vid-9"), "hit must be added to the library");
        assert!(matches!(app.overlay, Overlay::CatalogSearch { .. }));
    }

    /// Move the hit menu's selection to the entry matching `want` and press Enter.
    fn enter_hit_menu_entry(app: &mut App, want: crate::overlay::HitMenuEntry) {
        let Overlay::HitMenu { search, .. } = &app.overlay else {
            panic!("expected hit menu, got {:?}", app.overlay);
        };
        let hits = search.hits.clone();
        let hit = hits[search.selected].clone();
        let entries = crate::overlay::hit_menu_entries(&hit);
        let idx = entries.iter().position(|(e, _)| *e == want)
            .unwrap_or_else(|| panic!("entry {want:?} not in menu entries"));
        let down = crossterm::event::KeyEvent::new(crossterm::event::KeyCode::Down, crossterm::event::KeyModifiers::NONE);
        for _ in 0..idx { app.handle_hit_menu_key(down); }
        let plain_enter = crossterm::event::KeyEvent::new(crossterm::event::KeyCode::Enter, crossterm::event::KeyModifiers::NONE);
        app.handle_hit_menu_key(plain_enter);
    }

    #[test]
    fn hit_menu_view_artist_navigates_to_that_artist() {
        let mut item = MediaItem::new(
            "Existing".to_string(), "Artist A".to_string(), "Album X".to_string(), 100,
            SourceType::YouTubeMusic, None,
        );
        item.yt_video_id = Some("vid-keep".to_string());
        item.id = "yt:vid-keep".to_string();
        let mut app = catalog_search_app(item, vec![ytm_song_hit("vid-new", "Nite Song")]);
        let shift_enter = crossterm::event::KeyEvent::new(crossterm::event::KeyCode::Enter, crossterm::event::KeyModifiers::SHIFT);
        app.handle_catalog_search_key(shift_enter);
        enter_hit_menu_entry(&mut app, crate::overlay::HitMenuEntry::ViewArtist);
        assert!(matches!(app.overlay, Overlay::None), "search must close on navigation");
        assert_eq!(app.nav.section, crate::nav::Section::Artists);
        assert_eq!(app.nav.drill, Some(crate::nav::Drill::Artist("artist a".to_string())));
    }

    #[test]
    fn hit_menu_view_artist_not_in_library_keeps_search_open_with_a_note() {
        let mut app = catalog_search_app(local_item("existing", 10), vec![ytm_song_hit("vid-1", "T")]);
        let shift_enter = crossterm::event::KeyEvent::new(crossterm::event::KeyCode::Enter, crossterm::event::KeyModifiers::SHIFT);
        app.handle_catalog_search_key(shift_enter);
        enter_hit_menu_entry(&mut app, crate::overlay::HitMenuEntry::ViewArtist);
        match &app.overlay {
            Overlay::CatalogSearch { notes, .. } => {
                assert!(notes.iter().any(|n| n.contains("not in library")), "notes: {:?}", notes);
            }
            _ => panic!("expected search overlay to stay open"),
        }
    }

    #[test]
    fn shift_enter_with_no_hits_is_a_noop() {
        let (db, dbf) = test_db();
        let mut app = App::new(db, vec![], dbf, None, None);
        app.overlay = Overlay::CatalogSearch {
            query: "zzz".to_string(),
            hits: vec![],
            selected: 0,
            searching: false,
            notes: vec![],
            filter: None,
        };
        let key = crossterm::event::KeyEvent::new(crossterm::event::KeyCode::Enter, crossterm::event::KeyModifiers::SHIFT);
        app.handle_catalog_search_key(key);
        assert!(matches!(app.overlay, Overlay::CatalogSearch { .. }));
    }

    #[test]
    fn hit_menu_opens_and_adds_through_the_full_handle_key_path() {
        // End-to-end regression: Shift+Enter through `handle_key` must open
        // the hit menu and Enter must add the song to the library — the same
        // path a user drives (the direct `handle_catalog_search_key` tests
        // skip the `handle_key` dispatch and the kitty/shift-enter handling).
        let hits = vec![apple_song_hit("s1", "Song One", "Artist A")];
        let item = local_item("existing", 10);
        let mut app = catalog_search_app(item.clone(), hits);
        app.apple_lookup_stub = Some(Ok(vec![Some("PID-5".to_string())]));
        let shift_enter = crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Enter,
            crossterm::event::KeyModifiers::SHIFT,
        );
        app.handle_key(shift_enter);
        match &app.overlay {
            Overlay::HitMenu { .. } => {}
            other => panic!("expected hit menu, got {other:?}"),
        }
        // A context menu is never a sidebar change; the library view is kept.
        app.handle_key(crossterm::event::KeyEvent::new(crossterm::event::KeyCode::Enter, crossterm::event::KeyModifiers::NONE));
        assert!(matches!(app.overlay, Overlay::CatalogSearch { .. }),
            "adding from the menu must close it and restore the search: {:?}", app.overlay);
        // The add resolves through the Apple-lookup worker; drain it.
        app.poll_apple_lookup();
        assert!(app.items.iter().any(|i| i.id == "apple:PID-5"),
            "hit added to the library: {:?}", app.items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>());
    }

    #[test]
    fn hit_menu_is_menu_first_not_toggle_play_through_handle_key() {
        // Plain Enter (no shift) in search is play, not the menu — the two
        // must never be interchanged.
        let hits = vec![apple_song_hit("s1", "Song One", "Artist A")];
        let item = local_item("existing", 10);
        let mut app = catalog_search_app(item.clone(), hits);
        app.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Enter,
            crossterm::event::KeyModifiers::NONE,
        ));
        match &app.overlay {
            Overlay::Menu { .. } => panic!("plain Enter must not open the hit menu"),
            Overlay::CatalogSearch { .. } => {}
            _ => {}
        }
        assert!(app.catalog_artist.is_none());
    }

    #[test]
    fn apple_song_add_resolves_and_adds_with_persistent_id() {
        let mut app = catalog_search_app(local_item("existing", 10), vec![apple_song_hit("song-1", "Nite Song", "Artist A")]);
        app.apple_lookup_stub = Some(Ok(vec![Some("PID-1".to_string())]));
        app.add_catalog_hit();
        assert!(apple_lookup_in_flight(&app), "add must defer until the lookup lands");
        assert!(!app.items.iter().any(|i| i.catalog_id.as_deref() == Some("song-1")),
            "nothing may be added while the lookup is in flight");
        app.poll_apple_lookup();
        let new = app.items.iter().find(|i| i.catalog_id.as_deref() == Some("song-1"))
            .expect("resolved track must be added");
        assert_eq!(new.music_id.as_deref(), Some("PID-1"));
        assert_eq!(new.source_type, SourceType::AppleMusic);
        // The song is added and then starts playing (the fix-3 contract).
        let pending = app.pending_load.as_ref().map(|c| c.id.as_str().to_string());
        assert_eq!(pending.as_deref(), Some(new.id.as_str()),
            "resolved song must start playing: pending={:?} status={}", pending, app.status);
    }

    #[test]
    fn apple_song_add_not_in_library_is_not_added() {
        let mut app = catalog_search_app(local_item("existing", 10), vec![apple_song_hit("song-1", "Nite Song", "Artist A")]);
        // Stub unset — defaults to [None] (not in Music.app).
        app.add_catalog_hit();
        app.poll_apple_lookup();
        assert!(!app.items.iter().any(|i| i.catalog_id.as_deref() == Some("song-1")),
            "track must not be added when it is not in Music.app");
        assert!(app.status.contains("not in Music.app"), "status: {}", app.status);
    }

    #[test]
    fn apple_song_add_lookup_failure_is_honest() {
        let mut app = catalog_search_app(local_item("existing", 10), vec![apple_song_hit("song-1", "Nite Song", "Artist A")]);
        app.apple_lookup_stub = Some(Err("JXA exploded".to_string()));
        app.add_catalog_hit();
        app.poll_apple_lookup();
        assert!(!app.items.iter().any(|i| i.catalog_id.as_deref() == Some("song-1")));
        assert!(app.status.contains("lookup failed"), "status: {}", app.status);
    }

    #[test]
    fn apple_album_add_resolves_found_tracks_and_skips_absent_ones() {
        let (db, dbf) = test_db();
        let mut app = App::new(db, vec![local_item("existing", 10)], dbf, None, None);
        app.overlay = Overlay::CatalogSearch { query: "Diamond Life".to_string(), hits: vec![], selected: 0, searching: false, notes: vec![], filter: None };
        app.apple_lookup_stub = Some(Ok(vec![Some("PID-A".to_string()), None]));
        let (tx, rx) = std::sync::mpsc::channel();
        app.catalog_add_rx = Some(rx);
        tx.send(crate::catalog_search::CatalogAddMsg::Items {
            label: "Diamond Life".to_string(),
            items: vec![
                apple_item("song-1", "Song A", "Artist A", "Diamond Life"),
                apple_item("song-2", "Song B", "Artist A", "Diamond Life"),
            ],
            notes: vec![],
            album_id: None,
            album_source: None,
        }).unwrap();
        app.poll_catalog_add();
        assert!(apple_lookup_in_flight(&app), "album-add must wait for the Apple resolution");
        assert!(!app.items.iter().any(|i| i.catalog_id.as_deref() == Some("song-1")));
        app.poll_apple_lookup();
        let found = app.items.iter().find(|i| i.catalog_id.as_deref() == Some("song-1"))
            .expect("found track must be added");
        assert_eq!(found.music_id.as_deref(), Some("PID-A"));
        assert!(!app.items.iter().any(|i| i.catalog_id.as_deref() == Some("song-2")),
            "tracks not in Music.app must not be added");
        assert!(app.status.contains("not in Music.app"), "status: {}", app.status);
    }

    #[test]
    fn apple_album_add_all_absent_adds_nothing_and_does_not_open_the_album() {
        let (db, dbf) = test_db();
        let mut app = App::new(db, vec![local_item("existing", 10)], dbf, None, None);
        app.overlay = Overlay::CatalogSearch { query: "Diamond Life".to_string(), hits: vec![], selected: 0, searching: false, notes: vec![], filter: None };
        app.apple_lookup_stub = Some(Ok(vec![None, None]));
        let (tx, rx) = std::sync::mpsc::channel();
        app.catalog_add_rx = Some(rx);
        tx.send(crate::catalog_search::CatalogAddMsg::Items {
            label: "Diamond Life".to_string(),
            items: vec![
                apple_item("song-1", "Song A", "Artist A", "Diamond Life"),
                apple_item("song-2", "Song B", "Artist A", "Diamond Life"),
            ],
            notes: vec![],
            album_id: None,
            album_source: None,
        }).unwrap();
        app.poll_catalog_add();
        app.poll_apple_lookup();
        assert!(!app.items.iter().any(|i| i.source_type == SourceType::AppleMusic));
        assert!(app.status.contains("not in Music.app"), "status: {}", app.status);
        assert!(matches!(app.nav.section, crate::nav::Section::Songs), "album must not open when nothing was added");
    }

    #[test]
    fn apple_lookup_queued_while_one_in_flight_is_not_dropped() {
        // Regression: pressing Enter on a song while another Apple lookup is
        // in flight must queue the new lookup, not silently drop it — the
        // add would otherwise never happen and nothing would play.
        let mut app = catalog_search_app(
            local_item("existing", 10),
            vec![apple_song_hit("song-1", "First Song", "Artist A")],
        );
        app.apple_lookup_stub = Some(Ok(vec![Some("PID-1".to_string())]));
        app.start_apple_lookup(
            vec![("First Song".to_string(), "Artist A".to_string())],
            crate::app::search::AppleLookupKind::Song {
                hit: apple_song_hit("song-1", "First Song", "Artist A"),
            },
        );
        assert!(apple_lookup_in_flight(&app));
        app.start_apple_lookup(
            vec![("Second Song".to_string(), "Artist B".to_string())],
            crate::app::search::AppleLookupKind::Song {
                hit: apple_song_hit("song-2", "Second Song", "Artist B"),
            },
        );
        assert_eq!(app.apple_lookup_pending.len(), 1, "second lookup must be queued, not dropped");
        app.poll_apple_lookup();
        assert!(app.items.iter().any(|i| i.catalog_id.as_deref() == Some("song-1")),
            "first lookup must be applied: {:?}", app.items.iter().map(|i| i.catalog_id.clone()).collect::<Vec<_>>());
        assert!(app.apple_lookup_pending.is_empty(), "pending queue must be drained");
        assert!(apple_lookup_in_flight(&app), "second lookup must start once the first lands");
        app.poll_apple_lookup();
        assert!(!apple_lookup_in_flight(&app), "second lookup must finish");
        let notes = match &app.overlay {
            crate::app::Overlay::CatalogSearch { notes, .. } => notes.clone(),
            _ => vec![],
        };
        assert!(notes.iter().any(|n| n.contains("already in library")),
            "second lookup must be applied (deduped): {:?}", notes);
    }

    #[test]
    fn library_add_song_fires_for_apple_song_add() {
        use crate::library_add::{AddKind, ExternalLibrary};
        let mut app = catalog_search_app(local_item("existing", 10), vec![apple_song_hit("song-1", "Nite Song", "Artist A")]);
        app.apple_lookup_stub = Some(Ok(vec![Some("PID-1".to_string())]));
        app.add_catalog_hit();
        assert!(apple_lookup_in_flight(&app));
        let (library, kind, id, label) = app.library_add_stub.clone()
            .expect("apple song add must request an external library add");
        assert_eq!(library, ExternalLibrary::AppleMusic);
        assert_eq!(kind, AddKind::Song);
        assert_eq!(id, "song-1");
        assert_eq!(label, "Nite Song");
    }

    #[test]
    fn library_add_song_does_not_fire_when_local_bookmark_exists() {
        // Song already in the local library: cloud add must not fire either.
        let mut existing = apple_item("song-1", "Nite Song", "Artist A", "Album X");
        existing.id = "apple:Nite Song|Artist A".to_string();
        let mut app = catalog_search_app(existing, vec![apple_song_hit("song-1", "Nite Song", "Artist A")]);
        app.apple_lookup_stub = Some(Ok(vec![Some("PID-1".to_string())]));
        app.add_catalog_hit();
        app.poll_apple_lookup();
        assert!(app.library_add_stub.is_none(), "no external add when the song is already in the library");
    }

    #[test]
    fn library_add_album_fires_for_apple_album_add() {
        use crate::library_add::{AddKind, ExternalLibrary};
        let (db, dbf) = test_db();
        let mut app = App::new(db, vec![local_item("existing", 10)], dbf, None, None);
        app.overlay = Overlay::CatalogSearch { query: "Diamond Life".to_string(), hits: vec![], selected: 0, searching: false, notes: vec![], filter: None };
        app.apple_lookup_stub = Some(Ok(vec![Some("PID-A".to_string()), None]));
        let (tx, rx) = std::sync::mpsc::channel();
        app.catalog_add_rx = Some(rx);
        tx.send(crate::catalog_search::CatalogAddMsg::Items {
            label: "Diamond Life".to_string(),
            items: vec![
                apple_item("song-1", "Song A", "Artist A", "Diamond Life"),
                apple_item("song-2", "Song B", "Artist A", "Diamond Life"),
            ],
            notes: vec![],
            album_id: Some("ALB-9".to_string()),
            album_source: Some(SourceType::AppleMusic),
        }).unwrap();
        app.poll_catalog_add();
        app.poll_apple_lookup();
        let (library, kind, id, label) = app.library_add_stub.clone()
            .expect("apple album add must request an external library add");
        assert_eq!(library, ExternalLibrary::AppleMusic);
        assert_eq!(kind, AddKind::Album);
        assert_eq!(id, "ALB-9");
        assert_eq!(label, "Diamond Life");
    }

    #[test]
    fn library_add_album_does_not_fire_for_ytm_album() {
        let (db, dbf) = test_db();
        let mut app = App::new(db, vec![local_item("existing", 10)], dbf, None, None);
        app.overlay = Overlay::CatalogSearch { query: "Hits".to_string(), hits: vec![], selected: 0, searching: false, notes: vec![], filter: None };
        let (tx, rx) = std::sync::mpsc::channel();
        app.catalog_add_rx = Some(rx);
        tx.send(crate::catalog_search::CatalogAddMsg::Items {
            label: "2000".to_string(),
            items: vec![ytm_item("vid-1")],
            notes: vec![],
            album_id: Some("ALB-Y".to_string()),
            album_source: Some(SourceType::YouTubeMusic),
        }).unwrap();
        app.poll_catalog_add();
        assert!(app.library_add_stub.is_none(), "no external add for a YouTube Music album");
    }

    #[test]
    fn library_add_success_sets_title_bar_notice() {
        let mut app = test_app(test_db().0, test_db().1, local_item("existing", 10));
        app.overlay = Overlay::CatalogSearch { query: "zzz".to_string(), hits: vec![], selected: 0, searching: false, notes: vec!["old note".to_string()], filter: None };
        let (tx, rx) = std::sync::mpsc::channel();
        app.library_add_rx = Some(rx);
        tx.send(crate::library_add::Msg::Done {
            library: crate::library_add::ExternalLibrary::AppleMusic,
            kind: crate::library_add::AddKind::Song,
            label: "A Based Prayer".to_string(),
            outcome: crate::library_add::Outcome::Added,
        }).unwrap();
        app.poll_library_add();
        assert_eq!(app.library_add_notice.as_deref(), Some("A Based Prayer added to Apple Music library"));
        assert!(app.status.contains("A Based Prayer added to Apple Music library"), "status: {}", app.status);
        if let Overlay::CatalogSearch { notes, .. } = &app.overlay {
            assert!(notes.iter().any(|n| n.contains("A Based Prayer added to Apple Music library")), "notes: {:?}", notes);
        } else {
            panic!("expected catalog search overlay");
        }
        assert!(app.library_add_rx.is_none(), "receiver must be cleared after completion");
    }

    #[test]
    fn library_add_notice_auto_dismisses_after_eight_seconds() {
        let mut app = test_app(test_db().0, test_db().1, local_item("existing", 10));
        app.library_add_notice = Some("A Based Prayer added to Apple Music library".to_string());
        app.library_add_notice_at = Some(std::time::Instant::now() - std::time::Duration::from_secs(9));
        app.poll_messages();
        assert_eq!(app.library_add_notice, None, "notice must age out");
        assert!(app.library_add_notice_at.is_none());
    }

    #[test]
    fn library_add_notice_not_yet_dismissed_when_fresh() {
        let mut app = test_app(test_db().0, test_db().1, local_item("existing", 10));
        app.library_add_notice = Some("A Based Prayer added to Apple Music library".to_string());
        app.library_add_notice_at = Some(std::time::Instant::now());
        app.poll_messages();
        assert_eq!(app.library_add_notice.as_deref(), Some("A Based Prayer added to Apple Music library"));
    }

    #[test]
    fn library_add_success_triggers_reindex() {
        // Scratch dir as the index source; the local job against an empty
        // dir is fast. This is the behavior the user asked for: a successful
        // external library add must re-scan so the added album shows up.
        let dir = std::env::temp_dir().join(format!(
            "aurora-add-reindex-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cache = std::env::temp_dir().join(format!(
            "aurora-add-reindex-art-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::SeqCst)));
        let mut app = test_app(test_db().0, test_db().1, local_item("existing", 10));
        app.index_config = Some((vec![dir.clone()], vec![], false, cache.clone()));
        let (tx, rx) = std::sync::mpsc::channel();
        app.library_add_rx = Some(rx);
        tx.send(crate::library_add::Msg::Done {
            library: crate::library_add::ExternalLibrary::AppleMusic,
            kind: crate::library_add::AddKind::Song,
            label: "A Based Prayer".to_string(),
            outcome: crate::library_add::Outcome::Added,
        }).unwrap();
        app.poll_library_add();
        assert!(app.index_rx.is_some(), "a successful external add must trigger a re-index");
        for _ in 0..200 {
            app.poll_messages();
            if app.index_rx.is_none() { break; }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(app.index_rx.is_none(), "re-index must complete");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn library_add_failure_does_not_trigger_reindex() {
        let mut app = test_app(test_db().0, test_db().1, local_item("existing", 10));
        app.index_config = Some((vec![], vec![], false, std::env::temp_dir()));
        let (tx, rx) = std::sync::mpsc::channel();
        app.library_add_rx = Some(rx);
        tx.send(crate::library_add::Msg::Done {
            library: crate::library_add::ExternalLibrary::AppleMusic,
            kind: crate::library_add::AddKind::Song,
            label: "A Based Prayer".to_string(),
            outcome: crate::library_add::Outcome::Failed("HTTP 409".to_string()),
        }).unwrap();
        app.poll_library_add();
        assert!(app.index_rx.is_none(), "a failed add must not trigger a re-index");
    }

    #[test]
    fn library_add_failure_is_honest() {
        let mut app = test_app(test_db().0, test_db().1, local_item("existing", 10));
        let (tx, rx) = std::sync::mpsc::channel();
        app.library_add_rx = Some(rx);
        tx.send(crate::library_add::Msg::Done {
            library: crate::library_add::ExternalLibrary::AppleMusic,
            kind: crate::library_add::AddKind::Song,
            label: "A Based Prayer".to_string(),
            outcome: crate::library_add::Outcome::Failed("HTTP 409".to_string()),
        }).unwrap();
        app.poll_library_add();
        assert_eq!(app.library_add_notice.as_deref(), Some("could not add A Based Prayer to Apple Music library: HTTP 409"));
        assert!(app.status.contains("could not add"), "status: {}", app.status);
    }

    #[test]
    fn library_add_worker_end_is_honest() {
        let mut app = test_app(test_db().0, test_db().1, local_item("existing", 10));
        let (tx, rx) = std::sync::mpsc::channel();
        app.library_add_rx = Some(rx);
        drop(tx);
        app.poll_library_add();
        assert_eq!(app.library_add_notice, None);
        assert_eq!(app.status, "library add failed — worker ended");
        assert!(app.library_add_rx.is_none());
    }

    #[test]
    fn apple_album_already_in_library_opens_it_after_resolution() {
        // Simulate a scan-created row: persistent-id key, like the index writes.
        let mut existing = apple_item("song-1", "Song A", "Artist A", "Diamond Life");
        existing.id = "apple:PID-1".to_string();
        existing.music_id = Some("PID-1".to_string());
        let (db, dbf) = test_db();
        let mut app = App::new(db, vec![existing], dbf, None, None);
        app.overlay = Overlay::CatalogSearch { query: "Diamond Life".to_string(), hits: vec![], selected: 0, searching: false, notes: vec![], filter: None };
        app.apple_lookup_stub = Some(Ok(vec![Some("PID-1".to_string())]));
        let (tx, rx) = std::sync::mpsc::channel();
        app.catalog_add_rx = Some(rx);
        tx.send(crate::catalog_search::CatalogAddMsg::Items {
            label: "Diamond Life".to_string(),
            items: vec![apple_item("song-1", "Song A", "Artist A", "Diamond Life")],
            notes: vec![],
            album_id: None,
            album_source: None,
        }).unwrap();
        app.poll_catalog_add();
        app.poll_apple_lookup();
        assert_eq!(app.items.len(), 1, "album already in the library must not gain items");
        assert!(matches!(app.nav.section, crate::nav::Section::Albums), "album must open in the library");
    }

    #[test]
    fn enter_on_song_already_in_library_jumps_and_plays() {
        let item = ytm_item("vid-1");
        let mut app = catalog_search_app(item.clone(), vec![ytm_song_hit("vid-1", "Nite Song")]);
        app.handle_key(crossterm::event::KeyEvent::new(crossterm::event::KeyCode::Enter, crossterm::event::KeyModifiers::NONE));
        assert!(matches!(app.overlay, Overlay::None), "overlay must close: {:?}", app.overlay);
        assert_eq!(app.items.len(), 1, "already-in-library song must not be re-added");
        let pending = app.pending_load.as_ref().map(|c| c.id.as_str().to_string());
        assert_eq!(pending.as_deref(), Some(item.id.as_str()), "must start playing: pending={:?}", pending);
        let selected_row = app.view.get(app.selected);
        assert_eq!(selected_row.and_then(|r| app.row_item_id(r)), Some(item.id.as_str()),
            "must jump the library cursor to the song");
    }


    #[test]
    fn driver_warning_event_sets_status_line() {
        let item = MediaItem::new(
            "T".to_string(), "A".to_string(), "B".to_string(), 30,
            SourceType::YouTubeMusic, None,
        );
        let (db, dbf) = test_db();
        let mut app = test_app(db, dbf, item.clone());
        let (cmd_tx, _cmd_rx) = std::sync::mpsc::channel();
        let (evt_tx, evt_rx) = std::sync::mpsc::channel();
        app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
        let _ = evt_tx.send(crate::player::Event::Warning { message: "YTM session cookies rotated".to_string() });
        app.poll_player_events();
        assert_eq!(app.status, "YTM session cookies rotated");
    }
}
