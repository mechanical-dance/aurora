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
    let mut app = App::new(db, items, path);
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

/// One frame as text: one line per row, trailing spaces trimmed, the
/// version in the top bar replaced so a release doesn't break snapshots.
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
    out.replace(concat!("v", env!("CARGO_PKG_VERSION")), "vX.Y.Z")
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
fn snap_narrow_widths_never_panics() {
    let its = items();
    for (w, h) in [(1, 1), (20, 5), (40, 10), (63, 13), (64, 14), (80, 24), (200, 60)] {
        let mut app = snap_app(its.clone());
        app.queue = Some(crate::queue::Queue::new(its.clone(), 0));
        app.current = Some(CurrentPlay { item: its[0].clone(), paused: true, resume_from: None });
        app.clock.on_load(61.0, 185.0);
        app.clock.set_running(false);
        let _ = render(&mut app, w, h);
    }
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

#[test]
fn lyrics_pane_shows_no_token_hint() {
    let mut item = MediaItem::new(
        "Song 1".to_string(), "Artist".to_string(), "Album".to_string(), 180, SourceType::AppleMusic, None);
    item.music_id = Some("pid1".to_string());
    let mut app = snap_app(vec![item.clone()]);
    app.show_lyrics = true;
    app.current = Some(CurrentPlay { item: item.clone(), paused: false, resume_from: None });
    app.has_apple_token = false;
    let s = render(&mut app, 100, 30);
    assert!(s.contains("no apple lyrics token"), "pane should show the no-token hint:\n{s}");
    app.has_apple_token = true;
    let s = render(&mut app, 100, 30);
    assert!(!s.contains("no apple lyrics token"), "pane should not show the hint with a token stored:\n{s}");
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
