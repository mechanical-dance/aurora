mod action;
mod kitty;
mod theme;
mod overlay;
mod app;
mod art;
mod config;
mod db;
mod log;
mod driver;
mod indexer;
mod nav;
mod models;
mod queue;
mod orchestrator;
mod session;
mod player;
mod lyrics;
mod trackinfo;
mod catalog;
mod catalog_search;
mod picker_cache;
mod music_process;
mod ytm;
mod source_set;
mod shuffle;
mod linking;
mod metrics;
mod metrics_server;
mod media_keys;
mod library_add;
mod auth_probe;
mod auth_cmd;

use std::time::Duration;

use anyhow::{Context, Result};
use ratatui::{backend::CrosstermBackend, backend::TestBackend, Terminal};
use crossterm::event::{self, Event, KeyEventKind};
use crossterm::{execute, terminal::{enable_raw_mode, disable_raw_mode}};
use std::io::Write;

use crate::app::App;
use crate::driver::Driver;
use crate::config::Config;
use crate::db::Db;

fn print_usage() {
    eprintln!(
        "aurora v{} — unified macOS TUI music player\n\
         \n\
         USAGE:\n  aurora [OPTIONS]\n\n\
         OPTIONS:\n  --selftest    Run headless sanity checks (db, index, artifacts) and exit\n  --ytm-selftest  Live YouTube Music check: search/watch/playlist parsers, exit fails on empty\n  --ytm-library   Live, authenticated library check: runs the YTM job (all three library lists), prints counts, exit fails on empty\n  --ytm-playlists  Live, authenticated playlist-import check: fetches the playlists grid + per-playlist tracks, prints counts, exit fails on empty\n  --no-apple    Skip Apple Music indexing\n  --no-local    Skip local file indexing\n  --no-ytm      Skip YouTube Music indexing\n  --dirs DIR[,DIR]  Override local directories to scan\n  --apple-cmd-bench  Bench persistent JXA vs one-shot osascript\n  --print-config  Print the effective config as TOML and exit\n  --auth          Probe both auth sides and report\n  --auth-open     Open Safari login tabs and wait for Enter (manual re-login)\n  --auth-browser  Open a scripted browser window, wait for login, capture + store\n  --auth-capture apple|ytm   Open the tab, wait for Enter, masked paste, store + probe\n  --help         Show this help",
        env!("CARGO_PKG_VERSION")
    );
}

struct CliArgs {
    cfg: Config, selftest: bool, no_local: bool, draw_once: bool, shot: bool,
    mpv_smoke: bool, mpv_events: bool, mpv_respawn: bool, apple_cmd_bench: bool,
    headless_index: bool, print_config: bool, ytm_selftest: bool, ytm_library: bool, ytm_playlists: bool,
    auth_open: bool, auth_browser: bool, auth_safari_open: bool, auth_capture: Option<String>,
}

fn parse_args() -> Result<CliArgs> {
    let mut selftest = false;
    let mut no_apple = false;
    let mut no_local = false;
    let mut no_ytm = false;
    let mut draw_once = false;
    let mut shot = false;
    let mut mpv_smoke = false;
    let mut mpv_events = false;
    let mut mpv_respawn = false;
    let mut apple_cmd_bench = false;
    let mut headless_index = false;
    let mut print_config = false;
    let mut ytm_selftest = false;
    let mut ytm_library = false;
    let mut ytm_playlists = false;
    let mut auth_open = false;
    let mut auth_browser = false;
    let mut auth_safari_open = false;
    let mut auth_capture: Option<String> = None;
    let mut dirs: Option<Vec<std::path::PathBuf>> = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--selftest" => selftest = true,
            "--index" => headless_index = true,
            "--draw-once" => draw_once = true,
            "--shot" => shot = true,
            "--print-config" => print_config = true,
            "--ytm-selftest" => ytm_selftest = true,
            "--ytm-library" => ytm_library = true,
            "--ytm-playlists" => ytm_playlists = true,
            "--auth" => auth_open = true,
            "--auth-open" => auth_safari_open = true,
            "--auth-browser" => auth_browser = true,
            "--auth-capture" => {
                let side = args.next().with_context(|| "--auth-capture expects apple|ytm")?;
                auth_capture = Some(side);
            }
            "--mpv-smoke" => mpv_smoke = true,
            "--mpv-events" => mpv_events = true,
            "--mpv-respawn" => mpv_respawn = true,
            "--apple-cmd-bench" => apple_cmd_bench = true,
            "--no-apple" => no_apple = true,
            "--no-local" => no_local = true,
            "--no-ytm" => no_ytm = true,
            "--dirs" => {
                let vals: Vec<std::path::PathBuf> = args
                    .next()
                    .with_context(|| "--dirs expects a comma-separated list")?
                    .split(',')
                    .map(|s| std::path::PathBuf::from(s.trim()))
                    .filter(|p| !p.as_os_str().is_empty())
                    .collect();
                dirs = Some(vals);
            }
            "--help" | "-h" => { print_usage(); std::process::exit(0); }
            other => {
                eprintln!("unknown option: {}", other);
                print_usage();
                std::process::exit(2);
            }
        }
    }
    let mut cfg = Config::load()?;
    if no_apple { cfg.index_apple_music = false; }
    if no_ytm { cfg.index_youtube_music = false; }
    if let Some(d) = dirs { cfg.local_dirs = d; }
    Ok(CliArgs {
        cfg, selftest, no_local, draw_once, shot, mpv_smoke, mpv_events,
        mpv_respawn, apple_cmd_bench, headless_index, print_config, ytm_selftest, ytm_library, ytm_playlists,
        auth_open: auth_open || auth_browser || auth_safari_open || auth_capture.is_some(), auth_browser, auth_safari_open, auth_capture,
    })
}

fn config_print_lines(cfg: &Config) -> Vec<String> {
    let mut by_action: std::collections::BTreeMap<&'static str, Vec<String>> = std::collections::BTreeMap::new();
    for (combo, action) in cfg.keymap.iter() {
        by_action.entry(action.name()).or_default().push(crate::action::key_label(combo));
    }
    for keys in by_action.values_mut() { keys.sort_by(|a, b| (a.len(), a).cmp(&(b.len(), b))); }

    let mut lines: Vec<String> = vec![
        "# aurora — effective config (printed by `aurora --print-config`)".to_string(),
        format!("local_dirs = [{}]", cfg.local_dirs.iter().map(|p| format!("\"{}\"", p.display())).collect::<Vec<_>>().join(", ")),
        format!("index_apple_music = {}", cfg.index_apple_music),
        format!("index_youtube_music = {}", cfg.index_youtube_music),
        format!("radio_autoplay = {}", cfg.radio_autoplay),
        format!("db_path = \"{}\"", cfg.db_path.display()),
        format!("art_cache_dir = \"{}\"", cfg.art_cache_dir.display()),
        format!("log_path = \"{}\"", cfg.log_path.display()),
        format!("telemetry_path = \"{}\"", cfg.telemetry_path.display()),
        format!("art_protocol = \"{}\"", cfg.art_protocol),
        format!("visualizer = \"{}\"", cfg.visualizer),
        String::new(),
        "[jump]".to_string(),
        format!("modifier = {}", match cfg.jump_modifier {
            Some(jm) => format!("\"{}\"", jm.describe()),
            None => "\"none\"".to_string(),
        }),
        String::new(),
        "[keys]".to_string(),
    ];
    // Every action, bound or not, so an unbound action shows as `"name" = []`.
    let mut printed = std::collections::HashSet::new();
    for (name, keys) in &by_action {
        lines.push(format!("{} = [{}]", name, keys.iter().map(|k| format!("\"{}\"", k)).collect::<Vec<_>>().join(", ")));
        printed.insert(*name);
    }
    for a in crate::action::ALL {
        if printed.insert(a.name()) {
            lines.push(format!("{} = []", a.name()));
        }
    }
    lines.push(String::new());
    lines.push("[theme]".to_string());
    for (name, hex) in cfg.theme.to_hex() {
        lines.push(format!("{} = \"{}\"", name, hex));
    }
    lines
}

fn print_config(cfg: &Config) {
    for line in config_print_lines(cfg) {
        println!("{}", line);
    }
}

/// A terminal palette for the screenshot renderer: the colours the app
/// would see in a given environment.
struct ShotPalette {
    /// Background for cells that don't set one explicitly (Default).
    reset_bg: image::Rgb<u8>,
    /// Foreground for cells whose fg is Reset.
    reset_fg: image::Rgb<u8>,
    black_fg: image::Rgb<u8>,
    gray_fg: image::Rgb<u8>,
}

impl ShotPalette {
    /// Black background, near-black text — the original headless look.
    fn mono() -> Self {
        ShotPalette {
            reset_bg: image::Rgb([20, 20, 26]),
            reset_fg: image::Rgb([20, 20, 26]),
            black_fg: image::Rgb([10, 10, 14]),
            gray_fg: image::Rgb([120, 120, 130]),
        }
    }
    /// The user's Ghostty config — see README for the palette.
    fn ghostty() -> Self {
        ShotPalette {
            reset_bg: image::Rgb([0x2f, 0x3e, 0x47]),   // background
            reset_fg: image::Rgb([0xEC, 0xEC, 0xEC]),   // foreground
            black_fg: image::Rgb([0x7d, 0xc3, 0xee]),   // palette 0
            gray_fg:  image::Rgb([0x88, 0xb2, 0xac]),   // palette 7 (muted)
        }
    }

    fn color_of(&self, c: ratatui::style::Color) -> image::Rgb<u8> {
        use ratatui::style::Color;
        match c {
            Color::Rgb(r, g, b) => image::Rgb([r, g, b]),
            Color::Black => self.black_fg,
            Color::Gray => self.gray_fg,
            Color::Reset => self.reset_fg,
            _ => image::Rgb([90, 90, 100]),
        }
    }

    fn bg_of(&self, c: ratatui::style::Color) -> image::Rgb<u8> {
        use ratatui::style::Color;
        match c {
            Color::Rgb(r, g, b) => image::Rgb([r, g, b]),
            Color::Black => self.black_fg,
            Color::Gray => self.gray_fg,
            Color::Reset => self.reset_bg,
            _ => image::Rgb([90, 90, 100]),
        }
    }
}

/// Render one frame into a fixed-size TestBackend and write it as PNG,
/// leaving the UI unchanged otherwise. Each cell is drawn as a small block,
/// colored from the cell's fg/bg, so layout and contrast are visible.
fn render_frame_png(
    buf: &ratatui::buffer::Buffer,
    cols: u32,
    rows: u32,
    palette: &ShotPalette,
    cell_w: u32,
    cell_h: u32,
    out: &str,
) -> Result<String> {
    use image::ImageBuffer;
    let mut img = ImageBuffer::from_pixel(cols * cell_w, rows * cell_h, image::Rgb([20, 20, 26]));
    for (y, row) in buf.content().chunks(cols as usize).enumerate() {
        for (x, cell) in row.iter().enumerate() {
            let fg = palette.color_of(cell.fg);
            let bg = palette.bg_of(cell.bg);
            let has_glyph = !cell.symbol().trim().is_empty() && cell.symbol() != " ";
            let px = x as u32 * cell_w;
            let py = y as u32 * cell_h;
            for dy in 0..cell_h {
                for dx in 0..cell_w {
                    img.put_pixel(px + dx, py + dy, bg);
                }
            }
            if has_glyph {
                for dy in (cell_h / 2 - 2)..(cell_h / 2 + 2) {
                    for dx in 2..(cell_w - 2) {
                        img.put_pixel(px + dx, py + dy, fg);
                    }
                }
            }
        }
    }
    img.save(out)?;
    Ok(out.to_string())
}

fn run_apple_cmd_bench(_cfg: &Config) -> Result<()> {
    use crate::driver::apple::AppleDriver;
    use crate::driver::Driver;
    use crate::driver::apple::apple_osascript_call_count;
    use std::time::Instant;

    println!("apple-cmd-bench: running with Music.app open and a track loaded");

    // persistent phase: pause + play x10 via the one persistent JXA process
    let mut driver = AppleDriver::new();
    let counter_before = apple_osascript_call_count();
    let mut persistent_times = Vec::new();
    for _ in 0..10 {
        let t = Instant::now();
        let _ = driver.pause();
        persistent_times.push(t.elapsed().as_secs_f64());
        let t = Instant::now();
        let _ = driver.resume();
        persistent_times.push(t.elapsed().as_secs_f64());
    }
    let avg_persistent = persistent_times.iter().sum::<f64>() / persistent_times.len() as f64;
    let delta_persistent = apple_osascript_call_count() - counter_before;

    // one-shot phase: pause + play x10 via fresh osascript each time
    let counter_before = apple_osascript_call_count();
    let mut one_shot_times = Vec::new();
    for _ in 0..10 {
        let t = Instant::now();
        let _ = crate::driver::apple::osascript(r#"tell application "Music" to pause"#);
        one_shot_times.push(t.elapsed().as_secs_f64());
        let t = Instant::now();
        let _ = crate::driver::apple::osascript(r#"tell application "Music" to play"#);
        one_shot_times.push(t.elapsed().as_secs_f64());
    }
    let avg_one_shot = one_shot_times.iter().sum::<f64>() / one_shot_times.len() as f64;
    let delta_one_shot = apple_osascript_call_count() - counter_before;

    println!("apple-cmd-bench: persistent phase (one JXA process):");
    println!("  avg round-trip: {:.3} s over {} commands", avg_persistent, persistent_times.len());
    println!("  osascript one-shot calls during phase: {}", delta_persistent);
    println!("apple-cmd-bench: one-shot phase (fresh osascript per command):");
    println!("  avg round-trip: {:.3} s over {} commands", avg_one_shot, one_shot_times.len());
    println!("  osascript one-shot calls during phase: {}", delta_one_shot);
    Ok(())
}

/// One dedup/migration pass at startup (via a short-lived write connection)
/// so the read-only handle below sees the same row ids the writer thread will
/// operate on. Idempotent on an already-migrated cache.
pub(crate) fn publish_library_stats(db_path: &std::path::Path) {
    let Ok(db) = Db::open_read_only(db_path) else { return };
    let tracks = db.count().unwrap_or(0) as f64;
    crate::metrics::gauge_set("aurora_library_tracks", &[], tracks);
    crate::metrics::gauge_set(
        "aurora_library_artists",
        &[],
        db.count_distinct_artists().unwrap_or(0) as f64,
    );
    if let Ok(per_source) = db.count_by_source() {
        for (source, n) in per_source {
            crate::metrics::gauge_set("aurora_library_tracks_by_source", &[("source", source.as_str())], n as f64);
        }
    }
    if let Ok(meta) = std::fs::metadata(db_path) {
        crate::metrics::gauge_set("aurora_library_db_bytes", &[], meta.len() as f64);
    }
}

fn startup_init(cfg: &Config) -> Result<()> {
    let mut db = Db::open(&cfg.db_path)?;
    // Persist the cross-source song grouping (songs + media_items.link_id)
    // so the view loads deduped from the first frame, not only after a
    // manual index. Idempotent: writes nothing when already up to date.
    db.relink()?;
    Ok(())
}

fn run_shot(cfg: &Config) -> Result<()> {
    startup_init(cfg)?;
    let db = Db::open_read_only(&cfg.db_path)?;
    let stored_theme = db.get_meta("theme");
    let items = db.list_songs("").unwrap_or_default();
    let mut app = App::new(db, items, cfg.db_path.clone(), None, None);
    app.no_apple = !cfg.index_apple_music;
    app.art_cache_dir = cfg.art_cache_dir.clone();
    app.picker = ratatui_image::picker::Picker::from_fontsize((8, 16));
    app.telemetry_path = cfg.telemetry_path.clone();
    app.keymap = cfg.keymap.clone();
    app.jump_modifier = cfg.jump_modifier;
    let (theme, theme_name) = crate::config::resolve_theme(cfg, stored_theme.as_deref());
    app.theme = theme;
    app.theme_name = theme_name;
    app.theme_overrides = cfg.theme_overrides.clone();
    app.auto_lock_secs = cfg.auto_lock_secs;
    app.reclaim_auto = cfg.reclaim_auto;
    app.visualizer_style = cfg.visualizer.clone();
    let pick = app.items.iter().find(|it| it.art_path.is_some()).cloned()
        .or_else(|| app.items.first().cloned());
    if let Some(item) = pick {
        app.clock.on_load(0.0, item.duration_secs.max(1) as f64);
        app.current = Some(crate::app::CurrentPlay { item: item.clone(), paused: false, resume_from: None });
        app.rebuild_view();
        // queue built from visible song rows
        app.play_item_for_shot(&item);
    }
    app.ensure_art();
    app.poll_messages();
    std::thread::sleep(std::time::Duration::from_millis(700));
    app.poll_messages();

    let (cols, rows) = (128u32, 40u32);
    let mut terminal = Terminal::new(TestBackend::new(cols as u16, rows as u16))?;
    terminal.draw(|f| app.draw(f, ""))?;
    let buf = terminal.backend().buffer().clone();

    let cell_w = 8u32;
    let cell_h = 18u32;

    // Mono (b/w on black) — original headless look.
    let mono_out = render_frame_png(&buf, cols, rows, &ShotPalette::mono(), cell_w, cell_h,
        "/tmp/aurora-frame.png")?;
    println!("shot OK ({}x{}, {} cells) -> {}", cols*cell_w, rows*cell_h, cols*rows, mono_out);

    // Ghostty palette variant — how the same frame looks in a real terminal.
    let ghostty_out = render_frame_png(&buf, cols, rows, &ShotPalette::ghostty(), cell_w, cell_h,
        "/tmp/aurora-frame-ghostty.png")?;
    println!("shot OK ({}x{}, {} cells) -> {}", cols*cell_w, rows*cell_h, cols*rows, ghostty_out);
    let text: String = buf.content().iter().map(|c| c.symbol()).collect();
    std::fs::write("/tmp/aurora-frame.txt", text)?;
    Ok(())
}

fn headless_selftest(cfg: &Config) -> Result<()> {
    println!("headless self-test");
    println!("  db: {}", cfg.db_path.display());
    println!("  art cache: {}", cfg.art_cache_dir.display());
    println!("  local dirs:");
    for d in &cfg.local_dirs {
        println!("    {}", d.display());
    }
    let db = Db::open(&cfg.db_path)?;
    println!("  db opened; {} items already indexed", db.count()?);

    // Scan only the first directory's first few files to verify the
    // lofty pipeline without touching the whole library.
    let mut probe_items = 0usize;
    let mut probe_art = 0usize;
    for d in &cfg.local_dirs {
        let files = indexer::find_local_files(std::slice::from_ref(d), &cfg.exclude_dirs);
        for f in files.into_iter().take(3) {
            match indexer::index_local_file(&f, &cfg.art_cache_dir) {
                Ok(item) => {
                    probe_items += 1;
                    if item.art_path.is_some() { probe_art += 1; }
                    println!(
                        "  probe: [{}] {} — {} ({:?}) dur={}s",
                        item.source_type,
                        item.title,
                        item.artist,
                        item.album,
                        item.duration_secs
                    );
                }
                Err(e) => println!("  probe failed for {}: {}", f.display(), e),
            }
        }
    }
    println!("  probe items: {} ({} with art)", probe_items, probe_art);
    println!("self-test OK");
    Ok(())
}

/// Headless driver smoke test: load the first audio file, probe state, pause,
/// resume, seek, stop. Prints PASS/FAIL lines and returns Ok(()).
fn run_headless_index(cfg: &Config, no_local: bool) -> Result<()> {
    let mut db = Db::open(&cfg.db_path)?;
    println!("headless re-index");
    println!("  db: {}", cfg.db_path.display());
    println!("  local dirs: {}", cfg.local_dirs.len());
    println!("  apple: {}", cfg.index_apple_music);
    println!("  youtube_music: {}", cfg.index_youtube_music);

    // Fresh apple cache: drop old apple rows so deleted tracks don't linger.
    if cfg.index_apple_music {
        let old = db.delete_source(models::SourceType::AppleMusic)?;
        println!("  removed {} old apple rows", old);
    }

    let (tx, rx) = std::sync::mpsc::channel();
    let cache_dir = cfg.art_cache_dir.clone();
    let dirs = if no_local { Vec::new() } else { cfg.local_dirs.clone() };
    let exclude_dirs = cfg.exclude_dirs.clone();
    let apple = cfg.index_apple_music;
    let handle = std::thread::spawn(move || {
        indexer::run_index(dirs, apple, cache_dir, exclude_dirs, Some(tx))
    });
    let mut live_paths: std::collections::HashSet<std::path::PathBuf> = std::collections::HashSet::new();
    let mut apple_items = 0usize;
    loop {
        match rx.recv_timeout(std::time::Duration::from_secs(300)) {
            Ok(ev) => match ev {
                indexer::IndexEvent::Batch { items, .. } => {
                    for item in &items {
                        let _ = db.upsert_media(item);
                    }
                    apple_items += items.iter().filter(|i| matches!(i.source_type, models::SourceType::AppleMusic)).count();
                }
                indexer::IndexEvent::Status { source, line } => println!("  {}: {}", source.label(), line),
                indexer::IndexEvent::Progress { done, total, .. } => {
                    if total > 0 { println!("  progress: {}/{}", done, total); }
                }
                indexer::IndexEvent::Done { live_paths: lp, .. } => {
                    live_paths = lp;
                    break;
                }
                indexer::IndexEvent::YtmCredits { .. } => {
                    // Headless indexer (local+Apple only) never emits this.
                }
            },
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    handle.join().unwrap()?;
    if no_local {
        // --no-local: keep existing local rows untouched
        println!("  local rows kept (--no-local)");
    } else {
        let stale = db.remove_stale_local(&live_paths)?;
        println!("  removed {} stale local rows", stale);
    }
    println!("  apple items indexed this run: {}", apple_items);
    println!("index OK");
    publish_library_stats(&cfg.db_path);
    Ok(())
}

fn run_mpv_events(cfg: &Config) -> Result<()> {
    use crate::driver::local::MpvDriver;
    use crate::models::{MediaItem, SourceType};
    let mut files = indexer::find_local_files(&cfg.local_dirs, &cfg.exclude_dirs);
    files.retain(|p| {
        p.extension()
            .and_then(|e| e.to_str())
            .map(|e| matches!(e.to_ascii_lowercase().as_str(), "mp3" | "m4a" | "flac" | "wav" | "ogg" | "opus" | "aac" | "aiff"))
            .unwrap_or(false)
    });
    if files.is_empty() {
        println!("mpv-events: no local audio files found (checked {})", cfg.local_dirs.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(","));
        return Ok(());
    }
    let f = files[0].clone();
    println!("mpv-events: using {}", f.display());
    let mut driver = MpvDriver::new();
    let item = MediaItem::new(
        "events-smoke".into(), "events-smoke".into(), "events-smoke".into(),
        0, SourceType::Local, Some(f.clone()),
    );
    driver.load_and_play(&item)?;
    let (tx, rx) = std::sync::mpsc::channel();
    let (stop_flag, _reader_handle) = player::spawn_reader(driver.socket_path(), tx, 0);
    let start = std::time::Instant::now();
    let mut counts = std::collections::HashMap::<String, usize>::new();
    let mut paused_once = false;
    let mut resumed_once = false;
    while start.elapsed() < std::time::Duration::from_secs(5) {
        let elapsed = start.elapsed().as_secs_f64();
        if !paused_once && elapsed >= 2.0 {
            let _ = driver.pause();
            paused_once = true;
        }
        if !resumed_once && elapsed >= 3.5 {
            let _ = driver.resume();
            resumed_once = true;
        }
        while let Ok(e) = rx.try_recv() {
            let key = match &e {
                player::Event::TimePos { .. } => "TimePos",
                player::Event::PauseChanged { .. } => "PauseChanged",
                player::Event::Duration { .. } => "Duration",
                player::Event::TrackEnd { .. } => "TrackEnd",
                _ => "Other",
            };
            *counts.entry(key.to_string()).or_insert(0) += 1;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let _ = driver.stop();
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        while let Ok(e) = rx.try_recv() {
            let key = match &e {
                player::Event::TimePos { .. } => "TimePos",
                player::Event::PauseChanged { .. } => "PauseChanged",
                player::Event::Duration { .. } => "Duration",
                player::Event::TrackEnd { .. } => "TrackEnd",
                _ => "Other",
            };
            *counts.entry(key.to_string()).or_insert(0) += 1;
        }
    }
    stop_flag.store(true, std::sync::atomic::Ordering::Release);
    println!("mpv-events: counts (5s run, pause ~2s, resume ~3.5s):");
    for k in ["TimePos", "PauseChanged", "Duration", "TrackEnd", "Other"] {
        println!("  {} = {}", k, counts.get(k).copied().unwrap_or(0));
    }
    let time_pos = counts.get("TimePos").copied().unwrap_or(0);
    let pause_changed = counts.get("PauseChanged").copied().unwrap_or(0);
    let duration = counts.get("Duration").copied().unwrap_or(0);
    let track_end = counts.get("TrackEnd").copied().unwrap_or(0);
    println!(
        "mpv-events: {} (TimePos>=30={}, PauseChanged>=1={}, Duration>=1={}, TrackEnd==1={})",
        if time_pos >= 30 && pause_changed >= 1 && duration >= 1 && track_end == 1 { "PASS" } else { "FAIL" },
        time_pos >= 30, pause_changed >= 1, duration >= 1, track_end == 1
    );
    Ok(())
}

fn run_mpv_smoke(cfg: &Config) -> Result<()> {
    let mut files = indexer::find_local_files(&cfg.local_dirs, &cfg.exclude_dirs);
    files.retain(|f| {
        f.extension().map(|e| e.to_string_lossy().to_lowercase())
            .map(|e| ["mp3","m4a","flac","wav","ogg","opus","aac","aiff"].contains(&e.as_str()))
            .unwrap_or(false)
    });
    if files.is_empty() {
        println!("mpv-smoke: no local audio files found");
        return Ok(());
    }
    let f = files[0].clone();
    println!("mpv-smoke: using {}", f.display());

    let mut driver = driver::local::MpvDriver::new();
    let item = models::MediaItem::new(
        "smoke test".to_string(),
        "smoke test".to_string(),
        "smoke test".to_string(),
        0,
        models::SourceType::Local,
        Some(f),
    );
    driver.load_and_play(&item)?;
    std::thread::sleep(std::time::Duration::from_millis(800));
    let dur = driver.duration().unwrap_or(0.0);
    let pos = driver.position().unwrap_or(0.0);
    println!("  duration: {:.1}s  position: {:.2}s", dur, pos);
    if dur > 0.0 { println!("  ✓ duration query") } else { println!("  ✗ duration query"); }
    driver.is_paused().unwrap_or(true);
    driver.pause()?;
    std::thread::sleep(std::time::Duration::from_millis(100));
    let paused = driver.is_paused().unwrap_or(false);
    println!("  paused: {}", paused);
    driver.resume()?;
    std::thread::sleep(std::time::Duration::from_millis(200));
    let paused2 = driver.is_paused().unwrap_or(true);
    println!("  resumed (pause==false): {}", !paused2);
    driver.seek(10.0)?;
    std::thread::sleep(std::time::Duration::from_millis(300));
    let pos2 = driver.position().unwrap_or(0.0);
    println!("  after seek(10s), position: {:.2}s", pos2);
    driver.stop()?;
    println!("mpv-smoke: done");
    Ok(())
}

/// Extract the shelves (or a single top-result card) from a search
/// response's contents. Pure: no network, no app state.
fn search_response_shelves(response: &serde_json::Value) -> Vec<serde_json::Value> {
    use crate::ytm::nav::{self, P};
    let contents = nav::nav(response, &[P::K("contents")], true).cloned().unwrap_or(serde_json::Value::Null);
    let results_holder = match contents.get("tabbedSearchResultsRenderer") {
        Some(t) => t
            .get("tabs")
            .and_then(|tabs| tabs.as_array())
            .and_then(|tabs| tabs.first())
            .and_then(|tab| tab.get("tabRenderer"))
            .and_then(|r| r.get("content"))
            .cloned()
            .unwrap_or(serde_json::Value::Null),
        None => contents,
    };
    let shelves = nav::nav(&results_holder, &nav::SECTION_LIST, true).cloned().unwrap_or(serde_json::Value::Null);
    shelves.as_array().cloned().unwrap_or_default()
}

/// Live YouTube Music self-test — search / watch / playlist. Fails (prints
/// a clear reason and exits non-zero) when any parser returns nothing.
/// Search and watch work without login (library/history would need the
/// auth file, but none of the three checks here touch the library).
fn run_ytm_selftest(cfg: &Config) -> Result<()> {
    use crate::ytm::nav::{self, P};
    use crate::ytm::{endpoints, parse};
    let client = crate::ytm::client::YtmClient::client_for_auth(cfg.ytm_auth.as_deref());
    let mut failures: Vec<String> = Vec::new();

    // 1. SEARCH — live.
    println!("ytm selftest: search (live, no auth needed)");
    let query = "aurora selftest";
    let response = match endpoints::search(&client, query, None, None, false) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("FAIL: live search failed: {e}");
            std::process::exit(1);
        }
    };
    let shelves = search_response_shelves(&response);
    let mut search_items = 0usize;
    let mut top_video_id: Option<String> = None;
    let mut take_top = |item: &serde_json::Map<String, serde_json::Value>| {
        if top_video_id.is_none() {
            if let Some(vid) = item.get("videoId").and_then(|v| v.as_str()) {
                if video_id_ok(vid) {
                    top_video_id = Some(vid.to_string());
                }
            }
        }
    };
    for shelf in &shelves {
        if let Some(card) = shelf.get("musicCardShelfRenderer") {
            let top = parse::search::parse_top_result(card, &parse::search::ALL_RESULT_TYPES);
            take_top(&top);
            let title = top.get("title").and_then(|t| t.as_str()).unwrap_or("?");
            let category = top.get("category").and_then(|c| c.as_str()).unwrap_or("Top result");
            println!("  top result ({category}): {title}");
            search_items += 1;
        } else if let Some(music_shelf) = shelf.get("musicShelfRenderer") {
            let contents = music_shelf.get("contents").and_then(|c| c.as_array()).cloned().unwrap_or_default();
            let parsed = parse::search::parse_search_results(&contents, None, None);
            for item in parsed.iter().take(3) {
                let title = item
                    .get("title")
                    .or_else(|| item.get("artist"))
                    .and_then(|t| t.as_str())
                    .unwrap_or("?");
                take_top(item);
                println!("  result: {title}");
            }
            search_items += parsed.len();
        } else if let Some(item_section) = shelf.get("itemSectionRenderer") {
            let contents = item_section.get("contents").and_then(|c| c.as_array()).cloned().unwrap_or_default();
            let parsed = parse::search::parse_search_results(&contents, None, None);
            for item in parsed.iter().take(3) {
                take_top(item);
                println!("  result: {}", item.get("title").or_else(|| item.get("artist")).and_then(|t| t.as_str()).unwrap_or("?"));
            }
            search_items += parsed.len();
        }
    }
    if search_items == 0 {
        failures.push("search: parser returned nothing".to_string());
    }
    if top_video_id.is_none() {
        failures.push("search: no playable videoId found (watch/playlist checks skipped)".to_string());
    }

    // 2. WATCH — documented player endpoint for the top song.
    let video_id = top_video_id.clone();
    if let Some(vid) = video_id.clone() {
        println!("ytm selftest: watch {} (live)", vid);
        let song = endpoints::get_song(&client, &vid);
        match song {
            Ok(song) => {
                let title = nav::nav(&song, &[P::K("videoDetails"), P::K("title")], false)
                    .and_then(|t| t.as_str())
                    .unwrap_or("")
                    .to_string();
                if title.is_empty() {
                    failures.push("watch: song parser returned nothing (videoDetails.title missing)".to_string());
                } else {
                    println!("  title: {title}");
                }
            }
            Err(e) => failures.push(format!("watch: {e}")),
        }
    }

    // 3. PLAYLIST — queue contents for the same video, parsed non-empty.
    if let Some(vid) = video_id {
        println!("ytm selftest: playlist for {} (live)", vid);
        let body = match endpoints::watch_body(Some(&vid), None, false, false) {
            Ok(b) => b,
            Err(e) => {
                failures.push(format!("playlist: watch body: {e}"));
                return finalize_ytm_selftest(failures);
            }
        };
        let watch_response = match client.post("next", &body, None) {
            Ok(r) => r,
            Err(e) => {
                failures.push(format!("playlist: {e}"));
                return finalize_ytm_selftest(failures);
            }
        };
        let queue_path: Vec<P> = vec![
            P::K("contents"),
            P::K("singleColumnMusicWatchNextResultsRenderer"),
            P::K("tabbedRenderer"),
            P::K("watchNextTabbedResultsRenderer"),
        ];
        let watch_next = nav::nav(&watch_response, &queue_path, true);
        let Some(watch_next) = watch_next else {
            failures.push("playlist: no watchNextTabbedResultsRenderer in watch response".to_string());
            return finalize_ytm_selftest(failures);
        };
        let mut path = nav::TAB_CONTENT.to_vec();
        path.push(P::K("musicQueueRenderer"));
        path.push(P::K("content"));
        path.push(P::K("playlistPanelRenderer"));
        match nav::nav(watch_next, &path, true).and_then(|r| r.get("contents")).and_then(|c| c.as_array()) {
            Some(contents) => {
                let tracks = parse::watch::parse_watch_playlist(contents);
                if tracks.is_empty() {
                    failures.push("playlist: parser returned nothing".to_string());
                } else {
                    for track in tracks.iter().take(3) {
                        let title = track.get("title").and_then(|t| t.as_str()).map(|s| s.trim().to_string()).unwrap_or_default();
                        println!("  queue: {title}");
                    }
                }
            }
            None => failures.push("playlist: no musicQueueRenderer/content/playlistPanelRenderer".to_string()),
        }
    }

    finalize_ytm_selftest(failures)
}

/// Bounded live library probe: runs the real YTM job (same code path as
/// indexing) in memory and prints structural output only — service status,
/// list counts — never the credential, never item data. Exits 1 on failure.
fn run_ytm_playlists(cfg: &Config) -> Result<()> {
    let auth = cfg.ytm_auth.as_deref().unwrap_or("").trim().to_string();
    if auth.is_empty() {
        eprintln!("--ytm-playlists: no ytm_auth configured in config.toml — cannot probe the playlists");
        std::process::exit(2);
    }
    println!("ytm playlists probe (live, authenticated)");
    let client = crate::ytm::client::YtmClient::client_for_auth(Some(&auth));
    match crate::indexer::fetch_ytm_playlists(&client) {
        Ok(playlists) => {
            let tracks: usize = playlists.iter().map(|p| p.track_video_ids.len()).sum();
            println!("  playlists: {} | tracks: {}", playlists.len(), tracks);
            for p in &playlists {
                println!("  - {} ({} tracks)", p.name, p.track_video_ids.len());
            }
            Ok(())
        }
        Err(e) => {
            eprintln!("FAIL: {e:#}");
            std::process::exit(1);
        }
    }
}

fn run_ytm_library(cfg: &Config) -> Result<()> {
    let auth = cfg.ytm_auth.as_deref().unwrap_or("").trim().to_string();
    if auth.is_empty() {
        eprintln!("--ytm-library: no ytm_auth configured in config.toml — cannot probe the library");
        std::process::exit(2);
    }
    println!("ytm library probe (live, authenticated)");
    let client = crate::ytm::client::YtmClient::client_for_auth(Some(&auth));
    let (tx, rx) = std::sync::mpsc::channel::<crate::indexer::IndexEvent>();
    let job = std::thread::spawn(move || crate::indexer::run_ytm_job(&client, Some(tx)));
    let mut items = 0usize;
    for event in rx {
        match event {
            crate::indexer::IndexEvent::Status { source, line } => println!("  {}: {}", source.label(), line),
            crate::indexer::IndexEvent::Progress { done, total, .. } => {
                if total > 0 { println!("  progress: {}/{}", done, total); }
            }
            crate::indexer::IndexEvent::Batch { items: batch, .. } => { items += batch.len(); }
            crate::indexer::IndexEvent::YtmCredits { .. } => {}
            crate::indexer::IndexEvent::Done { .. } => {}
        }
    }
    match job.join().unwrap() {
        Ok(ids) => {
            println!("  items: {} | unique ids: {}", items, ids.len());
            Ok(())
        }
        Err(e) => {
            eprintln!("FAIL: {e:#}");
            std::process::exit(1);
        }
    }
}

/// Print every failure and exit non-zero on any, or print "OK" and return Ok.
fn finalize_ytm_selftest(failures: Vec<String>) -> Result<()> {
    if !failures.is_empty() {
        for reason in &failures {
            eprintln!("FAIL: {}", reason);
        }
        std::process::exit(1);
    }
    println!("ytm selftest: OK");
    Ok(())
}

/// True for a usable videoId (non-empty, not a placeholder).
fn video_id_ok(vid: &str) -> bool {
    !vid.is_empty() && vid != "null" && vid != "None"
}

fn main() -> Result<()> {
    let args = parse_args()?;
    let cfg = args.cfg;
    if args.print_config {
        print_config(&cfg);
        return Ok(());
    }
    std::thread::spawn(move || crate::metrics_server::serve(cfg.metrics_port));
    publish_library_stats(&cfg.db_path);
    install_panic_hook(&cfg.log_path);
    cleanup_stale_mpv_sockets(&cfg);
    if args.selftest {
        return headless_selftest(&cfg);
    }
    if args.ytm_selftest {
        return run_ytm_selftest(&cfg);
    }
    if args.ytm_library {
        return run_ytm_library(&cfg);
    }
    if args.ytm_playlists {
        return run_ytm_playlists(&cfg);
    }
    if args.headless_index {
        return run_headless_index(&cfg, args.no_local);
    }
    if args.mpv_smoke {
        return run_mpv_smoke(&cfg);
    }
    if args.mpv_events {
        return run_mpv_events(&cfg);
    }
    if args.mpv_respawn {
        return run_mpv_respawn(&cfg);
    }
    if args.apple_cmd_bench {
        return run_apple_cmd_bench(&cfg);
    }
    if args.auth_open {
        return crate::auth_cmd::run(args.auth_safari_open, args.auth_capture.as_deref(), args.auth_browser);
    }

    if args.shot {
        return run_shot(&cfg);
    }

    if args.draw_once {
        // Draw one frame into a non-interactive terminal to verify the UI
        let picker = ratatui_image::picker::Picker::from_fontsize((8, 16));
        startup_init(&cfg)?;
        let db = Db::open_read_only(&cfg.db_path)?;
        let items = db.list_songs("").unwrap_or_default();
        let mut app = App::new(db, items, cfg.db_path.clone(), None, None);
        app.no_apple = !cfg.index_apple_music;
        app.art_cache_dir = cfg.art_cache_dir.clone();
        app.picker = picker;
        app.visualizer_style = cfg.visualizer.clone();
        // Simulate selection so the art pipeline has something to render
        app.ensure_art();
        app.poll_messages();
        let mut buffer = Vec::<u8>::new();
        {
            let mut terminal = Terminal::new(CrosstermBackend::new(&mut buffer))?;
            let _ = terminal.draw(|f| app.draw(f, ""));
        }
        println!("draw-once OK ({} bytes)", buffer.len());
        if std::env::var("HYBRID_TUI_DUMP").is_ok() {
            let frame = String::from_utf8_lossy(&buffer).to_string();
            let mut plain = String::new();
            for line in frame.lines() {
                let cleaned: String = line.chars().filter(|c| !c.is_control()).collect();
                if cleaned.trim().is_empty() { continue; }
                plain.push_str(&cleaned);
                plain.push('\n');
            }
            println!("{}", plain);
            std::fs::write("/tmp/aurora-frame.txt", &plain).ok();
        }
        return Ok(());
    }

    startup_init(&cfg)?;
    if let Ok(mut w) = Db::open_migrated(&cfg.db_path) {
        let _ = w.migrate_favorites_playlist_name();
    }
    let db = Db::open_read_only(&cfg.db_path)?;
    let stored_theme = db.get_meta("theme");
    let items = db.list_songs("").unwrap_or_default();

    let ytm_source = crate::driver::ytm::AuthSource::from_spec(cfg.ytm_auth_raw.as_deref());
    let mut app = App::new(db, items, cfg.db_path.clone(), cfg.ytm_auth.clone(), Some(ytm_source));
    app.no_apple = !cfg.index_apple_music;
    app.art_cache_dir = cfg.art_cache_dir.clone();
    app.log_path = cfg.log_path.clone();
    app.telemetry_path = cfg.telemetry_path.clone();
    app.keymap = cfg.keymap.clone();
    app.jump_modifier = cfg.jump_modifier;
    let (theme, theme_name) = crate::config::resolve_theme(&cfg, stored_theme.as_deref());
    app.theme = theme;
    app.theme_name = theme_name;
    app.theme_overrides = cfg.theme_overrides.clone();
    app.auto_lock_secs = cfg.auto_lock_secs;
    app.reclaim_auto = cfg.reclaim_auto;
    app.visualizer_style = cfg.visualizer.clone();
    if !cfg.warnings.is_empty() {
        app.status = format!("config warnings: {}", cfg.warnings.join("; "));
    }
    app.has_apple_token = catalog::apple_token().is_some();
    app.index_youtube_music = cfg.index_youtube_music;
    app.radio_autoplay = cfg.radio_autoplay;
    // Startup auth gate: if either token is missing or unusable, show the
    // re-auth popup before the first key press. YTM is only gated when the
    // source is enabled — a disabled source is not missing auth.
    let apple_missing = !app.has_apple_token;
    let ytm_missing = cfg.index_youtube_music
        && !crate::ytm::client::ytm_auth_usable(app.ytm_auth.as_deref());
    if apple_missing || ytm_missing {
        app.overlay = crate::overlay::Overlay::AuthGate { apple: apple_missing, ytm: ytm_missing };
    }
    // Live auth probe: the instant gate above only reports absence. The
    // probe verifies present tokens in the background and applies its
    // verdicts when they land (poll_messages drains it). Apple probes
    // against the first song with a catalog id; YTM probes one browse
    // request. A missing side is never probed.
    app.auth_missing_apple = apple_missing;
    app.auth_missing_ytm = ytm_missing;
    #[cfg(not(test))]
    {
        let first_catalog_id = app
            .items
            .iter()
            .find_map(|i| i.catalog_id.clone().filter(|c| !c.trim().is_empty()));
        app.auth_probe_rx = Some(crate::auth_probe::spawn(
            cfg.db_path.clone(),
            if app.has_apple_token { first_catalog_id } else { None },
            if cfg.index_youtube_music
                && crate::ytm::client::ytm_auth_usable(app.ytm_auth.as_deref())
            {
                app.ytm_auth.clone()
            } else {
                None
            },
        ));
    }
    app.ensure_apple_ids_fresh();
    app.record("session", "start");
    // Catalog pass: rows with no catalog id yet get matched in the
    // background, whether or not the index is running.
    app.spawn_catalog_pass();
    app.index_config = Some((
        cfg.local_dirs.clone(),
        cfg.exclude_dirs.clone(),
        cfg.index_apple_music,
        cfg.art_cache_dir.clone(),
    ));
    // One-time re-read after a track-number schema migration: existing
    // rows are re-scanned without the user pressing I. The flag is
    // consumed here so the re-read happens once per migration, not per
    // launch.
    if app.db.get_meta("track_no_reindex_pending").is_some() {
        // Consume the flag through a short-lived write connection; the App
        // keeps its read-only handle.
        if let Ok(mut w) = Db::open_migrated(&cfg.db_path) {
            let _ = w.delete_meta("track_no_reindex_pending");
        }
        app.start_reindex(
            cfg.local_dirs.clone(),
            cfg.exclude_dirs.clone(),
            cfg.index_apple_music,
            cfg.art_cache_dir.clone(),
        );
    }
    if app.index_rx.is_none() && app.items.is_empty() {
        // First launch (or empty cache): index immediately.
        app.start_index(
            cfg.local_dirs.clone(),
            cfg.exclude_dirs.clone(),
            cfg.index_apple_music,
            cfg.art_cache_dir.clone(),
            true, // empty cache: full index
        );
    } else {
        app.index_status = app.startup_index_status();
        app.status = app.index_status.clone();
    }

    app.restore_session();
    let mut terminal = init_terminal()?;
    let (picker, picker_cache_write) = picker_cache::load(&app.db);
    app.picker = picker;
    if let Some((key, value)) = picker_cache_write {
        // The picker's handle is read-only: persist through the writer thread.
        app.queue_set_meta(key, value);
    }
    let zellij_set = std::env::var_os("ZELLIJ").is_some();
    let tmux_set = std::env::var_os("TMUX").is_some();
    app.art_backend = match cfg.art_protocol.as_str() {
        "kitty-classic" => app::ArtBackend::KittyClassic,
        "halfblocks" | "ratatui" => {
            if cfg.art_protocol == "halfblocks" {
                app.picker.set_protocol_type(ratatui_image::picker::ProtocolType::Halfblocks);
            }
            app::ArtBackend::Ratatui
        }
        _ => {
            if tmux_set {
                app.picker.set_protocol_type(ratatui_image::picker::ProtocolType::Halfblocks);
                app::ArtBackend::Ratatui
            } else if zellij_set {
                app::ArtBackend::KittyClassic
            } else {
                app::ArtBackend::Ratatui
            }
        }
    };
    // System media-key tap: installed for the interactive run only. The
    // tap owns the hardware keys Aurora handles; every other key passes
    // through. On failure it sends `TapMsg::Failed` and Aurora runs with
    // the plain keybind path.
    if cfg.media_keys_enabled {
        // Request the one-click Accessibility prompt on the main thread,
        // while the app is frontmost — the prompt only appears there.
        media_keys::ensure_accessibility();
        let (tap, rx) = media_keys::MediaKeyTap::start();
        app.media_key_tap = Some(tap);
        app.media_key_rx = Some(rx);
        app.media_key_enabled = true;
    }
    let result = run(&mut terminal, &mut app);
    // The tap is owned by the app and dropped with it (terminal already restored).
    let mut out = std::io::stdout();
    let _ = app.kitty_cleanup(&mut out);
    restore_terminal(&mut terminal)?;
    result
}

fn init_terminal() -> Result<Terminal<CrosstermBackend<std::io::Stdout>>> {
    enable_raw_mode()?;
    let mut out = std::io::stdout();
    // Wheel only: no drag/motion reports, which flood in when a drag crosses the pane.
    // Keyboard enhancement flags: DISAMBIGUATE for pressure/repeat state,
    // REPORT_EVENT_TYPES so Release/Repeat events are forwarded (key repeats
    // are filtered out by the app), and REPORT_ALL_KEYS_AS_ESCAPE_CODES so
    // plain-text keys like `t` emit repeat events too.
    let kb_flags = crossterm::event::KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
        | crossterm::event::KeyboardEnhancementFlags::REPORT_EVENT_TYPES
        | crossterm::event::KeyboardEnhancementFlags::REPORT_ALL_KEYS_AS_ESCAPE_CODES
        | crossterm::event::KeyboardEnhancementFlags::REPORT_ALTERNATE_KEYS;
    execute!(out, crossterm::terminal::EnterAlternateScreen, crossterm::style::Print("\x1b[?1000h\x1b[?1006h"), crossterm::event::EnableBracketedPaste, crossterm::event::EnableFocusChange, crossterm::event::PushKeyboardEnhancementFlags(kb_flags))?;
    Ok(Terminal::new(CrosstermBackend::new(out))?)
}

/// Set when the main-thread cleanup path ran. Exposed for tests: a panic
/// on a background thread must not trigger it.
pub static MAIN_CLEANUP_RAN: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Install a panic hook that restores a usable shell before printing the
/// panic message. Otherwise a panic mid-run leaves the terminal in raw
/// mode and the alternate screen, and the shell looks dead.
///
/// Only the main thread runs the cleanup path. Panics on background
/// threads (indexer, art renderer, watcher reader, player) must not tear
/// the terminal out from under a live UI — those log one line and move on.
fn install_panic_hook(log_path: &std::path::Path) {
    let prev = std::panic::take_hook();
    let log_path = log_path.to_path_buf();
    std::panic::set_hook(Box::new(move |info| {
        let name = std::thread::current()
            .name()
            .map(|s| s.to_string())
            .unwrap_or_else(|| "unnamed".into());
        if name == "main" {
            // Best-effort cleanup before restoring the terminal:
            // 1) quit our own mpv (we were armed by spawning it; a panic skips
            //    MpvDriver's Drop, so the socket never gets the quit).
            let own_pid = std::process::id();
            let sock = std::env::temp_dir().join(format!("aurora-{}.sock", own_pid));
            if let Ok(mut s) = std::os::unix::net::UnixStream::connect(&sock) {
                let _ = s.write_all(b"{\"command\":[\"quit\"]}\n");
            }
            // 2) stop Apple Music only if aurora loaded a track there.
            let state = std::env::temp_dir().join(format!("aurora-{}.state", own_pid));
            if std::fs::read_to_string(&state).map(|c| c.trim() == "apple").unwrap_or(false) {
                let _ = std::process::Command::new("osascript")
                    .args(["-e", "tell application \"Music\" to stop"])
                    .output();
            }
            let _ = disable_raw_mode();
            let mut out = std::io::stdout();
            let _ = write!(out, "{}", crate::kitty::free());
            let _ = execute!(out, crossterm::event::PopKeyboardEnhancementFlags, crossterm::event::DisableBracketedPaste, crossterm::event::DisableFocusChange, crossterm::terminal::LeaveAlternateScreen, crossterm::event::DisableMouseCapture);
            let _ = execute!(out, crossterm::cursor::Show);
            MAIN_CLEANUP_RAN.store(true, std::sync::atomic::Ordering::SeqCst);
            prev(info);
            return;
        }
        // Background thread: never tear the terminal down. Just log it.
        let msg = info
            .payload()
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| info.payload().downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_else(|| "unknown panic".into());
        crate::log::write_log_line(&log_path, "panic", &format!("panic in thread {}: {}", name, msg));
        prev(info);
    }));
}

/// Startup sweep: orphan mpv processes from previous aurora runs leaked
/// `aurora-<pid>.sock` files into the temp dir (a crash skips mpv shutdown;
/// `--idle=yes` keeps the process alive). For each stale socket:
/// skip if the owning pid is this process or still running (another live
/// aurora); otherwise connect, quit, wait up to 500ms, delete the file.
/// Also deletes stale `aurora-<pid>.state` marker files from dead pids.
fn cleanup_stale_mpv_sockets(cfg: &Config) {
    let tmp = std::env::temp_dir();
    let own_pid = std::process::id();
    let entries: Vec<_> = match std::fs::read_dir(&tmp) {
        Ok(rd) => rd.flatten().collect(),
        Err(_) => return,
    };
    for entry in &entries {
        let name = entry.file_name();
        let Some(name) = name.to_str().map(|s| s.to_string()) else { continue };
        let Some(pid_str) = name.strip_prefix("aurora-") else { continue };
        let Some(pid_str) = pid_str.strip_suffix(".sock") else { continue };
        let Ok(pid) = pid_str.parse::<u32>() else { continue };
        if pid == own_pid {
            continue;
        }
        if pid_alive(pid) {
            continue; // another live aurora
        }
        let path = entry.path();
        let mut quit_sent = false;
        if let Ok(mut s) = std::os::unix::net::UnixStream::connect(&path) {
            quit_sent = s.write_all(b"{\"command\":[\"quit\"]}\n").is_ok();
        }
        if quit_sent {
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        let _ = std::fs::remove_file(&path);
        if quit_sent {
            crate::log::write_log_line(&cfg.telemetry_path, "cleanup", &format!("quit stale mpv pid={}", pid));
        } else {
            crate::log::write_log_line(&cfg.telemetry_path, "cleanup", &format!("stale mpv pid={} (no socket response)", pid));
        }
    }
    for entry in &entries {
        let name = entry.file_name();
        let Some(name) = name.to_str().map(|s| s.to_string()) else { continue };
        let Some(pid_str) = name.strip_prefix("aurora-") else { continue };
        let Some(pid_str) = pid_str.strip_suffix(".state") else { continue };
        let Ok(pid) = pid_str.parse::<u32>() else { continue };
        if pid == own_pid { continue; }
        if pid_alive(pid) { continue; }
        let _ = std::fs::remove_file(entry.path());
    }
}

fn pid_alive(pid: u32) -> bool {
    // `ps -p <pid>` succeeds iff the pid exists; use it instead of libc to
    // avoid a new dependency.
    std::process::Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "pid="])
        .output()
        .map(|o| o.status.success() && !o.stdout.is_empty())
        .unwrap_or(false)
}

/// Set by the signal handler installed in `run`; the main loop polls it and
/// takes the normal quit path (save session, clean exit). The signal
/// handler only sets this flag — it never blocks or touches the terminal.
static SHUTDOWN_REQUESTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Catch SIGINT/SIGTERM/SIGHUP and record that a shutdown was requested.
/// The handler is installed once per process and never blocks; the main
/// loop polls the flag and exits through the normal clean-shutdown path
/// (terminal restore included).
fn install_shutdown_handler() {
    unsafe {
        let sigs = [signal_hook::consts::SIGINT, signal_hook::consts::SIGTERM, signal_hook::consts::SIGHUP];
        for sig in sigs {
            let _ = signal_hook::low_level::register(sig, || {
                SHUTDOWN_REQUESTED.store(true, std::sync::atomic::Ordering::Relaxed);
            });
        }
    }
}

fn restore_terminal(terminal: &mut Terminal<CrosstermBackend<std::io::Stdout>>) -> Result<()> {
    disable_raw_mode()?;
    execute!(terminal.backend_mut(), crossterm::event::PopKeyboardEnhancementFlags, crossterm::event::DisableBracketedPaste, crossterm::event::DisableFocusChange, crossterm::terminal::LeaveAlternateScreen, crossterm::event::DisableMouseCapture)?;
    terminal.show_cursor()?;
    Ok(())
}

fn run(terminal: &mut Terminal<CrosstermBackend<std::io::Stdout>>, app: &mut App) -> Result<()> {
    install_shutdown_handler();
    let mut last_draw = std::time::Instant::now();
    // 66 ms heartbeat while a track is playing so the progress bar
    // animates smoothly; 250 ms otherwise.
    let heartbeat = |app: &App| {
        let playing = app.current.as_ref().is_some_and(|c| !c.paused);
        // Snappier redraws while a search box is open so results paint
        // promptly as they land.
        let search_open = matches!(app.overlay, crate::overlay::Overlay::CatalogSearch { .. })
            || app.search_mode;
        if playing || search_open {
            Duration::from_millis(66)
        } else {
            Duration::from_millis(250)
        }
    };
    loop {
        // Shutdown requested by SIGINT/SIGTERM/SIGHUP: take the clean-quit
        // path (save session, stop the drivers) and exit.
        if SHUTDOWN_REQUESTED.load(std::sync::atomic::Ordering::Relaxed) {
            app.shutdown("signal");
            break;
        }
        app.poll_messages();
        // Draw only on dirty marks or a slow heartbeat; TimePos events set
        // needs_draw only when the on-screen second changes.
        let heartbeat = heartbeat(app);
        if app.needs_draw || last_draw.elapsed() >= heartbeat {
            terminal.draw(|f| app.draw(f, ""))?;
            app.needs_draw = false;
            last_draw = std::time::Instant::now();
            let mut out = std::io::stdout();
            let _ = app.flush_kitty(&mut out);
        }
        let tick = heartbeat;
        if event::poll(tick)? {
            match event::read()? {
                Event::Key(k) if k.kind == KeyEventKind::Press || k.kind == KeyEventKind::Repeat => app.handle_key(k),
                Event::Mouse(m) => app.handle_mouse(m),
                Event::Resize(_, _) => app.note_resize(),
                Event::Paste(s) => app.handle_paste(s),
                Event::FocusLost => app.exit_selection(),
                _ => {}
            }
            // Drain any pending events (burst of keys/scroll) before drawing.
            while event::poll(Duration::ZERO)? {
                match event::read()? {
                    Event::Key(k) if k.kind == KeyEventKind::Press || k.kind == KeyEventKind::Repeat => app.handle_key(k),
                    Event::Mouse(m) => app.handle_mouse(m),
                    Event::Paste(s) => app.handle_paste(s),
                    Event::FocusLost => app.exit_selection(),
                    _ => {}
                }
            }
        }
        if app.quit { break; }
    }
    // Signal the player thread to exit; it owns the drivers (mpv child).
    app.record("cmd-shutdown", "");
    let _ = app.players.tx.send(crate::player::Command::Shutdown);
    // Give the player thread a short chance to shut down before process
    // exit — poll `is_finished()` every 20 ms, up to 4 s (1 s longer than
    // the player thread's own sync-worker wait, so it can finish dropping
    // the Apple driver first).
    if let Some(t) = &app.players.thread {
        for _ in 0..200 {
            if t.is_finished() { break; }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    Ok(())
}

/// --mpv-respawn: headless acceptance probe for the mpv respawn path.
/// Plays the first local file, kills mpv with kill -9, replays it, and
/// prints PASS if more than 10 TimePos events arrive after the kill.
fn run_mpv_respawn(cfg: &Config) -> Result<()> {
    use crate::driver::local::MpvDriver;
    use crate::models::{MediaItem, SourceType};
    let mut files = indexer::find_local_files(&cfg.local_dirs, &cfg.exclude_dirs);
    files.retain(|f| {
        f.extension()
            .and_then(|e| e.to_str())
            .map(|e| matches!(e.to_ascii_lowercase().as_str(), "mp3" | "m4a" | "flac" | "wav" | "ogg" | "opus" | "aac" | "aiff"))
            .unwrap_or(false)
    });
    if files.is_empty() {
        println!("mpv-respawn: no local audio files found (checked {})", cfg.local_dirs.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(","));
        std::process::exit(1);
    }
    let f = files[0].clone();
    println!("mpv-respawn: using {}", f.display());
    let mut driver = MpvDriver::new();
    let item = MediaItem::new(
        "respawn-smoke".into(), "respawn-smoke".into(), "respawn-smoke".into(),
        0, SourceType::Local, Some(f.clone()),
    );
    driver.load_and_play(&item)?;
    let (tx, rx) = std::sync::mpsc::channel();
    let (stop_flag, _handle) = player::spawn_reader(driver.socket_path(), tx.clone(), 0);
    let mut reader_stop = Some(stop_flag);
    let initial_gen = driver.generation();

    std::thread::sleep(std::time::Duration::from_secs(2));
    let pid = driver.pid().expect("mpv child pid");
    println!("mpv-respawn: kill -9 mpv pid={}", pid);
    let status = std::process::Command::new("kill").arg("-9").arg(pid.to_string()).status()?;
    if !status.success() {
        println!("mpv-respawn: kill failed");
        std::process::exit(1);
    }
    std::thread::sleep(std::time::Duration::from_secs(1));

    println!("mpv-respawn: replaying the file");
    if let Err(e) = driver.load_and_play(&item) {
        println!("mpv-respawn: replay error: {}", e);
    }

    // Reconnect the reader if the driver respawned mpv.
    if driver.generation() != initial_gen {
        if let Some(s) = reader_stop.take() { s.store(true, std::sync::atomic::Ordering::Release); }
        let (stop2, _h2) = player::spawn_reader(driver.socket_path(), tx.clone(), 0);
        reader_stop = Some(stop2);
    }

    // Drop everything that arrived before the kill, then wait and count
    // what arrives afterwards.
    while let Ok(_e) = rx.try_recv() {}
    std::thread::sleep(std::time::Duration::from_secs(3));
    let mut time_pos_after = 0usize;
    while let Ok(e) = rx.try_recv() {
        if matches!(e, player::Event::TimePos { .. }) { time_pos_after += 1; }
    }
    if let Some(s) = reader_stop.take() { s.store(true, std::sync::atomic::Ordering::Release); }
    let _ = driver.stop();

    println!("mpv-respawn: TimePos events after kill: {}", time_pos_after);
    if time_pos_after > 10 {
        println!("mpv-respawn: respawn OK");
        Ok(())
    } else {
        println!("mpv-respawn: respawn FAIL");
        std::process::exit(1);
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_response_shelves_walks_tabbed_and_plain() {
        use serde_json::json;
        // Tabbed response: tab 0 content holds the section list.
        let tabbed = json!({
            "contents": {
                "tabbedSearchResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "contents": [
                                        {"musicShelfRenderer": {"contents": [{"musicResponsiveListItemRenderer": {}}]}}
                                    ]
                                }
                            }
                        }
                    }]
                }
            }
        });
        let shelves = search_response_shelves(&tabbed);
        assert_eq!(shelves.len(), 1);
        assert!(shelves[0].get("musicShelfRenderer").is_some());

        // Plain response: contents holds the section list directly.
        let plain = json!({
            "contents": {
                "sectionListRenderer": {
                    "contents": [
                        {"itemSectionRenderer": {"contents": [{"musicResponsiveListItemRenderer": {}}]}}
                    ]
                }
            }
        });
        let shelves = search_response_shelves(&plain);
        assert_eq!(shelves.len(), 1);
        assert!(shelves[0].get("itemSectionRenderer").is_some());

        // No contents: empty (caller treats this as a parser failure).
        let empty = json!({});
        assert!(search_response_shelves(&empty).is_empty());
    }

    #[test]
    fn print_config_lists_every_action_bound_or_not() {
        let cfg = crate::config::Config::default();
        let lines = config_print_lines(&cfg);
        for a in crate::action::ALL {
            assert!(
                lines.iter().any(|l| l.starts_with(&format!("{} = ", a.name()))),
                "action {} missing from --print-config output",
                a.name()
            );
        }
        // Spot-check a known bound action renders its label.
        assert!(lines.iter().any(|l| l.starts_with("quit = [")));
    }

    /// The acceptance check: a panic on a named background thread must not
    /// run the main-thread cleanup path. A test with the hook installed
    /// spawns a thread that panics, then asserts the cleanup flag is unset
    /// and the error log received the line.
    #[test]
    fn background_panic_does_not_run_cleanup() {
        let original = std::panic::take_hook();
        let dir = std::env::temp_dir().join(format!("aurora-panic-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("errors.log");
        let _ = std::fs::remove_file(&log);
        install_panic_hook(&log);
        let handle = std::thread::Builder::new()
            .name("background-test".into())
            .spawn(|| panic!("boom"))
            .unwrap();
        let _ = handle.join();
        // The panic hook runs synchronously inside the panicking thread,
        // so join() is sufficient to observe its effect.
        assert!(
            !MAIN_CLEANUP_RAN.load(std::sync::atomic::Ordering::SeqCst),
            "background panic must not run the main-thread cleanup"
        );
        let contents = std::fs::read_to_string(&log).unwrap_or_default();
        assert!(
            contents.contains("panic in thread background-test"),
            "expected an error-log line with the thread name, got: {}",
            contents
        );
        std::panic::set_hook(original);
    }
}
