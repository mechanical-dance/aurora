mod app;
mod art;
mod config;
mod db;
mod log;
mod driver;
mod indexer;
mod nav;
mod models;
mod orchestrator;

use std::time::Duration;

use anyhow::{Context, Result};
use ratatui::{backend::CrosstermBackend, Terminal};
use crossterm::event::{self, Event, KeyEventKind};
use crossterm::{execute, terminal::{enable_raw_mode, disable_raw_mode}};

use crate::app::App;
use crate::driver::Driver;
use crate::config::Config;
use crate::db::Db;

fn print_usage() {
    eprintln!(
        "hybrid-tui — unified macOS TUI music player\n\
         \n\
         USAGE:\n  hybrid-tui [OPTIONS]\n\n\
         OPTIONS:\n  --selftest    Run headless sanity checks (db, index, artifacts) and exit\n  --no-apple    Skip Apple Music indexing
  --no-local    Skip local file indexing\n  --dirs DIR[,DIR]  Override local directories to scan\n  --help         Show this help"
    );
}

fn parse_args() -> Result<(Config, bool, bool, bool, bool, bool, bool)> {
    let mut selftest = false;
    let mut no_apple = false;
    let mut no_local = false;
    let mut draw_once = false;
    let mut mpv_smoke = false;
    let mut headless_index = false;
    let mut dirs: Option<Vec<std::path::PathBuf>> = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--selftest" => selftest = true,
            "--index" => headless_index = true,
            "--draw-once" => draw_once = true,
            "--mpv-smoke" => mpv_smoke = true,
            "--no-apple" => no_apple = true,
            "--no-local" => no_local = true,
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
    if let Some(d) = dirs { cfg.local_dirs = d; }
    Ok((cfg, selftest, no_apple, no_local, draw_once, mpv_smoke, headless_index))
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
    // ffprobe pipeline without touching the whole library.
    let mut probe_items = 0usize;
    let mut probe_art = 0usize;
    for d in &cfg.local_dirs {
        let files = indexer::find_local_files(std::slice::from_ref(d));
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

    // Fresh apple cache: drop old apple rows so deleted tracks don't linger.
    if cfg.index_apple_music {
        let old = db.delete_source(models::SourceType::AppleMusic)?;
        println!("  removed {} old apple rows", old);
    }

    let (tx, rx) = std::sync::mpsc::channel();
    let cache_dir = cfg.art_cache_dir.clone();
    let dirs = if no_local { Vec::new() } else { cfg.local_dirs.clone() };
    let apple = cfg.index_apple_music;
    let handle = std::thread::spawn(move || {
        indexer::run_index(dirs, apple, cache_dir, Some(tx))
    });
    let mut live_paths: std::collections::HashSet<std::path::PathBuf> = std::collections::HashSet::new();
    let mut apple_items = 0usize;
    loop {
        match rx.recv_timeout(std::time::Duration::from_secs(300)) {
            Ok(ev) => match ev {
                indexer::IndexEvent::Batch(items) => {
                    for item in &items {
                        let _ = db.upsert_media(item);
                    }
                    apple_items += items.iter().filter(|i| matches!(i.source_type, models::SourceType::AppleMusic)).count();
                }
                indexer::IndexEvent::Status(s) => println!("  {}", s),
                indexer::IndexEvent::Done { live_paths: lp } => {
                    live_paths = lp;
                    break;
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
    Ok(())
}

fn run_mpv_smoke(cfg: &Config) -> Result<()> {
    let mut files = indexer::find_local_files(&cfg.local_dirs);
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

fn main() -> Result<()> {
    let (cfg, selftest, _no_apple, _no_local, draw_once, mpv_smoke, headless_index) = parse_args()?;
    if selftest {
        return headless_selftest(&cfg);
    }
    if headless_index {
        return run_headless_index(&cfg, _no_local);
    }
    if mpv_smoke {
        return run_mpv_smoke(&cfg);
    }

    if draw_once {
        // Draw one frame into a non-interactive terminal to verify the UI
        let db = Db::open(&cfg.db_path)?;
        let items = db.list("").unwrap_or_default();
        let mut app = App::new(db, items, cfg.sync_interval_secs);
        // Simulate selection so the art pipeline has something to render
        app.ensure_art(40, 12);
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
            std::fs::write("/tmp/hybrid-tui-frame.txt", &plain).ok();
        }
        return Ok(());
    }

    let db = Db::open(&cfg.db_path)?;
    let items = db.list("").unwrap_or_default();

    let mut app = App::new(db, items, cfg.sync_interval_secs);
    app.log_path = cfg.log_path.clone();
    app.telemetry_path = cfg.telemetry_path.clone();
    app.record("session", "start");
    app.index_config = Some((
        cfg.local_dirs.clone(),
        cfg.index_apple_music,
        cfg.art_cache_dir.clone(),
    ));
    if app.items.is_empty() {
        // First launch (or empty cache): index immediately.
        app.start_index(
            cfg.local_dirs.clone(),
            cfg.index_apple_music,
            cfg.art_cache_dir.clone(),
        );
    } else {
        app.index_status = "press i to re-index".to_string();
        app.status = app.index_status.clone();
    }

    let mut terminal = init_terminal()?;
    let result = run(&mut terminal, &mut app);
    restore_terminal(&mut terminal)?;
    result
}

fn init_terminal() -> Result<Terminal<CrosstermBackend<std::io::Stdout>>> {
    enable_raw_mode()?;
    let mut out = std::io::stdout();
    execute!(out, crossterm::terminal::EnterAlternateScreen)?;
    Ok(Terminal::new(CrosstermBackend::new(out))?)
}

fn restore_terminal(terminal: &mut Terminal<CrosstermBackend<std::io::Stdout>>) -> Result<()> {
    disable_raw_mode()?;
    execute!(terminal.backend_mut(), crossterm::terminal::LeaveAlternateScreen)?;
    terminal.show_cursor()?;
    Ok(())
}

fn run(terminal: &mut Terminal<CrosstermBackend<std::io::Stdout>>, app: &mut App) -> Result<()> {
    let mut tick = Duration::from_millis(150);
    loop {
        app.poll_messages();
        app.maybe_sync();
        terminal.draw(|f| app.draw(f, ""))?;
        if event::poll(tick)? {
            if let Event::Key(k) = event::read()? {
                if k.kind == KeyEventKind::Press {
                    app.handle_key(k);
                }
            }
        }
        if app.quit { break; }
        tick = Duration::from_millis(150);
    }
    Ok(())
}

