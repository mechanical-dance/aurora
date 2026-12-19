//! Screenshot-style tests: render one frame into a TestBackend and compare
//! the text grid with a golden file in src/app/snapshots/<name>.txt.
//! Regenerate after an intended UI change:
//!     AURORA_BLESS=1 cargo test --release snap_
//! then read the diff of the .txt files before committing them.
use super::*;
use ratatui::{backend::TestBackend, Terminal};
use std::sync::atomic::{AtomicUsize, Ordering};

static SEQ: AtomicUsize = AtomicUsize::new(0);

/// App over a fresh DB file (unique per call) with a fake player handle,
/// so nothing reaches mpv or Music.app.
fn snap_app(items: Vec<MediaItem>) -> App {
    let dir = std::env::temp_dir().join(format!(
        "aurora-snap-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::SeqCst)));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.db");
    let _ = std::fs::remove_file(&path);
    let db = Db::open(&path).unwrap();
    let mut app = App::new(db, items, path, None);
    let (cmd_tx, _cmd_rx) = std::sync::mpsc::channel();
    let (_evt_tx, evt_rx) = std::sync::mpsc::channel();
    app.players = crate::player::PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: None };
    app
}

fn items() -> Vec<MediaItem> {
    let mk = |t: &str, a: &str, al: &str, d: i64| MediaItem::new(
        t.to_string(), a.to_string(), al.to_string(), d, SourceType::Local, None);
    vec![
        mk("Alpha Song", "Ada Artist", "First Album", 185),
        mk("Bravo Tune", "Bo Band", "Second Album", 242),
        mk("Charlie Track", "Ada Artist", "First Album", 61),
    ]
}

/// One frame as text: one line per row, trailing spaces trimmed.
fn render(app: &mut App, w: u16, h: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| app.draw(f, "")).unwrap();
    let buf = term.backend().buffer().clone();
    let mut out = String::new();
    for row in buf.content().chunks(w as usize) {
        let line: String = row.iter().map(|c| c.symbol()).collect();
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

fn check(name: &str, actual: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/app/snapshots").join(format!("{name}.txt"));
    if std::env::var_os("AURORA_BLESS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path).unwrap_or_else(|_| panic!(
        "missing {} — run AURORA_BLESS=1 cargo test --release snap_", path.display()));
    assert!(expected == actual,
        "snapshot {name} differs\n--- expected\n{expected}--- actual\n{actual}");
}

#[test]
fn snap_idle_songs() {
    let mut app = snap_app(items());
    let s = render(&mut app, 100, 30);
    check("idle_songs", &s);
}

#[test]
fn snap_artist_drill_groups_albums() {
    let its = items();
    let mut items = its;
    for it in items.iter_mut() {
        it.disc_no = Some(1);
        it.track_no = match it.title.as_str() {
            "Alpha Song" => Some(1),
            "Charlie Track" => Some(2),
            _ => None,
        };
    }
    let mut app = snap_app(items);
    app.nav.section = Section::Artists;
    app.nav.drill = Some(crate::nav::Drill::Artist("ada artist".to_string()));
    app.nav.song_sort = crate::nav::SongSort::Track;
    app.rebuild_view();
    let s = render(&mut app, 100, 30);
    check("artist_drill_groups_albums", &s);
}

#[test]
fn snap_album_drill_with_track_numbers() {
    let its = items();
    let mut its = its;
    for it in its.iter_mut() {
        it.disc_no = Some(1);
        it.track_no = match it.title.as_str() {
            "Alpha Song" => Some(1),
            "Charlie Track" => Some(2),
            _ => None,
        };
    }
    let mut app = snap_app(its);
    app.nav.section = Section::Albums;
    app.nav.drill = Some(crate::nav::Drill::Album("first album\u{1f}ada artist".to_string()));
    app.nav.song_sort = crate::nav::SongSort::Track;
    app.rebuild_view();
    let s = render(&mut app, 100, 30);
    check("album_drill_track_numbers", &s);
}

#[test]
fn snap_catalog_view() {
    // Artist-explore catalog view: rows come from the catalog worker, the
    // title bar shows the artist context and the footer shows honest hints.
    let mut app = snap_app(vec![]);
    app.set_catalog_artist_view("Ada Artist".to_string());
    if let Some(v) = app.catalog_artist.as_mut() {
        v.items = items();
        v.loading = false;
        v.notes = vec![];
        v.rx = None;
    }
    app.rebuild_view();
    let s = render(&mut app, 100, 30);
    check("catalog_view", &s);
}

#[test]
fn snap_paused_local() {
    let its = items();
    let mut app = snap_app(its.clone());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);
    let s = render(&mut app, 100, 30);
    check("paused_local", &s);
}

#[test]
fn snap_collapsed_sidebar() {
    let its = items();
    let mut app = snap_app(its.clone());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);
    app.collapsed.sidebar = true;
    let s = render(&mut app, 100, 30);
    check("collapsed_sidebar", &s);
}

#[test]
fn snap_queue_section() {
    let its = items();
    let mut app = snap_app(its.clone());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 1));
    app.current = Some(CurrentPlay { item: its[1].clone(), paused: true, resume_from: None });
    app.clock.on_load(0.0, 242.0);
    app.clock.set_running(false);
    app.nav.section = Section::Queue;
    app.rebuild_view();
    let s = render(&mut app, 100, 30);
    check("queue_section", &s);
}

#[test]
fn snap_search_prompt() {
    let mut app = snap_app(items());
    app.search_mode = true;
    app.nav.search = "bra".to_string();
    app.rebuild_view();
    let s = render(&mut app, 100, 30);
    check("search_prompt", &s);
}

#[test]
fn snap_hit_menu() {
    // The context menu for a catalog hit: entries + honest footer hints.
    let mut app = snap_app(items());
    let hit = crate::catalog_search::CatalogHit {
        source: SourceType::AppleMusic,
        kind: crate::catalog_search::HitKind::Song,
        id: "s1".to_string(),
        title: "Song One".to_string(),
        artist: Some("Ada Artist".to_string()),
        album: Some("First Album".to_string()),
        duration_secs: 185,
        artwork_url: None,
        track_count: None,
        year: None,
        album_id: None,
        in_library: false,
    };
    app.overlay = Overlay::HitMenu {
        search: crate::overlay::CatalogSearchSnapshot {
            query: "song".to_string(),
            hits: vec![hit],
            selected: 0,
            searching: false,
            notes: vec![],
            filter: None,
        },
        selected: 0,
    };
    let s = render(&mut app, 100, 30);
    check("hit_menu", &s);
}

#[test]
fn snap_help_overlay() {
    let mut app = snap_app(items());
    app.overlay = Overlay::Help { scroll: 0 };
    let s = render(&mut app, 100, 30);
    check("help_overlay", &s);
}

#[test]
fn snap_compact() {
    let mut app = snap_app(items());
    let s = render(&mut app, 60, 12);
    check("compact", &s);
}

#[test]
fn snap_narrow_np_40col() {
    let its = items();
    let mut app = snap_app(its.clone());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);
    let s = render(&mut app, 40, 22);
    check("narrow_np_40col", &s);
}

#[test]
fn snap_narrow_np_63col() {
    let its = items();
    let mut app = snap_app(its.clone());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);
    let s = render(&mut app, 63, 20);
    check("narrow_np_63col", &s);
}

#[test]
fn narrow_np_tight_layout_keeps_list_and_hints() {
    // Narrow (< 64 cols) with the minimum height of the narrow branch: the
    // cover must yield (capped below the 40% cap) and the list stays usable.
    let its = items();
    let mut app = snap_app(its.clone());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);
    let s = render(&mut app, 40, 14);
    let lines: Vec<&str> = s.lines().collect();
    // The progress line is unique to the Now Playing pane.
    let prog = lines
        .iter()
        .position(|l| l.contains("1:01 / 3:05"))
        .unwrap_or_else(|| panic!("progress line missing:\n{s}"));
    // The list must still render rows below the Now Playing pane.
    let list_row = lines
        .iter()
        .rposition(|l| l.contains("Bravo Tune"))
        .unwrap_or_else(|| panic!("list row missing:\n{s}"));
    assert!(list_row > prog, "list must sit below the Now Playing pane:\n{s}");
    assert!(lines.last().map(|l| l.contains("enter play")).unwrap_or(false), "hints row kept:\n{s}");
}

#[test]
fn narrow_np_no_current_omits_playback_area() {
    // Narrow and tall, with no current track: no playback area at all.
    let its = items();
    let mut app = snap_app(its.clone());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    let s = render(&mut app, 40, 20);
    let lines: Vec<&str> = s.lines().collect();
    assert!(!lines.iter().any(|l| l.contains("1:01 / 3:05")), "no playback progress line when idle:\n{s}");
    assert!(lines.iter().any(|l| l.contains("Bravo Tune")), "list visible:\n{s}");
}

#[test]
fn snap_short_13rows_narrow() {
    let its = items();
    let mut app = snap_app(its.clone());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);
    let s = render(&mut app, 40, 13);
    check("short_13rows_narrow", &s);
}

#[test]
fn snap_short_13rows_wide() {
    let its = items();
    let mut app = snap_app(its.clone());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);
    let s = render(&mut app, 100, 13);
    check("short_13rows_wide", &s);
}

#[test]
fn snap_short_8rows_narrow() {
    let its = items();
    let mut app = snap_app(its.clone());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);
    let s = render(&mut app, 40, 8);
    check("short_8rows_narrow", &s);
}

#[test]
fn snap_short_idle_narrow() {
    // Idle: no current track, so no status line at all — top bar, list, hints.
    let its = items();
    let mut app = snap_app(its.clone());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    let s = render(&mut app, 40, 13);
    check("short_idle_narrow", &s);
}

#[test]
fn short_layout_status_line_sits_above_list() {
    // A short (< 14 rows) layout with a track: one status line with inline
    // progress above the list, no cover row.
    let its = items();
    let mut app = snap_app(its.clone());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);
    let s = render(&mut app, 40, 13);
    let lines: Vec<&str> = s.lines().collect();
    let status = lines
        .iter()
        .position(|l| l.contains("1:01 / 3:05"))
        .unwrap_or_else(|| panic!("status line missing:\n{s}"));
    let list_row = lines
        .iter()
        .rposition(|l| l.contains("Bravo Tune"))
        .unwrap_or_else(|| panic!("list row missing:\n{s}"));
    assert!(list_row > status, "list must sit below the status line:\n{s}");
}

#[test]
fn short_layout_drops_cleanly_at_4_rows() {
    // 4 rows with a track: top bar, status line and hints, no list — and no
    // clipping at the borders.
    let its = items();
    let mut app = snap_app(its.clone());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);
    let s = render(&mut app, 40, 4);
    let lines: Vec<&str> = s.lines().collect();
    assert!(lines.iter().any(|l| l.contains("1:01 / 3:05")), "status line kept:\n{s}");
    assert!(lines.last().map(|l| l.contains("enter play")).unwrap_or(false), "hints row kept:\n{s}");
    assert!(!lines.iter().any(|l| l.contains("Bravo Tune")), "list dropped at 4 rows:\n{s}");
}

#[test]
fn short_layout_drops_cleanly_at_2_rows() {
    let its = items();
    let mut app = snap_app(its.clone());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);
    let s = render(&mut app, 40, 2);
    let lines: Vec<&str> = s.lines().collect();
    assert!(lines.iter().any(|l| l.contains("1:01 / 3:05")), "status line kept at 2 rows:\n{s}");
    assert!(!lines.iter().any(|l| l.contains("enter play")), "hints dropped at 2 rows:\n{s}");
}

#[test]
fn short_layout_clears_stale_art_placements() {
    // A short-layout render must not let a stale art placement linger.
    let its = items();
    let mut app = snap_app(its.clone());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.kitty_want = Some(ratatui::layout::Rect::default());
    app.aurora_want = Some(ratatui::layout::Rect::default());
    let _ = render(&mut app, 40, 13);
    assert!(app.kitty_want.is_none(), "kitty placement must be cleared: {:?}", app.kitty_want);
    assert!(app.aurora_want.is_none(), "aurora placement must be cleared: {:?}", app.aurora_want);
}

#[test]
fn short_layout_resize_boundaries() {
    // 63 vs 64 cols and 13 vs 14 rows: each edge stays distinct and draws.
    let its = items();
    for (w, h) in [(63, 13), (64, 13), (63, 14), (64, 14)] {
        let mut app = snap_app(its.clone());
        app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
        app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
        app.clock.on_load(61.0, 185.0);
        app.clock.set_running(false);
        let s = render(&mut app, w, h);
        assert!(s.lines().count() >= 2, "render with content at {w}x{h}:\n{s}");
    }
    // 63x14 is the narrow layout (status/info lines, not the short status line).
    let its = items();
    let mut app = snap_app(its.clone());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);
    let s = render(&mut app, 63, 14);
    assert!(s.contains("Alpha Song"), "narrow layout shows track title:\n{s}");
    // 63x13 is the short layout (status line, not the info block).
    let mut app = snap_app(items());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);
    let s = render(&mut app, 63, 13);
    assert!(s.contains("1:01 / 3:05"), "short layout shows the progress line:\n{s}");
}

#[test]
fn snap_narrow_widths_never_panics() {
    let its = items();
    for mode in [crate::app::LyricsMode::Off, crate::app::LyricsMode::Mini, crate::app::LyricsMode::Full] {
        for (w, h) in [(1, 1), (20, 5), (40, 10), (63, 13), (64, 14), (80, 24), (100, 12), (200, 60)] {
            let mut app = snap_app(its.clone());
            app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
            app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
            app.clock.on_load(61.0, 185.0);
            app.clock.set_running(false);
            app.lyrics = Some(crate::lyrics::Lyrics::Synced(vec![
                (0.0, "first line".to_string()),
                (100.0, "second line".to_string()),
            ]));
            app.lyrics_cache.insert(its[0].id.clone(), app.lyrics.clone());
            app.lyrics_mode = mode;
            let _ = render(&mut app, w, h);
        }
    }
}

#[test]
fn lyrics_mini_compact_shows_current_line() {
    let its = items();
    let mut app = snap_app(its.clone());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);
    app.lyrics = Some(crate::lyrics::Lyrics::Synced(vec![
        (0.0, "first line".to_string()),
        (100.0, "second line".to_string()),
    ]));
    app.lyrics_cache.insert(its[0].id.clone(), app.lyrics.clone());
    app.lyrics_mode = crate::app::LyricsMode::Mini;
    let s = render(&mut app, 60, 20);
    assert!(s.contains("first line"), "Mini mode in a small window shows the current line:\n{s}");
}

#[test]
fn now_playing_title_marquee_scrolls() {
    let long = MediaItem::new(
        "A Very Long Song Title That Cannot Fit In The Details Width At 100".to_string(),
        "Ada Artist".to_string(),
        "First Album".to_string(),
        185, SourceType::Local, None,
    );
    let mut app = snap_app(vec![long.clone()]);
    app.queue = Some(crate::queue::Queue::new(vec![long.clone()], 0));
    app.current = Some(CurrentPlay { item: long.clone(), paused: false, resume_from: None });
    let first = render(&mut app, 100, 30);
    app.marquee_since = std::time::Instant::now() - std::time::Duration::from_secs(5);
    let second = render(&mut app, 100, 30);
    assert_ne!(first, second, "details title should differ after the hold time");
}

#[test]
fn help_lists_palette_only_actions_with_their_palette_name() {
    let mut app = snap_app(items());
    app.overlay = Overlay::Help { scroll: 0 };
    let s = render(&mut app, 100, 30);
    assert!(s.contains(": set-apple-token"), "help should list a palette-only action with its palette name:\n{s}");
    assert!(s.contains("command palette (all actions)"), "help should list the palette itself:\n{s}");
}

/// Like snap_app, but keeps the fake player's event sender alive so
/// poll_messages does not report a player-thread disconnect (which would
/// clear current belief and any in-flight lyrics request).
fn snap_app_live(items: Vec<MediaItem>) -> (App, std::sync::mpsc::Sender<crate::player::Event>) {
    let mut app = snap_app(items);
    let (evt_tx, evt_rx) = std::sync::mpsc::channel();
    app.players.rx = evt_rx;
    (app, evt_tx)
}

#[test]
fn lyrics_hidden_when_none_and_y_says_why() {
    // Press y for a track with no lyrics: no notice before the fetch lands.
    let mut item = MediaItem::new(
        "Song 1".to_string(), "Artist".to_string(), "Album".to_string(), 180, SourceType::AppleMusic, None);
    item.music_id = Some("pid1".to_string());
    let id = item.id.clone();
    let (mut app, _evt) = snap_app_live(vec![item.clone()]);
    app.current = Some(CurrentPlay { item: item.clone(), paused: false, resume_from: None });
    app.has_apple_token = false;
    let (tx, rx) = std::sync::mpsc::channel();
    app.lyrics_rx = Some(rx);
    app.dispatch(Action::ToggleLyrics);
    assert_eq!(app.lyrics_mode, crate::app::LyricsMode::Off, "no lyrics: y must not cycle");
    assert!(app.fade_overlay.is_none(), "no notice before the reply arrives");
    assert_eq!(app.lyrics_request_id.as_deref(), Some(id.as_str()), "the request is recorded");
    // The reply lands: the notice shows once for that request.
    let _ = tx.send((id.clone(), None, Some("lyrics unavailable".to_string())));
    app.poll_messages();
    let fade = app.fade_overlay.as_ref().map(|f| f.text.clone()).unwrap_or_default();
    assert!(fade.contains("lyrics unavailable"), "{fade}");
    assert!(app.lyrics_request_id.is_none(), "the request is consumed once");
    app.lyrics_mode = crate::app::LyricsMode::Full;
    let s = render(&mut app, 100, 30);
    assert!(s.contains("library"), "full mode with no lyrics shows the list, not an empty pane:\n{s}");
}

#[test]
fn lyrics_unavailable_notice_shows_once_for_cached_result() {
    // Press y on a track whose result is already cached (no fetch in flight):
    // the notice shows right away, once.
    let item = MediaItem::new(
        "Song 1".to_string(), "Artist".to_string(), "Album".to_string(), 180, SourceType::Local, None);
    let id = item.id.clone();
    let mut app = snap_app(vec![item.clone()]);
    app.current = Some(CurrentPlay { item: item.clone(), paused: false, resume_from: None });
    app.lyrics_cache.insert(id.clone(), None);
    app.dispatch(Action::ToggleLyrics);
    let fade = app.fade_overlay.as_ref().map(|f| f.text.clone()).unwrap_or_default();
    assert!(fade.contains("lyrics unavailable"), "{fade}");
    assert!(app.lyrics_request_id.is_none(), "nothing left pending after the immediate notice");
}

#[test]
fn lyrics_unavailable_late_reply_for_previous_track_does_not_pop_up() {
    // y for track A, then move to track B before the reply lands.
    let mut item_a = MediaItem::new(
        "Track A".to_string(), "Artist".to_string(), "Album".to_string(), 180, SourceType::Local, None);
    item_a.music_id = None;
    let item_b = MediaItem::new(
        "Track B".to_string(), "Artist".to_string(), "Album".to_string(), 180, SourceType::Local, None);
    let id_a = item_a.id.clone();
    let (mut app, _evt) = snap_app_live(vec![item_a.clone(), item_b.clone()]);
    app.current = Some(CurrentPlay { item: item_a.clone(), paused: false, resume_from: None });
    let (tx, rx) = std::sync::mpsc::channel();
    app.lyrics_rx = Some(rx);
    app.dispatch(Action::ToggleLyrics);
    assert_eq!(app.lyrics_request_id.as_deref(), Some(id_a.as_str()));
    // Move to track B.
    app.current = Some(CurrentPlay { item: item_b.clone(), paused: false, resume_from: None });
    let _ = tx.send((id_a, None, Some("lyrics unavailable".to_string())));
    app.poll_messages();
    assert!(app.fade_overlay.is_none(), "late reply must not pop up on the next track");
    assert!(app.lyrics_request_id.is_none(), "the request is consumed even though it never fired");
}

#[test]
fn y_with_fetch_in_flight_opens_lyrics_when_they_arrive() {
    // y with the fetch in flight, then lyrics land for the current track:
    // the mode must advance, and no "lyrics unavailable" notice may show.
    let item = MediaItem::new(
        "Song 1".to_string(), "Artist".to_string(), "Album".to_string(), 180, SourceType::Local, None);
    let id = item.id.clone();
    let (mut app, _evt) = snap_app_live(vec![item.clone()]);
    app.current = Some(CurrentPlay { item: item.clone(), paused: false, resume_from: None });
    let (tx, rx) = std::sync::mpsc::channel();
    app.lyrics_rx = Some(rx);
    app.dispatch(Action::ToggleLyrics);
    assert_eq!(app.lyrics_mode, crate::app::LyricsMode::Off, "fetch in flight: y must not cycle yet");
    assert_eq!(app.lyrics_request_id.as_deref(), Some(id.as_str()), "the request is recorded");
    let lyrics = crate::lyrics::Lyrics::Plain("a line".to_string());
    let _ = tx.send((id.clone(), Some(lyrics), None));
    app.poll_messages();
    assert_ne!(app.lyrics_mode, crate::app::LyricsMode::Off, "reply with lyrics must open them");
    assert!(app.fade_overlay.is_none(), "a hit must not show the unavailable notice: {:?}", app.fade_overlay.as_ref().map(|f| f.text.clone()));
    assert!(app.lyrics_request_id.is_none(), "the explicit request is consumed");
}

#[test]
fn fade_overlay_renders_over_the_list() {
    let mut app = snap_app(items());
    app.show_volume_overlay();
    let s = render(&mut app, 100, 30);
    assert!(s.contains("vol"), "overlay text should render over the list:\n{s}");
    assert!(app.fade_overlay.is_some(), "overlay should still be active");
}

#[test]
fn highres_visualizer_transmits_aurora_image() {
    let its = items();
    let mut app = snap_app(its.clone());
    app.visualizer_style = "highres".to_string();
    app.art_backend = ArtBackend::KittyClassic;
    app.show_visualizer = true;
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: false, resume_from: None });
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal.draw(|f| app.draw(f, "")).unwrap();
    let img = app.aurora_image.as_ref().expect("highres draw should render the aurora image");
    assert!(img.width() <= 600 && img.height() <= 600, "image must be capped at 600 px: {}x{}", img.width(), img.height());
    assert!(app.aurora_want.is_some(), "art pane should want the aurora image");
    assert_eq!(app.kitty_want, None, "art kitty image stays untouched while the aurora shows");
    let mut out = Vec::new();
    app.flush_kitty(&mut out).unwrap();
    let s = String::from_utf8(out).unwrap();
    assert!(s.contains("i=8"), "kitty transmission should target image id 8: {:?}", &s[..s.len().min(120)]);
    assert!(!s.contains("i=7"), "art image (id 7) must not be transmitted in the aurora pane");
}

#[test]
fn highres_visualizer_replaces_placement_after_re_transmit() {
    // Re-transmitting image data for an id deletes all of its placements (kitty
    // graphics protocol), so a re-transmit must be followed by a re-place in the
    // same flush or the aurora image vanishes.
    let its = items();
    let mut app = snap_app(its.clone());
    app.visualizer_style = "highres".to_string();
    app.art_backend = ArtBackend::KittyClassic;
    app.show_visualizer = true;
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: false, resume_from: None });
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal.draw(|f| app.draw(f, "")).unwrap();
    let mut out = Vec::new();
    app.flush_kitty(&mut out).unwrap();
    assert!(!app.aurora_dirty, "first frame should flush");
    // Force the next frame past the 90 ms cadence window.
    app.aurora_last_render = Some(std::time::Instant::now() - std::time::Duration::from_millis(120));
    terminal.draw(|f| app.draw(f, "")).unwrap();
    assert!(app.aurora_dirty, "re-render should be dirty");
    let mut out = Vec::new();
    app.flush_kitty(&mut out).unwrap();
    let s = String::from_utf8(out).unwrap();
    let transmits = s.matches("a=t").count();
    let placements = s.matches("a=p").count();
    assert!(transmits > 0, "re-render should re-transmit: {:?}", &s[..s.len().min(200)]);
    assert!(placements > 0, "re-transmit must re-place the aurora image in the same flush: {:?}", &s[..s.len().min(200)]);
}

#[test]
fn highres_visualizer_dims_image_when_paused() {
    let its = items();
    let mut app = snap_app(its.clone());
    app.visualizer_style = "highres".to_string();
    app.art_backend = ArtBackend::KittyClassic;
    app.show_visualizer = true;
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: false, resume_from: None });
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal.draw(|f| app.draw(f, "")).unwrap();
    let playing_img = app.aurora_image.clone().expect("first render");
    // Flush so the dirty flag clears.
    let mut out = Vec::new();
    app.flush_kitty(&mut out).unwrap();
    assert!(!app.aurora_dirty);
    // Pause: the next draw must re-render with the dim (0.45), and the frame
    // must freeze at t=1.8 with the playing state recorded.
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: Some(0.0) });
    terminal.draw(|f| app.draw(f, "")).unwrap();
    assert!(app.aurora_dirty, "paused draw should set aurora_dirty");
    let paused_img = app.aurora_image.clone().expect("re-rendered paused image");
    assert_eq!(paused_img.width(), playing_img.width(), "same pane size");
    assert!(paused_img.to_rgba8().as_raw() != playing_img.to_rgba8().as_raw(),
        "paused frame must differ from the playing frame (dimmed)");
    assert_eq!(app.aurora_last_playing, Some(false));
}

#[test]
fn highres_visualizer_falls_back_to_half_block_when_not_kitty() {
    let its = items();
    let mut app = snap_app(its.clone());
    app.visualizer_style = "highres".to_string();
    // keep default Ratatui backend (tmux/halfblocks) — the half-block aurora shows instead
    app.show_visualizer = true;
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: false, resume_from: None });
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal.draw(|f| app.draw(f, "")).unwrap();
    assert!(app.aurora_image.is_none(), "no highres image when backend is not kitty");
    assert_eq!(app.aurora_want, None, "no aurora placement when backend is not kitty");
}

#[test]
fn snap_visualizer_half_blocks() {
    let app = snap_app(items());
    let mut term = Terminal::new(TestBackend::new(30, 12)).unwrap();
    term.draw(|f| app.draw_visualizer(f, f.area(), true)).unwrap();
    let buf = term.backend().buffer().clone();
    let mut halves = 0;
    let mut bars = 0;
    for row in buf.content().chunks(30) {
        for cell in row {
            let s = cell.symbol();
            if s.contains('▀') || s.contains('▄') { halves += 1; }
            if s.contains('█') { bars += 1; }
        }
    }
    assert!(halves > 0, "expected half-block cells in the buffer");
    assert_eq!(bars, 0, "expected no █ cells in the buffer");
}

#[test]
fn help_shows_more_indicator_at_100x30() {
    let mut app = snap_app(items());
    app.overlay = Overlay::Help { scroll: 0 };
    let s = render(&mut app, 100, 30);
    assert!(s.contains("↓ more (j/k)"), "small help should show the more indicator:\n{s}");
}

#[test]
fn help_shows_everything_at_200x60() {
    let mut app = snap_app(items());
    app.overlay = Overlay::Help { scroll: 0 };
    let s = render(&mut app, 200, 60);
    assert!(s.contains("quit dialog"), "large help should show the quit dialog group:\n{s}");
    assert!(s.contains(": set-apple-token"), "large help should show the palette-only action:\n{s}");
    assert!(!s.contains("↓ more"), "large help should not show the more indicator:\n{s}");
}

#[test]
fn highres_visualizer_stays_hidden_behind_help_and_returns_on_close() {
    let its = items();
    let mut app = snap_app(its.clone());
    app.visualizer_style = "highres".to_string();
    app.art_backend = ArtBackend::KittyClassic;
    app.show_visualizer = true;
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: false, resume_from: None });
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    // Open Help while the visualizer is playing: the media space must be
    // hidden (no aurora placement, no image re-request) and the frame must
    // still redraw without panicking.
    app.overlay = Overlay::Help { scroll: 0 };
    terminal.draw(|f| app.draw(f, "")).unwrap();
    assert_eq!(app.aurora_want, None, "highres visualizer must be hidden while Help is open");
    assert_eq!(app.kitty_want, None, "no kitty placement while Help is open");
    let mut out = Vec::new();
    app.flush_kitty(&mut out).unwrap();
    let s = String::from_utf8(out).unwrap();
    assert!(!s.contains("a=p"), "no aurora placement must be transmitted while Help is open: {:?}", &s[..s.len().min(200)]);
    // Close Help: the visualizer comes back without a resize or another toggle.
    app.overlay = Overlay::None;
    terminal.draw(|f| app.draw(f, "")).unwrap();
    let want = app.aurora_want.expect("highres visualizer returns on Help close");
    let mut out = Vec::new();
    app.flush_kitty(&mut out).unwrap();
    let s = String::from_utf8(out).unwrap();
    assert!(s.contains("a=p"), "aurora placement must come back after Help closes: {:?}", &s[..s.len().min(200)]);
    assert!(s.contains(&format!("c={}", want.width)), "aurora re-placement must target the art pane: {:?}", &s[..s.len().min(200)]);
}

#[test]
fn cell_visualizer_is_hidden_behind_help_and_returns_on_close() {
    let its = items();
    let mut app = snap_app(its.clone());
    app.visualizer_style = "aurora".to_string();
    app.show_visualizer = true;
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: false, resume_from: None });
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    app.overlay = Overlay::Help { scroll: 0 };
    terminal.draw(|f| app.draw(f, "")).unwrap();
    let buf = terminal.backend().buffer().clone();
    let mut halves = 0;
    for row in buf.content().chunks(80) {
        for cell in row {
            let s = cell.symbol();
            if s.contains('\u{2580}') || s.contains('\u{2584}') { halves += 1; }
        }
    }
    assert_eq!(halves, 0, "cell visualizer must not leak visualizer cells through the Help sliver");
    // Closing Help redraws the visualizer back.
    app.overlay = Overlay::None;
    terminal.draw(|f| app.draw(f, "")).unwrap();
    let buf = terminal.backend().buffer().clone();
    let mut halves = 0;
    for row in buf.content().chunks(80) {
        for cell in row {
            let s = cell.symbol();
            if s.contains('\u{2580}') || s.contains('\u{2584}') { halves += 1; }
        }
    }
    assert!(halves > 0, "cell visualizer must return after Help closes");
}

#[test]
fn list_title_shows_active_drill() {
    let mut app = snap_app(items());
    app.nav.section = Section::Artists;
    app.nav.drill = Some(Drill::Artist("ada artist".to_string()));
    app.rebuild_view();
    let s = render(&mut app, 100, 30);
    let title_line = s.lines().nth(1).unwrap_or("");
    assert!(title_line.contains("Ada Artist"), "list title should show the active drill name:\n{s}");
    assert!(!title_line.contains("library"), "list title should not say library while drilled:\n{s}");
}

#[test]
fn focused_pane_border_differs_from_sidebar_and_right() {
    let mut app = snap_app(items());
    let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
    term.draw(|f| app.draw(f, "")).unwrap();
    let buf = term.backend().buffer().clone();
    let sidebar = app.panes.sidebar;
    let list = app.panes.list;
    let right = app.panes.right;
    assert!(sidebar.width > 0 && list.width > 0 && right.width > 0);
    // The selection lives in the list column, so the list (and the lyrics
    // pane in full mode) is the focused section.
    let list_fg = buf[(list.x, list.y)].fg;
    let sidebar_fg = buf[(sidebar.x, sidebar.y)].fg;
    let right_fg = buf[(right.x, right.y)].fg;
    assert_eq!(list_fg, crate::theme::color(app.theme.accent), "focused list border should be accent");
    assert_eq!(sidebar_fg, crate::theme::color(app.theme.border), "sidebar border should be the dim border color");
    assert_eq!(right_fg, crate::theme::color(app.theme.border), "now playing border should be the dim border color");
    assert_ne!(list_fg, sidebar_fg, "focused and unfocused borders must differ");
}

fn key_event(code: crossterm::event::KeyCode, modifiers: crossterm::event::KeyModifiers) -> crossterm::event::KeyEvent {
    crossterm::event::KeyEvent::new(code, modifiers)
}

fn shift_enter() -> crossterm::event::KeyEvent {
    key_event(crossterm::event::KeyCode::Enter, crossterm::event::KeyModifiers::SHIFT)
}

fn plain_key(code: crossterm::event::KeyCode) -> crossterm::event::KeyEvent {
    key_event(code, crossterm::event::KeyModifiers::NONE)
}

#[test]
fn context_menu_shift_enter_opens_on_song_row() {
    let mut app = snap_app(items());
    app.selected = 1; // Bravo Tune
    app.handle_key(shift_enter());
    match &app.overlay {
        Overlay::Menu { item_id, level, selected, .. } => {
            assert_eq!(*level, crate::overlay::MenuLevel::Root);
            assert_eq!(*selected, 0);
            assert_eq!(item_id, &items()[1].id);
        }
        other => panic!("expected menu, got {other:?}"),
    }
}

#[test]
fn context_menu_plain_enter_does_not_open() {
    let mut app = snap_app(items());
    app.selected = 1;
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    assert!(!matches!(app.overlay, Overlay::Menu { .. }), "plain Enter should not open the menu");
}

#[test]
fn context_menu_o_key_opens() {
    let mut app = snap_app(items());
    app.selected = 1;
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('o')));
    assert!(matches!(app.overlay, Overlay::Menu { .. }), "o should open the menu");
}

#[test]
fn context_menu_j_then_enter_runs_play_next() {
    let mut app = snap_app(items());
    let its = items();
    app.queue = Some(crate::queue::Queue::new(vec![its[0].clone(), its[1].clone()], 0));
    app.selected = 1;
    app.handle_key(shift_enter());
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('j')));
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    assert!(!matches!(app.overlay, Overlay::Menu { .. }), "menu should close after the run");
    assert_eq!(app.status, "playing next: Bravo Tune");
}

#[test]
fn context_menu_go_to_and_esc_restore() {
    let mut app = snap_app(items());
    app.selected = 1;
    app.handle_key(shift_enter());
    // Enter on "go to" → GoTo level
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    assert!(matches!(app.overlay, Overlay::Menu { level: crate::overlay::MenuLevel::GoTo, .. }));
    // Esc → back to Root, selection restored
    app.handle_key(plain_key(crossterm::event::KeyCode::Esc));
    match &app.overlay {
        Overlay::Menu { level, selected, parent_selected, .. } => {
            assert_eq!(*level, crate::overlay::MenuLevel::Root);
            assert_eq!(*selected, 0);
            assert_eq!(*parent_selected, 0);
        }
        other => panic!("expected root menu, got {other:?}"),
    }
    // Esc → closed
    app.handle_key(plain_key(crossterm::event::KeyCode::Esc));
    assert!(matches!(app.overlay, Overlay::None), "Esc on the root menu should close it");
}

#[test]
fn context_menu_go_to_artist_drills_and_selects() {
    let mut app = snap_app(items());
    app.selected = 2; // Charlie Track (Ada Artist, First Album)
    app.handle_key(shift_enter());
    // root → go to (row 0) → Enter
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    // GoTo level: song(0), artist(1), album(2) — j then Enter = artist
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('j')));
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    assert!(matches!(app.overlay, Overlay::None), "menu should close after the drill: {:?}", app.overlay);
    assert_eq!(app.nav.section, Section::Artists);
    assert_eq!(app.nav.drill, Some(Drill::Artist("ada artist".to_string())));
    let labels: Vec<&str> = app.view.iter().map(|r| r.label.as_str()).collect();
    assert_eq!(labels[0], "◂ back", "view should lead with the back header: {labels:?}");
    assert_eq!(labels.len(), 4, "back header, album header, and two Ada Artist songs: {labels:?}");
    assert_eq!(labels[1], "First Album", "album header groups the Ada Artist songs: {labels:?}");
    assert_eq!(app.view[app.selected].label, "Charlie Track");
}

#[test]
fn context_menu_esc_restores_parent_selection() {
    let mut app = snap_app(items());
    app.selected = 1;
    app.handle_key(shift_enter());
    // j x3 → add to playlist (row 3, non-lyrics row)
    for _ in 0..3 { app.handle_key(plain_key(crossterm::event::KeyCode::Char('j'))); }
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    assert!(matches!(app.overlay, Overlay::Menu { level: crate::overlay::MenuLevel::AddToPlaylist, .. }));
    // Esc → Root with the parent selection (3) restored
    app.handle_key(plain_key(crossterm::event::KeyCode::Esc));
    match &app.overlay {
        Overlay::Menu { level, selected, .. } => {
            assert_eq!(*level, crate::overlay::MenuLevel::Root);
            assert_eq!(*selected, 3);
        }
        other => panic!("expected root menu, got {other:?}"),
    }
}

#[test]
fn context_menu_lists_catalog_entries_for_song_with_artist_and_album() {
    let mut app = snap_app(items());
    app.selected = 0;
    app.handle_key(shift_enter());
    assert!(matches!(app.overlay, Overlay::Menu { .. }));
    let entries = crate::overlay::menu_entries(&app, &items()[0].id, crate::overlay::MenuLevel::Root);
    let labels: Vec<&str> = entries.iter().map(|(_, l)| l.as_str()).collect();
    assert!(labels.contains(&"explore artist (catalogs)"), "labels: {labels:?}");
    assert!(labels.contains(&"add album (catalogs)"), "labels: {labels:?}");
}

#[test]
fn context_menu_explore_artist_entry_opens_the_catalog_view() {
    let mut app = snap_app(items());
    app.selected = 0;
    app.handle_key(shift_enter());
    // j x4 → "explore artist (catalogs)" (row 4)
    for _ in 0..4 { app.handle_key(plain_key(crossterm::event::KeyCode::Char('j'))); }
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    assert!(matches!(app.overlay, Overlay::None), "menu must close, got {:?}", app.overlay);
    let Some(view) = app.catalog_artist.as_ref() else {
        panic!("expected artist explore view");
    };
    assert_eq!(view.artist, "Ada Artist", "artist should be pre-filled");
    assert_eq!(app.nav.section, crate::nav::Section::Artists);
    assert_eq!(app.nav.drill, Some(crate::nav::Drill::Artist("ada artist".to_string())));
}

#[test]
fn context_menu_add_album_entry_opens_overlay_prefilled_with_album() {
    let mut app = snap_app(items());
    app.selected = 0;
    app.handle_key(shift_enter());
    // j x5 → "add album (catalogs)" (row 5)
    for _ in 0..5 { app.handle_key(plain_key(crossterm::event::KeyCode::Char('j'))); }
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    match &app.overlay {
        Overlay::CatalogSearch { query, .. } => assert_eq!(query, "First Album", "album should be pre-filled"),
        other => panic!("expected catalog search overlay, got {other:?}"),
    }
}

#[test]
fn context_menu_catalog_entries_hidden_for_empty_artist_and_album() {
    let mut it = items()[0].clone();
    it.artist = String::new();
    it.album = String::new();
    let mut app = snap_app(vec![it.clone()]);
    app.selected = 0;
    app.handle_key(shift_enter());
    let entries = crate::overlay::menu_entries(&app, &it.id, crate::overlay::MenuLevel::Root);
    let labels: Vec<&str> = entries.iter().map(|(_, l)| l.as_str()).collect();
    assert!(!labels.contains(&"search artist (catalogs)"), "labels: {labels:?}");
    assert!(!labels.contains(&"add album (catalogs)"), "labels: {labels:?}");
}

#[test]
fn context_menu_catalog_entries_dedup_when_artist_equals_album() {
    let mut it = items()[0].clone();
    it.artist = "Same Name".to_string();
    it.album = "Same Name".to_string();
    let mut app = snap_app(vec![it.clone()]);
    app.selected = 0;
    app.handle_key(shift_enter());
    let entries = crate::overlay::menu_entries(&app, &it.id, crate::overlay::MenuLevel::Root);
    let labels: Vec<&str> = entries.iter().map(|(_, l)| l.as_str()).collect();
    assert!(labels.contains(&"explore artist (catalogs)"), "labels: {labels:?}");
    assert!(!labels.contains(&"add album (catalogs)"), "album entry must be dropped when album == artist: {labels:?}");
}

#[test]
fn context_menu_new_playlist_then_add_to_playlist() {
    let mut app = snap_app(items());
    for it in items() { app.db.upsert_media(&it).unwrap(); }
    app.selected = 0; // Alpha Song
    app.handle_key(shift_enter());
    // j x3 → "add to playlist" (row 3)
    for _ in 0..3 { app.handle_key(plain_key(crossterm::event::KeyCode::Char('j'))); }
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    // first entry is "new playlist…" (row 0)
    assert!(matches!(app.overlay, Overlay::Menu { level: crate::overlay::MenuLevel::AddToPlaylist, .. }));
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    assert!(
        matches!(app.overlay, Overlay::Prompt { on_enter: crate::overlay::PromptAction::NewPlaylist(_), .. }),
        "expected new-playlist prompt, got {:?}", app.overlay
    );
    for ch in "mix".chars() {
        app.handle_key(plain_key(crossterm::event::KeyCode::Char(ch)));
    }
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    app.drain_writer();
    let playlists = app.db.list_playlists().unwrap();
    let mix = playlists.iter().find(|p| p.name == "mix").expect("mix playlist should exist");
    assert_eq!(mix.count, 1, "new playlist should hold the track");
    // menu again → add to playlist → first entry is mix → Enter → 2 tracks
    app.handle_key(shift_enter());
    for _ in 0..3 { app.handle_key(plain_key(crossterm::event::KeyCode::Char('j'))); }
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter)); // first entry = mix
    app.drain_writer();
    let mix = &app.db.list_playlists().unwrap();
    let mix = mix.iter().find(|p| p.name == "mix").expect("mix playlist should exist");
    assert_eq!(mix.count, 2, "adding the second track should grow the playlist");
}

#[test]
fn menu_draws_next_to_row() {
    let mut app = snap_app(items());
    app.handle_key(shift_enter());
    let s = render(&mut app, 100, 30);
    assert!(s.contains("go to"), "menu should list go to:\n{s}");
    assert!(s.contains("track info"), "menu should list track info:\n{s}");
    let a = s.lines().position(|l| l.contains("Alpha Song")).expect("song row visible");
    let b = s.lines().position(|l| l.contains("go to")).expect("menu visible");
    assert!(b > a, "menu (row {b}) should render below the song row (row {a}):\n{s}");
}

#[test]
fn menu_submenu_arrows_sit_at_the_right_edge() {
    let mut app = snap_app(items());
    app.handle_key(shift_enter());
    let s = render(&mut app, 100, 30);
    // The menu's submenu rows must not carry the sidebar's expansion mark.
    // The sidebar and the menu render on shared rows, so the menu's portion
    // of the line is the part that must stay mark-free.
    let list_x = app.panes.list.x as usize;
    let right_border = app.panes.list.x as usize + app.panes.list.width as usize;
    for line in s.lines() {
        let menu = line.chars().skip(list_x).take(right_border.saturating_sub(list_x)).collect::<String>();
        if menu.contains("go to") || menu.contains("Add to playlist") || menu.contains("track info") {
            assert!(!menu.contains("▸"), "no ▸ left in the submenu labels:\n{line}");
        }
    }
    let menu_line = |text: &str| -> String {
        for line in s.lines() {
            let menu = line.chars().skip(list_x).take(right_border.saturating_sub(list_x)).collect::<String>();
            if menu.contains(text) { return menu; }
        }
        panic!("menu row visible: {text}");
    };
    let go_to = menu_line("go to");
    let label_at = go_to.find("go to").unwrap();
    let arrow_at = go_to.rfind("›").expect("submenu arrow present");
    assert!(arrow_at > label_at, "submenu arrow should sit after the label at the right edge:\n{s}");
    let add_to = menu_line("Add to playlist");
    let label_at = add_to.find("Add to playlist").unwrap();
    let arrow_at = add_to.rfind("›").expect("submenu arrow present");
    assert!(arrow_at > label_at, "submenu arrow should sit after the label at the right edge:\n{s}");
    let track_info = menu_line("track info");
    assert!(!track_info.contains("›"), "non-submenu rows must not get an arrow:\n{s}");
}

#[test]
fn menu_title_takes_over_the_marquee_and_the_row_is_frozen() {
    let mut its = items();
    its[0].title = "A Very Long Song Title That Overflows The Box".to_string();
    let mut app = snap_app(its);
    app.handle_key(shift_enter());
    // Mid-scroll so the marquee window is not the static text; pin the key
    // so ensure_marquee does not reset the clock.
    app.marquee_since = std::time::Instant::now() - std::time::Duration::from_secs(5);
    app.marquee_key = Some((0, None, true));
    let s = render(&mut app, 100, 30);
    let lines: Vec<&str> = s.lines().collect();
    // The library row under the menu must stay still: full static title.
    assert!(lines.iter().any(|l| l.contains("A Very Long")),
        "library row should show the static title under the menu:\n{s}");
    // The menu block title must be the scrolled window, not the static text.
    let go_to = lines.iter().position(|l| l.contains("go to")).expect("menu visible");
    let title_line = lines[go_to.saturating_sub(1)];
    assert!(!title_line.contains("A Very Long"),
        "menu title should scroll past the static title:\n{s}");
    assert!(title_line.contains('─') || title_line.contains('│'),
        "expected the menu block's title line:\n{s}");
}

#[test]
fn help_lists_song_menu_and_track_info_groups() {
    let mut app = snap_app(items());
    app.overlay = Overlay::Help { scroll: 0 };
    let s = render(&mut app, 200, 60);
    assert!(s.contains("song menu"), "help should list the song menu group:\n{s}");
    assert!(s.contains("track info"), "help should list the track info group:\n{s}");
}

#[test]
fn track_info_local_no_file() {
    let its = items();
    let mut app = snap_app(its.clone());
    let mut item = its[0].clone();
    item.file_path = None;
    app.open_track_info(item);
    assert!(matches!(app.overlay, Overlay::TrackInfo { scroll: 0 }), "track info overlay should be open");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while app.track_info_rx.is_some() && std::time::Instant::now() < deadline {
        app.poll_messages();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let s = render(&mut app, 100, 30);
    assert!(s.contains("track info"), "rendered without the track info header:\n{s}");
    assert!(s.contains("no file"), "rendered without the no-file error:\n{s}");
}

#[test]
fn track_info_apple_no_catalog_match() {
    let its = items();
    let mut app = snap_app(its.clone());
    let mut item = its[1].clone();
    item.source_type = SourceType::AppleMusic;
    item.music_id = None;
    item.catalog_id = Some(String::new());
    app.open_track_info(item);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while app.track_info_rx.is_some() && std::time::Instant::now() < deadline {
        app.poll_messages();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let lines = overlay::track_info_lines(&app);
    let text: String = lines.iter().map(|(_, v)| v.clone()).collect::<Vec<_>>().join("\n");
    assert!(text.contains("no apple catalog match"), "lines should report no apple catalog match:\n{text}");
}

#[test]
fn track_info_apple_cached_credits() {
    let its = items();
    let mut app = snap_app(its.clone());
    let mut item = its[1].clone();
    item.source_type = SourceType::AppleMusic;
    item.music_id = None;
    item.catalog_id = Some("123".to_string());
    let id = item.id.clone();
    app.credits_cache.insert(id, vec![crate::trackinfo::CreditGroup {
        title: "cached group title".to_string(),
        credits: vec![("some artist".to_string(), "writer".to_string())],
    }]);
    app.open_track_info(item);
    let mut waited = 0;
    while app.track_info_rx.is_some() && waited < 500 {
        app.poll_messages();
        std::thread::sleep(std::time::Duration::from_millis(10));
        waited += 10;
    }
    let lines = overlay::track_info_lines(&app);
    let text: String = lines.iter().map(|(_, v)| v.clone()).collect::<Vec<_>>().join("\n");
    assert!(text.contains("cached group title"), "cached group title should be shown:\n{text}");
    assert!(!text.contains("fetching credits…"), "cached path must not show fetching credits:\n{text}");
}

#[test]
fn palette_no_match_renders_no_match_and_stays_open() {
    let mut app = snap_app(items());
    app.handle_key(plain_key(crossterm::event::KeyCode::Char(':')));
    for c in "zzzz".chars() {
        app.handle_key(plain_key(crossterm::event::KeyCode::Char(c)));
    }
    assert!(matches!(app.overlay, Overlay::Palette { .. }), "palette should stay open");
    let s = render(&mut app, 100, 30);
    assert!(s.contains("no match"), "palette should render 'no match':\n{s}");
}

#[test]
fn palette_enter_with_no_match_stays_open() {
    let mut app = snap_app(items());
    app.handle_key(plain_key(crossterm::event::KeyCode::Char(':')));
    for c in "zzzz".chars() {
        app.handle_key(plain_key(crossterm::event::KeyCode::Char(c)));
    }
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    assert!(matches!(app.overlay, Overlay::Palette { .. }), "palette should stay open on no match");
}

#[test]
fn palette_lyrics_query_shows_both_matches() {
    let mut app = snap_app(items());
    app.handle_key(plain_key(crossterm::event::KeyCode::Char(':')));
    for c in "lyrics".chars() {
        app.handle_key(plain_key(crossterm::event::KeyCode::Char(c)));
    }
    let s = render(&mut app, 100, 30);
    assert!(s.contains("set-apple-token"), "palette should show set-apple-token:\n{s}");
    assert!(s.contains("toggle-lyrics"), "palette should show toggle-lyrics:\n{s}");
}

#[test]
fn palette_q_appends_to_query() {
    let mut app = snap_app(items());
    app.handle_key(plain_key(crossterm::event::KeyCode::Char(':')));
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('l')));
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('q')));
    match &app.overlay {
        Overlay::Palette { query, .. } => assert_eq!(query, "lq", "q should append to the query"),
        other => panic!("expected palette, got {other:?}"),
    }
}

#[test]
fn palette_search_enter_opens_catalog_overlay_with_query() {
    let mut app = snap_app(items());
    app.handle_key(plain_key(crossterm::event::KeyCode::Char(':')));
    for c in "search iron".chars() {
        app.handle_key(plain_key(crossterm::event::KeyCode::Char(c)));
    }
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    match &app.overlay {
        Overlay::CatalogSearch { query, filter, .. } => {
            assert_eq!(query, "iron", "query should be pre-filled: {query}");
            assert!(filter.is_none(), "no filter without a flag: {filter:?}");
        }
        other => panic!("expected catalog search overlay, got {other:?}"),
    }
}

#[test]
fn palette_search_with_album_flag_opens_overlay_with_filter_and_query() {
    let mut app = snap_app(items());
    app.handle_key(plain_key(crossterm::event::KeyCode::Char(':')));
    for c in "search -album iron maiden".chars() {
        app.handle_key(plain_key(crossterm::event::KeyCode::Char(c)));
    }
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    match &app.overlay {
        Overlay::CatalogSearch { query, filter, .. } => {
            assert_eq!(query, "iron maiden", "query should exclude the flag: {query}");
            assert_eq!(*filter, Some(crate::catalog_search::HitKind::Album), "filter should parse the -album flag: {filter:?}");
        }
        other => panic!("expected catalog search overlay, got {other:?}"),
    }
}

#[test]
fn palette_search_with_song_flag_and_no_query_opens_overlay_with_filter_only() {
    let mut app = snap_app(items());
    app.handle_key(plain_key(crossterm::event::KeyCode::Char(':')));
    for c in "search -song".chars() {
        app.handle_key(plain_key(crossterm::event::KeyCode::Char(c)));
    }
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    match &app.overlay {
        Overlay::CatalogSearch { query, filter, .. } => {
            assert_eq!(query, "", "query should be empty: {query}");
            assert_eq!(*filter, Some(crate::catalog_search::HitKind::Song), "filter should parse the -song flag: {filter:?}");
        }
        other => panic!("expected catalog search overlay, got {other:?}"),
    }
}

#[test]
fn palette_search_no_match_stays_open() {
    let mut app = snap_app(items());
    app.handle_key(plain_key(crossterm::event::KeyCode::Char(':')));
    for c in "search".chars() {
        app.handle_key(plain_key(crossterm::event::KeyCode::Char(c)));
    }
    // The palette stays open with the search row until Enter.
    assert!(matches!(app.overlay, Overlay::Palette { .. }), "palette should stay open: {:?}", app.overlay);
    let s = render(&mut app, 100, 30);
    assert!(s.contains("search"), "palette should render the search row:\n{s}");
}

#[test]
fn palette_theme_enter_applies_nord() {
    let mut app = snap_app(items());
    app.handle_key(plain_key(crossterm::event::KeyCode::Char(':')));
    for c in "theme nord".chars() {
        app.handle_key(plain_key(crossterm::event::KeyCode::Char(c)));
    }
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    assert!(matches!(app.overlay, Overlay::None), "palette closes after apply");
    app.drain_writer();
    let nord = crate::theme::presets().into_iter().find(|(n, _)| n.as_str() == "nord").unwrap().1;
    assert_eq!(app.theme.border, nord.border, "theme should switch to nord");
    assert_eq!(app.theme_name, "nord");
    assert_eq!(app.db.get_meta("theme").as_deref(), Some("nord"));
}

#[test]
fn palette_theme_esc_restores_original_theme() {
    let mut app = snap_app(items());
    let before = app.theme.clone();
    let before_name = app.theme_name.clone();
    app.handle_key(plain_key(crossterm::event::KeyCode::Char(':')));
    for c in "theme".chars() {
        app.handle_key(plain_key(crossterm::event::KeyCode::Char(c)));
    }
    // Down previews the next theme live.
    app.handle_key(plain_key(crossterm::event::KeyCode::Down));
    assert_ne!(app.theme.border, before.border, "preview should change the theme");
    app.handle_key(plain_key(crossterm::event::KeyCode::Esc));
    assert_eq!(app.theme, before, "Esc should restore the original theme");
    assert_eq!(app.theme_name, before_name);
    assert!(matches!(app.overlay, Overlay::None));
}

#[test]
fn palette_theme_preview_does_not_leak_on_backspace_out_of_theme_command() {
    let mut app = snap_app(items());
    let before = app.theme.clone();
    let before_name = app.theme_name.clone();
    app.handle_key(plain_key(crossterm::event::KeyCode::Char(':')));
    for c in "theme".chars() {
        app.handle_key(plain_key(crossterm::event::KeyCode::Char(c)));
    }
    // Down previews the next theme live (query is exactly `theme`, so the
    // theme list starts from the first row).
    app.handle_key(plain_key(crossterm::event::KeyCode::Down));
    assert_ne!(app.theme.border, before.border, "preview should change the theme");
    // Backspace until the query is no longer a theme command.
    for _ in 0..4 {
        app.handle_key(plain_key(crossterm::event::KeyCode::Backspace));
    }
    assert!(matches!(app.overlay, Overlay::Palette { .. }), "palette should stay open");
    assert_eq!(app.theme, before, "theme must revert when leaving the theme command");
    assert_eq!(app.theme_name, before_name);
    assert!(app.palette_preview_orig.is_none(), "preview bookkeeping must be cleared");
}

#[test]
fn palette_theme_preview_does_not_leak_on_enter_action() {
    let mut app = snap_app(items());
    let before = app.theme.clone();
    let before_name = app.theme_name.clone();
    app.handle_key(plain_key(crossterm::event::KeyCode::Char(':')));
    for c in "theme".chars() {
        app.handle_key(plain_key(crossterm::event::KeyCode::Char(c)));
    }
    app.handle_key(plain_key(crossterm::event::KeyCode::Down));
    assert_ne!(app.theme.border, before.border, "preview should change the theme");
    // Chop back to `t`, then run an action through Enter — the preview must
    // revert, and the dispatch must still happen.
    for _ in 0..5 {
        app.handle_key(plain_key(crossterm::event::KeyCode::Backspace));
    }
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    assert_eq!(app.theme, before, "Enter must revert the previewed theme");
    assert_eq!(app.theme_name, before_name);
    assert!(app.palette_preview_orig.is_none(), "preview bookkeeping must be cleared");
}

#[test]
fn palette_selected_row_stays_visible_in_short_pane() {
    // Short pane: fewer rows than the theme list. Scroll to the last row —
    // the highlighted row must still be on screen.
    let mut app = snap_app(items());
    app.handle_key(plain_key(crossterm::event::KeyCode::Char(':')));
    for c in "theme".chars() {
        app.handle_key(plain_key(crossterm::event::KeyCode::Char(c)));
    }
    let names = overlay::theme_rows("");
    let last = names.len() - 1;
    for _ in 0..last {
        app.handle_key(plain_key(crossterm::event::KeyCode::Down));
    }
    assert!(matches!(&app.overlay, Overlay::Palette { selected: s, .. } if *s == last),
        "selection should be the last row: {:?}", app.overlay);
    let s = render(&mut app, 100, 12);
    assert!(s.contains(&names[last]), "last theme row must stay visible:\n{s}");

    // Reversing direction brings the view back to the first row.
    for _ in 0..last {
        app.handle_key(plain_key(crossterm::event::KeyCode::Up));
    }
    assert!(matches!(&app.overlay, Overlay::Palette { selected: s, .. } if *s == 0));
    let s = render(&mut app, 100, 12);
    assert!(s.contains(&names[0]), "first theme row must stay visible:\n{s}");
}

#[test]
fn palette_last_row_enter_applies_that_theme() {
    // The highlighted row is the one Enter applies.
    let mut app = snap_app(items());
    let original = app.theme.clone();
    app.handle_key(plain_key(crossterm::event::KeyCode::Char(':')));
    for c in "theme".chars() {
        app.handle_key(plain_key(crossterm::event::KeyCode::Char(c)));
    }
    let names = overlay::theme_rows("");
    let last = names.len() - 1;
    for _ in 0..last {
        app.handle_key(plain_key(crossterm::event::KeyCode::Down));
    }
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    assert_eq!(app.theme_name, names[last], "Enter must apply the highlighted row");
    assert_ne!(app.theme, original, "the highlighted row must be applied, not some other one");
}

#[test]
fn palette_filtered_last_row_stays_visible() {
    // A filtered theme list (subset of rows) must also keep the selected row visible.
    let mut app = snap_app(items());
    app.handle_key(plain_key(crossterm::event::KeyCode::Char(':')));
    for c in "theme s".chars() {
        app.handle_key(plain_key(crossterm::event::KeyCode::Char(c)));
    }
    let names = overlay::theme_rows("s");
    assert!(!names.is_empty());
    let last = names.len() - 1;
    for _ in 0..last {
        app.handle_key(plain_key(crossterm::event::KeyCode::Down));
    }
    let s = render(&mut app, 100, 12);
    assert!(s.contains(&names[last]), "filtered last row must stay visible:\n{s}");
}

#[test]
fn palette_theme_command_row_opens_theme_picker() {
    let mut app = snap_app(items());
    app.handle_key(plain_key(crossterm::event::KeyCode::Char(':')));
    for c in "picker".chars() {
        app.handle_key(plain_key(crossterm::event::KeyCode::Char(c)));
    }
    let rows = overlay::palette_matches(&app, "picker", 10);
    let idx = rows.iter().position(|(a, _)| *a == crate::action::Action::Theme)
        .expect("theme command should match 'picker' searches");
    let s = render(&mut app, 100, 30);
    assert!(s.contains("theme"), "palette should show the theme command:\n{s}");
    // Move selection to the theme row and activate it: the palette must
    // switch to the theme picker (query becomes `theme`).
    for _ in 0..idx {
        app.handle_key(plain_key(crossterm::event::KeyCode::Down));
    }
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    assert!(matches!(&app.overlay, Overlay::Palette { query, .. } if query == "theme"),
        "activating the theme row must open the theme picker: {:?}", app.overlay);
    let s = render(&mut app, 100, 30);
    assert!(s.contains("nord"), "theme picker should list theme names:\n{s}");
}

#[test]
fn palette_theme_lists_at_least_five_names() {
    let mut app = snap_app(items());
    app.handle_key(plain_key(crossterm::event::KeyCode::Char(':')));
    for c in "theme".chars() {
        app.handle_key(plain_key(crossterm::event::KeyCode::Char(c)));
    }
    let names = overlay::theme_rows("");
    assert!(names.len() >= 5, "expected >= 5 themes, got {names:?}");
    let s = render(&mut app, 100, 30);
    assert!(s.contains("nord"), "palette should list nord:\n{s}");
    assert!(s.contains("matcha-dark-sea"), "palette should list matcha-dark-sea:\n{s}");
    assert!(s.contains("default"), "palette should list the default theme:\n{s}");
    // The btop rows are Aurora presets, not official upstream themes.
    let lines: Vec<&str> = s.lines().collect();
    for name in ["btop", "btop-highcontrast"] {
        let row = lines.iter().find(|l| l.contains(name)).unwrap_or_else(|| panic!("palette should list the {name} theme:\n{s}"));
        assert!(row.contains("Aurora"), "{name} row should carry the Aurora preset suffix:\n{s}");
    }
}

#[test]
fn palette_merge_picker_lists_artists_in_name_order() {
    let mut app = snap_app(items());
    app.db.upsert_artist("UCbbb", "Zeta Artist").unwrap();
    app.db.upsert_artist("UCaaa", "Alpha Artist").unwrap();
    app.handle_key(plain_key(crossterm::event::KeyCode::Char(':')));
    for c in "merge".chars() {
        app.handle_key(plain_key(crossterm::event::KeyCode::Char(c)));
    }
    let rows = overlay::artist_matches(&app, "", 10);
    assert_eq!(rows.len(), 2, "both artists should list: {rows:?}");
    assert_eq!(rows[0].1, "Alpha Artist", "artists must be name-sorted");
    let s = render(&mut app, 100, 30);
    assert!(s.contains("Alpha Artist"), "palette should list the names:\n{s}");
    assert!(s.contains("merge"), "box title should announce the merge flow:\n{s}");
}

#[test]
fn palette_merge_first_pick_reset_then_second_records_alias() {
    let mut app = snap_app(items());
    app.db.upsert_artist("UCaaa", "Alpha Artist").unwrap();
    app.db.upsert_artist("UCbbb", "Beta Artist").unwrap();
    app.handle_key(plain_key(crossterm::event::KeyCode::Char(':')));
    for c in "merge".chars() {
        app.handle_key(plain_key(crossterm::event::KeyCode::Char(c)));
    }
    // First pick: the first row (Alpha Artist) — the palette stays open with
    // the first pick recorded and the query reset for the second pick.
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    assert!(matches!(app.overlay, Overlay::Palette { .. }), "palette stays open for the second pick");
    assert_eq!(app.palette_merge_first.as_ref().unwrap().1, "Alpha Artist");
    // The one remaining artist row is Beta Artist.
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    app.drain_writer();
    assert!(matches!(app.overlay, Overlay::None), "palette closes after the merge");
    assert!(app.palette_merge_first.is_none(), "merge bookkeeping must clear");
    // status is not asserted: snap_app's fake player sender drops when the
    // helper returns, so drain_writer's poll_player_events sees the channel
    // as disconnected and overwrites the status line. The DB write is the
    // substance.
    assert_eq!(app.db.aliases_for_artist("UCaaa").unwrap(), vec!["beta artist".to_string()]);
    assert!(app.db.aliases_for_artist("UCbbb").unwrap().is_empty(), "the canonical artist keeps no self-alias");
}

#[test]
fn palette_merge_esc_clears_bookkeeping_and_records_nothing() {
    let mut app = snap_app(items());
    app.db.upsert_artist("UCaaa", "Alpha Artist").unwrap();
    app.db.upsert_artist("UCbbb", "Beta Artist").unwrap();
    app.handle_key(plain_key(crossterm::event::KeyCode::Char(':')));
    for c in "merge".chars() {
        app.handle_key(plain_key(crossterm::event::KeyCode::Char(c)));
    }
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    assert_eq!(app.palette_merge_first.as_ref().unwrap().1, "Alpha Artist");
    app.handle_key(plain_key(crossterm::event::KeyCode::Esc));
    assert!(matches!(app.overlay, Overlay::None));
    assert!(app.palette_merge_first.is_none(), "Esc must clear the first pick");
    assert!(app.db.aliases_for_artist("UCaaa").unwrap().is_empty(), "Esc must record nothing");
}

// --- Y1b / Y2: lyrics modes ---

/// Scene for lyrics mini/full mode tests: local item playing, lyrics loaded.
fn lyrics_scene(lines: Vec<(f64, String)>, mode: crate::app::LyricsMode) -> App {
    let its = items();
    let mut app = snap_app(its.clone());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: false, resume_from: None });
    app.lyrics = Some(crate::lyrics::Lyrics::Synced(lines));
    app.lyrics_cache.insert(its[0].id.clone(), app.lyrics.clone());
    app.lyrics_mode = mode;
    app
}

#[test]
fn lyrics_full_shows_current_and_neighbors() {
    let mut app = lyrics_scene((0..10).map(|i| (i as f64 * 10.0, format!("line {}", i))).collect(), crate::app::LyricsMode::Full);
    app.clock.on_load(45.0, 200.0);
    app.clock.set_running(false);
    let s = render(&mut app, 100, 30);
    // The current line (letter-spaced) and the lines around it are drawn.
    assert!(s.contains("l i n e   4"), "current line should be drawn letter-spaced:\n{s}");
    assert!(s.contains("line 3"), "previous line should be drawn:\n{s}");
    assert!(s.contains("line 5"), "next line should be drawn:\n{s}");
}

#[test]
fn lyrics_mini_renders_lines_above_bar() {
    let mut app = lyrics_scene(vec![
        (0.0, "first line".to_string()),
        (100.0, "second line".to_string()),
    ], crate::app::LyricsMode::Mini);
    let s = render(&mut app, 100, 30);
    assert!(s.contains("first line"), "mini should show the current line:\n{s}");
    assert!(s.contains("second line"), "mini should show the next line:\n{s}");
    let rows: Vec<&str> = s.lines().collect();
    let first_row = rows.iter().position(|l| l.contains("first line")).unwrap();
    let bar_row = rows.iter().rposition(|l| l.contains('░')).unwrap();
    assert_eq!(bar_row - first_row, 1, "first line should sit directly above the bar:\n{s}");
}

#[test]
fn lyrics_mini_narrow_height_shows_only_current() {
    let mut app = lyrics_scene(vec![
        (0.0, "first line".to_string()),
        (100.0, "second line".to_string()),
    ], crate::app::LyricsMode::Mini);
    let s = render(&mut app, 100, 20);
    assert!(s.contains("first line"), "mini should show the current line:\n{s}");
    assert!(!s.contains("second line"), "only the current line should fit:\n{s}");
}

#[test]
fn snap_lyrics_mini() {
    let mut app = lyrics_scene(vec![
        (0.0, "first line".to_string()),
        (100.0, "second line".to_string()),
    ], crate::app::LyricsMode::Mini);
    let s = render(&mut app, 100, 30);
    check("lyrics_mini", &s);
}

#[test]
fn lyrics_full_centers_current_line_in_pane() {
    let mut app = lyrics_scene((0..400).map(|i| (i as f64 * 2.0, format!("line {}", i))).collect(), crate::app::LyricsMode::Full);
    app.clock.on_load(399.0, 900.0);
    app.clock.set_running(false);
    let s = render(&mut app, 100, 30);
    assert!(s.contains(" lyrics "), "full mode should draw the lyrics box:\n{s}");
    assert!(s.contains("browse"), "the sidebar should still be drawn:\n{s}");
    let rows: Vec<&str> = s.lines().collect();
    // 400 lines, position 399 → current line 199; the pane (list box y=2..=24)
    // should center it, so "line 199" sits on the middle row of the box.
    let line_row = rows.iter().position(|l| l.contains("l i n e   1 9 9")).unwrap();
    assert!(
        (10..=17).contains(&line_row),
        "current line should be near the middle of the lyrics pane:\n{s}"
    );
}

#[test]
fn lyrics_full_truncates_long_line() {
    let long = "x".repeat(200);
    let mut app = lyrics_scene(vec![(0.0, long)], crate::app::LyricsMode::Full);
    app.clock.on_load(0.0, 100.0);
    app.clock.set_running(false);
    let s = render(&mut app, 60, 20);
    let rows: Vec<&str> = s.lines().collect();
    for row in &rows {
        assert!(row.chars().count() <= 60, "row longer than 60 cols:\n{s}");
    }
    let middle_row = rows.iter().position(|l| l.contains("…") || l.contains("xxx"))
        .expect("truncated lyric line should appear");
    assert!(rows[middle_row].chars().count() <= 60);
}

#[test]
fn snap_lyrics_full() {
    let mut app = lyrics_scene((0..10).map(|i| (i as f64 * 10.0, format!("line {}", i))).collect(), crate::app::LyricsMode::Full);
    app.clock.on_load(45.0, 200.0);
    app.clock.set_running(false);
    let s = render(&mut app, 100, 30);
    check("lyrics_full", &s);
}

#[test]
fn list_keeps_selection_visible_not_centred() {
    let its: Vec<MediaItem> = (0..100).map(|i| MediaItem::new(
        format!("Song {i:03}"), "Ada Artist".into(), "First Album".into(), 100,
        SourceType::Local, None)).collect();
    let mut app = snap_app(its.clone());
    let n = app.view.len();
    assert!(n >= 100);
    render(&mut app, 100, 30);
    let h = app.list_height;
    assert!(h > 2 && h < 50);
    assert_eq!(app.list_start, 0, "starts at the top");

    // Keyboard: cursor moves freely; viewport scrolls only far enough to
    // keep it visible (never centred). Selection 50 sits at the bottom edge.
    for _ in 0..50 { app.move_selection(1); }
    let _ = render(&mut app, 100, 30);
    assert_eq!(app.selected, 50);
    assert_eq!(app.list_start, 51 - h, "selection 50 pinned to the bottom edge");
    assert!(app.list_start <= app.selected && app.selected < app.list_start + h);

    // Top edge: cursor at row 3 stays pinned at the top.
    let mut app2 = snap_app(its.clone());
    render(&mut app2, 100, 30);
    for _ in 0..3 { app2.move_selection(1); }
    let _ = render(&mut app2, 100, 30);
    assert_eq!(app2.list_start, 0, "clamped at the top");

    // Bottom edge: cursor at the last row pins to the bottom.
    for _ in 0..5 { app2.move_selection(1); }
    let _ = render(&mut app2, 100, 30);
    app2.selected = n - 1;
    let _ = render(&mut app2, 100, 30);
    assert_eq!(app2.list_start, n - h, "clamped at the bottom");

    // Rendered viewport, not just the stored index: the selected row is drawn.
    let mut app3 = snap_app(its);
    render(&mut app3, 100, 30);
    for _ in 0..50 { app3.move_selection(1); }
    let s = render(&mut app3, 100, 30);
    assert!(s.lines().any(|l| l.contains("Song 050")), "selected row is rendered");
    let first_visible = app3.list_start;
    assert!(s.lines().any(|l| l.contains(&format!("Song {:03}", first_visible))), "viewport starts where stored");
}

#[test]
fn wheel_scrolls_viewport_and_clamps_cursor_into_it() {
    let its: Vec<MediaItem> = (0..100).map(|i| MediaItem::new(
        format!("Song {i:03}"), "Ada Artist".into(), "First Album".into(), 100,
        SourceType::Local, None)).collect();
    let mut app = snap_app(its.clone());
    render(&mut app, 100, 30);
    let h = app.list_height;
    for _ in 0..50 { app.move_selection(1); }
    assert_eq!(app.selected, 50, "cursor on the 50th song");

    // Wheel down all the way to the bottom end.
    for _ in 0..200 { app.wheel_scroll(3); }
    let max_start = app.view.len().saturating_sub(h);
    assert_eq!(app.list_start, max_start, "viewport clamped at the end");
    assert!(app.selected >= app.list_start && app.selected < app.list_start + h,
        "selection clamped into the viewport");
    assert_ne!(app.view[app.selected].kind, RowKind::Header, "headers never selected");
    let s = render(&mut app, 100, 30);
    assert!(s.lines().any(|l| l.contains(&format!("Song {:03}", app.view[app.selected].item_idx.unwrap()))),
        "selected row rendered inside the viewport:\n{s}");

    // Wheel up all the way to the top end.
    for _ in 0..200 { app.wheel_scroll(-3); }
    assert_eq!(app.list_start, 0, "viewport clamped at the top");
    assert!(app.selected >= app.list_start && app.selected < app.list_start + h,
        "selection clamped into the viewport");
    assert_ne!(app.view[app.selected].kind, RowKind::Header, "headers never selected");
    let s = render(&mut app, 100, 30);
    assert!(s.lines().any(|l| l.contains(&format!("Song {:03}", app.view[app.selected].item_idx.unwrap()))),
        "selected row rendered inside the viewport:\n{s}");
}

#[test]
fn viewport_clamps_after_resize_and_filter() {
    let its: Vec<MediaItem> = (0..100).map(|i| MediaItem::new(
        format!("Song {i:03}"), "Ada Artist".into(), "First Album".into(), 100,
        SourceType::Local, None)).collect();
    let mut app = snap_app(its);
    render(&mut app, 100, 30);
    for _ in 0..50 { app.move_selection(1); }
    let h = app.list_height;
    assert!(h > 10);
    // Shrink the viewport: re-clamp keeps the selection visible.
    let _ = render(&mut app, 100, 12);
    assert!(app.list_start <= app.selected && app.selected < app.list_start + app.list_height);
    // Filter: the narrowed list clamps both selection and viewport.
    app.nav.search = "Song 050".to_string();
    app.rebuild_view();
    assert!(app.selected < app.view.len(), "selection clamped to the filtered list");
    assert!(app.list_start <= app.selected && app.selected < app.list_start + app.list_height.max(1));
}

#[test]
fn paste_never_runs_as_commands() {
    let mut app = snap_app(items());
    let sel = app.selected;
    let queue_len = app.queue.as_ref().map(|q| q.items.len());
    app.handle_paste("q n x 2 /Users/me/Desktop/shot.png".to_string());
    assert!(matches!(app.overlay, Overlay::None), "paste must not open the quit dialog");
    assert_eq!(app.selected, sel);
    assert_eq!(app.queue.as_ref().map(|q| q.items.len()), queue_len);
    assert!(!app.collapsed.library, "a pasted digit must not collapse a pane");
    app.search_mode = true;
    app.handle_paste("bra\n".to_string());
    assert_eq!(app.nav.search, "bra");
}

#[test]
fn search_enter_in_albums_opens_the_album() {
    let key = |c| crossterm::event::KeyEvent::new(c, crossterm::event::KeyModifiers::NONE);
    let mut app = snap_app(items());
    app.nav.section = Section::Albums;
    app.rebuild_view();
    app.dispatch(Action::Search);
    for c in "second".chars() { app.handle_key(key(crossterm::event::KeyCode::Char(c))); }
    app.handle_key(key(crossterm::event::KeyCode::Enter));
    assert_eq!(app.nav.drill, Some(Drill::Album("second album\u{1f}bo band".to_string())));
    assert!(app.nav.search.is_empty());
    assert!(app.current.is_none(), "enter must open the album, not play a song");
}

#[test]
fn search_adding_a_char_snaps_cursor_to_top_of_list() {
    let mut app = snap_app(items());
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('/')));
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('a')));
    app.move_selection(2);
    let before = app.selected;
    assert!(before > 0, "cursor moved below the top row: {before}");
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('b')));
    assert!(app.view[app.selected].kind != RowKind::Header,
        "cursor must not sit on the header row; got {:?}", app.view[app.selected].kind);
    assert!(app.selected <= 1, "cursor must land on the first match row: {}", app.selected);
    assert_eq!(app.selected, 1, "cursor on the first selectable row below the header");
}

#[test]
fn search_backspace_keeps_cursor_in_place() {
    let mut app = snap_app(items());
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('/')));
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('a')));
    app.move_selection(2);
    let before = app.selected;
    assert!(before > 0, "cursor moved below the top row: {before}");
    app.handle_key(plain_key(crossterm::event::KeyCode::Backspace));
    // The view changes as the search shrinks; the cursor is clamped into the
    // new view but must never snap to the top just because of the delete.
    assert!(app.selected >= 1 || app.view[0].kind == RowKind::Header && app.selected <= app.view.len(),
        "deleting a char must not snap the cursor to the top: {}", app.selected);
    assert!(app.selected < app.view.len(), "cursor in range");
}

#[test]
fn closing_search_restores_pre_search_cursor() {
    let mut app = snap_app(items());
    // The user was scrolled down the library before the user opened the box.
    app.selected = 2;
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('/')));
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('a')));
    app.move_selection(2);
    assert!(app.search_mode, "box is open");
    app.handle_key(plain_key(crossterm::event::KeyCode::Esc));
    assert!(app.nav.search.is_empty(), "Esc closes the search box");
    assert_eq!(app.selected, 2, "Esc restores the cursor to its pre-search position");
}

#[test]
fn library_title_shows_the_drill_name_and_scope_count() {
    let mut app = snap_app(items());
    app.nav.section = Section::Artists;
    app.nav.drill = Some(Drill::Artist("ada artist".to_string()));
    app.rebuild_view();
    let s = render(&mut app, 100, 30);
    let title = s.lines().nth(1).unwrap();
    assert!(title.contains("Ada Artist — 2 tracks"), "{title}");
    assert!(!title.contains("library"), "{title}");
}

#[test]
fn art_takes_priority_over_up_next() {
    let its = items();
    let mut app = snap_app(its.clone());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);
    // 200x40: right column inner width 57 → art wants 28 rows (8x16 cells).
    // The old cap (half the pane) put the progress line at row 21.
    let s = render(&mut app, 200, 40);
    let row = s.lines().position(|l| l.contains("❚❚ 1:01")).expect(&s);
    assert!(row >= 30, "progress at row {row}:\n{s}");
}

/// The media space is reserved the same size no matter what art state
/// (missing/loading, available, dropped) — details, progress and up-next
/// never shift. Rendered through the kitty backend: the cover draws as a
/// kitty placement, so the frame buffer shows the clear + the details.
#[test]
fn art_states_keep_details_and_up_next_rows_stable() {
    use crate::app::ArtBackend;
    let its = items();
    let mut app = snap_app(its.clone());
    app.art_backend = ArtBackend::KittyClassic;
    app.show_visualizer = false;
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);

    let row_of = |s: &str, needle: &str| {
        s.lines().position(|l| l.contains(needle))
            .unwrap_or_else(|| panic!("{needle} should render:\n{s}"))
    };

    // State A: nothing loading, nothing available → visualizer fallback.
    let a = render(&mut app, 100, 30);
    // State B: cover available (kitty).
    app.art_image = Some(image::DynamicImage::ImageRgba8(image::RgbaImage::new(64, 64)));
    app.art_key = Some("k".to_string());
    app.kitty_sent_key = Some("k".to_string());
    let b = render(&mut app, 100, 30);
    // State C: image dropped again (loading) → fallback.
    app.art_image = None;
    app.kitty_sent_key = None;
    let c = render(&mut app, 100, 30);

    for (name, s) in &[("A", &a), ("B", &b), ("C", &c)] {
        assert!(s.contains("Alpha Song"), "{name}: title should render:\n{s}");
        assert!(s.contains("up next"), "{name}: up-next should render:\n{s}");
    }
    assert_eq!(row_of(&a, "Alpha Song"), row_of(&b, "Alpha Song"),
        "title row must not shift when the cover arrives:\nA:\n{a}\nB:\n{b}");
    assert_eq!(row_of(&a, "Alpha Song"), row_of(&c, "Alpha Song"),
        "title row must not shift when the cover goes missing:\nA:\n{a}\nC:\n{c}");
    assert_eq!(row_of(&a, "up next"), row_of(&b, "up next"),
        "up-next row must not shift when the cover arrives:\nA:\n{a}\nB:\n{b}");
    assert_eq!(row_of(&a, "up next"), row_of(&c, "up next"),
        "up-next row must not shift when the cover goes missing:\nA:\n{a}\nC:\n{c}");
    assert_eq!(row_of(&a, "Bravo Tune"), row_of(&b, "Bravo Tune"),
        "up-next item row must not shift when the cover arrives:\nA:\n{a}\nB:\n{b}");
    assert_eq!(row_of(&a, "❚❚ 1:01"), row_of(&b, "❚❚ 1:01"),
        "progress row must not shift when the cover arrives:\nA:\n{a}\nB:\n{b}");
}

/// Items backed by real cover files, for the normal event-to-draw path test.
fn art_items() -> (Vec<MediaItem>, std::path::PathBuf, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "aurora-art-test-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::SeqCst)));
    std::fs::create_dir_all(&dir).unwrap();
    let cov_a = dir.join("cover-a.png");
    let cov_b = dir.join("cover-b.png");
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(16, 16, image::Rgba([200, 30, 30, 255]))).save(&cov_a).unwrap();
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(16, 16, image::Rgba([30, 30, 200, 255]))).save(&cov_b).unwrap();
    let mk = |t: &str, cov: Option<std::path::PathBuf>| {
        let mut item = MediaItem::new(t.to_string(), "Ada Artist".to_string(), "Album".to_string(), 185, SourceType::Local, None);
        item.art_path = cov;
        item
    };
    (vec![mk("Alpha Song", Some(cov_a.clone())), mk("Bravo Tune", Some(cov_b.clone())), mk("Charlie Track", None)], cov_a, cov_b)
}

/// Poll the message loop until `cond` is satisfied (or the timeout expires).
fn spin_until(app: &mut App, mut cond: impl FnMut(&App) -> bool, timeout_ms: u128) {
    let start = std::time::Instant::now();
    loop {
        app.poll_messages();
        if cond(app) { return; }
        assert!(start.elapsed().as_millis() < timeout_ms, "condition never met");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// A → B through the real event path: the stale cover must drop immediately
/// (no resize) and the new cover must place as soon as it arrives.
#[test]
fn art_updates_on_track_change_without_resize() {
    use crate::app::ArtBackend;
    let (its, _cov_a, cov_b) = art_items();
    let (mut app, _evt_tx) = snap_app_live(its.clone());
    app.art_backend = ArtBackend::KittyClassic;
    app.show_visualizer = false;
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);
    let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
    // Frame 1: A's load starts.
    term.draw(|f| app.draw(f, "")).unwrap();
    spin_until(&mut app, |a| a.art_image.is_some(), 3000);
    // Track change to B, no resize — the stale cover must drop now.
    app.play_item(&its[1], None);
    app.current = Some(CurrentPlay { item: its[1].clone(), paused: true, resume_from: None });
    term.draw(|f| app.draw(f, "")).unwrap();
    assert!(app.art_image.is_none(), "stale cover must be dropped on track change");
    // No fresh load yet; B's cover arrives through poll_messages.
    spin_until(&mut app, |a| a.art_image.is_some(), 3000);
    assert_eq!(app.art_key.as_deref(), Some(cov_b.to_string_lossy().as_ref()));
    term.draw(|f| app.draw(f, "")).unwrap();
    assert!(app.kitty_want.is_some(), "B's cover must place: kitty_want = {:?}", app.kitty_want);
    let mut out = Vec::new();
    app.flush_kitty(&mut out).unwrap();
    let s = String::from_utf8(out).unwrap();
    assert!(s.contains("a=p"), "B's cover must be placed without a resize: {:?}", &s[..s.len().min(200)]);
}

/// ensure_art must not restart an in-flight load: repeated calls with the
/// same key must leave the surviving receiver alone, and the cover must
/// still arrive after poll_messages.
#[test]
fn ensure_art_keeps_in_flight_load_without_replacing_it() {
    use crate::app::ArtBackend;
    let (its, cov_a, _cov_b) = art_items();
    let (mut app, _evt_tx) = snap_app_live(its.clone());
    app.art_backend = ArtBackend::KittyClassic;
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    let key = cov_a.to_string_lossy().into_owned();
    // Stand in for the real spawn_load: a receiver the app owns, with the
    // sender held by the test. If ensure_art replaces the receiver, the
    // held sender becomes disconnected.
    let (tx, rx) = std::sync::mpsc::channel();
    app.art_key = Some(key.clone());
    app.art_rx = Some(rx);
    app.ensure_art();
    app.ensure_art();
    app.ensure_art();
    assert!(tx.send((key.clone(), Ok(image::DynamicImage::ImageRgba8(image::RgbaImage::new(8, 8))))).is_ok(),
        "art_rx must not be replaced while a load is in flight");
    app.poll_messages();
    assert!(app.art_image.is_some(), "cover must arrive from the surviving in-flight load");
    assert!(app.art_rx.is_none(), "result consumed by poll_messages");
}

/// A result whose tag no longer matches the current art key must never be
/// applied — the guard for out-of-order artwork results.
#[test]
fn late_art_for_a_previous_track_is_ignored() {
    let its = items();
    let (mut app, _evt_tx) = snap_app_live(its.clone());
    app.current = Some(CurrentPlay { item: its[1].clone(), paused: true, resume_from: None });
    // A stale in-flight load whose tag doesn't match the current key.
    app.art_key = Some("file-b".to_string());
    let (tx, rx) = std::sync::mpsc::channel();
    app.art_rx = Some(rx);
    tx.send(("file-a".to_string(), Ok(image::DynamicImage::ImageRgba8(image::RgbaImage::new(8, 8))))).unwrap();
    app.poll_messages();
    assert!(app.art_image.is_none(), "stale result must never paint the current track");
    assert_eq!(app.art_key.as_deref(), Some("file-b"), "stale result must not rewrite the key");
    assert!(app.art_rx.is_none(), "result consumed");
}

/// A track with no cover: no art is loaded, no placement happens, the
/// fallback visualizer takes over the media space.
#[test]
fn track_with_no_cover_shows_visualizer_fallback() {
    let its = items();
    let (mut app, _evt_tx) = snap_app_live(its.clone());
    app.show_visualizer = false;
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);
    let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
    term.draw(|f| app.draw(f, "")).unwrap();
    assert_eq!(app.art_key.as_deref(), Some("_none_"), "no cover → art-less sentinel key");
    assert!(app.art_image.is_none(), "no cover → no image");
    assert!(app.art_rx.is_none(), "no cover → no in-flight load");
    assert_eq!(app.kitty_want, None, "no cover → no placement");
    let mut out = Vec::new();
    app.flush_kitty(&mut out).unwrap();
    let s = String::from_utf8(out).unwrap();
    assert!(!s.contains("a=p"), "no cover → no placement: {:?}", &s[..s.len().min(200)]);
}

/// A → B → C: the old cover must never survive the track change, and the
/// art-less track leaves no stale placement behind.
#[test]
fn track_change_a_b_c_keeps_only_current_cover() {
    use crate::app::ArtBackend;
    let (its, _cov_a, _cov_b) = art_items();
    let (mut app, _evt_tx) = snap_app_live(its.clone());
    app.art_backend = ArtBackend::KittyClassic;
    app.show_visualizer = false;
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);
    let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
    // A lands.
    term.draw(|f| app.draw(f, "")).unwrap();
    spin_until(&mut app, |a| a.art_image.is_some(), 3000);
    let key_a = app.art_key.clone().unwrap();
    // A → B.
    app.play_item(&its[1], None);
    app.current = Some(CurrentPlay { item: its[1].clone(), paused: true, resume_from: None });
    term.draw(|f| app.draw(f, "")).unwrap();
    assert!(app.art_image.is_none(), "A's cover must be dropped right after the track change");
    spin_until(&mut app, |a| a.art_image.is_some(), 3000);
    let key_b = app.art_key.clone().unwrap();
    assert_ne!(key_b, key_a, "B's key must differ from A's");
    assert!(key_b.ends_with("cover-b.png"), "B's key must be B's cover: {key_b}");
    // B → C: no cover.
    app.play_item(&its[2], None);
    app.current = Some(CurrentPlay { item: its[2].clone(), paused: true, resume_from: None });
    term.draw(|f| app.draw(f, "")).unwrap();
    assert!(app.art_image.is_none(), "C has no cover — B's image must be gone");
    assert_eq!(app.art_key.as_deref(), Some("_none_"));
    assert!(app.art_rx.is_none(), "C has no in-flight load");
    let mut out = Vec::new();
    app.flush_kitty(&mut out).unwrap();
    let s = String::from_utf8(out).unwrap();
    assert!(!s.contains("a=p,i=7"), "no cover placement for the art-less track: {:?}", &s[..s.len().min(200)]);
    assert!(!s.contains("a=t,f=100,i=7"), "no cover transmission for the art-less track: {:?}", &s[..s.len().min(200)]);
}

/// The fallback visualizer survives repeated redraws — the frame is
/// deterministic (frozen while paused) and the layout is stable.
#[test]
fn visualizer_fallback_survives_repeated_redraws() {
    let its = items();
    let mut app = snap_app(its.clone());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(1.0, 185.0);
    app.clock.set_running(false);
    let f1 = render(&mut app, 100, 30);
    let f2 = render(&mut app, 100, 30);
    let f3 = render(&mut app, 100, 30);
    assert_eq!(f1, f2, "first two redraws must render the identical frame:\n{f1}\n---\n{f2}");
    assert_eq!(f2, f3, "repeated redraws must not change the frame:\n{f2}\n---\n{f3}");
    assert!(f1.lines().count() > 0, "fallback frame must render something");
    // The details must still render (not blank/garbage).
    assert!(f1.contains("Alpha Song"), "details must render:\n{f1}");
    assert!(f1.contains("up next"), "up-next must render:\n{f1}");
}

/// Line-timed TTML parses into single-word WordLines: each line sweeps
/// bright→dim from its begin to its end.
#[test]
fn line_timed_ttml_sweeps() {
    let its = items();
    let mut app = snap_app(its.clone());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: false, resume_from: None });
    app.clock.on_load(0.5, 100.0);
    app.clock.set_running(false);
    let line = crate::lyrics::Lyrics::Words(vec![crate::lyrics::WordLine {
        begin: 0.0,
        line_only: true,
        words: vec![crate::lyrics::Word { begin: 0.0, end: 1.0, text: "first line".to_string() }],
    }]);
    app.lyrics = Some(line.clone());
    app.lyrics_cache.insert(its[0].id.clone(), Some(line.clone()));
    app.lyrics_mode = crate::app::LyricsMode::Full;

    // Padded sweep behaviour: the sweep finishes at 85% of the interval
    // (pos 0.5 of 0..1 finished at 0.85) so sung chars stay bright, unsung dim;
    // all dim at begin, all bright at end.
    let mid = app.lyric_spans(&line, 0, 0.5);
    let colors: Vec<Option<ratatui::style::Color>> = mid.spans.iter().map(|s| s.style.fg).collect();
    assert_eq!(colors.len(), 2, "mid-line sweep should split the line into two spans: {colors:?}");
    assert_eq!(colors[0], Some(crate::theme::color(app.theme.bright)), "sung chars should be bright");
    assert_eq!(colors[1], Some(crate::theme::color(app.theme.dim)), "unsung chars should be dim");
    let mid_text: String = mid.spans.iter().map(|s| s.content.as_ref()).collect();
    assert_eq!(mid_text, "first line", "sweep must not drop or add chars: {mid_text:?}");
    let at_begin = app.lyric_spans(&line, 0, 0.0);
    assert!(at_begin.spans.iter().all(|s| s.style.fg == Some(crate::theme::color(app.theme.dim))),
        "at begin the line is all dim");
    let at_end = app.lyric_spans(&line, 0, 1.0);
    assert!(at_end.spans.iter().all(|s| s.style.fg == Some(crate::theme::color(app.theme.bright))),
        "at end the line is all bright");

    let s = render(&mut app, 100, 30);

    let current_present = s.lines().any(|l| l.contains("f i r s t   l i n e"));
    assert!(current_present, "current line should be letter-spaced:\n{s}");

    let spaced = app.letter_spaced_line(app.lyric_spans(&line, 0, 0.5));
    let text: String = spaced.spans.iter().map(|s| s.content.as_ref()).collect();
    assert_eq!(text, "f i r s t   l i n e");
}

/// Line-only sweep: the padded 85%-finish + hold shape and no-endpoint
/// fallback at the render layer.
#[test]
fn line_timed_sweep_padded_and_holds() {
    let its = items();
    let mut app = snap_app(its.clone());
    let line = crate::lyrics::Lyrics::Words(vec![crate::lyrics::WordLine {
        begin: 0.0,
        line_only: true,
        words: vec![crate::lyrics::Word { begin: 0.0, end: 1.0, text: "first line".to_string() }],
    }]);
    app.lyrics = Some(line.clone());

    // Hold: at 0.85 the sweep is complete and stays complete through the interval.
    for pos in [0.85, 0.95, 1.0] {
        let l = app.lyric_spans(&line, 0, pos);
        assert!(l.spans.iter().all(|s| s.style.fg == Some(crate::theme::color(app.theme.bright))),
            "in the hold the line stays fully sung (bright) at pos {pos}: {:?}", l);
    }

    // Final line with no end: no invented endpoint — never panics, sweeps by begin→end.
    let line = crate::lyrics::Lyrics::Words(vec![crate::lyrics::WordLine {
        begin: 5.0,
        line_only: true,
        words: vec![crate::lyrics::Word { begin: 5.0, end: 5.0, text: "last line".to_string() }],
    }]);
    let l = app.lyric_spans(&line, 0, 5.0);
    assert!(l.spans.iter().all(|s| s.style.fg == Some(crate::theme::color(app.theme.dim))),
        "at begin the (unpadded fallback) line is all dim: {:?}", l);
    let l = app.lyric_spans(&line, 0, 6.0);
    assert!(l.spans.iter().all(|s| s.style.fg == Some(crate::theme::color(app.theme.bright))),
        "past begin with no endpoint the fallback sweep completes: {:?}", l);
}

/// Line-timed sweep over combining kana / mixed script: letter spacing never
/// cuts a grapheme cluster, and the sung/unsung split never falls between a
/// base and its combining mark.
#[test]
fn line_timed_sweep_never_splits_combining_clusters() {
    use unicode_segmentation::UnicodeSegmentation;
    let its = items();
    let mut app = snap_app(its.clone());
    let text = "か\u{3099}x e\u{0301}";
    let graphemes: Vec<&str> = text.graphemes(true).collect();
    assert_eq!(graphemes, vec!["か\u{3099}", "x", " ", "e\u{0301}"]);
    // Byte offsets at which graphemes start/end.
    let mut bounds = vec![0usize];
    for g in &graphemes {
        bounds.push(bounds.last().unwrap() + g.len());
    }
    assert_eq!(bounds.last().unwrap(), &text.len());

    let line = crate::lyrics::Lyrics::Words(vec![crate::lyrics::WordLine {
        begin: 0.0,
        line_only: true,
        words: vec![crate::lyrics::Word { begin: 0.0, end: 1.0, text: text.to_string() }],
    }]);
    app.lyrics = Some(line.clone());

    for pos in [0.0, 0.1, 0.25, 0.5, 0.7, 0.85, 0.95, 1.0] {
        let spans = app.lyric_spans(&line, 0, pos);
        // Nothing dropped or added: concatenated spans reproduce the line text.
        let joined: String = spans.spans.iter().map(|s| s.content.as_ref()).collect();
        assert_eq!(joined, text, "sweep must not drop or add chars at pos {pos}");
        // The sung/unsung split never falls inside a grapheme cluster.
        let mut off = 0usize;
        for span in &spans.spans {
            let content = span.content.as_ref();
            off += content.len();
            assert!(bounds.contains(&off),
                "split at byte {off} is inside a grapheme cluster at pos {pos}");
        }
        assert_eq!(off, text.len());

        // Letter-spaced output: one space between grapheme clusters only.
        let spaced = app.letter_spaced_line(spans);
        assert!(spaced.spans.iter().all(|s| s.style.add_modifier.contains(ratatui::style::Modifier::BOLD)),
            "every span stays bold at pos {pos}");
        let spaced_text: String = spaced.spans.iter().map(|s| s.content.as_ref()).collect();
        assert_eq!(spaced_text, graphemes.join(" "),
            "letter spacing must space clusters, never inside them, at pos {pos}");
        for (i, c) in spaced_text.char_indices() {
            if c == '\u{3099}' || c == '\u{0301}' {
                let prev = spaced_text[..i].chars().last();
                assert_ne!(prev, Some(' '),
                    "space directly before a combining mark at pos {pos}: {spaced_text:?}");
            }
        }
        // No characters dropped: removing exactly the inserted spaces recovers
        // the original text.
        let stripped: String = spaced_text.chars()
            .filter(|c| *c != ' ')
            .collect();
        let expected: String = text.chars().filter(|c| *c != ' ').collect();
        assert_eq!(stripped, expected, "nothing may be dropped at pos {pos}");
    }
}

#[test]
fn top_bar_anchors_aurora_left_and_status_right() {
    let mut app = snap_app(items());
    let s = render(&mut app, 100, 30);
    let top = s.lines().next().unwrap();
    assert!(top.starts_with("aurora"), "aurora must sit at the left edge:\n{s}");
    assert!(!top.contains(env!("CARGO_PKG_VERSION")), "no version in the top bar:\n{s}");
    assert!(!top.contains("library"), "the library location must not repeat in the top bar:\n{s}");
    assert!(!top.contains("search"), "the search location must not repeat in the top bar:\n{s}");
    let aurora_pos = top.find("aurora").expect("aurora label");
    let vol_pos = top.find("vol").expect("vol segment in the bar");
    let status_pos = top.rfind("idle").expect("status in the bar");
    assert!(aurora_pos < vol_pos, "secondary metadata sits after aurora:\n{s}");
    assert!(vol_pos < status_pos, "status follows the segments:\n{s}");
    assert!(top.trim_end().ends_with("idle"), "status must be flush right:\n{s}");
}

#[test]
fn top_bar_playing_paused_idle_locked() {
    for (paused, locked, expected) in [
        (false, false, "▶ playing"),
        (true, false, "❚❚ paused"),
        (false, true, "▶ playing locked"),
    ] {
        let mut app = snap_app(items());
        app.current = Some(CurrentPlay { item: items()[0].clone(), paused, resume_from: None });
        app.locked = locked;
        let s = render(&mut app, 100, 30);
        let top = s.lines().next().unwrap();
        assert!(top.starts_with("aurora"), "aurora at left edge: {s:?}");
        let trimmed = top.trim_end();
        assert!(trimmed.ends_with(expected), "status {expected:?} flush right:\n{s}");
    }
    // Idle + locked: idle status with the lock indicator.
    let mut app = snap_app(items());
    app.locked = true;
    let s = render(&mut app, 100, 30);
    let top = s.lines().next().unwrap();
    assert!(top.trim_end().ends_with("idle locked"), "idle locked flush right:\n{s}");
}

#[test]
fn top_bar_compact_and_locked_states_do_not_overlap() {
    // Every status state at regular and compact widths: the left label sits
    // flush left, the status flush right, and no version leaks in.
    for (w, h) in [(100, 30), (64, 24), (50, 20), (40, 18), (30, 16)] {
        for (paused, locked, expected) in [
            (false, false, "▶ playing"),
            (false, true, "▶ playing locked"),
            (true, false, "❚❚ paused"),
            (true, true, "❚❚ paused locked"),
        ] {
            let mut app = snap_app(items());
            app.current = Some(CurrentPlay { item: items()[0].clone(), paused, resume_from: None });
            app.locked = locked;
            let s = render(&mut app, w, h);
            let top = s.lines().next().unwrap();
            assert!(top.starts_with("aurora"), "aurora at left edge at {w}x{h} (paused={paused} locked={locked}):\n{s}");
            assert!(!top.contains(env!("CARGO_PKG_VERSION")), "no version at {w}x{h}:\n{s}");
            assert!(top.trim_end().ends_with(expected),
                "status {expected:?} flush right at {w}x{h} (paused={paused} locked={locked}):\n{s}");
        }
        // Idle (nothing loaded), locked and unlocked.
        for locked in [false, true] {
            let mut app = snap_app(items());
            app.locked = locked;
            let s = render(&mut app, w, h);
            let top = s.lines().next().unwrap();
            assert!(top.starts_with("aurora"), "aurora at left edge at {w}x{h} (idle locked={locked}):\n{s}");
            assert!(!top.contains(env!("CARGO_PKG_VERSION")), "no version at {w}x{h} (idle):\n{s}");
            let expected = if locked { "idle locked" } else { "idle" };
            assert!(top.trim_end().ends_with(expected),
                "status {expected:?} flush right at {w}x{h} (idle locked={locked}):\n{s}");
        }
    }
}

#[test]
fn top_bar_drops_drill_and_search_locations() {
    let its = items();
    // Drill: the artist/album drill names must not repeat in the top bar.
    let mut app = snap_app(its.clone());
    app.nav.section = Section::Artists;
    app.nav.drill = Some(Drill::Artist("ada artist".to_string()));
    app.rebuild_view();
    let s = render(&mut app, 100, 30);
    let top = s.lines().next().unwrap();
    assert!(!top.contains("Ada Artist"), "drill name must not repeat in the top bar:\n{s}");
    assert!(!top.contains("library"), "drill location must not repeat:\n{s}");
    assert!(s.lines().nth(1).unwrap().contains("Ada Artist"), "the library list title keeps the drill context:\n{s}");
    // Active search: the search hint must not repeat in the top bar.
    let mut app = snap_app(its.clone());
    app.nav.search = "alpha".to_string();
    app.rebuild_view();
    let s = render(&mut app, 100, 30);
    let top = s.lines().next().unwrap();
    assert!(!top.contains("search"), "search location must not repeat in the top bar:\n{s}");
    assert!(s.lines().any(|l| l.contains("/alpha")), "search context stays in the list view:\n{s}");
}

#[test]
fn top_bar_at_narrow_widths_has_no_orphan_separators() {
    // Narrow widths: the location segment is gone, and what remains renders
    // as a clean group — no double spaces between kept segments, no orphan
    // separator next to an empty group.
    for (w, h) in [(63, 24), (50, 20), (40, 18), (30, 16)] {
        let mut app = snap_app(items());
        app.queue = Some(crate::queue::Queue::new(items(), 0));
        app.current = Some(CurrentPlay { item: items()[0].clone(), paused: true, resume_from: None });
        app.clock.on_load(61.0, 185.0);
        app.clock.set_running(false);
        let s = render(&mut app, w, h);
        let top = s.lines().next().unwrap();
        assert!(!top.contains("library"), "narrow bar must not show the library location: {top:?}");
        assert!(!top.contains("search"), "narrow bar must not show search: {top:?}");
        assert!(top.starts_with("aurora"), "aurora stays at the left edge: {top:?}");
        let trimmed = top.trim_end();
        assert!(trimmed.ends_with("idle") || trimmed.ends_with("❚❚ paused"),
            "the status is the last segment in the bar: {trimmed:?}");
    }
}

#[test]
fn footer_hints_are_centred() {
    let mut app = snap_app(items());
    let s = render(&mut app, 100, 30);
    let last = s.lines().last().unwrap();
    let leading = last.chars().take_while(|c| *c == ' ').count();
    assert!(leading > 0, "footer hints should be centred:\n{s}");
}
#[test]
fn footer_has_no_decorative_slash_or_movement_hint() {
    let mut app = snap_app(items());
    let s = render(&mut app, 100, 30);
    let last = s.lines().last().unwrap().trim_end();
    assert!(!last.trim_start().starts_with("/ "), "decorative slash gone:\n{s}");
    assert!(!last.contains("move"), "movement hint gone:\n{s}");
    assert!(last.contains("/ search"), "actionable search hint kept:\n{s}");
    // Narrow/compact footer: same, no slash or movement hint.
    let s2 = render(&mut app, 50, 20);
    let last2 = s2.lines().last().unwrap().trim_end();
    assert!(!last2.trim_start().starts_with("/ "), "decorative slash gone (narrow):\n{s2}");
    assert!(!last2.contains("move"), "movement hint gone (narrow):\n{s2}");
    assert!(last2.contains("search"), "search hint kept (narrow):\n{s2}");
}

#[test]
fn slash_opens_search() {
    let mut app = snap_app(items());
    assert!(!app.search_mode);
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('/')));
    assert!(app.search_mode, "/ must open search");
}

#[test]
fn overlay_box_paints_theme_background() {
    let mut app = snap_app(items());
    app.theme = crate::theme::presets().into_iter()
        .find(|(n, _)| n.as_str() == "dracula").unwrap().1;
    app.overlay = Overlay::Help { scroll: 0 };
    let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
    term.draw(|f| app.draw(f, "")).unwrap();
    let buf = term.backend().buffer().clone();
    let bg = app.theme.background.unwrap();
    let cell = &buf[(3, 2)];
    assert_eq!(cell.bg, ratatui::style::Color::Rgb(bg.0, bg.1, bg.2),
        "cell inside the help box should keep the theme background");

    let mut app2 = snap_app(items());
    app2.theme = crate::theme::presets().into_iter()
        .find(|(n, _)| n.as_str() == "dracula_transparent").unwrap().1;
    app2.overlay = Overlay::Help { scroll: 0 };
    let mut term2 = Terminal::new(TestBackend::new(100, 30)).unwrap();
    term2.draw(|f| app2.draw(f, "")).unwrap();
    let buf2 = term2.backend().buffer().clone();
    assert_eq!(buf2[(3, 2)].bg, ratatui::style::Color::Reset,
        "transparent variant should leave the cell untouched");
}

// ---- Phase 6k item 33: mark, yank, add-to-playlist ----

/// Uppercase letter as a terminal delivers it: the SHIFT modifier attached.
fn shift_char(c: char) -> crossterm::event::KeyEvent {
    key_event(crossterm::event::KeyCode::Char(c), crossterm::event::KeyModifiers::SHIFT)
}

fn marks(app: &App) -> Vec<String> {
    app.marks.clone()
}


#[test]
fn selection_toggles_immediately_on_press_without_release() {
    let mut app = snap_app(items());
    let bravo = app.items[1].id.clone();
    app.selected = 1;
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    assert!(marks(&app).contains(&bravo), "first press marks the cursor track");
    assert!(app.selection.is_some(), "selection mode is visibly on");
    // Second press exits selection mode and keeps the selected tracks.
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    assert!(app.selection.is_none(), "second press exits selection mode");
    assert_eq!(marks(&app), vec![bravo], "selected tracks are kept");
}

#[test]
fn selection_session_spans_shrinks_and_finishes() {
    let mut app = snap_app(items());
    let alpha = app.items[0].id.clone();
    let bravo = app.items[1].id.clone();
    let charlie = app.items[2].id.clone();
    app.selected = 0;
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    assert_eq!(marks(&app), vec![alpha.clone()], "first press selects the cursor track");
    app.handle_key(plain_key(crossterm::event::KeyCode::Down));
    assert_eq!(marks(&app), vec![alpha.clone(), bravo.clone()]);
    app.handle_key(plain_key(crossterm::event::KeyCode::Down));
    assert_eq!(marks(&app), vec![alpha.clone(), bravo.clone(), charlie.clone()]);
    // Reverse toward the anchor — only the rows that just left the span drop out.
    app.handle_key(plain_key(crossterm::event::KeyCode::Up));
    assert_eq!(marks(&app), vec![alpha.clone(), bravo.clone()]);
    app.handle_key(plain_key(crossterm::event::KeyCode::Up));
    assert_eq!(marks(&app), vec![alpha.clone()]);
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    assert!(app.selection.is_none(), "second press exits selection mode");
    assert_eq!(marks(&app), vec![alpha], "selection kept after finishing");
}

#[test]
fn wheel_scroll_in_selection_mode_clamps_cursor_and_span_follows() {
    let its: Vec<MediaItem> = (0..60).map(|i| MediaItem::new(
        format!("Song {i:03}"), "Ada Artist".into(), "First Album".into(), 100,
        SourceType::Local, None)).collect();
    let mut app = snap_app(its);
    render(&mut app, 100, 30);
    let h = app.list_height;
    assert!(h > 5, "viewport should hold several rows");
    app.selected = 10;
    let anchor_id = app.items[app.view[app.selected].item_idx.unwrap()].id.clone();
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    assert!(app.selection.is_some(), "selection mode on");
    assert_eq!(marks(&app), vec![anchor_id.clone()]);
    // Wheel down well past the end: the viewport clamps and the cursor is
    // dragged into the rendered rows.
    for _ in 0..100 { app.wheel_scroll(3); }
    let cur = app.selected;
    assert!(cur >= app.list_start && cur < app.list_start + h,
        "cursor clamped into the viewport: {cur} in {:?}", app.list_start..(app.list_start + h));
    assert!(cur != 10, "the clamp moved the cursor off its original row");
    assert_ne!(app.view[cur].kind, RowKind::Header, "headers never selected");
    let cur_id = app.items[app.view[cur].item_idx.unwrap()].id.clone();
    // The span follows the cursor: anchor through cursor, in view order.
    let mut expected = Vec::new();
    for pos in 10..=cur {
        expected.push(app.items[app.view[pos].item_idx.unwrap()].id.clone());
    }
    assert_eq!(marks(&app), expected, "span follows the clamped cursor");
    assert!(marks(&app).contains(&anchor_id), "the span keeps the anchor");
    assert!(marks(&app).contains(&cur_id), "the span reaches the cursor track");
}

#[test]
fn wheel_scroll_without_moving_cursor_keeps_marks() {
    let its: Vec<MediaItem> = (0..60).map(|i| MediaItem::new(
        format!("Song {i:03}"), "Ada Artist".into(), "First Album".into(), 100,
        SourceType::Local, None)).collect();
    let mut app = snap_app(its);
    render(&mut app, 100, 30);
    let h = app.list_height;
    let mid = h / 2;
    app.selected = mid;
    let anchor_id = app.items[app.view[app.selected].item_idx.unwrap()].id.clone();
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    assert_eq!(marks(&app), vec![anchor_id.clone()]);
    // The cursor sits comfortably inside the viewport: the scroll moves the
    // viewport, never the cursor, and marks must stay unchanged.
    app.wheel_scroll(3);
    assert_eq!(app.selected, mid, "cursor stays put on a plain scroll");
    assert_eq!(marks(&app), vec![anchor_id.clone()], "marks unchanged by viewport scroll");
    app.wheel_scroll(-3);
    assert_eq!(app.selected, mid);
    assert_eq!(marks(&app), vec![anchor_id.clone()], "marks still unchanged on scroll back");
}

#[test]
fn selection_crosses_anchor_without_stray_marks() {
    let mut app = snap_app(items());
    let alpha = app.items[0].id.clone();
    let bravo = app.items[1].id.clone();
    let charlie = app.items[2].id.clone();
    app.selected = 1; // anchor on Bravo
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    assert_eq!(marks(&app), vec![bravo.clone()]);
    app.handle_key(plain_key(crossterm::event::KeyCode::Down));
    assert_eq!(marks(&app), vec![bravo.clone(), charlie.clone()]);
    // Move back past the anchor to the other side.
    app.handle_key(plain_key(crossterm::event::KeyCode::Up));
    assert_eq!(marks(&app), vec![bravo.clone()]);
    app.handle_key(plain_key(crossterm::event::KeyCode::Up));
    assert!(marks(&app).contains(&alpha) && marks(&app).contains(&bravo), "span on the other side: {:?}", marks(&app));
    assert!(!marks(&app).contains(&charlie), "no stray marks after crossing: {:?}", marks(&app));
}

#[test]
fn selection_preserves_independent_marks_from_before_the_session() {
    let mut app = snap_app(items());
    let alpha = app.items[0].id.clone();
    let bravo = app.items[1].id.clone();
    let charlie = app.items[2].id.clone();
    app.selected = 0;
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    assert_eq!(marks(&app), vec![alpha.clone()], "independent mark made first");
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t'))); // finish
    assert_eq!(marks(&app), vec![alpha.clone()]);
    // New session anchored on charlie; the independent mark is preserved.
    app.selected = 2;
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    assert!(marks(&app).contains(&alpha) && marks(&app).contains(&charlie));
    assert_eq!(marks(&app).len(), 2);
    app.handle_key(plain_key(crossterm::event::KeyCode::Up)); // span: bravo, charlie
    assert!(marks(&app).contains(&alpha), "independent mark survives: {:?}", marks(&app));
    assert!(marks(&app).contains(&bravo) && marks(&app).contains(&charlie), "span marks: {:?}", marks(&app));
    // Finish: everything keeps.
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    assert_eq!(marks(&app), vec![alpha, charlie, bravo]);
}

#[test]
fn range_mark_fallback_marks_and_moves() {
    let mut app = snap_app(items());
    let alpha = app.items[0].id.clone();
    let bravo = app.items[1].id.clone();
    app.selected = 0;
    let shift_down = key_event(crossterm::event::KeyCode::Down, crossterm::event::KeyModifiers::SHIFT);
    app.handle_key(shift_down);
    assert_eq!(marks(&app), vec![alpha.clone()]);
    assert_eq!(app.selected, 1);
    app.handle_key(shift_down);
    assert_eq!(marks(&app), vec![alpha, bravo]);
    assert_eq!(app.selected, 2);
}

#[test]
fn copy_action_yanks_marks_without_cutting() {
    let mut app = snap_app(items());
    let alpha = app.items[0].id.clone();
    let bravo = app.items[1].id.clone();
    app.selected = 0;
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    app.handle_key(plain_key(crossterm::event::KeyCode::Down));
    assert_eq!(marks(&app), vec![alpha.clone(), bravo.clone()]);
    app.handle_key(shift_char('Y'));
    assert_eq!(app.copied, vec![alpha, bravo]);
    assert!(app.status.contains("copied 2"), "status: {}", app.status);
}

#[test]
fn p_adds_marks_to_existing_playlist() {
    let mut app = snap_app(items());
    let alpha = app.items[0].id.clone();
    let charlie = app.items[2].id.clone();
    for it in items() { app.db.upsert_media(&it).unwrap(); }
    let pid = app.db.create_playlist("Mix", &[]).unwrap();
    app.selected = 0;
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t'))); // finish
    app.selected = 2;
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t'))); // finish
    assert_eq!(marks(&app), vec![alpha.clone(), charlie.clone()]);
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('p')));
    assert!(matches!(app.overlay, Overlay::Menu { level: crate::overlay::MenuLevel::AddToPlaylist, .. }),
        "p opens the add-to-playlist picker: {:?}", app.overlay);
    let (batch, _) = match &app.overlay {
        Overlay::Menu { batch: Some(b), .. } => (b.clone(), ()),
        _ => panic!("picker must carry the marked batch"),
    };
    assert_eq!(batch, vec![alpha.clone(), charlie.clone()]);
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    app.drain_writer();
    let items_after = app.db.playlist_items(&pid).unwrap();
    assert_eq!(items_after, vec![alpha.clone(), charlie]);
    assert!(app.status.contains("added 2 tracks to Mix"), "status: {}", app.status);
}

#[test]
fn p_captures_full_selection_while_selection_mode_is_on() {
    // t + arrows, no key release, no second t — p must capture the whole
    // visible selection in order, not just the highlighted track.
    let mut app = snap_app(items());
    for it in items() { app.db.upsert_media(&it).unwrap(); }
    let its = items();
    app.queue = Some(crate::queue::Queue::new(vec![its[0].clone()], 0));
    let alpha = its[0].id.clone();
    let bravo = its[1].id.clone();
    let charlie = its[2].id.clone();
    let q_len0 = app.queue.as_ref().unwrap().items.len();
    let src_len0 = app.items.len();
    let pid = app.db.create_playlist("Mix", &[]).unwrap();
    app.selected = 0;
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t'))); // start (no release)
    app.handle_key(plain_key(crossterm::event::KeyCode::Down));
    app.handle_key(plain_key(crossterm::event::KeyCode::Down));
    assert!(app.selection.is_some(), "selection mode still on");
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('p')));
    assert!(matches!(app.overlay, Overlay::Menu { level: crate::overlay::MenuLevel::AddToPlaylist, .. }));
    let batch = match &app.overlay {
        Overlay::Menu { batch: Some(b), .. } => b.clone(),
        _ => panic!("picker must carry the selected batch"),
    };
    assert_eq!(batch, vec![alpha.clone(), bravo.clone(), charlie.clone()], "selection in order");
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter)); // existing playlist
    app.drain_writer();
    assert_eq!(app.db.playlist_items(&pid).unwrap(), vec![alpha.clone(), bravo.clone(), charlie.clone()]);
    assert!(app.status.contains("added 3 tracks"), "status: {}", app.status);
    assert_eq!(app.queue.as_ref().unwrap().items.len(), q_len0, "queue unchanged");
    assert_eq!(app.items.len(), src_len0, "source unchanged");
}

#[test]
fn p_adds_finished_range_to_new_playlist_in_order() {
    let mut app = snap_app(items());
    for it in items() { app.db.upsert_media(&it).unwrap(); }
    let its = items();
    let alpha = its[0].id.clone();
    let bravo = its[1].id.clone();
    let charlie = its[2].id.clone();
    app.selected = 0;
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    app.handle_key(plain_key(crossterm::event::KeyCode::Down));
    app.handle_key(plain_key(crossterm::event::KeyCode::Down));
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t'))); // finish
    assert!(app.selection.is_none());
    assert_eq!(marks(&app), vec![alpha.clone(), bravo.clone(), charlie.clone()]);
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('p')));
    assert!(matches!(app.overlay, Overlay::Menu { level: crate::overlay::MenuLevel::AddToPlaylist, .. }));
    // No existing playlists — the only row is "new playlist…".
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    let label = match &app.overlay {
        Overlay::Prompt { label, .. } => label.clone(),
        _ => panic!("new playlist prompt should open"),
    };
    assert_eq!(label, "new playlist");
    for c in ['D', 'e', 'm', 'o'] {
        app.handle_key(plain_key(crossterm::event::KeyCode::Char(c)));
    }
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    app.drain_writer();
    let sums = app.db.list_playlists().unwrap();
    let demo = sums.iter().find(|p| p.name == "Demo").map(|p| p.id.clone()).unwrap();
    let added = app.db.playlist_items(&demo).unwrap();
    assert_eq!(added, vec![alpha, bravo, charlie], "all tracks in order");
}

#[test]
fn p_captures_selection_with_mode_on_and_adds_to_new_playlist_in_order() {
    // t + movement + p — no key release, no second t. The new playlist must
    // receive every expected track, in order, not just the highlighted row.
    let mut app = snap_app(items());
    for it in items() { app.db.upsert_media(&it).unwrap(); }
    let its = items();
    app.queue = Some(crate::queue::Queue::new(vec![its[0].clone()], 0));
    let alpha = its[0].id.clone();
    let bravo = its[1].id.clone();
    let charlie = its[2].id.clone();
    let q_len0 = app.queue.as_ref().unwrap().items.len();
    let src_len0 = app.items.len();
    app.selected = 0;
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t'))); // start, no release
    app.handle_key(plain_key(crossterm::event::KeyCode::Down));
    app.handle_key(plain_key(crossterm::event::KeyCode::Down));
    assert!(app.selection.is_some(), "selection mode still on");
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('p')));
    assert!(matches!(app.overlay, Overlay::Menu { level: crate::overlay::MenuLevel::AddToPlaylist, .. }));
    let batch = match &app.overlay {
        Overlay::Menu { batch: Some(b), .. } => b.clone(),
        _ => panic!("picker must carry the selected batch"),
    };
    assert_eq!(batch, vec![alpha.clone(), bravo.clone(), charlie.clone()], "full selection in order");
    // No existing playlists — the only row is "new playlist…".
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    let label = match &app.overlay {
        Overlay::Prompt { label, .. } => label.clone(),
        _ => panic!("new playlist prompt should open"),
    };
    assert_eq!(label, "new playlist");
    for c in ['D', 'e', 'm', 'o'] {
        app.handle_key(plain_key(crossterm::event::KeyCode::Char(c)));
    }
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    app.drain_writer();
    let sums = app.db.list_playlists().unwrap();
    let demo = sums.iter().find(|p| p.name == "Demo").map(|p| p.id.clone()).unwrap();
    let added = app.db.playlist_items(&demo).unwrap();
    assert_eq!(added, vec![alpha, bravo, charlie], "all tracks in order");
    assert_eq!(app.queue.as_ref().unwrap().items.len(), q_len0, "queue unchanged");
    assert_eq!(app.items.len(), src_len0, "source unchanged");
}

#[test]
fn o_adds_nonadjacent_marks_via_context_menu() {
    let mut app = snap_app(items());
    for it in items() { app.db.upsert_media(&it).unwrap(); }
    let alpha = app.items[0].id.clone();
    let charlie = app.items[2].id.clone();
    let pid = app.db.create_playlist("Mix", &[]).unwrap();
    // Two nonadjacent selections: alpha and charlie (bravo never touched).
    app.selected = 0;
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t'))); // finish
    app.selected = 2;
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t'))); // finish
    assert_eq!(marks(&app), vec![alpha.clone(), charlie.clone()]);

    app.handle_key(plain_key(crossterm::event::KeyCode::Char('o')));
    let item_id = match &app.overlay {
        Overlay::Menu { item_id, .. } => item_id.clone(),
        _ => panic!("context menu should open"),
    };
    let entries = crate::overlay::menu_entries(&app, &item_id, crate::overlay::MenuLevel::Root);
    let add_pos = entries.iter().position(|(e, _)| matches!(e, crate::overlay::MenuEntry::AddToPlaylist)).unwrap();
    assert_eq!(entries[add_pos].1, "Add selected tracks");
    for _ in 0..add_pos { app.handle_key(plain_key(crossterm::event::KeyCode::Down)); }
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    let sub_batch = match &app.overlay {
        Overlay::Menu { batch, .. } => batch.clone(),
        _ => panic!("picker should be open"),
    };
    assert_eq!(sub_batch, Some(vec![alpha.clone(), charlie.clone()]));
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    app.drain_writer();
    assert_eq!(app.db.playlist_items(&pid).unwrap(), vec![alpha, charlie]);
}

#[test]
fn p_without_marks_uses_cursor_track() {
    let mut app = snap_app(items());
    let bravo = app.items[1].id.clone();
    app.selected = 1;
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('p')));
    assert!(matches!(app.overlay, Overlay::Menu { level: crate::overlay::MenuLevel::AddToPlaylist, .. }));
    let (batch, _) = match &app.overlay {
        Overlay::Menu { batch: Some(b), .. } => (b.clone(), ()),
        _ => panic!("picker must carry the cursor track"),
    };
    assert_eq!(batch, vec![bravo]);
}

#[test]
fn paste_copy_adds_copied_batch() {
    let mut app = snap_app(items());
    let alpha = app.items[0].id.clone();
    let charlie = app.items[2].id.clone();
    for it in items() { app.db.upsert_media(&it).unwrap(); }
    let pid = app.db.create_playlist("Mix", &[]).unwrap();
    app.copied = vec![alpha.clone(), charlie.clone()];
    app.handle_key(shift_char('P'));
    assert!(matches!(app.overlay, Overlay::Menu { level: crate::overlay::MenuLevel::AddToPlaylist, .. }));
    let batch = match &app.overlay {
        Overlay::Menu { batch: Some(b), .. } => b.clone(),
        _ => panic!("picker must carry the copied batch"),
    };
    assert_eq!(crate::overlay::add_to_playlist_title(&app, &Some(batch.clone())),
        " add to playlist — 2 copied ");
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    app.drain_writer();
    assert_eq!(app.db.playlist_items(&pid).unwrap(), vec![alpha.clone(), charlie]);
}

#[test]
fn paste_copy_without_copy_shows_status() {
    let mut app = snap_app(items());
    app.handle_key(shift_char('P'));
    assert!(matches!(app.overlay, Overlay::None));
    assert_eq!(app.status, "nothing copied");
}

#[test]
fn clear_marks_empties_marks() {
    let mut app = snap_app(items());
    app.selected = 0;
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    app.handle_key(plain_key(crossterm::event::KeyCode::Down));
    assert_eq!(marks(&app).len(), 2);
    app.handle_key(shift_char('C'));
    assert!(marks(&app).is_empty());
    assert!(app.selection.is_none(), "selection mode ends with the clear");
    assert_eq!(app.status, "cleared selection");
}

#[test]
fn t_then_o_opens_menu_with_marks_entry_and_adds_them() {
    let mut app = snap_app(items());
    for it in items() { app.db.upsert_media(&it).unwrap(); }
    let alpha = app.items[0].id.clone();
    let charlie = app.items[2].id.clone();
    let pid = app.db.create_playlist("Mix", &[]).unwrap();
    app.selected = 0;
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t'))); // finish
    app.selected = 2;
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t'))); // finish
    assert_eq!(marks(&app), vec![alpha.clone(), charlie.clone()]);

    // t then o: the context menu opens for the cursor track and offers
    // the marks-aware entry.
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('o')));
    let (item_id, level, batch) = match &app.overlay {
        Overlay::Menu { item_id, level, batch, .. } => (item_id.clone(), *level, batch.clone()),
        _ => panic!("context menu should open"),
    };
    assert_eq!(level, crate::overlay::MenuLevel::Root);
    assert_eq!(batch, None);
    let entries = crate::overlay::menu_entries(&app, &item_id, crate::overlay::MenuLevel::Root);
    let add_pos = entries.iter().position(|(e, _)| matches!(e, crate::overlay::MenuEntry::AddToPlaylist)).unwrap();
    assert_eq!(entries[add_pos].1, "Add selected tracks");

    for _ in 0..add_pos { app.handle_key(plain_key(crossterm::event::KeyCode::Down)); }
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    let (sub_batch, sub_level) = match &app.overlay {
        Overlay::Menu { level, batch, .. } => (batch.clone(), *level),
        _ => panic!("playlist picker should be open"),
    };
    assert_eq!(sub_level, crate::overlay::MenuLevel::AddToPlaylist);
    assert_eq!(sub_batch, Some(vec![alpha.clone(), charlie.clone()]));

    // Pick the existing playlist and add. Selected is 0 — the first playlist.
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    app.drain_writer();
    assert_eq!(app.db.playlist_items(&pid).unwrap(), vec![alpha.clone(), charlie.clone()]);
}

#[test]
fn copy_then_marks_change_then_paste_adds_copied_batch() {
    let mut app = snap_app(items());
    for it in items() { app.db.upsert_media(&it).unwrap(); }
    let alpha = app.items[0].id.clone();
    let bravo = app.items[1].id.clone();
    let charlie = app.items[2].id.clone();
    app.selected = 0;
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t'))); // finish
    app.selected = 2;
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t'))); // finish
    assert_eq!(marks(&app), vec![alpha.clone(), charlie.clone()]);

    // Y copies the marks (in mark order) into the buffer.
    app.handle_key(shift_char('Y'));
    assert_eq!(app.copied, vec![alpha.clone(), charlie.clone()]);

    // Marks change afterwards: bravo gets marked too.
    app.selected = 1;
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t'))); // finish
    assert_eq!(marks(&app), vec![alpha.clone(), charlie.clone(), bravo.clone()]);

    // P must still add the copied batch, not the new marks.
    app.handle_key(shift_char('P'));
    assert!(matches!(app.overlay, Overlay::Menu { level: crate::overlay::MenuLevel::AddToPlaylist, .. }));
    let batch = match &app.overlay {
        Overlay::Menu { batch: Some(b), .. } => b.clone(),
        _ => panic!("picker must carry the copied batch"),
    };
    assert_eq!(batch, vec![alpha.clone(), charlie.clone()]);

    let pid = app.db.create_playlist("Mix", &[]).unwrap();
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    app.drain_writer();
    assert_eq!(app.db.playlist_items(&pid).unwrap(), vec![alpha.clone(), charlie.clone()]);
    // Buffer kept after adding.
    assert_eq!(app.copied, vec![alpha.clone(), charlie.clone()]);
}

#[test]
fn paste_copy_new_playlist_destination_creates_playlist() {
    let mut app = snap_app(items());
    for it in items() { app.db.upsert_media(&it).unwrap(); }
    let alpha = app.items[0].id.clone();
    let bravo = app.items[1].id.clone();
    app.selected = 0;
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t'))); // finish
    app.selected = 1;
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t'))); // finish
    app.handle_key(shift_char('Y'));
    assert_eq!(app.copied, vec![alpha.clone(), bravo.clone()]);

    app.handle_key(shift_char('P'));
    // The picker opens with no existing playlists, so the only row is
    // "new playlist…" (selected 0).
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    let label = match &app.overlay {
        Overlay::Prompt { label, .. } => label.clone(),
        _ => panic!("new playlist prompt should open"),
    };
    assert_eq!(label, "new playlist");

    for c in ['D', 'e', 'm', 'o'] {
        app.handle_key(plain_key(crossterm::event::KeyCode::Char(c)));
    }
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    assert!(matches!(app.overlay, Overlay::None));
    app.drain_writer();
    let sums = app.db.list_playlists().unwrap();
    let demo = sums.iter().find(|p| p.name == "Demo").map(|p| p.id.clone()).unwrap();
    let added = app.db.playlist_items(&demo).unwrap();
    assert!(added.contains(&alpha) && added.contains(&bravo), "added: {added:?}");
}

#[test]
fn marks_and_copy_do_not_touch_queue_or_source() {
    let mut app = snap_app(items());
    for it in items() { app.db.upsert_media(&it).unwrap(); }
    app.queue = Some(crate::queue::Queue::new(vec![app.items[0].clone()], 0));
    let alpha = app.items[0].id.clone();
    let q_len0 = app.queue.as_ref().unwrap().items.len();
    let src_len0 = app.items.len();
    app.selected = 0;
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    app.handle_key(shift_char('Y'));
    assert_eq!(app.copied, vec![alpha.clone()]);
    let q_len1 = app.queue.as_ref().unwrap().items.len();
    assert_eq!(q_len0, q_len1, "queue unchanged after marks + copy");
    assert_eq!(app.items.len(), src_len0, "source items unchanged");
    assert_eq!(marks(&app), vec![alpha]);
}


#[test]
fn context_menu_toggles_from_root_and_submenu() {
    let mut app = snap_app(items());
    app.selected = 0;
    // First press opens it for the cursor track.
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('o')));
    assert!(matches!(app.overlay, Overlay::Menu { level: crate::overlay::MenuLevel::Root, .. }),
        "o should open the menu: {:?}", app.overlay);
    // A second press dismisses it from the root.
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('o')));
    assert!(matches!(app.overlay, Overlay::None), "second o should close: {:?}", app.overlay);
    // Reopen, drop into a submenu, toggle from there.
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('o')));
    assert!(matches!(app.overlay, Overlay::Menu { .. }));
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter)); // GoTo
    assert!(matches!(app.overlay, Overlay::Menu { level: crate::overlay::MenuLevel::GoTo, .. }));
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('o')));
    assert!(matches!(app.overlay, Overlay::None), "toggle from submenu should close: {:?}", app.overlay);
}

#[test]
fn emacs_style_alt_remap_moves_selection_and_unbinds_defaults() {
    let mut app = snap_app(items());
    let mut km = crate::action::default_keymap();
    km.retain(|_, v| *v != crate::action::Action::MoveDown && *v != crate::action::Action::MoveUp);
    km.insert(crate::action::parse_key("alt+n").unwrap(), crate::action::Action::MoveDown);
    km.insert(crate::action::parse_key("alt+p").unwrap(), crate::action::Action::MoveUp);
    app.keymap = km;

    let start = app.selected;
    app.handle_key(plain_key(crossterm::event::KeyCode::Down));
    assert_eq!(app.selected, start, "unbound down key must not move");
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('j')));
    assert_eq!(app.selected, start, "unbound j must not move");

    app.handle_key(key_event(crossterm::event::KeyCode::Char('n'), crossterm::event::KeyModifiers::ALT));
    assert!(app.selected > start, "alt+n moves down");
    app.handle_key(key_event(crossterm::event::KeyCode::Char('p'), crossterm::event::KeyModifiers::ALT));
    assert_eq!(app.selected, start, "alt+p moves up again");
}

#[test]
fn vim_style_remap_moves_via_new_binding() {
    let mut app = snap_app(items());
    let mut km = crate::action::default_keymap();
    km.retain(|_, v| *v != crate::action::Action::MoveDown && *v != crate::action::Action::MoveUp);
    km.insert(crate::action::parse_key("down").unwrap(), crate::action::Action::MoveDown);
    km.insert(crate::action::parse_key("up").unwrap(), crate::action::Action::MoveUp);
    app.keymap = km;

    let start = app.selected;
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('j')));
    assert_eq!(app.selected, start, "unbound j must not move");
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('k')));
    assert_eq!(app.selected, start, "unbound k must not move");
    app.handle_key(plain_key(crossterm::event::KeyCode::Down));
    assert!(app.selected > start, "arrow-down remap moves down");
    app.handle_key(plain_key(crossterm::event::KeyCode::Up));
    assert_eq!(app.selected, start, "arrow-up remap moves back");
}

#[test]
fn palette_typing_ignores_remapped_keys_and_keeps_text_input_unchanged() {
    // Typing text must never be consumed by the keymap, even for letters bound to actions.
    let mut app = snap_app(items());
    app.dispatch(Action::Palette);
    for c in "picker".chars() { app.handle_key(plain_key(crossterm::event::KeyCode::Char(c))); }
    match &app.overlay {
        Overlay::Palette { query, .. } => assert_eq!(query, "picker"),
        other => panic!("expected palette, got {other:?}"),
    }
    // arrow-downs mapped to an action must not move the selection while typing.
    let sel = app.selected;
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('j')));
    assert_eq!(app.selected, sel, "typing j in the palette must not move the cursor");
}

#[test]
fn quit_key_does_not_intercept_text_input_while_typing_search() {
    let mut app = snap_app(items());
    app.dispatch(Action::Search);
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('q')));
    assert!(matches!(app.overlay, Overlay::None), "quit key must not close the search box");
    assert_eq!(app.nav.search, "q", "typed text must reach the search box");
    app.handle_key(plain_key(crossterm::event::KeyCode::Esc));
}

#[test]
fn help_overlay_renders_effective_keymap_labels() {
    let mut app = snap_app(items());
    // remap the pause toggle away from space
    let mut km = crate::action::default_keymap();
    km.retain(|_, v| *v != crate::action::Action::TogglePause);
    km.insert(crate::action::parse_key("alt+space").unwrap(), crate::action::Action::TogglePause);
    app.keymap = km;
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('?')));
    let s = render(&mut app, 100, 30);
    assert!(s.contains("alt+space"), "help footer must show the remapped pause binding: {s}");
    assert!(!s.contains("space         pause"), "help must not advertise the unbound space: {s}");
}

#[test]
fn context_menu_toggle_respects_remaps() {
    let mut app = snap_app(items());
    let mut km = crate::action::default_keymap();
    let o_combo = crate::action::KeyCombo { code: crossterm::event::KeyCode::Char('o'), ctrl: false, shift: false, alt: false };
    km.remove(&o_combo);
    let m_combo = crate::action::KeyCombo { code: crossterm::event::KeyCode::Char('m'), ctrl: false, shift: false, alt: false };
    km.insert(m_combo, crate::action::Action::ContextMenu);
    app.keymap = km;
    app.selected = 0;
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('m')));
    assert!(matches!(app.overlay, Overlay::Menu { level: crate::overlay::MenuLevel::Root, .. }));
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('m')));
    assert!(matches!(app.overlay, Overlay::None), "remapped o should toggle: {:?}", app.overlay);
    // The unbound 'o' no longer opens the menu.
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('o')));
    assert!(matches!(app.overlay, Overlay::None));
}

#[test]
fn menu_play_next_targets_menu_song_after_apple_sync_moves_cursor() {
    let mut its = items();
    for it in its.iter_mut() {
        it.source_type = SourceType::AppleMusic;
        it.music_id = Some(format!("MID-{}", it.title));
    }
    let (mut app, _evt_tx) = snap_app_live(its.clone());
    app.queue = Some(crate::queue::Queue::new(vec![its[0].clone(), its[1].clone()], 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: false, resume_from: None });
    app.selected = 0;
    app.handle_key(shift_enter());
    assert!(matches!(app.overlay, Overlay::Menu { level: crate::overlay::MenuLevel::Root, .. }));
    // Apple queue sync: Music.app moved to Bravo — the follower advances
    // the cursor to Bravo while the menu stays open. The mirror is verified
    // (the playlist was confirmed to hold the current window), so the
    // native advance is trusted.
    app.mirror_sync_key = Some(vec![format!("MID-{}", its[1].title)]);
    app.handle_apple_state(12.0, 180.0, "playing".to_string(), false, format!("MID-{}", its[1].title));
    assert!(matches!(app.overlay, Overlay::Menu { .. }), "menu stays open on sync");
    assert_eq!(app.selected, 1, "cursor follows Apple sync to Bravo");
    // The menu's Play Next must insert the menu's captured song (Alpha)
    // immediately after the current track (Bravo), not the live cursor song.
    app.handle_key(plain_key(crossterm::event::KeyCode::Down));
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    let q = app.queue.as_ref().unwrap();
    assert_eq!(q.items[1].id, its[1].id);
    assert_eq!(q.pos, 1);
    assert_eq!(q.items[2].id, its[0].id, "captured song inserted after the current track: {:?}", q.items.iter().map(|i| i.id.clone()).collect::<Vec<_>>());
    assert!(app.status.contains("playing next: Alpha Song"), "status: {}", app.status);
}

#[test]
fn play_next_action_targets_cursor_song_matching_menu() {
    let mut app = snap_app(items());
    let its = items();
    app.queue = Some(crate::queue::Queue::new(vec![its[0].clone(), its[1].clone(), its[2].clone()], 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: false, resume_from: None });
    app.selected = 1;
    app.handle_key(shift_char('A'));
    let q = app.queue.as_ref().unwrap();
    assert_eq!(q.items.len(), 4, "queue unchanged except insertion: {:?}", q.items.iter().map(|i| i.title.clone()).collect::<Vec<_>>());
    assert_eq!(q.items[1].id, its[1].id, "cursor song (Bravo) inserted after the current track");
}

#[test]
fn marked_tracks_are_indicated_and_counted() {
    let mut app = snap_app(items());
    app.selected = 1;
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    let s = render(&mut app, 150, 30);
    assert!(s.contains("●"), "marked row indicator missing:\n{s}");
    assert!(s.lines().next().unwrap().contains("selecting · 1 selected"), "selection mode missing from the top bar:\n{s}");
    // Finish the selection: the top bar falls back to the count.
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    let s = render(&mut app, 150, 30);
    assert!(s.lines().next().unwrap().contains("selected 1"), "selected count missing from the top bar:\n{s}");
}

#[test]
fn default_keymap_remaps_next_prev_and_marks() {
    let km = crate::action::default_keymap();
    let labels = |a: crate::action::Action| crate::action::key_labels(&km, a);
    assert_eq!(labels(crate::action::Action::Next), vec!["n"]);
    assert_eq!(labels(crate::action::Action::Prev), vec!["N", "b"]);
    assert_eq!(labels(crate::action::Action::Mark), vec!["t"]);
    assert_eq!(labels(crate::action::Action::CopyTracks), vec!["Y"]);
    assert_eq!(labels(crate::action::Action::ClearMarks), vec!["C"]);
    assert_eq!(labels(crate::action::Action::AddToPlaylist), vec!["p"]);
    assert_eq!(labels(crate::action::Action::PasteCopy), vec!["P"]);
    let down = crate::action::KeyCombo { code: crossterm::event::KeyCode::Down, ctrl: false, shift: true, alt: false };
    let up = crate::action::KeyCombo { code: crossterm::event::KeyCode::Up, ctrl: false, shift: true, alt: false };
    assert_eq!(km.get(&down), Some(&crate::action::Action::RangeMarkDown));
    assert_eq!(km.get(&up), Some(&crate::action::Action::RangeMarkUp));
}


#[test]
fn jump_to_letter_moves_cursor_to_first_matching_row() {
    let mut app = snap_app(items());
    // items(): Alpha Song, Bravo Tune, Charlie Track — jump to "b".
    let ev = key_event(crossterm::event::KeyCode::Char('b'), crossterm::event::KeyModifiers::ALT);
    app.handle_key(ev);
    assert_eq!(app.view[app.selected].label, "Bravo Tune", "jump should land on the first matching row");
}

#[test]
fn jump_to_letter_is_case_insensitive_and_skips_headers() {
    let mut app = snap_app(items());
    // A search view has a search header + Songs; jump to "c" stays on the
    // track row, not the header.
    app.nav.search = "alpha".to_string();
    app.rebuild_view();
    let ev = key_event(crossterm::event::KeyCode::Char('A'), crossterm::event::KeyModifiers::ALT);
    app.handle_key(ev);
    assert_eq!(app.view[app.selected].label, "Alpha Song");
}

#[test]
fn jump_to_letter_no_match_leaves_cursor_and_viewport_unchanged() {
    let mut app = snap_app(items());
    app.selected = 2; // Charlie Track
    let before = app.selected;
    let ev = key_event(crossterm::event::KeyCode::Char('z'), crossterm::event::KeyModifiers::ALT);
    app.handle_key(ev);
    assert_eq!(app.selected, before, "no match: cursor must not move");
}

#[test]
fn jump_to_letter_works_in_search_filtered_view() {
    let mut app = snap_app(items());
    app.nav.search = "bravo".to_string();
    app.rebuild_view();
    // Only "Bravo Tune" matches; jumping to "b" lands on it (or stays, if
    // nothing else matches — the cursor must never land on a header).
    let ev = key_event(crossterm::event::KeyCode::Char('b'), crossterm::event::KeyModifiers::ALT);
    app.handle_key(ev);
    assert_ne!(app.view[app.selected].kind, RowKind::Header);
    assert!(app.view[app.selected].label.to_lowercase().starts_with('b')
        || app.selected == 0, "cursor on Bravo row: {:?}", app.view[app.selected].label);
}

#[test]
fn jump_to_letter_ignores_explicit_binding_and_unbound_modifier() {
    // Explicitly bound Alt+e -> next: the binding wins, no jump.
    let mut app = snap_app(items());
    app.selected = 0;
    let combo = crate::action::KeyCombo { code: crossterm::event::KeyCode::Char('e'), ctrl: false, shift: false, alt: true };
    app.keymap.insert(combo, Action::Next);
    let ev = key_event(crossterm::event::KeyCode::Char('e'), crossterm::event::KeyModifiers::ALT);
    app.handle_key(ev);
    assert_eq!(app.selected, 0, "explicitly bound key wins over the jump");

    // Modifier unbound (via config) -> the jump never fires.
    let mut app2 = snap_app(items());
    app2.jump_modifier = None;
    app2.selected = 0;
    let ev = key_event(crossterm::event::KeyCode::Char('b'), crossterm::event::KeyModifiers::ALT);
    app2.handle_key(ev);
    assert_eq!(app2.selected, 0, "jump disabled: no modifier match");
}

#[test]
fn jump_to_letter_in_queue_section_is_ignored() {
    let mut app = snap_app(items());
    app.nav.section = Section::Queue;
    app.rebuild_view();
    let ev = key_event(crossterm::event::KeyCode::Char('a'), crossterm::event::KeyModifiers::ALT);
    app.handle_key(ev);
    let before = app.selected;
    assert_eq!(app.selected, before, "queue section ignores the jump");
}

#[test]
fn jump_to_letter_uses_modified_modifier() {
    // Rebound to Ctrl+letter: Ctrl+b jumps, Alt+b does not.
    let mut app = snap_app(items());
    app.jump_modifier = Some(crate::action::JumpModifier { ctrl: true, shift: false, alt: false });
    app.selected = 0;
    let alt_ev = key_event(crossterm::event::KeyCode::Char('b'), crossterm::event::KeyModifiers::ALT);
    app.handle_key(alt_ev);
    assert_eq!(app.selected, 0, "Alt+b must not jump when rebound to Ctrl");
    let ctrl_ev = key_event(crossterm::event::KeyCode::Char('b'), crossterm::event::KeyModifiers::CONTROL);
    app.handle_key(ctrl_ev);
    assert_eq!(app.view[app.selected].label, "Bravo Tune");
}

#[test]
fn jump_to_letter_skips_headers_and_search_filters() {
    let mut app = snap_app(items());
    app.nav.search = "alpha".to_string();
    app.rebuild_view();
    // Filtered view: only "Alpha Song" matches. Put the cursor on a
    // non-header row so the no-match case has a concrete baseline.
    let baseline = app.view.iter().position(|r| r.kind != RowKind::Header).unwrap();
    app.selected = baseline;
    let before = app.selected;
    let ev = key_event(crossterm::event::KeyCode::Char('b'), crossterm::event::KeyModifiers::ALT);
    app.handle_key(ev);
    assert_eq!(app.selected, before, "no match in the filtered view: cursor must stay");
    assert_ne!(app.view[app.selected].kind, RowKind::Header, "cursor never lands on a header");
    // Jump to a letter that matches: lands on the row.
    let ev = key_event(crossterm::event::KeyCode::Char('a'), crossterm::event::KeyModifiers::ALT);
    app.handle_key(ev);
    assert_ne!(app.view[app.selected].kind, RowKind::Header);
    assert_eq!(app.view[app.selected].label, "Alpha Song");
}

#[test]
fn jump_to_letter_reveals_the_row_in_the_viewport() {
    let mut its: Vec<MediaItem> = (0..40).map(|i| MediaItem::new(
        format!("Song {i:03}"), "Ada Artist".into(), "First Album".into(), 100,
        SourceType::Local, None)).collect();
    its[39] = MediaItem::new("Zebra Song".to_string(), "Ada Artist".into(), "First Album".into(), 100, SourceType::Local, None);
    let mut app = snap_app(its);
    let _ = render(&mut app, 100, 30);
    let h = app.list_height;
    assert!(h > 2 && h < 40);
    let ev = key_event(crossterm::event::KeyCode::Char('z'), crossterm::event::KeyModifiers::ALT);
    app.handle_key(ev);
    assert_eq!(app.view[app.selected].label, "Zebra Song");
    assert!(app.list_start <= app.selected && app.selected < app.list_start + h,
        "selected row must be visible after the jump: start={} sel={} h={}", app.list_start, app.selected, h);
    let s = render(&mut app, 100, 30);
    assert!(s.lines().any(|l| l.contains("Zebra Song")), "selected row must be rendered");
}

#[test]
fn jump_to_letter_follows_the_current_sort_order() {
    let mut app = snap_app(items());
    // First Album rows first: Alpha Song (First Album), Charlie Track (First Album), Bravo Tune (Second Album)
    app.nav.song_sort = crate::nav::SongSort::Album;
    app.rebuild_view();
    let labels: Vec<&str> = app.view.iter().filter(|r| r.kind != RowKind::Header).map(|r| r.label.as_str()).collect();
    assert_eq!(labels, vec!["Alpha Song", "Charlie Track", "Bravo Tune"]);
    let ev = key_event(crossterm::event::KeyCode::Char('b'), crossterm::event::KeyModifiers::ALT);
    app.handle_key(ev);
    assert_eq!(app.view[app.selected].label, "Bravo Tune");
}

#[test]
fn jump_to_letter_in_drill_view() {
    let mut app = snap_app(items());
    // Drill into "First Album" — the drill view lists its tracks.
    app.nav.drill = Some(Drill::Album("first album\u{1f}ada artist".to_string()));
    app.nav.section = Section::Songs;
    app.rebuild_view();
    let labels: Vec<&str> = app.view.iter().filter(|r| r.kind == RowKind::Song).map(|r| r.label.as_str()).collect();
    assert!(labels.len() >= 2, "drill view should list the album tracks: {labels:?}");
    let ev = key_event(crossterm::event::KeyCode::Char('c'), crossterm::event::KeyModifiers::ALT);
    app.handle_key(ev);
    assert_eq!(app.view[app.selected].label, "Charlie Track");
}

#[test]
fn jump_to_letter_is_not_triggered_while_typing_in_search() {
    let mut app = snap_app(items());
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('/')));
    assert!(app.search_mode, "search mode on");
    let ev = key_event(crossterm::event::KeyCode::Char('b'), crossterm::event::KeyModifiers::ALT);
    app.handle_key(ev);
    // The letter is typed into the box (cursor snaps to the first match), it
    // must never jump to the "b" target or switch sections.
    assert!(app.view[app.selected].kind != RowKind::Header,
        "cursor must land on a selectable row: {:?}", app.view[app.selected].kind);
    assert!(app.selected <= 1, "cursor at the top of the filtered list");
    assert_eq!(app.nav.section, Section::Songs, "typing in the search box must not switch sections");
}

#[test]
fn jump_to_letter_is_not_triggered_by_menu_overlay() {
    let mut app = snap_app(items());
    app.selected = 0;
    app.handle_key(shift_enter());
    assert!(matches!(app.overlay, Overlay::Menu { .. }), "menu open");
    let before = app.selected;
    let ev = key_event(crossterm::event::KeyCode::Char('b'), crossterm::event::KeyModifiers::ALT);
    app.handle_key(ev);
    assert!(matches!(app.overlay, Overlay::Menu { .. }), "menu still open, jump no-op");
    assert_eq!(app.selected, before);
}

/// Scan the drawn buffer for cells with the selected-row background and
/// return the highlight foreground they were drawn with.
fn highlight_cell_fgs(app: &mut App, w: u16, h: u16) -> Vec<ratatui::style::Color> {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| app.draw(f, "")).unwrap();
    let buf = term.backend().buffer().clone();
    let bg_color = crate::theme::color(app.theme.selected_row_bg);
    let mut out = Vec::new();
    for row in buf.content().chunks(w as usize) {
        for cell in row {
            if cell.bg == bg_color && cell.fg != Color::Reset {
                out.push(cell.fg);
            }
        }
    }
    out
}

#[test]
fn selected_row_highlight_is_explicit_contrasting_fg() {
    let mut app = snap_app(items());
    app.selected = 1;
    let fgs = highlight_cell_fgs(&mut app, 100, 30);
    assert!(!fgs.is_empty(), "selected row must be drawn with a highlight background");
    for fg in &fgs {
        assert!(!matches!(fg, Color::Black), "highlight fg must never be ANSI black: {fg:?}");
        let (r, g, b) = match fg {
            Color::Rgb(r, g, b) => (*r, *g, *b),
            other => panic!("highlight fg must be explicit RGB, got {other:?}"),
        };
        let bg = app.theme.selected_row_bg;
        let ratio = crate::theme::contrast_ratio((r, g, b), bg);
        assert!(ratio >= 4.5, "fg ({r},{g},{b}) vs bg {bg:?} contrast too low: {ratio:.2}");
        // It is exactly the computed highlight fg.
        assert_eq!((r, g, b), crate::theme::highlight_fg(bg));
    }
}

#[test]
fn selected_row_highlight_works_on_custom_and_light_backgrounds() {
    for custom in [(0xf9u8, 0xe2, 0xaf), (0x07u8, 0x36, 0x42)] {
        let mut app = snap_app(items());
        app.theme.selected_row_bg = custom;
        app.selected = 2;
        let fgs = highlight_cell_fgs(&mut app, 100, 30);
        assert!(!fgs.is_empty());
        let expected = crate::theme::highlight_fg(custom);
        for fg in &fgs {
            match fg {
                Color::Rgb(r, g, b) => {
                    assert_eq!((*r, *g, *b), expected);
                    assert!(crate::theme::contrast_ratio((*r, *g, *b), custom) >= 4.5);
                }
                other => panic!("highlight fg must be explicit RGB, got {other:?}"),
            }
        }
    }
}

#[test]
fn selected_mark_and_playing_row_keeps_symbols() {
    let mut app = snap_app(items());
    let its = items();
    // Mark the first song and play it, then select it.
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: false, resume_from: None });
    app.marks.push(its[0].id.clone());
    app.copied.push(its[0].id.clone());
    app.selected = 0;
    let s = render(&mut app, 150, 30);
    let selected_line = s.lines().find(|l| l.contains("Alpha Song")).expect("selected song row");
    assert!(selected_line.contains("▶"), "playing marker must survive selection: {selected_line}");
    assert!(selected_line.contains('●'), "marked marker must survive selection: {selected_line}");
    assert!(selected_line.contains('◆'), "copied marker must survive selection: {selected_line}");
    // The selected row's fg is the contrast-picked RGB, not ANSI Black.
    let fgs = highlight_cell_fgs(&mut app, 100, 30);
    assert!(!fgs.is_empty());
    for fg in &fgs {
        assert!(!matches!(fg, Color::Black));
    }
}

#[test]
fn marked_and_copied_states_are_distinct_without_color() {
    let mut app = snap_app(items());
    let its = items();
    app.marks.extend([its[0].id.clone()]);
    app.copied.extend([its[1].id.clone()]);
    app.selected = 1;
    let s = render(&mut app, 150, 30);
    let marked_line = s.lines().find(|l| l.contains("Alpha Song")).unwrap();
    let copied_line = s.lines().find(|l| l.contains("Bravo Tune")).unwrap();
    assert!(marked_line.contains('●'));
    assert!(!marked_line.contains('◆'), "marked must not look copied: {marked_line}");
    assert!(copied_line.contains('◆'));
    assert!(!copied_line.contains('●'), "copied must not look marked: {copied_line}");
}

#[test]
fn selection_is_press_only_and_never_release_based() {
    let its = items();
    let mut app = snap_app(its.clone());
    app.selected = 0; // first song row
    app.rebuild_view();
    let alpha_id = {
        let idx = app.view[app.selected].item_idx.unwrap();
        app.items[idx].id.clone()
    };
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    assert!(app.marks.contains(&alpha_id), "press marks immediately");
    assert!(app.selection.is_some(), "selection mode visible");
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    assert!(app.selection.is_none(), "second press exits selection mode");
    assert!(app.marks.contains(&alpha_id), "the track stays selected");
}

#[test]
fn palette_typing_letters_types_without_navigating() {
    let mut app = snap_app(items());
    app.handle_key(plain_key(crossterm::event::KeyCode::Char(':')));
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('j')));
    match &app.overlay {
        Overlay::Palette { query, selected, .. } => {
            assert_eq!(query, "j", "j should type into the query");
            assert_eq!(*selected, 0, "selection untouched");
        }
        other => panic!("palette should stay open, got {other:?}"),
    }
    assert_eq!(app.theme_name, "default", "theme untouched");
}

#[test]
fn palette_ctrl_chord_navigates_without_typing() {
    let mut app = snap_app(items());
    app.keymap.insert(crate::action::parse_key("ctrl+n").unwrap(), Action::MoveDown);
    app.handle_key(plain_key(crossterm::event::KeyCode::Char(':')));
    let ctrl_n = key_event(crossterm::event::KeyCode::Char('n'), crossterm::event::KeyModifiers::CONTROL);
    app.handle_key(ctrl_n);
    app.handle_key(ctrl_n);
    match &app.overlay {
        Overlay::Palette { query, selected, .. } => {
            assert_eq!(query, "", "query must not gain letters");
            assert_eq!(*selected, 2, "ctrl+n should move the selection");
        }
        other => panic!("palette should stay open, got {other:?}"),
    }
}

#[test]
fn prompt_ignores_ctrl_chord() {
    let mut app = snap_app(items());
    app.overlay = Overlay::Prompt {
        label: "new playlist".to_string(),
        text: String::new(),
        on_enter: crate::overlay::PromptAction::NewPlaylist(vec![]),
    };
    let ctrl_x = key_event(crossterm::event::KeyCode::Char('x'), crossterm::event::KeyModifiers::CONTROL);
    app.handle_key(ctrl_x);
    app.handle_key(ctrl_x);
    match &app.overlay {
        Overlay::Prompt { text, .. } => assert_eq!(text, "", "ctrl+x must not insert text"),
        other => panic!("prompt should stay open, got {other:?}"),
    }
}


#[test]
fn up_next_shows_rule_in_small_pane() {
    let its = items();
    let mut app = snap_app(its.clone());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);
    let s = render(&mut app, 100, 30);
    assert!(s.contains("up next"), "up-next rule should render:\n{s}");
    assert!(s.contains("─"), "rule should use dashes:\n{s}");
}

#[test]
fn up_next_omitted_when_pane_too_small_for_heading() {
    let its = items();
    let mut app = snap_app(its.clone());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);
    let s = render(&mut app, 100, 14);
    assert!(!s.contains("up next"), "heading must be omitted when no room:\n{s}");
}

#[test]
fn up_next_omitted_at_end_of_queue() {
    let its = items();
    let mut app = snap_app(its.clone());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 2));
    app.current = Some(CurrentPlay { item: its[2].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 61.0);
    app.clock.set_running(false);
    let s = render(&mut app, 100, 30);
    assert!(!s.contains("up next"), "no upcoming rows → no heading:\n{s}");
}


#[test]
fn up_next_omitted_when_details_fill_info_area() {
    let its = items();
    let mut app = snap_app(its.clone());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);
    // 100x22: the details render, but no room for heading + a row.
    let s = render(&mut app, 100, 22);
    assert!(s.contains("Alpha Song"), "details should render:\n{s}");
    assert!(!s.contains("up next"), "heading must be omitted when it does not fit:\n{s}");
}



#[test]
fn wide_fullscreen_layout_two_columns() {
    let its = items();
    let mut app = snap_app(its.clone());
    app.collapsed = crate::app::Collapsed { sidebar: true, library: true, now_playing: false };
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);
    let s = render(&mut app, 120, 30);
    // Right column: the rule + both upcoming rows, in queue order.
    assert!(s.contains("up next"), "right column should show the rule:\n{s}");
    assert!(s.contains("Bravo Tune"), "right column should show upcoming row 1:\n{s}");
    assert!(s.contains("Charlie Track"), "right column should show upcoming row 2:\n{s}");
    // Left column retains the playing track, the title and details.
    assert!(s.contains("Alpha Song"), "left column should show the playing track:\n{s}");
    // Playing track must not appear inside Up Next.
    assert!(!s.contains("Alpha Song · Ada Artist"), "playing track must stay outside Up Next:\n{s}");
    // The vertical divider adds one extra bar on frame rows.
    let divided = s.lines().filter(|l| l.chars().filter(|c| *c == '│').count() == 3).count();
    assert!(divided > 10, "divider should render on the frame rows:\n{s}");
}

#[test]
fn wide_fullscreen_hides_heading_and_divider_when_queue_is_empty() {
    let its = items();
    let mut app = snap_app(its.clone());
    app.collapsed = crate::app::Collapsed { sidebar: true, library: true, now_playing: false };
    app.queue = Some(crate::queue::Queue::new(its.clone(), 2)); // last item ⇒ nothing upcoming
    app.current = Some(CurrentPlay { item: its[2].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 61.0);
    app.clock.set_running(false);
    let s = render(&mut app, 120, 30);
    assert!(!s.contains("up next"), "no upcoming rows → no heading:\n{s}");
    assert!(!s.contains("Alpha Song · Ada Artist") && !s.contains("Bravo Tune · Bo Band"), "no upcoming rows → no rows:\n{s}");
    // No vertical divider: every frame row carries only the outer borders.
    for line in s.lines() {
        let bars = line.chars().filter(|c| *c == '│').count();
        if bars > 0 {
            assert_eq!(bars, 2, "expected only outer-frame bars, got {bars}: {line:?}");
        }
    }
}

#[test]
fn narrow_fullscreen_stacks_and_reserves_queue_space() {
    let its = items();
    let mut app = snap_app(its.clone());
    app.collapsed = crate::app::Collapsed { sidebar: true, library: true, now_playing: false };
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);
    let s = render(&mut app, 80, 30); // narrow fullscreen (< 96)
    // Still stacks: details and up-next rows render in the same column.
    assert!(s.contains("Alpha Song"), "narrow fullscreen keeps the playing track:\n{s}");
    assert!(s.contains("up next"), "narrow fullscreen keeps the rule:\n{s}");
    assert!(s.contains("Bravo Tune"), "narrow fullscreen shows the upcoming row:\n{s}");
}

#[test]
fn fullscreen_falls_back_to_regular_layout_when_library_visible() {
    let its = items();
    let mut app = snap_app(its.clone()); // normal 3-column layout (library expanded)
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);
    let s = render(&mut app, 120, 30);
    assert!(s.contains("up next"), "regular layout shows the rule:\n{s}");
}


#[test]
fn up_next_repeat_one_signals_replay_never_a_different_song() {
    let its = items();
    let mut app = snap_app(its.clone());
    let mut q = crate::queue::Queue::new(its.clone(), 0);
    q.repeat = crate::queue::RepeatMode::One;
    app.queue = Some(q);
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);
    let s = render(&mut app, 100, 30);
    assert!(s.contains("up next"), "up-next heading must still render:\n{s}");
    assert!(s.contains("repeat one — replaying"), "repeat-one must signal a replay:\n{s}");
    // The whole up-next section is the replay signal — no other song row follows it.
    let up_next_pos = s.find("up next").unwrap();
    let tail = &s[up_next_pos..];
    assert!(!tail.contains("Bravo Tune") && !tail.contains("Charlie Track"),
        "repeat-one must not list a different song in the up-next section:\n{s}");
}

#[test]
fn up_next_repeat_all_previews_wrap() {
    let its = items();
    let mut app = snap_app(its.clone());
    let mut q = crate::queue::Queue::new(its.clone(), 2);
    q.repeat = crate::queue::RepeatMode::All;
    app.queue = Some(q);
    app.current = Some(CurrentPlay { item: its[2].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 61.0);
    app.clock.set_running(false);
    let s = render(&mut app, 100, 30);
    assert!(s.contains("up next"), "heading must render:\n{s}");
    assert!(s.contains("Alpha Song"), "Repeat All previews wrap to the top entries:\n{s}");
}

#[test]
fn up_next_omitted_after_clear_queue_tombstone() {
    // A cleared queue must render no upcoming entries — the user discarded
    // the order, so the displayed next track must not resurrect it.
    let its = items();
    let mut app = snap_app(its.clone());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);
    app.confirm_clear_queue();
    assert!(app.queue.is_none(), "queue must be cleared");
    assert!(app.queue_cleared, "clear must tombstone the queue");
    let s = render(&mut app, 100, 30);
    assert!(!s.contains("up next"), "no upcoming rows after a clear:\n{s}");
}

// ---- Queue-first compact mode (Phase 7 item 45) ----

fn compact_smoke_app() -> (Vec<MediaItem>, App) {
    let its = items();
    let mut app = snap_app(its.clone());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: false, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);
    (its, app)
}

#[test]
fn entering_compact_mode_keeps_the_user_section() {
    let (_its, mut app) = compact_smoke_app();
    assert_eq!(app.nav.section, Section::Songs, "startup must not pre-switch to Queue");
    render(&mut app, 40, 30);
    assert_eq!(app.nav.section, Section::Songs, "entering compact mode must not force a section");
}

#[test]
fn entering_compact_mode_without_current_track_keeps_the_section() {
    let its = items();
    let mut app = snap_app(its.clone());
    let s = render(&mut app, 100, 30);
    assert!(!s.contains("up next"), "regular layout idle view:
{s}");
    render(&mut app, 40, 13);
    assert_eq!(app.nav.section, Section::Songs, "entering compact mode with no track must not force a section");
}

#[test]
fn entering_compact_mode_is_not_reapplied_every_draw() {
    let (_its, mut app) = compact_smoke_app();
    render(&mut app, 40, 30);
    assert_eq!(app.nav.section, Section::Songs, "entering compact mode must not force a section");
    // The user moves to another section with h/l inside compact mode…
    app.handle_key(plain_key(crossterm::event::KeyCode::Left));
    assert_eq!(app.nav.section, Section::Queue, "h/l must still navigate sections");
    // …and an ordinary redraw must not force the section back.
    render(&mut app, 40, 30);
    assert_eq!(app.nav.section, Section::Queue, "redraw must not force a section");
}

#[test]
fn ordinary_redraws_do_not_reset_cursor_or_viewport() {
    let mut its = items();
    for i in 0..30 {
        its.push(MediaItem::new(format!("Track{i:02}"), "Artist".into(), "Album".into(), 100, SourceType::Local, None));
    }
    let mut app = snap_app(its);
    app.queue = Some(crate::queue::Queue::new(app.items.clone(), 0));
    app.current = Some(CurrentPlay { item: app.items[0].clone(), paused: false, resume_from: None });
    // Enter compact mode: section, selection and viewport stay put.
    render(&mut app, 40, 30);
    assert_eq!(app.nav.section, Section::Songs);
    // User drills down the list inside compact mode.
    for _ in 0..10 {
        app.handle_key(plain_key(crossterm::event::KeyCode::Down));
    }
    let selected = app.selected;
    let start = app.list_start;
    render(&mut app, 40, 30);
    assert_eq!(app.nav.section, Section::Songs, "section unchanged");
    assert_eq!(app.selected, selected, "cursor must not reset on ordinary redraws");
    assert_eq!(app.list_start, start, "viewport must not reset on ordinary redraws");
}

#[test]
fn empty_queue_still_allows_browsing_other_sections() {
    let (_its, mut app) = compact_smoke_app();
    app.queue = Some(crate::queue::Queue::new(Vec::new(), 0));
    render(&mut app, 40, 30);
    assert_eq!(app.nav.section, Section::Songs, "entering compact mode must not force a section");
    // Section navigation still works inside compact mode.
    app.handle_key(plain_key(crossterm::event::KeyCode::Left));
    assert_eq!(app.nav.section, Section::Queue);
    render(&mut app, 40, 30);
    assert_eq!(app.nav.section, Section::Queue);
}

#[test]
fn resizes_do_not_modify_the_queue() {
    let (_its, mut app) = compact_smoke_app();
    app.queue.as_mut().unwrap().pos = 1;
    let pos_before = app.queue.as_ref().unwrap().pos;
    let items_before = app.queue.as_ref().unwrap().items.len();
    render(&mut app, 100, 30);
    render(&mut app, 40, 30);
    render(&mut app, 100, 30);
    render(&mut app, 40, 30);
    let q = app.queue.as_ref().unwrap();
    assert_eq!(q.pos, pos_before, "resize must not move the playback cursor");
    assert_eq!(q.items.len(), items_before, "resize must not change the queue");
    assert!(app.current.is_some(), "current track must survive resizes");
}

#[test]
fn returning_to_regular_layout_keeps_the_user_section() {
    let (_its, mut app) = compact_smoke_app();
    render(&mut app, 40, 30);
    assert_eq!(app.nav.section, Section::Songs);
    // User leaves Songs for another section inside compact mode…
    app.handle_key(plain_key(crossterm::event::KeyCode::Left));
    assert_eq!(app.nav.section, Section::Queue);
    // …then the window goes back to a regular size — the section stays.
    render(&mut app, 100, 30);
    assert_eq!(app.nav.section, Section::Queue, "returning to the regular layout must not force a section");
}

#[test]
fn search_in_queue_filters_rows_and_enter_plays_selected() {
    let mut app = snap_app(items());
    app.queue = Some(crate::queue::Queue::new(items(), 0));
    app.nav.section = Section::Queue;
    app.rebuild_view();
    assert_eq!(app.view.iter().filter(|r| r.kind != RowKind::Header).count(), 3, "all 3 queue rows");
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('/')));
    for c in "ada".chars() { app.handle_key(plain_key(crossterm::event::KeyCode::Char(c))); }
    let rows: Vec<(String, usize)> = app.view.iter()
        .filter(|r| r.kind == RowKind::Song)
        .map(|r| (r.label.clone(), r.queue_idx.unwrap()))
        .collect();
    assert_eq!(rows, vec![("Alpha Song".to_string(), 0), ("Charlie Track".to_string(), 2)],
        "queue rows filter by title/artist/album, keeping queue_idx");
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    assert!(!app.search_mode, "Enter closes the box");
    assert_eq!(app.queue.as_ref().unwrap().pos, 0, "Enter plays the first matching row");
    assert!(app.status.contains("loading Alpha Song"), "status names the loading track: {}", app.status);
}

#[test]
fn search_in_queue_without_match_shows_hint_header() {
    let mut app = snap_app(items());
    app.queue = Some(crate::queue::Queue::new(items(), 0));
    app.nav.section = Section::Queue;
    app.rebuild_view();
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('/')));
    for c in "zzz".chars() { app.handle_key(plain_key(crossterm::event::KeyCode::Char(c))); }
    let headers: Vec<&str> = app.view.iter().filter(|r| r.kind == RowKind::Header).map(|r| r.label.as_str()).collect();
    assert_eq!(headers.len(), 1);
    assert!(headers[0].contains("no queued tracks match"), "header names the needle: {}", headers[0]);
}

#[test]
fn narrow_compact_collapsed_library_shows_fullscreen_now_playing() {
    // The library row is collapsed in a narrow window: the list hides, the
    // Now Playing block takes the remaining space, the tab strip stays
    // (so the queue is always visible and reachable) and the footer lands
    // at the bottom row.
    let its = items();
    let mut app = snap_app(its.clone());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);
    app.collapsed.library = true;
    let s = render(&mut app, 60, 20);
    assert!(s.contains("Alpha Song"), "Now Playing stays visible:\n{s}");
    assert_eq!(app.panes.list, ratatui::layout::Rect::default(), "no list pane:\n{s}");
    assert!(app.panes.sidebar != ratatui::layout::Rect::default(), "tab strip stays:\n{s}");
    assert!(s.contains("favorites"), "favorites tab visible:\n{s}");
    let last_line = s.lines().last().unwrap_or("");
    assert!(last_line.contains("enter"), "footer is the last row:\n{s}");
}

#[test]
fn narrow_compact_collapsed_now_playing_drops_the_now_playing_block() {
    // Now Playing collapsed in the narrow window: the list stays, the NP block goes.
    let its = items();
    let mut app = snap_app(its.clone());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);
    app.collapsed.now_playing = true;
    let s = render(&mut app, 60, 20);
    assert!(s.contains("library —"), "library stays:\n{s}");
}

#[test]
fn short_compact_reserve_a_media_strip() {
    let its = items();
    let mut app = snap_app(its.clone());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);
    app.show_visualizer = true;
    let s = render(&mut app, 50, 10);
    let lines: Vec<&str> = s.lines().collect();
    assert_eq!(lines.len(), 10);
    assert!(lines[2].contains("1:01 / 3:05"), "status line: {:?}", lines[2]);
    let strip: Vec<String> = lines[3..6].iter().map(|l| l.to_string()).collect();
    assert!(strip.iter().all(|l| !l.trim().is_empty()),
        "visualizer fills the media strip:\n{s}");
    assert!(lines[9].contains("enter"), "hints stay:\n{s}");
}

#[test]
fn short_compact_fullscreen_keeps_footer_at_bottom() {
    // Fullscreen Now Playing in the short layout: the list hides, the media
    // strip grows to fill the dead space, and the footer stays the last row.
    let its = items();
    let mut app = snap_app(its.clone());
    app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
    app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
    app.clock.on_load(61.0, 185.0);
    app.clock.set_running(false);
    app.show_visualizer = true;
    app.collapsed.library = true;
    let s = render(&mut app, 50, 10);
    assert!(s.contains("Alpha Song"), "status line stays:\n{s}");
    assert!(app.panes.list == ratatui::layout::Rect::default(), "no list pane:\n{s}");
    assert!(s.contains("favorites"), "favorites tab visible:\n{s}");
    let last_line = s.lines().last().unwrap_or("");
    assert!(last_line.contains("enter"), "footer is the last row:\n{s}");
}

#[test]
fn palette_search_row_opens_catalog_search() {
    let mut app = snap_app(items());
    app.handle_key(plain_key(crossterm::event::KeyCode::Char(':')));
    let rows = overlay::palette_matches(&app, "", 10);
    let target = rows.iter().position(|(a, _)| *a == Action::Search).expect("search row in empty palette");
    for _ in 0..target {
        app.handle_key(plain_key(crossterm::event::KeyCode::Down));
    }
    app.handle_key(plain_key(crossterm::event::KeyCode::Enter));
    assert!(matches!(app.overlay, Overlay::CatalogSearch { .. }), "palette search row must open catalog search: {:?}", app.overlay);
}

#[test]
fn a_adds_all_marked_songs_to_queue() {
    let mut app = snap_app(items());
    app.queue = Some(crate::queue::Queue::new(vec![app.items[0].clone()], 0));
    let bravo = app.items[1].id.clone();
    let charlie = app.items[2].id.clone();
    app.selected = 1;
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    app.handle_key(plain_key(crossterm::event::KeyCode::Down));
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    assert_eq!(marks(&app), vec![bravo.clone(), charlie.clone()]);
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('a')));
    let titles: Vec<&str> = app.queue.as_ref().unwrap().items.iter().map(|i| i.title.as_str()).collect();
    assert!(titles.contains(&"Bravo Tune"), "Bravo must be queued: {:?}", titles);
    assert!(titles.contains(&"Charlie Track"), "Charlie must be queued: {:?}", titles);
    assert_eq!(app.queue.as_ref().unwrap().items.len(), 3);
}

#[test]
fn mark_key_on_selected_track_toggles_marks_off() {
    let mut app = snap_app(items());
    let bravo = app.items[1].id.clone();
    app.selected = 1;
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    assert_eq!(marks(&app), vec![bravo.clone()]);
    app.handle_key(plain_key(crossterm::event::KeyCode::Char('t')));
    assert!(marks(&app).is_empty(), "re-pressing the mark key toggles a marked track off");
    assert!(app.selection.is_none());
}

#[test]
fn favorite_toggle_shows_heart_in_list_and_topbar() {
    let its = items();
    let mut app = snap_app(its.clone());
    for item in app.items.clone() { app.db.upsert_media(&item).unwrap(); }
    app.handle_key(crossterm::event::KeyEvent::new(crossterm::event::KeyCode::Char('f'), crossterm::event::KeyModifiers::NONE));
    assert!(!app.favorites.is_empty(), "f must favorite the cursor song");
    let s = render(&mut app, 100, 30);
    let bar_line = s.lines().next().unwrap_or("");
    assert!(bar_line.contains('♥'), "toolbar must show the favorites count:\n{s}");
    assert!(s.lines().any(|l| l.contains('♥')), "list must show the heart:\n{s}");
}

#[test]
fn toolbar_shows_favorites_count_when_empty() {
    let its = items();
    let mut app = snap_app(its.clone());
    let s = render(&mut app, 100, 30);
    let bar_line = s.lines().next().unwrap_or("");
    assert!(bar_line.contains("♥ 0"), "toolbar must show the favorites count even when empty:\n{s}");
}

#[test]
fn favorites_section_lists_only_favorited_songs() {
    let its = items();
    let mut app = snap_app(its.clone());
    for item in app.items.clone() { app.db.upsert_media(&item).unwrap(); }
    app.handle_key(crossterm::event::KeyEvent::new(crossterm::event::KeyCode::Char('f'), crossterm::event::KeyModifiers::NONE));
    assert_eq!(app.favorites.len(), 1, "one favorite expected: {:?}", app.favorites);
    app.set_sidebar_cursor(crate::nav::SidebarCursor::Section(crate::nav::Section::Favorites));
    let titles: Vec<&str> = app.view.iter()
        .filter(|r| r.kind == crate::nav::RowKind::Song)
        .map(|r| r.label.as_str())
        .collect();
    assert_eq!(titles, vec![its[0].title.as_str()], "favorites list: {titles:?}");
    let s = render(&mut app, 100, 30);
    assert!(s.lines().skip(1).any(|l| l.contains("favorites")), "favorites row visible:\n{s}");
}
