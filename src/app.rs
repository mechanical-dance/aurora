use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};

use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph},
    Frame,
};

use crate::art::{spawn_load, spawn_apple_art, music_is_running, album_art_key, fetch_apple_art};
use crate::catalog::{self, CatalogMsg};
use crate::lyrics::{self, Lyrics};
use ratatui_image::protocol::StatefulProtocol;
use crate::db::Db;
use crate::indexer;
use crate::models::{MediaItem, SourceType};
use crate::orchestrator::PredictiveClock;
use crate::action::{default_keymap, Action, KeyCombo, Keymap};
use crate::overlay::{self, Overlay};
use crate::nav::{self, Drill, Nav, RowKind, Section, ViewRow};

pub enum IndexMsg {
    Status(String),
    Batch(Vec<MediaItem>),
    Done { live_paths: HashSet<PathBuf>, apple_ok: bool, apple_ids: Option<std::collections::HashSet<String>> },
    Failed(String),
}

/// Result of the deferred play-confirmation (Apple Music path). Carries the
/// target item so the event loop can apply the confirmed state.
#[derive(Clone)]
pub(crate) struct CurrentPlay {
    pub item: MediaItem,
    pub paused: bool,
    /// When set, the clock was frozen because the driver stopped: resume
    /// back here on unpause. None on a normally-playing track.
    pub resume_from: Option<f64>,
}

/// How the art pane renders. KittyClassic sends kitty graphics escapes
/// out-of-band and the pane interior stays blank; Ratatui renders in-buffer
/// via ratatui-image (optionally forced to half-blocks).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtBackend {
    Ratatui,
    KittyClassic,
}

/// Rectangles captured in the last `draw` call — hit-tested on mouse scroll.
#[derive(Debug, Clone, Copy, Default)]
pub struct Panes {
    pub list: Rect,
    pub sidebar: Rect,
    pub right: Rect,
    pub hints: Rect,
}

impl Panes {
    fn contains(&self, col: u16, row: u16) -> Option<Pane> {
        let pos = ratatui::layout::Position::new(col, row);
        if self.list.width > 0 && self.list.contains(pos) { return Some(Pane::List); }
        if self.sidebar.width > 0 && self.sidebar.contains(pos) { return Some(Pane::Sidebar); }
        if self.right.width > 0 && self.right.contains(pos) { return Some(Pane::Right); }
        if self.hints.width > 0 && self.hints.contains(pos) { return Some(Pane::Hints); }
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane { List, Sidebar, Right, Hints }

pub struct App {
    pub db: Db,
    /// Path to the SQLite database (reopened by the lyrics thread for TTML cache).
    pub db_path: std::path::PathBuf,
    /// Set once per run when an apple-token status line is shown.
    pub apple_token_hint_shown: bool,
    pub items: Vec<MediaItem>,
    pub nav: Nav,
    pub search_mode: bool,
    pub view: Vec<ViewRow>,
    pub selected: usize,
    pub current: Option<CurrentPlay>,
    pub clock: PredictiveClock,
    pub players: crate::player::PlayerHandle,
    /// Play command in flight: an event has not arrived yet.
    pub pending_load: Option<MediaItem>,
    /// End-file arrived before the Loaded event (sub-second local files).
    /// Consumed by the Loaded handler, which then calls auto_next.
    pub pending_eof: bool,
    /// Snapshot request in flight.
    pub pending_snapshot: bool,
    /// Last time-pos tick applied to the clock (local event throttle).
    /// Set when the next redraw is warranted (state change, or the
    /// whole second shown on screen moved). Consumed by the main loop.
    pub needs_draw: bool,
    pub panes: Panes,
    /// Last whole-second shown in the clock; TimePos events only set
    /// `needs_draw` when this changes.
    pub last_drawn_second: Option<u64>,
    pub art: Option<StatefulProtocol>,
    pub art_rx: Option<Receiver<anyhow::Result<image::DynamicImage>>>,
    pub art_key: Option<String>,
    pub art_cache_dir: std::path::PathBuf,
    pub picker: ratatui_image::picker::Picker,
    /// Kitty-classic state: the decoded image, its cache-file key, the
    /// last-placed rect, and what we last attempted to place.
    pub art_image: Option<image::DynamicImage>,
    pub kitty_sent_key: Option<String>,
    pub kitty_placed: Option<ratatui::layout::Rect>,
    pub kitty_want: Option<ratatui::layout::Rect>,
    /// Cached lyrics for the current track (None while loading or if absent).
    pub lyrics: Option<Lyrics>,
    /// Per-item-id lyrics cache (None = no lyrics).
    pub lyrics_cache: std::collections::HashMap<String, Option<Lyrics>>,
    /// Line offset into the plain-text lyrics view (0 = top).
    pub lyrics_scroll: u16,
    /// Max lyrics_scroll value: wrapped line count minus pane height.
    pub lyrics_scroll_max: u16,
    /// Last item id seen by ensure_lyrics (resets lyrics_scroll on change).
    pub lyrics_last_id: Option<String>,
    /// In-flight lyrics load.
    pub lyrics_rx: Option<Receiver<(String, Option<Lyrics>, Option<String>)>>,
    pub prefetch_rx: Option<std::sync::mpsc::Receiver<String>>,
    pub prefetch_cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    pub catalog_rx: Option<std::sync::mpsc::Receiver<CatalogMsg>>,
    pub art_backend: ArtBackend,
    /// Deferred play-confirmation channel: after load_and_play we wait
    /// ~1.5s and only then trust the state Music.app reports.
    pub index_rx: Option<Receiver<IndexMsg>>,
    pub index_status: String,
    pub status: String,
    /// Visible error persisting until a key is pressed (or play succeeds).
    pub error: Option<String>,
    /// Timestamped error log path; set once from main.
    pub log_path: std::path::PathBuf,
    /// Append-only telemetry log for monitoring playback from another process.
    pub telemetry_path: std::path::PathBuf,
    pub quit: bool,
    pub index_config: Option<(Vec<PathBuf>, Vec<PathBuf>, bool, PathBuf)>,
    /// The active queue built from the visible song rows. None when nothing
    /// is loaded or the visible list is empty.
    /// One-shot seek request: set by the resume-track in toggle_pause, then
    /// sent to the driver after the next load confirms.
    pub pending_seek: Option<f64>,
    pub queue: Option<crate::queue::Queue>,
    /// Playlists from the local cache (name-sorted). Loaded on entry to the Playlists section.
    pub playlists: Vec<crate::db::PlaylistSummary>,
    /// Cached per-playlist media-id lists (id → ordered media ids). Refreshed
    /// alongside `playlists`, not on every rebuild_view.
    pub playlist_items: std::collections::HashMap<String, Vec<String>>,
    /// Channel for the in-flight Apple playlist import (spawned at index Done).
    pub apple_import_rx: Option<Receiver<anyhow::Result<Vec<crate::db::ApplePlaylistImport>>>>,
    /// Visualizer toggle: false = show artwork; true = aurora waves.
    /// Defaults to on while playing.
    pub show_visualizer: bool,
    /// Show lyrics instead of art/visualizer.
    pub show_lyrics: bool,
    /// Output volume 0–100. Loaded from meta at startup, saved on change.
    pub volume: u8,
    /// Muted state, saved alongside volume.
    pub muted: bool,
    pub list_height: usize,
    pub overlay: Overlay,
    /// Two-step delete arm for a Playlists row (P4).
    pub armed_delete: Option<(String, String)>,
    pub theme: crate::theme::Theme,
    pub keymap: Keymap,
    /// Start instant for the visualizer animation clock.
    pub anim_start: std::time::Instant,
    /// Cached counts for the top bar — computed once in rebuild_view, not
    /// on every frame.
    pub cached_artist_count: usize,
    pub cached_album_count: usize,
    pub cached_art_count: usize,
    /// True once the player thread is known to be dead. All send arms
    /// short-circuit while this is set.
    pub player_dead: bool,
    /// How many ticks the current load has been confirmed with without a
    /// matching persistent ID; reset on each new load.
    pending_confirm_attempts: u8,
    /// Last state reported by the Apple watcher (e.g. "playing", "stopped").
    last_watcher_state: Option<String>,
    /// When the current Apple track first reached `pos >= dur - 0.4`; used to
    /// distinguish "stuck at the end" from "at the end" (estimated_position
    /// is capped at the duration).
    apple_end_since: Option<std::time::Instant>,
    /// Pid list of the queue window last mirrored into Music.app's
    /// `aurora queue` playlist. Re-sync only when the current item's pid
    /// is missing or near the window's end, or the window itself changed.
    pub mirror_sync_key: Option<Vec<String>>,
    /// Locked UI: ignore everything except the lock key and Ctrl+C.
    pub locked: bool,
    /// Last accepted-input instant (drives auto_lock_secs).
    last_input: std::time::Instant,
    /// Auto-lock after this many seconds without input (0 = off).
    pub auto_lock_secs: u64,
    /// Clock for the long-title marquee (reset when the selected row or the
    /// current track changes).
    marquee_since: std::time::Instant,
    /// (selected row, current track id) the marquee was started for.
    marquee_key: Option<(usize, Option<String>)>,
}

/// Live Apple-track marker so the panic hook can stop Music.app only when
/// aurora actually loaded a track there. The hook reads this file.
fn write_apple_marker() {
    let path = std::env::temp_dir().join(format!("aurora-{}.state", std::process::id()));
    let _ = std::fs::write(&path, "apple");
}

fn remove_apple_marker() {
    let path = std::env::temp_dir().join(format!("aurora-{}.state", std::process::id()));
    let _ = std::fs::remove_file(&path);
}

impl App {
    pub fn new(
        db: Db,
        items: Vec<MediaItem>,
        db_path: std::path::PathBuf,
    ) -> App {
        let mut app = App {
            db,
            db_path,
            apple_token_hint_shown: false,
            items,
            nav: Nav::default(),
            search_mode: false,
            view: Vec::new(),
            selected: 0,
            current: None,
            clock: PredictiveClock::new(),
            players: crate::player::spawn(),
            pending_load: None,
            pending_eof: false,
            pending_seek: None,
            pending_snapshot: false,
            needs_draw: true,
            panes: Panes::default(),
        last_drawn_second: None,
            art: None,
            art_rx: None,
            art_key: None,
            art_cache_dir: std::path::PathBuf::new(),
            picker: ratatui_image::picker::Picker::from_fontsize((8, 16)),
            art_image: None,
            kitty_sent_key: None,
            kitty_placed: None,
            kitty_want: None,
            lyrics: None,
            lyrics_cache: std::collections::HashMap::new(),
            lyrics_scroll: 0,
            lyrics_scroll_max: 0,
            lyrics_last_id: None,
            lyrics_rx: None,
            prefetch_rx: None,
            prefetch_cancel: None,
            catalog_rx: None,
            art_backend: ArtBackend::Ratatui,
            index_rx: None,
            index_status: String::new(),
            status: String::new(),
            error: None,
            log_path: std::path::PathBuf::from("/dev/null"),
            telemetry_path: std::path::PathBuf::from("/dev/null"),
            index_config: None,
            quit: false,
            queue: None,
            playlists: Vec::new(),
            playlist_items: std::collections::HashMap::new(),
            apple_import_rx: None,
            show_visualizer: false,
            show_lyrics: false,
            list_height: 0,
            volume: 100,
            muted: false,
            overlay: Overlay::None,
            armed_delete: None,
            theme: crate::theme::default_theme(),
            keymap: default_keymap(),
            cached_artist_count: 0,
            cached_album_count: 0,
            cached_art_count: 0,
            anim_start: std::time::Instant::now(),
            player_dead: false,
            pending_confirm_attempts: 0,
            last_watcher_state: None,
            apple_end_since: None,
            mirror_sync_key: None,
            locked: false,
            last_input: std::time::Instant::now(),
            auto_lock_secs: 0,
            marquee_since: std::time::Instant::now(),
            marquee_key: None,
        };
        // Load persisted volume (default 100). Mute is not persisted —
        // it starts off each launch.
        if let Some(v) = app.db.get_meta("volume") {
            if let Ok(n) = v.parse::<u8>() { app.volume = n.min(100); }
        }
        app.reload_playlists();
        app.rebuild_view();
        app
    }

    /// Reload the playlist cache (playlists + per-playlist item lists). Called
    /// whenever playlists change: startup, save_queue, delete_playlist, Apple import.
    fn reload_playlists(&mut self) {
        if let Ok(ps) = self.db.list_playlists() { self.playlists = ps; }
        let mut cache = std::collections::HashMap::new();
        for p in &self.playlists {
            if let Ok(ids) = self.db.playlist_items(&p.id) {
                if !ids.is_empty() { cache.insert(p.id.clone(), ids); }
            }
        }
        self.playlist_items = cache;
    }

    /// Count artists/albums/art once per data refresh — never per frame.
    pub fn recompute_counts(&mut self) {
        let mut artists = std::collections::HashSet::new();
        let mut albums = std::collections::HashSet::new();
        for it in &self.items {
            if !it.artist.trim().is_empty() { artists.insert(it.artist.trim().to_lowercase()); }
            if !it.album.trim().is_empty() { albums.insert(it.album.trim().to_lowercase()); }
        }
        self.cached_artist_count = artists.len();
        self.cached_album_count = albums.len();
        self.cached_art_count = self.db.count_art().unwrap_or(0);
    }

    /// Recompute the section view from the items + nav state.
    pub fn rebuild_view(&mut self) {
        self.view = nav::view(&self.items, &self.nav, self.queue.as_ref(), &self.playlists, &self.playlist_items);
        if self.selected >= self.view.len() {
            self.selected = self.view.len().saturating_sub(1);
        }
        self.recompute_counts();
    }

    /// Startup sweep: legacy Apple rows keyed by a library-local database ID
    /// are dead after a library rebuild. Clear them and mark the Apple scan
    /// stale (delete apple_indexed_at) so the next `i` re-scans with
    /// persistent IDs.
    pub fn ensure_apple_ids_fresh(&mut self) {
        let stale = self.db.has_legacy_apple_music_ids();
        if !stale { return; }
        let cleared = self.db.clear_apple_rows().unwrap_or(0);
        let _ = self.db.delete_meta("apple_indexed_at");
        self.items.retain(|it| it.source_type != SourceType::AppleMusic);
        self.rebuild_view();
        self.record(
            "startup",
            &format!("cleared {} Apple rows keyed by old database IDs — next i re-scans (persistent IDs)", cleared),
        );
    }

    /// Status line shown at startup when the cache is not empty:
    /// "last indexed <N> <unit> ago (<count> items) — i to re-index".
    pub fn startup_index_status(&self) -> String {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
        let ago = self.db.get_meta("last_index_completed_at")
            .and_then(|ts| ts.parse::<u64>().ok())
            .map(|epoch| now.saturating_sub(epoch));
        let count = self.db.get_meta("last_index_count").unwrap_or_else(|| self.items.len().to_string());
        let ago_str = match ago {
            Some(secs) if secs < 3600 => format!("{} minutes ago", secs / 60),
            Some(secs) if secs < 48 * 3600 => format!("{}h ago", secs / 3600),
            Some(secs) => format!("{} days ago", secs / 86400),
            None => "never".to_string(),
        };
        format!("last indexed {} ({} items) — i to re-index", ago_str, count)
    }

    // ---------- indexer ----------

    pub fn start_index(&mut self, dirs: Vec<PathBuf>, exclude_dirs: Vec<PathBuf>, apple: bool, cache_dir: PathBuf, force: bool) {
        if self.index_rx.is_some() {
            self.index_status = "indexing…".to_string();
            return;
        }
        // Incremental mode: skip local files already in the cache.
        // Apple Music is re-scanned only when stale (>24h) or forced.
        if force { let _ = self.db.reset_empty_catalog_ids(); }
        let skip_existing = if force { None } else { Some(self.db.existing_local_files()) };
        let apple_stale = self.apple_scan_stale();
        let apple = apple && (force || apple_stale);
        let (tx, rx) = channel();
        self.index_rx = Some(rx);
        self.index_status = "indexing…".to_string();
        self.record("index-start", &format!("force={} incremental={} apple={}", force, !force, apple));
        std::thread::spawn(move || {
            let tx2 = tx.clone();
            let (events_tx, events_rx) = channel();
            let fwd = std::thread::spawn(move || {
                while let Ok(ev) = events_rx.recv() {
                    let msg = match ev {
                        indexer::IndexEvent::Batch(items) => IndexMsg::Batch(items),
                        indexer::IndexEvent::Status(s) => IndexMsg::Status(s),
                        indexer::IndexEvent::Done { live_paths, apple_ok, apple_ids } => IndexMsg::Done { live_paths, apple_ok, apple_ids },
                    };
                    if tx2.send(msg).is_err() { return; }
                }
            });
            let msg = match indexer::run_index_incremental(dirs, apple, cache_dir, exclude_dirs, skip_existing, Some(events_tx)) {
                Ok(()) => None,
                Err(e) => Some(e),
            };
            fwd.join().ok();
            if let Some(e) = msg {
                let _ = tx.send(IndexMsg::Failed(e.to_string()));
            }
        });
    }

    /// True when the stored "apple_indexed_at" is missing, older than 24h, or
    /// Music.app's track count differs from the DB's. Used to skip a fresh
    /// Apple re-scan on `i`.
    fn apple_scan_stale(&self) -> bool {
        if let Some(n) = music_track_count() {
            if n != self.db.count_apple().unwrap_or(0) { return true; }
        }
        let Some(ts) = self.db.get_meta("apple_indexed_at") else { return true; };
        let Some(epoch) = ts.parse::<u64>().ok() else { return true; };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
        now.saturating_sub(epoch) > 24 * 60 * 60
    }

    fn apply_index_batch(&mut self, items: Vec<MediaItem>) {
        let _ = self.db.upsert_many(&items);
        self.index_status = "indexing…".to_string();
        self.refresh_list();
    }

    fn handle_index_msg(&mut self, msg: IndexMsg) {
        self.needs_draw = true;
        match msg {
            IndexMsg::Status(s) => { self.index_status = s; return; }
            IndexMsg::Batch(items) => {
                self.apply_index_batch(items);
            }
            IndexMsg::Done { live_paths, apple_ok, apple_ids } => {
                if apple_ok {
                    let (tx, rx) = channel();
                    self.apple_import_rx = Some(rx);
                    std::thread::spawn(move || {
                        let _ = tx.send(indexer::fetch_apple_playlists());
                    });
                    self.spawn_art_prefetch();
                    self.spawn_catalog_pass();
                }
                if let Err(e) = self.db.remove_stale_local(&live_paths) {
                    self.set_error("index", &format!("apply failed: {}", e));
                    self.index_status = format!("index apply failed: {}", e);
                    return;
                }
                if let Some(ref cfg) = self.index_config {
                    if let Err(e) = self.db.remove_excluded_local(&cfg.0, &cfg.1) {
                        self.record("index", &format!("remove_excluded_local: {}", e));
                    }
                }
                if let Some(ids) = &apple_ids {
                    let _ = self.db.remove_stale_apple(ids);
                }
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
                if apple_ok {
                    let _ = self.db.set_meta("apple_indexed_at", &now.to_string());
                }
                let _ = self.db.set_meta("last_index_completed_at", &now.to_string());
                self.refresh_list();
                let _ = self.db.set_meta("last_index_count", &self.items.len().to_string());
                self.index_rx = None;
                self.index_status = format!("indexed {} items (just now)", self.items.len());
                self.status = self.index_status.clone();
                self.record("index-done", &format!("{} items", self.items.len()));
            }
            IndexMsg::Failed(e) => {
                self.index_rx = None;
                self.index_status = format!("index failed: {}", e);
                self.set_error("index", &e);
                self.status = self.index_status.clone();
            }
        }
    }

    fn refresh_list(&mut self) {
        self.items = self.db.list("").unwrap_or_default();
        self.rebuild_view();
    }

    // ---------- playback ----------

    /// Used by --shot to exercise the playing pipeline without playing sound.
    pub fn play_item_for_shot(&mut self, item: &MediaItem) {
        self.build_queue_for(&item.id);
    }

    /// Build a queue from the currently visible song rows. `current_item_id`
    /// is the track that was just pressed.
    fn build_queue_for(&mut self, current_item_id: &str) {
        let mut rows: Vec<MediaItem> = Vec::new();
        let mut start = 0usize;
        for row in self.view.iter() {
            if row.kind != RowKind::Song { continue; }
            if let Some(idx) = row.item_idx {
                if let Some(it) = self.items.get(idx).cloned() {
                    if it.id == current_item_id { start = rows.len(); }
                    rows.push(it);
                }
            }
        }
        if rows.is_empty() {
            // Fallback: queue = full library
            rows = self.items.clone();
            start = rows.iter().position(|it| it.id == current_item_id).unwrap_or(0);
        }
        self.queue = Some(crate::queue::Queue::new(rows, start));
    }

    /// Resolve the MediaItem a view row currently points at.
    fn row_item(&self, row: &nav::ViewRow) -> Option<MediaItem> {
        if let Some(qi) = row.queue_idx {
            return self.queue.as_ref().and_then(|q| q.items.get(qi).cloned());
        }
        if let Some(idx) = row.item_idx {
            return self.items.get(idx).cloned();
        }
        None
    }

    /// Apple queue window for mirroring into Music.app: up to 10 Apple
    /// items before the current pos, plus the Apple items from pos forward
    /// (stopping at the first non-Apple item, max 50).
    fn mirrored_window(&self) -> Vec<(usize, MediaItem)> {
        let Some(q) = self.queue.as_ref() else { return Vec::new() };
        let pos = q.pos;
        let mut out: Vec<(usize, MediaItem)> = Vec::new();
        let mut before = 0usize;
        for (i, it) in q.items.iter().enumerate().take(pos).rev() {
            if before >= 10 { break; }
            if it.source_type != SourceType::AppleMusic { continue; }
            out.push((i, it.clone()));
            before += 1;
        }
        let mut after = 0usize;
        for (i, it) in q.items.iter().enumerate().skip(pos) {
            if after >= 50 { break; }
            if it.source_type != SourceType::AppleMusic { break; }
            out.push((i, it.clone()));
            after += 1;
        }
        out.sort_by_key(|(i, _)| *i);
        out
    }

    fn mirrored_window_pids(&self) -> Vec<String> {
        self.mirrored_window()
            .into_iter()
            .filter_map(|(_, it)| it.music_id.clone())
            .collect()
    }

    /// Apple pids from `start_idx` forward (stopping at the first non-Apple
    /// item, max 50) — the window to start a playlist play at a target.
    fn mirrored_window_from(&self, start_idx: usize) -> Vec<String> {
        let Some(q) = self.queue.as_ref() else { return Vec::new() };
        let mut out = Vec::new();
        let mut after = 0usize;
        for (_, it) in q.items.iter().enumerate().skip(start_idx) {
            if after >= 50 { break; }
            if it.source_type != SourceType::AppleMusic { break; }
            if let Some(pid) = it.music_id.clone() { out.push(pid); }
            after += 1;
        }
        out
    }

    /// Queue the mirror sync for the current Apple window. Called after any
    /// queue change while an Apple item is current (spec M3).
    fn queue_sync_window(&mut self) {
        let pids = self.mirrored_window_pids();
        if pids.is_empty() { return; }
        self.mirror_sync_key = Some(pids.clone());
        let _ = self.players.tx.send(crate::player::Command::QueueSync(pids));
    }

    /// Queue the mirror sync only when an Apple item is current (spec M3).
    fn queue_sync_window_if_current_apple(&mut self) {
        let is_apple = self.current.as_ref()
            .map(|c| c.item.source_type == SourceType::AppleMusic)
            .unwrap_or(false);
        if !is_apple { return; }
        self.queue_sync_window();
    }

    fn add_to_queue(&mut self) {
        let Some(row) = self.view.get(self.selected).cloned() else { return };
        let Some(item) = self.row_item(&row) else { return };
        if self.queue.as_ref().map(|q| q.items.is_empty()).unwrap_or(true) {
            self.play_item(&item);
            return;
        }
        if let Some(q) = self.queue.as_mut() {
            q.append(item.clone());
        }
        self.status = format!("added to queue: {}", item.title);
        self.rebuild_view();
        self.queue_sync_window_if_current_apple();
    }

    fn play_next(&mut self) {
        let Some(row) = self.view.get(self.selected).cloned() else { return };
        let Some(item) = self.row_item(&row) else { return };
        if self.queue.as_ref().map(|q| q.items.is_empty()).unwrap_or(true) {
            self.play_item(&item);
            return;
        }
        if let Some(q) = self.queue.as_mut() {
            q.insert_next(item.clone());
        }
        self.status = format!("playing next: {}", item.title);
        self.rebuild_view();
        self.queue_sync_window_if_current_apple();
    }

    fn queue_remove(&mut self) {
        if self.nav.section != Section::Queue { self.status = "queue view only".to_string(); return; }
        let Some(row) = self.view.get(self.selected).cloned() else { return };
        let Some(qi) = row.queue_idx else { self.status = "queue view only".to_string(); return };
        let Some(q) = self.queue.as_mut() else { return };
        if qi == q.pos {
            self.status = "can't remove the playing track".to_string();
            return;
        }
        let removed = q.remove_at(qi).unwrap();
        self.status = format!("removed from queue: {}", removed.title);
        // Selection: followed the row that was in place (which shifted).
        if self.selected >= qi && self.selected < self.view.len() {
            // view rebuilt below; just clamp selection to valid range
        }
        self.rebuild_view();
        self.queue_sync_window_if_current_apple();
    }

    fn queue_move(&mut self, delta: isize) {
        if self.nav.section != Section::Queue { self.status = "queue view only".to_string(); return }
        let Some(row) = self.view.get(self.selected).cloned() else { return };
        let Some(qi) = row.queue_idx else { self.status = "queue view only".to_string(); return };
        let len = self.queue.as_ref().map(|q| q.items.len()).unwrap_or(0);
        let target = qi as isize + delta;
        if target < 0 || target as usize >= len { return }
        if let Some(q) = self.queue.as_mut() {
            q.move_item(qi, target as usize);
        }
        self.selected = target as usize;
        self.rebuild_view();
        self.queue_sync_window_if_current_apple();
    }

    fn open_prompt_save_queue(&mut self) {
        if self.queue.as_ref().map(|q| q.items.is_empty()).unwrap_or(true) {
            self.status = "queue is empty".to_string();
            return;
        }
        self.overlay = crate::overlay::Overlay::Prompt {
            label: "save queue as".to_string(),
            text: String::new(),
            on_enter: crate::overlay::PromptAction::SaveQueue,
        };
    }

    /// Open the masked "apple token:" prompt (palette-only).
    fn open_prompt_set_apple_token(&mut self) {
        self.overlay = crate::overlay::Overlay::Prompt {
            label: "apple token".to_string(),
            text: String::new(),
            on_enter: crate::overlay::PromptAction::SetAppleToken,
        };
    }

    /// Save the media-user-token in the macOS Keychain, then re-check the
    /// current track's lyrics.
    fn save_apple_token(&mut self, text: String) {
        let token = text.trim().to_string();
        if token.is_empty() {
            self.status = "token required".to_string();
            return;
        }
        match crate::catalog::set_apple_token(&token) {
            Ok(()) => {
                self.status = "apple token saved".to_string();
                // Refresh the current track's lyrics now that a token exists.
                let id = self.current.as_ref().map(|c| c.item.id.clone());
                if let Some(id) = id {
                    self.lyrics_cache.remove(&id);
                    self.lyrics = None;
                }
                self.ensure_lyrics();
            }
            Err(e) => {
                self.status = format!("token save failed: {}", e);
            }
        }
    }

    /// Save the current queue as a local playlist (Q4).
    fn save_queue(&mut self, text: String) {
        let name = text.trim().to_string();
        if name.is_empty() {
            self.status = "queue name required".to_string();
            self.overlay = crate::overlay::Overlay::Prompt {
                label: "save queue as".to_string(),
                text: String::new(),
                on_enter: crate::overlay::PromptAction::SaveQueue,
            };
            return;
        }
        let ids: Vec<String> = self.queue.as_ref().map(|q| q.items.iter().map(|i| i.id.clone()).collect()).unwrap_or_default();
        if ids.is_empty() {
            self.status = "queue is empty".to_string();
            return;
        }
        let q_len = ids.len();
        match self.db.create_playlist(&name, &ids) {
            Ok(_) => {
                self.status = format!("saved playlist {} ({} tracks)", name, q_len);
                self.reload_playlists();
                self.rebuild_view();
            }
            Err(e) => {
                let msg = e.to_string();
                if msg.contains("playlist exists") {
                    self.status = format!("playlist exists: {}", name);
                    self.overlay = crate::overlay::Overlay::Prompt {
                        label: "save queue as".to_string(),
                        text: name.clone(),
                        on_enter: crate::overlay::PromptAction::SaveQueue,
                    };
                } else {
                    self.status = format!("save failed: {}", msg);
                    self.overlay = crate::overlay::Overlay::None;
                }
            }
        }
    }

    /// Delete a local playlist via the two-step x-again flow (P4).
    fn playlist_remove(&mut self) {
        let Some(row) = self.view.get(self.selected).cloned() else { return };
        if row.kind != RowKind::Playlist {
            self.status = "no playlist selected".to_string();
            return;
        }
        let Some(crate::nav::Drill::Playlist(id)) = row.drill else {
            self.status = "no playlist selected".to_string();
            return;
        };
        let Some(summary) = self.playlists.iter().find(|p| p.id == id).cloned() else {
            self.status = "playlist not found".to_string();
            return;
        };
        if summary.source_type == "apple_music" {
            self.status = "Apple playlists are read-only".to_string();
            return;
        }
        if self.armed_delete.as_ref().map(|(aid, _)| aid.as_str()) == Some(id.as_str()) {
            self.armed_delete = None;
            match self.db.delete_playlist(&id) {
                Ok(_) => {
                    self.status = format!("deleted playlist {}", summary.name);
                    self.reload_playlists();
                    self.rebuild_view();
                }
                Err(e) => self.status = format!("delete failed: {}", e),
            }
            return;
        }
        self.armed_delete = Some((id.clone(), summary.name.clone()));
        self.status = format!("x again to delete {}", summary.name);
    }

    fn play_item(&mut self, item: &MediaItem) {
        self.record("play", &format!("target: {} | music_id: {:?}", item.title, item.music_id));
        // Build the queue only when the item isn't in the current queue —
        // otherwise keep shuffle order and play history (next/prev/repeat
        // were driven by the queue, which already knows the right position).
        let in_queue = self.queue.as_ref()
            .map(|q| q.items.iter().any(|it| it.id == item.id))
            .unwrap_or(false);
        if !in_queue {
            self.build_queue_for(&item.id);
        } else if let Some(q) = self.queue.as_mut() {
            if q.current().map(|c| c.id.as_str()) != Some(item.id.as_str()) {
                if let Some(p) = q.items.iter().position(|it| it.id == item.id) {
                    q.pos = p;
                }
            }
        }
        // The previous track is stopped by the player-core thread before
        // the new one loads. The UI just queues the command and waits for
        // the Loaded/Error event.
        if item.source_type == SourceType::AppleMusic {
            write_apple_marker();
        } else {
            remove_apple_marker();
        }
        if self.player_dead {
            self.status = "player thread stopped".to_string();
            return;
        }
        self.status = format!("loading {}", item.title);
        if item.source_type == SourceType::AppleMusic {
            // Rebuild the window starting at the target track: drop every pid
            // before it so Music.app's playlist starts at the target.
            let start = self.queue.as_ref()
                .and_then(|q| q.items.iter().position(|it| it.id == item.id));
            let pids: Vec<String> = start
                .map(|i| self.mirrored_window_from(i))
                .unwrap_or_default();
            if !pids.is_empty() {
                self.mirror_sync_key = Some(pids.clone());
                let _ = self.players.tx.send(crate::player::Command::QueueSync(pids));
            }
            let _ = self.players.tx.send(crate::player::Command::LoadInQueue(item.clone()));
            self.record("cmd-load-in-queue", &format!("{} ({})", item.title, item.source_type));
        } else {
            self.record("cmd-load-play", &format!("{} ({})", item.title, item.source_type));
            let _ = self.players.tx.send(crate::player::Command::LoadAndPlay(item.clone()));
        }
        self.pending_load = Some(item.clone());
        self.pending_eof = false;
        self.apple_end_since = None;
        self.pending_confirm_attempts = 0;
        self.pending_snapshot = false;
        self.clear_current_belief();
    }

    /// Apply an event from the player-core thread.
    fn poll_player_events(&mut self) {
        while let Ok(evt) = self.players.rx.try_recv() {
            match &evt {
                crate::player::Event::Loaded { .. } => self.record("event-loaded", ""),
                crate::player::Event::TrackEnd { .. } => self.record("event-track-end", ""),
                crate::player::Event::Error { message, .. } => self.record("event-error", message),
                _ => {}
            }
            match evt {
                crate::player::Event::Loaded { item, position, duration } => {
                    self.needs_draw = true;
                    self.record("play", &format!("load_and_play ok: {}", item.title));
                    if item.source_type == SourceType::AppleMusic {
                        // The persistent watcher process streams state every
                        // ~1s; its first tick is the confirmation. Keep the
                        // pending load — the AppleState handler performs the
                        // confirm and only then sets `current`. Do not trust
                        // the transient state observed right after the play.
                        self.record("play", &format!("expecting confirmation for: {}", item.title));
                        continue;
                    }
                    self.pending_load = None;
                    // Local playback: trust the player's reported position.
                    let mut dur = item.duration_secs as f64;
                    if duration > 0.0 { dur = duration; }
                    self.clock.on_load(position, dur);
                    self.current = Some(CurrentPlay { item: item.clone(), paused: false, resume_from: None });
                    self.status = format!("playing: {}", item.title);
                    self.apply_volume_on_load();
                    if let Some(pos) = self.pending_seek.take() {
                        let _ = self.players.tx.send(crate::player::Command::Seek(pos));
                        self.clock.hard_sync(pos, dur);
                    }
                    // End-file fired while the load was in flight (sub-second
                    // file): advance the queue now that the track is set.
                    if self.pending_eof {
                        self.pending_eof = false;
                        self.auto_next();
                    }
                }
                crate::player::Event::Snapshot { position, duration, paused, state } => {
                    self.pending_snapshot = false;
                    self.needs_draw = true;
                    // Skip stale snapshots: a load is in flight and will set
                    // everything when it lands.
                    if self.pending_load.is_some() { continue; }
                    // Stopping emits a zero snapshot with state="stopped" —
                    // that clears the belief on the UI side.
                    if state == "stopped" {
                        self.current = None;
                        self.art_rx = None;
                        self.art = None;
                        self.art_key = None;
                        self.status = "stopped".to_string();
                        continue;
                    }
                    if self.current.is_none() { continue; }
                    self.clock.hard_sync(position, duration);
                    if let Some(c) = self.current.as_mut() {
                        c.paused = paused;
                    }
                    self.clock.set_running(!paused);
                    if state == "stopped" {
                        self.current = None;
                        self.status = "stopped".to_string();
                    }
                }
                crate::player::Event::TimePos { position } => {
                    if self.pending_load.is_some() { continue; }
                    if self.current.is_none() { continue; }
                    let dur = self.clock.duration();
                    self.clock.hard_sync(position, dur);
                    // Redraw only when the whole second shown changes.
                    let sec = self.clock.estimated_position() as u64;
                    if self.last_drawn_second != Some(sec) {
                        self.last_drawn_second = Some(sec);
                        self.needs_draw = true;
                    }
                }
                crate::player::Event::PauseChanged { paused } => {
                    if self.pending_load.is_some() { continue; }
                    if self.current.is_none() { continue; }
                    if let Some(c) = self.current.as_mut() { c.paused = paused; }
                    self.clock.set_running(!paused);
                    self.needs_draw = true;
                }
                crate::player::Event::Duration { secs } => {
                    if self.pending_load.is_some() { continue; }
                    if self.current.is_none() { continue; }
                    self.clock.set_duration(secs);
                    self.needs_draw = true;
                }
                crate::player::Event::TrackEnd { reason } => {
                    // A sub-second local file can hit end-file before the
                    // Loaded event lands: remember it; the Loaded handler
                    // below advances the queue once the load is confirmed.
                    if reason == "eof" && self.pending_load.as_ref().map(|i| i.source_type != SourceType::AppleMusic).unwrap_or(false) {
                        self.pending_eof = true;
                        continue;
                    }
                    if self.pending_load.is_some() { continue; }
                    if self.current.is_none() { continue; }
                    self.needs_draw = true;
                    match reason.as_str() {
                        "eof" => {
                            self.record("track-end", &format!("eof: {}", self.current.as_ref().map(|c| c.item.title.as_str()).unwrap_or("")));
                            self.auto_next();
                        }
                        "error" => {
                            let title = self.current.as_ref().map(|c| c.item.title.clone()).unwrap_or_default();
                            let audio_error = format!("mpv could not play {}", title);
                            self.record("track-end", &format!("error: {}", title));
                            self.set_error("play", &audio_error);
                            self.auto_next();
                        }
                        _ => {}
                    }
                }
                crate::player::Event::MediaKey(key) => {
                    self.needs_draw = true;
                    match key {
                        crate::player::MediaKey::Next => self.next_item(),
                        crate::player::MediaKey::Prev => self.prev_item(),
                    }
                }
                crate::player::Event::AppleState { position, duration, state, paused, persistent_id } => {
                    self.handle_apple_state(position, duration, state, paused, persistent_id);
                }
                crate::player::Event::Error { message, context } => {
                    self.needs_draw = true;
                    if context == "load_and_play" || context == "apple watcher" {
                        self.pending_load = None;
                    }
                    self.pending_snapshot = false;
                    self.record("play", &format!("FAILED ({}): {}", context, message));
                    self.set_error(
                        if context == "mpv reader" { "mpv" } else { "play" },
                        &message,
                    );
                    if context == "load_and_play" || context == "apple watcher" {
                        self.clear_current_belief();
                    }
                    // C1: local track whose mpv reader died — freeze clock,
                    // allow space-to-resume (same mode as A6 notrunning).
                    if context == "mpv reader" && self.current.is_some() {
                        if let Some(c) = self.current.as_ref() {
                            if c.item.source_type == SourceType::Local {
                                let pos = self.clock.estimated_position();
                                self.clock.set_running(false);
                                self.pending_seek = None;
                                let mut c = c.clone();
                                c.resume_from = Some(pos);
                                c.paused = true;
                                self.current = Some(c);
                                self.status = "mpv stopped — space to resume".to_string();
                            }
                        }
                    }
                }
            }
        }
        if matches!(
            self.players.rx.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Disconnected)
        ) {
            self.handle_player_disconnect();
        }
    }

    /// Player thread died. Mark dead, set the error, restart aurora once
    /// (live path only), and stop sending commands.
    fn handle_player_disconnect(&mut self) {
        if self.player_dead {
            return;
        }
        self.player_dead = true;
        self.pending_load = None;
        self.clear_current_belief();
        self.set_error("player", "player thread stopped — restart aurora");
    }

    pub fn play_selected(&mut self) {
        let Some(row) = self.view.get(self.selected).cloned() else {
            self.status = "nothing to play".to_string();
            return;
        };
        match row.kind {
            RowKind::Song => {
                if let Some(qi) = row.queue_idx {
                    if let Some(q) = self.queue.as_mut() {
                        if qi < q.items.len() {
                            let already_current = q.pos == qi
                                && self.current.as_ref().map(|c| c.item.id == q.items[qi].id).unwrap_or(false);
                            if already_current { return; }
                            let item = q.items[qi].clone();
                            q.pos = qi;
                            self.play_item(&item);
                            self.sync_selection_to_current();
                        }
                    }
                } else if let Some(idx) = row.item_idx {
                    if let Some(item) = self.items.get(idx).cloned() {
                        self.play_item(&item);
                        self.sync_selection_to_current();
                    }
                }
            }
            RowKind::Artist | RowKind::Album | RowKind::Playlist => {
                if let Some(drill) = row.drill.clone() {
                    self.nav.section = match drill {
                        Drill::Artist(_) => Section::Artists,
                        Drill::Album(_) => Section::Albums,
                        Drill::Playlist(_) => Section::Playlists,
                    };
                    self.nav.drill = Some(drill);
                    self.nav.search.clear();
                    self.search_mode = false;
                    self.rebuild_view();
                    self.selected = 0;
                }
            }
            RowKind::Header => {
                if self.nav.drill.is_some() {
                    self.nav.drill = None;
                    self.rebuild_view();
                    self.selected = 0;
                }
            }
        }
    }

    

    // R2: write session state to meta (or delete it when nothing is playing).
    /// Restore the session saved on quit (R3): rebuild the queue from the
    /// saved ids and either re-attach to Music.app or set the current track
    /// paused with `resume_from`. Skips silently when the session is missing
    /// or unparsable or the item is gone from the library.
    pub fn restore_session(&mut self) {
        let Some(state) = crate::session::load(&self.db) else { return };
        let Some(item) = self.items.iter().find(|i| i.id == state.item_id).cloned() else { return };

        let mut queue_ids: Vec<String> = state.queue_ids.iter()
            .filter(|id| self.items.iter().any(|i| &i.id == *id))
            .cloned()
            .collect();
        if !queue_ids.contains(&item.id) { queue_ids.push(item.id.clone()); }
        let items: Vec<MediaItem> = queue_ids.iter()
            .filter_map(|id| self.items.iter().find(|i| &i.id == id).cloned())
            .collect();
        if items.is_empty() { return; }
        let original_ids = state.original_ids.as_ref().map(|v| v.iter()
            .filter(|id| self.items.iter().any(|i| &i.id == *id))
            .cloned()
            .collect::<Vec<String>>());
        let pos = items.iter().position(|i| i.id == item.id).unwrap_or(0);
        let repeat = match state.repeat.as_str() {
            "all" => crate::queue::RepeatMode::All,
            "one" => crate::queue::RepeatMode::One,
            _ => crate::queue::RepeatMode::Off,
        };
        let queue = crate::queue::Queue::from_parts(
            items, original_ids, pos, state.shuffle, repeat,
        );
        self.queue = Some(queue);

        // Keep the selected row pointed at the restored track.
        self.selected = 0;
        self.rebuild_view();

        let apple_pid = item.music_id.clone();
        let reattach = item.source_type == crate::models::SourceType::AppleMusic
            && crate::art::music_is_running()
            && apple_pid.as_deref().and_then(|p| crate::art::apple_current_track_pid().map(|cur| cur == p.to_string())).unwrap_or(false);

        if reattach {
            // Paused at the saved position; the watcher corrects if Music is
            // actually playing. The clock starts stopped.
            self.current = Some(CurrentPlay { item: item.clone(), paused: true, resume_from: None });
            self.clock.hard_sync(state.position, state.duration);
            self.clock.set_running(false);
            let _ = self.players.tx.send(crate::player::Command::Attach(item.clone()));
            self.status = "reattached to Music.app".to_string();
        } else {
            self.current = Some(CurrentPlay { item: item.clone(), paused: true, resume_from: Some(state.position) });
            self.clock.hard_sync(state.position, state.duration);
            self.clock.set_running(false);
            self.status = "restored — space to resume".to_string();
        }
        self.locked = state.locked;
        self.last_input = std::time::Instant::now();
        self.sync_selection_to_current();
    }

    fn save_session(&mut self) {
        match self.current.clone() {
            Some(c) => {
                let queue_ids: Vec<String> = self.queue.as_ref().map(|q| q.items.iter().map(|i| i.id.clone()).collect()).unwrap_or_default();
                let original_ids = self.queue.as_ref().and_then(|q| q.original_ids());
                let pos = self.queue.as_ref().map(|q| q.pos).unwrap_or(0);
                let shuffle = self.queue.as_ref().map(|q| q.shuffle).unwrap_or(false);
                let repeat = self.queue.as_ref().map(|q| q.repeat.label().to_string()).unwrap_or_else(|| "off".to_string());
                let state = crate::session::SessionState {
                    item_id: c.item.id.clone(),
                    position: self.clock.estimated_position(),
                    duration: self.clock.duration(),
                    queue_ids,
                    original_ids,
                    pos,
                    shuffle,
                    repeat,
                    volume: self.volume,
                    muted: self.muted,
                    locked: self.locked,
                };
                let _ = crate::session::save(&mut self.db, &state);
            }
            None => {
                let _ = crate::session::delete(&mut self.db);
            }
        }
    }


    /// Keep the selection on the currently playing track (Song row).
    fn sync_selection_to_current(&mut self) {
        let Some(cur) = self.current.clone() else { return; };
        let q_ids: Option<Vec<String>> = self.queue.as_ref().map(|q| q.items.iter().map(|i| i.id.clone()).collect());
        if let Some(i) = self.view.iter().position(|r| {
            r.queue_idx
                .and_then(|qi| q_ids.as_ref().and_then(|ids| ids.get(qi).cloned()))
                .map(|id| id == cur.item.id)
                .unwrap_or_else(|| r.item_idx.map(|idx| self.items.get(idx).map(|it| it.id == cur.item.id).unwrap_or(false)).unwrap_or(false))
        }) {
            self.selected = i;
        }
    }

    pub fn toggle_pause(&mut self) {
        // A6: if the clock was frozen because the driver stopped, resume into
        // it: re-load the track and seek back.
        if let Some(c) = &self.current {
            if let Some(pos) = c.resume_from {
                let item = c.item.clone();
                self.pending_seek = Some(pos);
                self.play_item(&item);
                return;
            }
        }
        let paused = match &self.current {
            Some(c) => c.paused,
            None => { self.status = "nothing playing".to_string(); return; }
        };
        self.record("pause-toggle", &format!("paused={} state: {}", paused, self.current.as_ref().map(|c| c.item.title.as_str()).unwrap_or("?")));
        if self.player_dead {
            self.status = "player thread stopped".to_string();
            return;
        }
        self.record("cmd-pause", &format!("paused={}", paused));
        let _ = self.players.tx.send(if paused {
            crate::player::Command::Resume
        } else {
            crate::player::Command::Pause
        });
        if let Some(c) = self.current.as_mut() { c.paused = !paused; }
        self.clock.set_running(paused);
        self.status = if paused { "resumed".to_string() } else { "paused".to_string() };
    }

    /// Advance because the track ended (not a key press).
    fn auto_next(&mut self) {
        let next = self.queue.as_mut().and_then(|q| q.next().cloned());
        match next {
            Some(item) => {
                // The mirrored-window skip is decided by the caller
                // (auto_advance_if_needed); auto_next always plays the next.
                self.play_item(&item);
                self.sync_selection_to_current();
            }
            None => {
                let _ = self.players.tx.send(crate::player::Command::Detach);
                self.clear_current_belief();
                self.status = "end of queue".to_string();
            }
        }
    }

    pub fn next_item(&mut self) {
        if let Some(q) = self.queue.as_mut() {
            if let Some(item) = q.next() {
                let item = item.clone();
                self.play_item(&item);
                self.sync_selection_to_current();
            } else {
                self.status = "end of queue".to_string();
            }
            return;
        }
        // Fallback: no queue — wrap through full library
        if self.items.is_empty() { return; }
        let pos = match &self.current {
            Some(c) => self.items.iter().position(|i| i.id == c.item.id).unwrap_or(0),
            None => 0,
        };
        let next = self.items[(pos + 1) % self.items.len()].clone();
        self.play_item(&next);
        self.sync_selection_to_current();
    }

    pub fn prev_item(&mut self) {
        // Media keys / "previous" behavior: if we're more than 3s into the
        // track, restart it instead of going back to the previous track.
        if self.clock.estimated_position() > 3.0 {
            let dur = self.clock.duration();
            let _ = self.players.tx.send(crate::player::Command::Seek(0.0));
            self.clock.hard_sync(0.0, dur);
            return;
        }
        if let Some(q) = self.queue.as_mut() {
            if let Some(item) = q.prev() {
                let item = item.clone();
                self.play_item(&item);
                self.sync_selection_to_current();
            }
            return;
        }
        if self.items.is_empty() { return; }
        let pos = match &self.current {
            Some(c) => self.items.iter().position(|i| i.id == c.item.id).unwrap_or(0),
            None => 0,
        };
        let prev = self.items[(pos + self.items.len() - 1) % self.items.len()].clone();
        self.play_item(&prev);
        self.sync_selection_to_current();
    }

    /// Toggle shuffle on the active queue.
    pub fn toggle_shuffle(&mut self) {
        if let Some(q) = self.queue.as_mut() {
            q.toggle_shuffle();
            self.status = format!("queue: {}", q.label());
            self.queue_sync_window_if_current_apple();
        } else {
            self.status = "nothing loaded".to_string();
        }
    }

    /// Cycle repeat mode on the active queue.
    pub fn cycle_repeat(&mut self) {
        if let Some(q) = self.queue.as_mut() {
            q.cycle_repeat();
            self.status = format!("repeat: {}", q.repeat.label());
        } else {
            self.status = "nothing loaded".to_string();
        }
    }

    /// Jump relative to estimated position.
    pub fn seek_delta(&mut self, delta: f64) {
        let dur = match &self.current {
            Some(c) => (c.item.duration_secs as f64).max(self.clock.duration()),
            None => { self.status = "nothing playing".to_string(); return; }
        }.max(1.0);
        let pos = (self.clock.estimated_position() + delta)
            .max(0.0)
            .min(dur);
        if self.player_dead {
            self.status = "player thread stopped".to_string();
            return;
        }
        self.record("cmd-seek", &format!("pos={:.1}", pos));
        let _ = self.players.tx.send(crate::player::Command::Seek(pos));
        self.clock.hard_sync(pos, dur);
    }

    // ---------- sync ----------

    /// First Apple watcher tick after a load confirms playback; later
    /// ticks update the clock like a hard sync.
    fn handle_apple_state(&mut self, position: f64, duration: f64, state: String, paused: bool, persistent_id: String) {
        self.last_watcher_state = Some(state.clone());
        // A6: Music.app is not running — freeze the clock, send Detach.
        if state == "notrunning" {
            if let Some(c) = self.current.as_ref() {
                if c.item.source_type == SourceType::AppleMusic {
                    let pos = self.clock.estimated_position();
                    self.clock.set_running(false);
                    self.pending_seek = None;
                    let mut c = c.clone();
                    c.resume_from = Some(pos);
                    c.paused = true;
                    self.current = Some(c);
                    self.status = "Music.app closed — space to resume".to_string();
                    let _ = self.players.tx.send(crate::player::Command::Detach);
                    self.needs_draw = true;
                    return;
                }
            }
        }
        if let Some(item) = self.pending_load.clone() {
            self.needs_draw = true;
            let item_id = item.music_id.clone().unwrap_or_default();
            let match_id = !persistent_id.is_empty()
                && !item_id.is_empty()
                && persistent_id.eq_ignore_ascii_case(item_id.as_str());
            let state_ok = state == "playing" || state == "paused";
            if state_ok && match_id {
                self.pending_load = None;
                self.pending_confirm_attempts = 0;
                self.record(
                    "confirm",
                    &format!("state={} pos={:.1}s dur={:.1}s for: {} (persistent id {})", state, position, duration, item.title, persistent_id),
                );
                self.clock.on_load(position, duration);
                self.current = Some(CurrentPlay { item: item.clone(), paused, resume_from: None });
                self.status = format!("playing: {}", item.title);
                if let Some(pos) = self.pending_seek.take() {
                    let _ = self.players.tx.send(crate::player::Command::Seek(pos));
                    self.clock.hard_sync(pos, duration);
                }
            } else {
                // Unknown state while Music.app starts the track is not a
                // real mismatch — don't count it toward the give-up limit.
                if state != "unknown" {
                    self.pending_confirm_attempts += 1;
                }
                self.record(
                    "confirm",
                    &format!("pending tick {}/3 state={} id={}/{} for: {}", self.pending_confirm_attempts, state, persistent_id, item.music_id.as_deref().unwrap_or(""), item.title),
                );
                if self.pending_confirm_attempts >= 3 {
                    self.pending_load = None;
                    self.pending_confirm_attempts = 0;
                    self.set_error(
                        "play",
                        &format!("Music.app is playing a different track (state: {}, id: {})", state, persistent_id),
                    );
                    self.clear_current_belief();
                }
            }
        } else if let Some(c) = self.current.as_ref() {
            // No load pending: a changed persistent ID means Music.app moved
            // to a different track on its own.
            if let Some(mid) = &c.item.music_id {
                if !persistent_id.is_empty()
                    && !mid.trim().is_empty()
                    && !persistent_id.eq_ignore_ascii_case(mid)
                {
                    // Spec M3: if the new track is in our queue, follow it
                    // instead of erroring.
                    let new_id = persistent_id.trim().to_string();
                    let match_qi = self.queue.as_ref().and_then(|q| {
                        q.items.iter().position(|it| {
                            it.music_id.as_deref()
                                .map(|m| m.trim().eq_ignore_ascii_case(&new_id))
                                .unwrap_or(false)
                        })
                    });
                    if let Some(qi) = match_qi {
                        let (item, _) = {
                            let q = self.queue.as_mut().unwrap();
                            q.pos = qi;
                            (q.items[qi].clone(), qi)
                        };
                        self.current = Some(CurrentPlay { item: item.clone(), paused, resume_from: None });
                        self.clock.hard_sync(position, duration);
                        self.clock.set_running(!paused);
                        self.sync_selection_to_current();
                        self.apple_end_since = None;
                        self.record("follow", &format!("{} ({})", item.title, new_id));
                        self.status = format!("playing: {}", item.title);
                        self.needs_draw = true;
                        return;
                    }
                    let title = c.item.title.clone();
                    self.current = None;
                    self.clear_current_belief();
                    self.set_error("play", &format!("Music.app changed track outside aurora (was: {})", title));
                    return;
                }
            }
        } else if state == "playing" && !persistent_id.trim().is_empty() {
            // Neither pending nor current: adopt a track Music.app is
            // already playing that aurora lost track of.
            let new_id = persistent_id.trim().to_string();
            let match_qi = self.queue.as_ref().and_then(|q| {
                q.items.iter().position(|it| {
                    it.music_id.as_deref()
                        .map(|m| m.trim().eq_ignore_ascii_case(&new_id))
                        .unwrap_or(false)
                })
            });
            let item = match match_qi {
                Some(qi) => {
                    let q = self.queue.as_mut().unwrap();
                    q.pos = qi;
                    Some(q.items[qi].clone())
                }
                None => self.items.iter().find(|it| {
                    it.music_id.as_deref()
                        .map(|m| m.trim().eq_ignore_ascii_case(&new_id))
                        .unwrap_or(false)
                }).cloned(),
            };
            if let Some(item) = item {
                self.current = Some(CurrentPlay { item: item.clone(), paused, resume_from: None });
                self.clock.on_load(position, duration);
                self.sync_selection_to_current();
                self.apple_end_since = None;
                self.record("follow", &format!("adopt: {} ({})", item.title, new_id));
                self.status = format!("playing: {}", item.title);
                self.needs_draw = true;
                return;
            }
        }
        if self.current.is_none() { return; }
        self.clock.hard_sync(position, duration);
        if let Some(c) = self.current.as_mut() {
            c.paused = paused;
        }
        self.clock.set_running(!paused);
        let sec = self.clock.estimated_position() as u64;
        if self.last_drawn_second != Some(sec) {
            self.last_drawn_second = Some(sec);
            self.needs_draw = true;
        }
    }

    // ---------- shared messages ----------

    pub fn poll_messages(&mut self) {
        // Auto-lock after the configured idle time.
        if self.auto_lock_secs > 0 && !self.locked
            && self.last_input.elapsed() >= std::time::Duration::from_secs(self.auto_lock_secs)
        {
            self.locked = true;
            self.status = "locked".to_string();
            self.needs_draw = true;
        }
        // indexer: drain all pending messages
        if self.index_rx.is_some() {
            loop {
                match self.index_rx.as_ref().unwrap().try_recv() {
                    Ok(IndexMsg::Status(s)) => { self.index_status = s; self.needs_draw = true; }
                    Ok(msg @ IndexMsg::Batch(_)) => self.handle_index_msg(msg),
                    Ok(msg @ (IndexMsg::Done { .. } | IndexMsg::Failed(_))) => {
                        self.index_rx = None;
                        self.handle_index_msg(msg);
                        break;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(_) => { self.index_rx = None; break; }
                }
            }
        }
        // Apple playlist import in flight (spawned at index Done)
        if let Some(rx) = self.apple_import_rx.as_ref() {
            match rx.try_recv() {
                Ok(Ok(plist)) => {
                    self.apple_import_rx = None;
                    let n = plist.len();
                    match self.db.replace_apple_playlists(&plist) {
                        Ok(matched) => self.record("apple-playlists-indexed", &format!("{} playlists, {} tracks", n, matched)),
                        Err(e) => self.record("apple-playlists-failed", &e.to_string()),
                    }
                    self.reload_playlists();
                    self.rebuild_view();
                    self.needs_draw = true;
                }
                Ok(Err(e)) => {
                    self.apple_import_rx = None;
                    self.record("apple-playlists-failed", &e.to_string());
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(_) => { self.apple_import_rx = None; }
            }
        }
        // art renderer
        if let Some(rx) = self.art_rx.as_ref() {
            if let Ok(res) = rx.try_recv() {
                self.art_rx = None;
                match res {
                    Ok(img) => {
                        if self.art_backend == ArtBackend::KittyClassic {
                            self.art_image = Some(img);
                            self.art = None;
                        } else {
                            self.art = Some(self.picker.new_resize_protocol(img));
                            self.art_image = None;
                        }
                        // If this was a pending Apple-Music fetch, point
                        // art_key at the real cache file so ensure_art
                        // doesn't re-fetch every frame.
                        if let Some(ref key) = self.art_key {
                            if let Some(album_key) = key.strip_prefix("apple-album-pending:") {
                                let cache_file = self.art_cache_dir.join(format!("apple-album-{album_key}.img"));
                                self.art_key = Some(cache_file.to_string_lossy().into_owned());
                            } else if let Some(pid) = key.strip_prefix("apple-pending:") {
                                let cache_file = self.art_cache_dir.join(format!("apple-{pid}.img"));
                                self.art_key = Some(cache_file.to_string_lossy().into_owned());
                            }
                        }
                        self.needs_draw = true;
                    }
                    Err(_) => {
                        // A failed Apple fetch marks this track as art-less so ensure_art doesn't respawn osascript every frame.
                        if let Some(ref key) = self.art_key {
                            if let Some(album_key) = key.strip_prefix("apple-album-pending:") {
                                self.art_key = Some(format!("apple-album-none:{album_key}"));
                            } else if let Some(pid) = key.strip_prefix("apple-pending:") {
                                self.art_key = Some(format!("apple-none:{pid}"));
                            }
                        }
                        /* keep previous art */
                    }
                }
            }
        }
        // F4: a long-running art prefetch dies with the app.
        if self.quit {
            if let Some(c) = &self.prefetch_cancel { c.store(true, std::sync::atomic::Ordering::Relaxed); }
        }
        if let Some(rx) = self.prefetch_rx.as_ref() {
            while let Ok(s) = rx.try_recv() {
                self.index_status = s;
                self.needs_draw = true;
            }
        }
        if let Some(rx) = self.catalog_rx.as_ref() {
            loop {
                match rx.try_recv() {
                    Ok(msg) => match msg {
                        CatalogMsg::Status(s) => { self.index_status = s; self.needs_draw = true; }
                        CatalogMsg::Token(t) => { let _ = self.db.set_meta("amp_token", &t); }
                        CatalogMsg::AlbumDone { catalog_id, assignments } => {
                            for (item_id, cid) in &assignments {
                                let _ = self.db.set_catalog_id(item_id, cid);
                                let cid_opt = Some(cid.clone());
                                for it in self.items.iter_mut() {
                                    if it.id == *item_id { it.catalog_id = cid_opt.clone(); }
                                }
                                if let Some(q) = self.queue.as_mut() {
                                    for it in q.items.iter_mut() {
                                        if it.id == *item_id { it.catalog_id = cid_opt.clone(); }
                                    }
                                }
                                if let Some(c) = self.current.as_mut() {
                                    if c.item.id == *item_id { c.item.catalog_id = cid_opt.clone(); }
                                }
                                self.lyrics_cache.remove(item_id);
                                if self.current.as_ref().map(|c| c.item.id.as_str()) == Some(item_id.as_str()) {
                                    self.lyrics = None;
                                }
                            }
                            self.index_status = format!("catalog ids: album {}", catalog_id);
                        }
                    },
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => { self.catalog_rx = None; break; }
                }
            }
        }
        self.poll_player_events();
        // lyrics: drain an in-flight load
        if let Some(rx) = self.lyrics_rx.as_ref() {
            if let Ok((id, lyrics, status)) = rx.try_recv() {
                self.lyrics_rx = None;
                self.lyrics_cache.insert(id.clone(), lyrics.clone());
                if let Some(line) = status {
                    if !self.apple_token_hint_shown {
                        self.apple_token_hint_shown = true;
                        self.status = line;
                        self.needs_draw = true;
                    }
                }
                if self.current.as_ref().map(|c| c.item.id.clone()).as_deref() == Some(id.as_str()) {
                    self.lyrics = lyrics;
                    self.needs_draw = true;
                }
            }
        }
        self.ensure_lyrics();
        self.auto_advance_if_needed();
    }

    /// Handle the deferred play-confirmation after load_and_play.
    /// Auto-advance at track end.
    fn auto_advance_if_needed(&mut self) {
        // Local advance is driven by the end-file event; keep the estimated-
        // clock heuristic for Apple only (no event stream there).
        if self.pending_load.is_some() { return; }
        let Some(c) = &self.current else { return };
        if !matches!(c.item.source_type, SourceType::AppleMusic) { return; }
        let paused = c.paused;
        let (dur, pos) = (self.clock.duration(), self.clock.estimated_position());
        if paused {
            self.apple_end_since = None;
            return;
        }
        if dur <= 0.0 { return; }
        if pos >= dur - 0.4 {
            // Distinguish "stuck at the end" from "at the end": estimated_position
            // is capped at the duration, so track when we first reached the end.
            if self.apple_end_since.is_none() {
                self.apple_end_since = Some(std::time::Instant::now());
            }
            let next = self.queue.as_ref().and_then(|q| q.peek_next().cloned());
            if let Some(item) = next {
                if item.source_type == SourceType::AppleMusic {
                    let pid = item.music_id.clone().unwrap_or_default();
                    if !pid.is_empty() && self.mirrored_window_pids().contains(&pid) {
                        // Music.app advances on its own through the mirrored
                        // window — don't play the track; the AppleState
                        // branch follows it instead. Play only when the
                        // watcher reports `stopped` or the track has sat at
                        // its end for >= 3 s (stuck).
                        let watcher_stopped = self.last_watcher_state.as_deref() == Some("stopped");
                        let stuck = self.apple_end_since
                            .map(|t| t.elapsed() >= std::time::Duration::from_secs(3))
                            .unwrap_or(false);
                        if !watcher_stopped && !stuck {
                            return;
                        }
                    }
                }
            }
            // Avoid double auto-advance: auto_next will reset the clock.
            self.auto_next();
        } else {
            self.apple_end_since = None;
        }
    }

    // ---------- art pipeline ----------

    pub fn ensure_art(&mut self) {
        let Some(current) = self.current.clone() else {
            self.art_rx = None;
            self.art = None;
            self.art_key = None;
            self.art_image = None;
            self.kitty_want = None;
            return;
        };
        let item = current.item.clone();
        let mut art_path = item.art_path.clone();
        // No local artwork? Fall back to Apple Music's cached artwork.
        let pid = if item.source_type == SourceType::AppleMusic { item.music_id.clone() } else { None };
        if art_path.is_none() && pid.is_some() {
            let pid = pid.unwrap();
            let album_key = album_art_key(&item.artist, &item.album);
            let album_file = self.art_cache_dir.join(format!("apple-album-{album_key}.img"));
            let old_file = self.art_cache_dir.join(format!("apple-{pid}.img"));
            if album_file.exists() {
                art_path = Some(album_file);
            } else if old_file.exists() {
                art_path = Some(old_file);
            } else {
                let pending = format!("apple-album-pending:{album_key}");
                let none = format!("apple-album-none:{album_key}");
                if matches!(self.art_key.as_deref(), Some(k) if k == pending || k == none) {
                    return;
                } else if music_is_running() {
                    let pid2 = pid.clone();
                    let album_file2 = album_file.clone();
                    self.art_rx = Some(spawn_apple_art(album_file2.clone(), pid2));
                    self.art = None;
                    self.art_key = Some(pending);
                    return;
                }
            }
        }
        let key = art_path.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| "_none_".into());
        if self.art_key.as_deref() == Some(key.as_str()) && (self.art.is_some() || self.art_image.is_some()) { return; }
        self.art_key = Some(key);
        match art_path {
            Some(p) => { self.art_rx = Some(spawn_load(p)); self.art = None; }
            None => {
                self.art_rx = None;
                self.art = None;
            }
        }
    }

    /// One image per album that has no file yet; one at a time, using the
    /// first track's pid. Progress lines go to index_status; the thread is
    /// stopped by `prefetch_cancel` when the app quits.

    /// F5: one album-level lookup per album that still has a track with
    /// `catalog_id` NULL, then a per-track match against the album's track
    /// list. Resumable (only NULL rows); force resets "" to NULL first.
    fn spawn_catalog_pass(&mut self) {
        let rows = match self.db.untried_catalog_rows() {
            Ok(r) => r,
            Err(e) => { self.index_status = format!("catalog ids: {}", e); return; }
        };
        if rows.is_empty() { return; }
        let token = self.db.get_meta("amp_token");
        let rx = catalog::spawn_catalog_pass(rows, token);
        self.catalog_rx = Some(rx);
    }

    /// ended by `prefetch_cancel` when the app quits.
    fn spawn_art_prefetch(&mut self) {
        use std::collections::HashMap;
        let mut albums: HashMap<String, String> = HashMap::new();
        for item in &self.items {
            if item.source_type != SourceType::AppleMusic { continue; }
            let Some(pid) = item.music_id.clone() else { continue; };
            let key = album_art_key(&item.artist, &item.album);
            let album_file = self.art_cache_dir.join(format!("apple-album-{key}.img"));
            if album_file.exists() { continue; }
            albums.entry(key).or_insert(pid);
        }
        if albums.is_empty() { return; }
        let albums: Vec<(String, String)> = albums.into_iter().collect();
        let total = albums.len();
        let cache_dir = self.art_cache_dir.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.prefetch_rx = Some(rx);
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.prefetch_cancel = Some(cancel.clone());
        std::thread::spawn(move || {
            for (i, (key, pid)) in albums.iter().enumerate() {
                if cancel.load(std::sync::atomic::Ordering::Relaxed) { return; }
                if !music_is_running() { return; }
                let file = cache_dir.join(format!("apple-album-{key}.img"));
                let _ = fetch_apple_art(&file, pid);
                let _ = tx.send(format!("prefetching album art: {}/{} albums", i + 1, total));
            }
            let _ = tx.send(format!("album art prefetch complete ({}/{} albums)", total, total));
        });
    }

    /// Kick a background lyrics load for the current track (cached per
    /// item id). Resets `self.lyrics` when the track or its cache entry ends.
    pub fn ensure_lyrics(&mut self) {
        let Some(current) = self.current.as_ref() else {
            self.lyrics = None;
            self.lyrics_rx = None;
            return;
        };
        let id = current.item.id.clone();
        if self.lyrics_last_id.as_deref() != Some(id.as_str()) {
            self.lyrics_scroll = 0;
            self.lyrics_last_id = Some(id.clone());
        }
        if self.lyrics_cache.contains_key(&id) {
            self.lyrics = self.lyrics_cache.get(&id).cloned().unwrap_or(None);
            return;
        }
        if self.lyrics_rx.is_some() {
            // In-flight load for this exact item.
            return;
        }
        let rx = lyrics::spawn_load(current.item.clone(), self.db_path.clone());
        self.lyrics_rx = Some(rx);
    }

    // ---------- kitty-classic graphics ----------

    /// Write any pending kitty escape sequences and flush. Called after every
    /// `terminal.draw` in the interactive loop. No-op for Ratatui backend.
    pub fn flush_kitty(&mut self, out: &mut dyn std::io::Write) -> std::io::Result<()> {
        if self.art_backend != ArtBackend::KittyClassic { return Ok(()); }
        // Image gone (track cleared / art dropped)? Release the transmission.
        if self.art_image.is_none() && self.kitty_sent_key.is_some() {
            write!(out, "{}", crate::kitty::free())?;
            self.kitty_sent_key = None;
            self.kitty_placed = None;
        }
        if let Some(img) = self.art_image.as_ref() {
            if self.kitty_sent_key.as_deref() != self.art_key.as_deref() {
                write!(out, "{}", crate::kitty::free())?;
                write!(out, "{}", crate::kitty::transmit(img))?;
                self.kitty_sent_key = self.art_key.clone();
                self.kitty_placed = None; // force re-place
            }
        }
        if self.kitty_want != self.kitty_placed {
            match self.kitty_want {
                Some(r) => write!(out, "{}", crate::kitty::place(r))?,
                None => {
                    if self.kitty_placed.is_some() {
                        write!(out, "{}", crate::kitty::hide())?;
                    }
                }
            }
            self.kitty_placed = self.kitty_want;
        }
        out.flush()?;
        Ok(())
    }

    /// Free the kitty image transmission (used on quit/panic paths).
    pub fn kitty_cleanup(&mut self, out: &mut dyn std::io::Write) -> std::io::Result<()> {
        if self.art_backend != ArtBackend::KittyClassic { return Ok(()); }
        if self.kitty_sent_key.is_some() {
            write!(out, "{}", crate::kitty::free())?;
            out.flush()?;
            self.kitty_sent_key = None;
            self.kitty_placed = None;
        }
        Ok(())
    }

    /// Force the next flush to re-place the image (terminal resized).
    pub fn note_resize(&mut self) {
        self.kitty_placed = None;
        // Zellij drops the image on resize — force re-transmit (not just
        // re-place) on the next flush_kitty.
        self.kitty_sent_key = None;
        self.needs_draw = true;
    }

    // ---------- drawing ----------

    pub fn draw(&mut self, f: &mut Frame, _size_note: &str) {
        let area = f.area();
        if area.width == 0 || area.height == 0 { return; }

        self.ensure_marquee();

        let compact = area.width < 64 || area.height < 14;

        if compact {
            // Narrow/short pane: top bar, single column list, hints. No art, no gauge.
            let layout = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(1),
                    Constraint::Min(1),
                    Constraint::Length(1),
                ])
                .split(area);
            self.draw_top(f, layout[0]);
            self.draw_main(f, layout[1]);
            if matches!(self.overlay, Overlay::Prompt { .. }) {
                overlay::draw_prompt(f, layout[2], self);
            } else {
                self.draw_hints(f, layout[2]);
            }
            self.panes.hints = layout[2];
            self.kitty_want = None;
            match self.overlay {
                Overlay::None => {}
                Overlay::Help { .. } => overlay::draw_help(f, area, self),
                Overlay::Palette { .. } => overlay::draw_palette(f, area, self),
                Overlay::Quit => overlay::draw_quit(f, area, self),
                Overlay::Prompt { .. } => {}
            }
            return;
        }

        // Explicit fixed heights so the bottom row is never cut off.
        let top_h: u16 = 1;
        let gauge_h: u16 = 3;      // bordered gauge (1 content row)
        let hints_h: u16 = 1;
        let fixed = top_h + gauge_h + hints_h;
        let main_h = area.height.saturating_sub(fixed).max(1);

        let layout = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(top_h),
                Constraint::Length(main_h),
                Constraint::Length(gauge_h),
                Constraint::Length(hints_h),
            ])
            .split(area);

        self.draw_top(f, layout[0]);
        self.draw_main(f, layout[1]);
        self.draw_bottom_gauge(f, layout[2]);
        if matches!(self.overlay, Overlay::Prompt { .. }) {
            overlay::draw_prompt(f, layout[3], self);
        } else {
            self.draw_hints(f, layout[3]);
        }

        self.panes.hints = layout[3];

        // Overlay above everything (help/palette/prompt/quit).
        match self.overlay {
            Overlay::None => {}
            Overlay::Help { .. } => overlay::draw_help(f, area, self),
            Overlay::Palette { .. } => overlay::draw_palette(f, area, self),
            Overlay::Quit => overlay::draw_quit(f, area, self),
            Overlay::Prompt { .. } => {}
        }
    }

    fn draw_top(&mut self, f: &mut Frame, area: Rect) {
        let status = if self.current.is_some() {
            if self.current.as_ref().unwrap().paused { " ❚❚ PAUSED" } else { " ▶ PLAYING" }
        } else {
            " IDLE"
        };
        let status_style = if self.current.is_some() && !self.current.as_ref().unwrap().paused {
            Style::default().fg(crate::theme::color(self.theme.playing)).add_modifier(Modifier::BOLD)
        } else if self.current.is_some() {
            Style::default().fg(crate::theme::color(self.theme.accent)).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(crate::theme::color(self.theme.dim))
        };
        let vol_bit = if self.muted { "muted".to_string() } else { format!("vol {}", self.volume) };
        let track_count = self.items.len();
        let artist_count = self.cached_artist_count;
        let album_count = self.cached_album_count;
        let art_count = self.cached_art_count;
        let section_bit = if self.nav.search.is_empty() {
            format!("{} [{}]", self.nav.section.label(), self.sort_label())
        } else {
            "search".to_string()
        };
        let mut spans = vec![
            Span::styled(format!(" aurora v{}", env!("CARGO_PKG_VERSION")), Style::default().fg(crate::theme::color(self.theme.title)).add_modifier(Modifier::BOLD)),
            Span::styled(
                format!("   {} tracks · {} artists · {} albums · {} art", track_count, artist_count, album_count, art_count),
                Style::default().fg(crate::theme::color(self.theme.label_dim)),
            ),
            Span::styled(
                format!("   {}   ", if self.index_status.is_empty() { "—" } else { &self.index_status }),
                Style::default().fg(crate::theme::color(self.theme.panel_fg)),
            ),
            Span::styled(vol_bit, Style::default().fg(crate::theme::color(self.theme.label_dim))),
            Span::styled(section_bit.clone(), Style::default().fg(crate::theme::color(self.theme.section_header)).add_modifier(Modifier::BOLD)),
        ];
        if self.locked {
            spans.push(Span::styled(" locked", Style::default().fg(crate::theme::color(self.theme.accent)).add_modifier(Modifier::BOLD)));
        }
        let status_w = status.chars().count();
        let used = spans.iter().map(|sp| sp.content.chars().count()).sum::<usize>() + status_w;
        let pad = area.width.saturating_sub(used as u16) as usize;
        spans.push(Span::raw(" ".repeat(pad)));
        spans.push(Span::styled(status.to_string(), status_style));
        let line = Line::from(spans);
        f.render_widget(
            Paragraph::new(line)
                .style(Style::default().bg(crate::theme::color(self.theme.top_bg))),
            area,
        );
    }

    fn sort_label(&self) -> String {
        match self.nav.section {
            Section::Songs => self.nav.song_sort.label().to_string(),
            Section::Artists => self.nav.artists_sort.label().to_string(),
            Section::Albums => self.nav.albums_sort.label().to_string(),
            Section::Playlists | Section::Queue => "queue".to_string(),
        }
    }

    fn draw_main(&mut self, f: &mut Frame, area: Rect) {
        // Hand layout: compact mode shows list only; otherwise a sidebar
        // (sections) followed by the list, then the art/details column.
        let compact = area.width < 64;
        let sidebar_w = if compact { 0 } else { 22u16.min(area.width.saturating_sub(40)) };
        let right_w = if compact { 0 } else { area.width.saturating_sub(sidebar_w) / 3 };
        let list_w = area.width.saturating_sub(sidebar_w + right_w).max(10);

        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Length(sidebar_w),
                Constraint::Length(list_w),
                Constraint::Length(right_w),
            ])
            .split(area);
        if sidebar_w > 0 { self.draw_sidebar(f, cols[0]); }
        self.draw_list(f, cols[1]);
        if right_w > 0 { self.draw_right(f, cols[2]); }
        self.panes.list = cols[1];
        self.panes.sidebar = cols[0];
        self.panes.right = cols[2];
    }

    fn draw_sidebar(&mut self, f: &mut Frame, area: Rect) {
        let mut lines: Vec<Line> = Vec::new();
        lines.push(Line::from(Span::styled(
            truncate_to_width("  Sections", area.width.saturating_sub(2)),
            Style::default().fg(crate::theme::color(self.theme.panel_fg)).add_modifier(Modifier::BOLD),
        )));
        lines.push(Line::from(""));
        for section in Section::ALL {
            let active = self.nav.search.is_empty() && self.nav.section == section;
            let (label, count) = match section {
                Section::Songs => (section.label(), self.items.len()),
                Section::Artists => (section.label(), self.distinct_artists()),
                Section::Albums => (section.label(), self.distinct_albums()),
                Section::Playlists => (section.label(), self.playlists.len()),
                Section::Queue => (section.label(), self.queue.as_ref().map(|q| q.items.len()).unwrap_or(0)),
            };
            let marker = if active { "▶" } else { "·" };
            let text = format!("{}   {}", label, count);
            let style = if active {
                Style::default().fg(crate::theme::color(self.theme.panel_fg)).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(crate::theme::color(self.theme.dim))
            };
            let text_w = truncate_to_width(&text, area.width.saturating_sub(4));
            let marker_style = if active {
                Style::default().fg(crate::theme::color(self.theme.hover)).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(crate::theme::color(self.theme.outline_dim))
            };
            let mut spans = vec![Span::styled(format!("{} ", marker), marker_style)];
            spans.push(Span::styled(text_w, style));
            lines.push(Line::from(spans));
        }
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            truncate_to_width(&format!(" sort: {}", self.sort_label()), area.width.saturating_sub(2)),
            Style::default().fg(crate::theme::color(self.theme.panel_fg)),
        )));
        if let Some(q) = &self.queue {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                truncate_to_width(&format!(" queue: {}", q.label()), area.width.saturating_sub(2)),
                Style::default().fg(crate::theme::color(self.theme.hover)),
            )));
        }
        if let Some(drill) = &self.nav.drill {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                truncate_to_width("drill:", area.width.saturating_sub(2)),
                Style::default().fg(crate::theme::color(self.theme.dim)),
            )));
            let label = match drill {
                Drill::Artist(a) => a.as_str(),
                Drill::Album(a) => a.as_str(),
                Drill::Playlist(id) => self.playlists.iter().find(|p| p.id == *id).map(|p| p.name.as_str()).unwrap_or(id.as_str()),
            };
            lines.push(Line::from(Span::styled(truncate_to_width(label, area.width.saturating_sub(2)), Style::default().fg(crate::theme::color(self.theme.bright)))));
        }
        if !self.nav.search.is_empty() {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                truncate_to_width(&format!("/{}", self.nav.search), area.width.saturating_sub(2)),
                Style::default().fg(crate::theme::color(self.theme.accent)).add_modifier(Modifier::BOLD),
            )));
        }
        let widget = Paragraph::new(lines)
            .block(Block::default().borders(Borders::RIGHT).border_style(Style::default().fg(crate::theme::color(self.theme.border))))
            .style(Style::default().bg(crate::theme::color(self.theme.panel_bg)));
        f.render_widget(widget, area);
    }

    fn distinct_artists(&self) -> usize {
        let mut s = std::collections::HashSet::new();
        for it in &self.items { if !it.artist.trim().is_empty() { s.insert(it.artist.trim().to_lowercase()); } }
        s.len()
    }

    fn distinct_albums(&self) -> usize {
        let mut s = std::collections::HashSet::new();
        for it in &self.items { if !it.album.trim().is_empty() { s.insert(it.album.trim().to_lowercase()); } }
        s.len()
    }

    /// Reset the marquee clock when the selected row or the current track
    /// changes. Called at the top of `draw`.
    fn ensure_marquee(&mut self) {
        let track = self.current.as_ref().map(|c| c.item.id.clone());
        let key = (self.selected, track);
        if self.marquee_key.as_ref() != Some(&key) {
            self.marquee_key = Some(key);
            self.marquee_since = std::time::Instant::now();
        }
    }

    /// Long song title: hold 2s at the start, shift left one column per 250
    /// ms until the end is visible, hold 1s, jump back, repeat. Returns the
    /// visible window and whether it is currently scrolling (so the caller
    /// can request another frame).
    fn marquee_title(&self, text: &str, width: u16) -> (String, bool) {
        let w = width as usize;
        if w == 0 || text.is_empty() { return (String::new(), false); }
        let tw = unicode_width::UnicodeWidthStr::width(text);
        if tw <= w { return (text.to_string(), false); }
        const HOLD_START: f64 = 2.0;
        const HOLD_END: f64 = 1.0;
        const STEP: f64 = 0.25;
        let total = tw - w;
        let scroll_secs = total as f64 * STEP;
        let period = HOLD_START + scroll_secs + HOLD_END;
        let t = self.marquee_since.elapsed().as_secs_f64() % period;
        let (col, scrolling) = if t < HOLD_START {
            (0usize, false)
        } else if t < HOLD_START + scroll_secs {
            (((t - HOLD_START) / STEP).floor() as usize, true)
        } else {
            (total, false)
        };
        // Walk columns to extract [col, col + w). Chars clipped at the
        // left edge are dropped whole (keeps the window simple).
        let mut out = String::new();
        let mut used = 0usize;
        let mut skip = col;
        for ch in text.chars() {
            let cw = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(1);
            if skip >= cw { skip -= cw; continue; }
            if skip > 0 { skip = 0; continue; }
            if used + cw > w { break; }
            out.push(ch);
            used += cw;
        }
        (out, scrolling)
    }

    fn draw_list(&mut self, f: &mut Frame, area: Rect) {
        let rows = &self.view;
        let h = area.height.saturating_sub(2) as usize; // borders
        self.list_height = h;

        // Virtual scroll: render only the visible slice.
        let mut start = 0usize;
        if self.selected >= h {
            start = self.selected - h + 1;
        }
        start = start.min(rows.len().saturating_sub(h));
        let end = (start + h).min(rows.len());

        let playing_id = self.current.as_ref().map(|c| c.item.id.clone());
        let queue_pos = self.queue.as_ref().map(|q| q.pos).unwrap_or(0);
        let queue_items: Option<&Vec<MediaItem>> = self.queue.as_ref().map(|q| &q.items);
        let table_cols = TableCols::from_width(area.width.saturating_sub(2));
        let mut lines: Vec<Line> = Vec::new();
        for (offset, row) in rows[start..end].iter().enumerate() {
            let idx_in_view = start + offset;
            let is_selected = idx_in_view == self.selected;

            let playing = playing_id.as_ref().map(|pid| {
                row.item_idx.map(|i| self.items.get(i).map(|it| &it.id == pid).unwrap_or(false))
                    .or_else(|| row.queue_idx.and_then(|qi| queue_items.and_then(|qs| qs.get(qi))).map(|it| &it.id == pid))
                    .unwrap_or(false)
            }).unwrap_or(false);
            // Items before pos in the queue are dimmed (history).
            let dimmed = row.queue_idx
                .map(|qi| qi < queue_pos)
                .unwrap_or(false);

            let (text, style): (String, Style) = match row.kind {
                RowKind::Header => (
                    format!("  {}", row.label),
                    Style::default().fg(crate::theme::color(self.theme.panel_fg)).add_modifier(Modifier::BOLD),
                ),
                RowKind::Artist | RowKind::Album | RowKind::Playlist => (
                    format!("  {}  {}", truncate_chars(&row.label, 30), row.detail),
                    Style::default().fg(crate::theme::color(self.theme.bright)),
                ),
                RowKind::Song => {
                    let marker = if playing { "▶" } else { " " };
                    let cols = &table_cols;
                    let item = row.item_idx.and_then(|i| self.items.get(i))
                        .or_else(|| row.queue_idx.and_then(|qi| queue_items.and_then(|qs| qs.get(qi))));
                    let (title, artist, album, dur) = match item {
                        Some(it) => {
                            let title = if is_selected {
                                let (t, scrolling) = self.marquee_title(&it.title, cols.title);
                                if scrolling { self.needs_draw = true; }
                                t
                            } else {
                                truncate_to_width(&it.title, cols.title)
                            };
                            (title,
                             truncate_to_width(&it.artist, cols.artist),
                             truncate_to_width(&it.album, cols.album),
                             fmt_secs(it.duration_secs as f64))
                        }
                        None => (truncate_chars(&row.label, cols.title as usize), String::new(), String::new(), String::new()),
                    };
                    let pad = |s: &str, w: u16| -> String {
                        let mut t = s.to_string();
                        let cur = unicode_width::UnicodeWidthStr::width(t.as_str());
                        if cur < w as usize { t.push_str(&" ".repeat(w as usize - cur)); }
                        t
                    };
                    let (text, _) = if cols.artist > 0 {
                        (
                            format!("{} {}  {}  {}  {}", marker, pad(&title, cols.title), pad(&artist, cols.artist), pad(&album, cols.album), dur),
                            (),
                        )
                    } else {
                        (
                            format!("{} {}", marker, pad(&title, cols.title)),
                            (),
                        )
                    };
                    (
                        text,
                        if playing {
                            Style::default().fg(crate::theme::color(self.theme.accent)).add_modifier(Modifier::BOLD)
                        } else if dimmed {
                            Style::default().fg(crate::theme::color(self.theme.dim))
                        } else {
                            Style::default().fg(crate::theme::color(self.theme.bright))
                        },
                    )
                }
            };
            let style = if is_selected && row.kind != RowKind::Header {
                Style::default().fg(Color::Black).bg(crate::theme::color(self.theme.selected_row_bg)).add_modifier(Modifier::BOLD)
            } else {
                style
            };
            let row_text = truncate_to_width(&text, area.width.saturating_sub(2));
            lines.push(Line::from(Span::styled(row_text, style)));
        }
        let total = self.items.len();
        let title_text = match self.nav.section {
            Section::Queue => format!(" queue — {} tracks ", self.queue.as_ref().map(|q| q.items.len()).unwrap_or(0)),
            Section::Playlists => " playlists ".to_string(),
            _ => format!(" library — {} tracks ", total),
        };
        let title = truncate_to_width(&title_text, area.width.saturating_sub(2));
        let widget = Paragraph::new(lines)
            .block(Block::default().borders(Borders::ALL).title(title).border_style(Style::default().fg(crate::theme::color(self.theme.border))));
        f.render_widget(widget, area);
    }

    fn draw_right(&mut self, f: &mut Frame, area: Rect) {
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Percentage(55),
                Constraint::Percentage(45),
            ])
            .split(area);

        // --- art / visualizer / lyrics ---
        let art_area = rows[0];
        let is_playing = self.current.as_ref().map(|c| !c.paused).unwrap_or(false);
        let show_vis = self.show_visualizer
            && self.current.is_some();

        if self.show_lyrics {
            self.draw_lyrics(f, art_area);
            self.kitty_want = None;
        } else if show_vis {
            self.draw_visualizer(f, art_area, is_playing);
            self.kitty_want = None;
        } else {
            self.ensure_art();

            let art_title = self.current.as_ref()
                .map(|c| if !c.item.title.trim().is_empty() { c.item.title.clone() } else { "artwork".to_string() })
                .unwrap_or_else(|| "no artwork".to_string());
            let (art_title, scrolling) = self.marquee_title(&art_title, art_area.width.saturating_sub(10));
            if scrolling { self.needs_draw = true; }
            let art_title = truncate_to_width(&art_title, art_area.width.saturating_sub(10));
            let block = Block::default()
                .borders(Borders::ALL)
                .title(format!(" art ▸ {} ", art_title))
                .border_style(Style::default().fg(crate::theme::color(self.theme.border)));
            let inner = block.inner(art_area);
            f.render_widget(block, art_area);
            if self.art_backend == ArtBackend::KittyClassic {
                f.render_widget(ratatui::widgets::Clear, inner);
                self.kitty_want = if let Some(img) = self.art_image.as_ref() {
                    if self.overlay == Overlay::None && img.width() > 0 && img.height() > 0 {
                        let (cw, ch) = self.picker.font_size();
                        let iw = img.width() as f64;
                        let ih = img.height() as f64;
                        let scale = (inner.width as f64 * cw as f64 / iw).min(inner.height as f64 * ch as f64 / ih);
                        let mut cols = (iw * scale / cw as f64).round().max(1.0) as u16;
                        let mut rows = (ih * scale / ch as f64).round().max(1.0) as u16;
                        cols = cols.min(inner.width);
                        rows = rows.min(inner.height);
                        let x = inner.x + (inner.width - cols) / 2;
                        let y = inner.y + (inner.height - rows) / 2;
                        Some(ratatui::layout::Rect::new(x, y, cols, rows))
                    } else {
                        None
                    }
                } else {
                    None
                };
            } else {
                self.kitty_want = None;
                if let Some(art) = &mut self.art {
                    f.render_stateful_widget(ratatui_image::StatefulImage::default(), inner, art);
                } else if self.art_rx.is_some() {
                    f.render_widget(Paragraph::new(" (loading art…)").style(Style::default().fg(crate::theme::color(self.theme.dim))), inner);
                } else {
                    f.render_widget(Paragraph::new(" (artwork omitted · nothing playing)").style(Style::default().fg(crate::theme::color(self.theme.dim))), inner);
                }
            }
        }

        // --- details ---
        let mut lines: Vec<Line> = Vec::new();
        let details_w = rows[1].width.saturating_sub(2);
        if let Some(cur) = &self.current {
            let i = &cur.item;
            lines.push(Line::from(Span::styled(truncate_to_width(&i.title, details_w), Style::default().fg(crate::theme::color(self.theme.accent)).add_modifier(Modifier::BOLD))));
            lines.push(Line::from(Span::styled(truncate_to_width(&i.artist, details_w), Style::default().fg(crate::theme::color(self.theme.dim)))));
            lines.push(Line::from(Span::styled(truncate_to_width(&format!("{} · {}", i.album, source_label(i.source_type.clone())), details_w), Style::default().fg(crate::theme::color(self.theme.dim)))));
            lines.push(Line::default());
            let dur = self.clock.duration();
            if dur > 0.0 {
                let pos = self.clock.estimated_position();
                lines.push(Line::from(Span::styled(truncate_to_width(&format!("⏱  {} / {}", fmt_secs(pos), fmt_secs(dur)), details_w), Style::default().fg(crate::theme::color(self.theme.playing)))));
            } else {
                lines.push(Line::default());
            }
            if let Some(p) = &i.file_path {
                lines.push(Line::from(Span::styled(truncate_to_width(&p.to_string_lossy().into_owned(), details_w), Style::default().fg(crate::theme::color(self.theme.panel_fg)))));
            }
            lines.push(Line::default());
            lines.push(Line::from(Span::styled(
                truncate_to_width(if cur.paused { "state: paused" } else { "state: playing" }, details_w),
                Style::default().add_modifier(Modifier::BOLD).fg(crate::theme::color(self.theme.white)),
            )));
        } else {
            lines.push(Line::from(Span::styled(truncate_to_width("Nothing loaded.", details_w), Style::default().fg(crate::theme::color(self.theme.dim)).add_modifier(Modifier::BOLD))));
            lines.push(Line::default());
            if !self.index_status.is_empty() {
                lines.push(Line::from(Span::styled(truncate_to_width(&format!("indexing: {}", self.index_status), details_w), Style::default().fg(crate::theme::color(self.theme.dim)))));
            } else if let Some(err) = &self.error {
                lines.push(Line::from(Span::styled(truncate_to_width(err, details_w), Style::default().fg(crate::theme::color(self.theme.error)).add_modifier(Modifier::BOLD))));
            } else if !self.status.is_empty() {
                lines.push(Line::from(Span::styled(truncate_to_width(&self.status, details_w), Style::default().fg(crate::theme::color(self.theme.dim)))));
            }
        }
        let details_widget = Paragraph::new(lines)
            .block(Block::default().borders(Borders::ALL).title(" details ").border_style(Style::default().fg(crate::theme::color(self.theme.border))));
        f.render_widget(details_widget, rows[1]);
    }


    /// Animated aurora ribbons in the art pane: a living gradient sweep with
    /// faint twinkling stars. Frozen and dim while paused.
    fn draw_lyrics(&mut self, f: &mut Frame, area: Rect) {
        let block = Block::default()
            .borders(Borders::ALL)
            .title(" lyrics ")
            .border_style(Style::default().fg(crate::theme::color(self.theme.border)));
        let inner = block.inner(area);
        f.render_widget(block, area);
        let Some(cur) = self.current.as_ref() else {
            let msg = Paragraph::new("no lyrics").style(Style::default().fg(crate::theme::color(self.theme.dim)));
            f.render_widget(msg, inner);
            return;
        };
        let Some(lyrics) = self.lyrics.as_ref() else {
            let msg = Paragraph::new("no lyrics").style(Style::default().fg(crate::theme::color(self.theme.dim)));
            f.render_widget(msg, inner);
            return;
        };
        let _ = cur;
        match lyrics {
            Lyrics::Synced(lines) => {
                if lines.is_empty() {
                    let msg = Paragraph::new("no lyrics").style(Style::default().fg(crate::theme::color(self.theme.dim)));
                    f.render_widget(msg, inner);
                    return;
                }
                let pos = self.clock.estimated_position();
                let mut line_idx = 0usize;
                for (i, (t, _)) in lines.iter().enumerate() {
                    if *t <= pos { line_idx = i; } else { break; }
                }
                let (_, text) = &lines[line_idx];
                let style = Style::default()
                    .fg(crate::theme::color(self.theme.accent))
                    .add_modifier(Modifier::BOLD);
                let lines_vec = vec![Line::from(Span::styled(text.clone(), style))];
                // Vertically centered single-line display (no scroll — it
                // would skip the single line).
                let total = inner.height as usize;
                let avail = lines_vec.len();
                let y_offset = if total > avail { ((total - avail) / 2) as u16 } else { 0 };
                let rect = Rect {
                    y: inner.y + y_offset,
                    height: 1,
                    ..inner
                };
                let para = Paragraph::new(lines_vec)
                    .wrap(ratatui::widgets::Wrap { trim: false });
                f.render_widget(para, rect);
            }
            Lyrics::Plain(text) => {
                let lines: Vec<Line> = text.lines().map(|l| Line::from(Span::styled(l.to_string(), Style::default().fg(crate::theme::color(self.theme.dim))))).collect();
                let total = inner.height as usize;
                let wrapped = wrapped_line_count(text, inner.width);
                self.lyrics_scroll_max = wrapped.saturating_sub(total) as u16;
                let para = Paragraph::new(lines)
                    .scroll((self.lyrics_scroll.min(self.lyrics_scroll_max), 0))
                    .wrap(ratatui::widgets::Wrap { trim: false });
                f.render_widget(para, inner);
            }
        }
    }

    fn draw_visualizer(&self, f: &mut Frame, area: Rect, playing: bool) {
        let cols = area.width.saturating_sub(2) as usize;
        let rows = area.height.saturating_sub(2) as usize;
        if cols == 0 || rows == 0 { return; }

        let t = if playing {
            self.anim_start.elapsed().as_secs_f64() * 1.4
        } else {
            1.8 // frozen phase
        };
        let dim: f64 = if playing { 1.0 } else { 0.45 };

        let outer = Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(crate::theme::color(self.theme.border)));
        f.render_widget(outer, area);

        let bg = crate::theme::color(self.theme.visualizer_bg);
        let inner = Rect {
            x: area.x + 1,
            y: area.y + 1,
            width: area.width.saturating_sub(2),
            height: area.height.saturating_sub(2),
        };
        f.render_widget(ratatui::widgets::Clear, inner);

        let stars: Vec<(usize, usize, u64)> = {
            let mut v = Vec::new();
            let n = (cols * rows / 6).max(1);
            for i in 0..n as u64 {
                let seed = i.wrapping_mul(2_654_435_761).wrapping_add(123_456_789);
                let xx = (seed % cols as u64) as usize;
                let yy = ((seed / 7) % rows as u64) as usize;
                v.push((xx, yy, seed));
            }
            v
        };

        let mut lines: Vec<Line> = Vec::new();
        for y in 0..rows {
            let mut spans: Vec<Span> = Vec::with_capacity(cols);
            for x in 0..cols {
                let mut r = 0u8; let mut g = 0u8; let mut b = 0u8;
                let mut bg_override = bg;

                for &(sx, sy, _seed) in stars.iter() {
                    if sx == x && sy == y {
                        let tw = (t * 0.7 + x as f64 * 0.3 + y as f64 * 0.15).sin().abs();
                        let bright = (35.0 + tw * 75.0) as f64 * dim;
                        r = bright.min(255.0) as u8;
                        g = (bright * 1.1).min(255.0) as u8;
                        b = (bright * 1.4).min(255.0) as u8;
                        break;
                    }
                }

                // aurora ribbons: 3 bands
                let mut intensity = 0.0f64;
                let mut rr = 0.0f64; let mut gg = 0.0f64; let mut bb = 0.0f64;
                for band in 0..3i32 {
                    let phase = t * (0.5 + band as f64 * 0.33) + band as f64 * 1.7;
                    let amp = rows as f64 * (0.18 + band as f64 * 0.12);
                    let freq = 0.16 + band as f64 * 0.05;
                    let center = rows as f64 / 2.0 + (band as f64 - 1.0) * 2.0;
                    let wave = center - amp * (x as f64 * freq + phase).sin();
                    let d = (y as f64 - wave).abs();
                    let sigma = 1.6 + band as f64 * 0.8;
                    let i = (-(d * d) / (2.0 * sigma * sigma)).exp();
                    let color = match band {
                        0 => (60.0, 255.0, 130.0),
                        1 => (90.0, 180.0, 255.0),
                        _ => (220.0, 120.0, 255.0),
                    };
                    intensity += i;
                    rr += color.0 * i;
                    gg += color.1 * i;
                    bb += color.2 * i;
                }
                if intensity > 0.08 {
                    let inv = 1.0 / intensity.max(0.0001);
                    let norm = (intensity.min(1.4) / 1.4) * dim;
                    let cr = (rr * inv * norm * 1.4).min(255.0) as u8;
                    let cg = (gg * inv * norm * 1.4).min(255.0) as u8;
                    let cb = (bb * inv * norm * 1.4).min(255.0) as u8;
                    r = cr; g = cg; b = cb;
                    bg_override = Color::Rgb((cr / 4).max(1), (cg / 4).max(1), (cb / 3).max(1));
                }

                spans.push(Span::styled("█", Style::default().fg(Color::Rgb(r, g, b)).bg(bg_override)));
            }
            lines.push(Line::from(spans));
        }
        let inner_widget = Paragraph::new(lines);
        f.render_widget(inner_widget, inner);

        // overlay a small mode chip in the top border
        let mode = if playing { " aurora ▶ " } else { " aurora ❚❚ " };
        let title_area = Rect {
            x: area.x + 1,
            y: area.y,
            width: area.width.saturating_sub(2),
            height: 1,
        };
        let title = Paragraph::new(Line::from(Span::styled(
            mode,
            Style::default().fg(crate::theme::color(self.theme.playing)).add_modifier(Modifier::BOLD),
        )))
        .style(Style::default().bg(bg));
        f.render_widget(title, title_area);
    }

    fn draw_bottom_gauge(&mut self, f: &mut Frame, area: Rect) {
        let pos = self.clock.estimated_position();
        let dur = self.clock.duration();
        let ratio = if dur > 0.0 { (pos / dur).clamp(0.0, 1.0) } else { 0.0 };
        // bordered outer box; center row carries the block bar and times.
        let outer = Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(crate::theme::color(self.theme.border)));
        let inner = outer.inner(area);
        f.render_widget(outer, area);

        // inner content: pos on the left, bar in the middle, duration on the right
        let inner_w = inner.width as usize;
        let pos_text = fmt_secs(pos);
        let dur_text = fmt_secs(dur);
        let spare = inner_w.saturating_sub(pos_text.len() + dur_text.len() + 4);
        let too_narrow = spare < 8;
        let bar_w2 = if too_narrow { 12usize } else { spare.min(60) };
        let filled = ((bar_w2 as f64) * ratio).round() as usize;

        let mut spans: Vec<Span> = Vec::new();
        spans.push(Span::styled(pos_text.clone(), Style::default().fg(crate::theme::color(self.theme.dim))));
        spans.push(Span::raw("  "));
        let mut bar = String::new();
        for i in 0..bar_w2 {
            bar.push(if i < filled { '█' } else { '░' });
        }
        spans.push(Span::styled(bar, Style::default().fg(crate::theme::color(self.theme.playing))));
        spans.push(Span::raw("  "));
        spans.push(Span::styled(dur_text.clone(), Style::default().fg(crate::theme::color(self.theme.dim))));
        let line = Line::from(spans);
        let mut line_area = Rect { x: inner.x, y: inner.y, width: inner.width, height: 1 };
        // vertical center in the bordered box
        let cy = inner.y + (inner.height.saturating_sub(1) / 2);
        line_area.y = cy;
        f.render_widget(Paragraph::new(line), line_area);
    }

    fn draw_hints(&mut self, f: &mut Frame, area: Rect) {
        // Prompt bar — always visible. Enter applies, Esc clears, / toggles.
        if self.search_mode || !self.nav.search.is_empty() {
            let query = if self.search_mode {
                format!("/{}▍", self.nav.search)
            } else {
                format!("/{}", self.nav.search)
            };
            let prompt = Line::from(Span::styled(
                truncate_to_width(&query, area.width),
                Style::default().fg(crate::theme::color(self.theme.playing)),
            ));
            f.render_widget(
                Paragraph::new(prompt).style(Style::default().bg(crate::theme::color(self.theme.search_bg))),
                area,
            );
            return;
        }
        // Idle: built from the keymap so it always matches real bindings.
        let actions = [
            Action::MoveDown,
            Action::Play,
            Action::Search,
            Action::TogglePause,
            Action::Next,
            Action::Prev,
            Action::CycleSort,
            Action::ToggleShuffle,
            Action::ToggleVisualizer,
            Action::Help,
            Action::Quit,
        ];
        let mut parts: Vec<String> = Vec::new();
        for a in actions {
            let labels = crate::action::key_labels(&self.keymap, a);
            if let Some(label) = labels.first() {
                let label = label.clone();
                let short: &str = match a {
                    Action::MoveDown => "move",
                    Action::Play => "play",
                    Action::Search => "search",
                    Action::TogglePause => "pause",
                    Action::Next => "next",
                    Action::Prev => "prev",
                    Action::CycleSort => "sort",
                    Action::ToggleShuffle => "shuffle",
                    Action::ToggleVisualizer => if self.show_visualizer { "art" } else { "visuals" },
                    Action::Help => "help",
                    Action::Quit => "quit",
                    _ => a.name(),
                };
                parts.push(format!("{} {}", label, short));
            }
        }
        let hints = Line::from(vec![
            Span::styled("/ ", Style::default().fg(crate::theme::color(self.theme.search_hint))),
            Span::styled(
                truncate_to_width(&parts.join(" · "), area.width.saturating_sub(2)),
                Style::default().fg(crate::theme::color(self.theme.dim)),
            ),
        ]);
        f.render_widget(Paragraph::new(hints), area);
    }

    // ---------- input ----------


    /// Record a telemetry event. Never breaks playback.
    pub fn record(&self, kind: &str, msg: &str) {
        crate::log::write_log_line(&self.telemetry_path, kind, msg);
    }

    fn clear_current_belief(&mut self) {
        self.current = None;
        self.art_rx = None;
        self.art = None;
        self.art_key = None;
        self.art_image = None;
        self.kitty_want = None;
        self.lyrics = None;
        self.lyrics_rx = None;
        self.lyrics_scroll = 0;
        self.lyrics_scroll_max = 0;
        self.lyrics_last_id = None;
        self.last_watcher_state = None;
        self.apple_end_since = None;
        self.pending_eof = false;
    }

    /// Surface an error: write it to the log file and keep it visible in
    /// the status line until the user acts on it.
    pub fn set_error(&mut self, kind: &str, msg: &str) {
        crate::log::write_log_line(&self.log_path, kind, msg);
        self.error = Some(format!("{kind}: {msg}"));
        self.status = self.error.clone().unwrap();
    }

    /// Any key press counts as the user acting on an error.
    fn clear_error(&mut self) { self.error = None; }

    /// Handle a single key press. Maps the key to an `Action` and dispatches.
    fn handle_overlay_key(&mut self, key: crossterm::event::KeyEvent) {
        let is_palette = matches!(self.overlay, Overlay::Palette { .. });
        let is_help = matches!(self.overlay, Overlay::Help { .. });
        let query = if is_palette {
            match &self.overlay { Overlay::Palette { query, .. } => query.clone(), _ => String::new() }
        } else { String::new() };
        let rows = if is_palette { overlay::palette_matches(self, &query, 10) } else { Vec::new() };
        let total = if is_help { overlay::help_lines(self).len() } else { 0usize };
        match &mut self.overlay {
            Overlay::Help { scroll } => {
                match key.code {
                    crossterm::event::KeyCode::Down | crossterm::event::KeyCode::Char('j') => {
                        *scroll = (*scroll + 1).min(total.saturating_sub(1));
                    }
                    crossterm::event::KeyCode::Up | crossterm::event::KeyCode::Char('k') => {
                        *scroll = scroll.saturating_sub(1);
                    }
                    crossterm::event::KeyCode::PageDown => { *scroll = (*scroll + 8).min(total.saturating_sub(1)); }
                    crossterm::event::KeyCode::PageUp => { *scroll = scroll.saturating_sub(8); }
                    crossterm::event::KeyCode::Esc | crossterm::event::KeyCode::Char('?') | crossterm::event::KeyCode::Char('q') => {
                        self.overlay = Overlay::None;
                    }
                    _ => {}
                }
            }
            Overlay::Palette { query, selected } => {
                let max = rows.len().saturating_sub(1);
                match key.code {
                    crossterm::event::KeyCode::Esc => { self.overlay = Overlay::None; }
                    crossterm::event::KeyCode::Enter => {
                        if let Some((a, _)) = rows.get(*selected) {
                            self.overlay = Overlay::None;
                            self.dispatch(*a);
                        }
                    }
                    crossterm::event::KeyCode::Up => {
                        *selected = selected.saturating_sub(1);
                    }
                    crossterm::event::KeyCode::Down => {
                        *selected = (*selected + 1).min(max);
                    }
                    crossterm::event::KeyCode::Backspace => { query.pop(); *selected = 0; }
                    crossterm::event::KeyCode::Char(c) => { query.push(c); *selected = 0; }
                    _ => {}
                }
            }
            Overlay::None => {}
            Overlay::Quit => {
                match key.code {
                    crossterm::event::KeyCode::Enter
                    | crossterm::event::KeyCode::Char('y')
                    | crossterm::event::KeyCode::Char('Y')
                        => self.confirm_quit(),
                    _ => { self.overlay = Overlay::None; }
                }
            }
            Overlay::Prompt { label: _, text, on_enter } => {
                match key.code {
                    crossterm::event::KeyCode::Esc => { self.overlay = Overlay::None; }
                    crossterm::event::KeyCode::Enter => {
                        let on_enter = on_enter.clone();
                        let text = text.clone();
                        self.overlay = Overlay::None;
                        match on_enter {
                            crate::overlay::PromptAction::SaveQueue => { self.save_queue(text); }
                            crate::overlay::PromptAction::SetAppleToken => { self.save_apple_token(text); }
                        }
                    }
                    crossterm::event::KeyCode::Backspace => { text.pop(); }
                    crossterm::event::KeyCode::Char(c) => { text.push(c); }
                    _ => {}
                }
            }
        }
    }

    /// On the quit dialog, "Yes": stop the player and its driver, remove the
    /// Apple marker, save the session, record the final telemetry line, quit.
    fn confirm_quit(&mut self) {
        self.overlay = Overlay::None;
        // Apple Music: pause and detach so Music.app stays on the track,
        // paused. Local: full stop as before.
        let is_apple = self.current.as_ref().map(|c| c.item.source_type == crate::models::SourceType::AppleMusic).unwrap_or(false);
        if is_apple {
            let _ = self.players.tx.send(crate::player::Command::Pause);
            let _ = self.players.tx.send(crate::player::Command::Detach);
        } else {
            let _ = self.players.tx.send(crate::player::Command::Stop);
        }
        remove_apple_marker();
        self.save_session();
        self.record("session-end", "");
        self.quit = true;
    }

    /// Wheel → move through the list. Ignored while an overlay is open.
    pub fn handle_mouse(&mut self, m: crossterm::event::MouseEvent) {
        if self.locked { return; }
        self.last_input = std::time::Instant::now();
        if self.overlay.is_open() { return; }
        let pane = self.panes.contains(m.column, m.row);
        match (m.kind, pane) {
            (crossterm::event::MouseEventKind::ScrollUp, Some(Pane::List)) => {
                for _ in 0..3 { self.dispatch(Action::MoveUp); }
            }
            (crossterm::event::MouseEventKind::ScrollDown, Some(Pane::List)) => {
                for _ in 0..3 { self.dispatch(Action::MoveDown); }
            }
            (crossterm::event::MouseEventKind::ScrollUp, Some(Pane::Right)) if self.show_lyrics => {
                self.lyrics_scroll = self.lyrics_scroll.saturating_sub(3);
            }
            (crossterm::event::MouseEventKind::ScrollDown, Some(Pane::Right)) if self.show_lyrics => {
                self.lyrics_scroll = self.lyrics_scroll.saturating_add(3).min(self.lyrics_scroll_max);
            }
            _ => {}
        }
        self.needs_draw = true;
    }

    pub fn handle_key(&mut self, key: crossterm::event::KeyEvent) {
        self.needs_draw = true;
        self.clear_error();

        let combo = KeyCombo {
            code: key.code,
            ctrl: key.modifiers.contains(crossterm::event::KeyModifiers::CONTROL),
        };
        let ctrl_c = key.code == crossterm::event::KeyCode::Char('c')
            && key.modifiers.contains(crossterm::event::KeyModifiers::CONTROL);

        // Lock mode: ignore everything except the lock key and Ctrl+C.
        if self.locked {
            if matches!(self.keymap.get(&combo), Some(Action::ToggleLock)) {
                self.locked = false;
                self.last_input = std::time::Instant::now();
                self.status = "unlocked".to_string();
                self.needs_draw = true;
                return;
            }
            if !ctrl_c {
                self.status = "locked — ctrl+l to unlock".to_string();
                self.needs_draw = true;
                return;
            }
            // Ctrl+C falls through to the quit handling below.
        } else {
            self.last_input = std::time::Instant::now();
        }

        // Quit is intercepted before any dialog or search-mode handler.
        // Ctrl+C always intercepts; the Quit key intercepts unless the user
        // is typing in the search box (where 'q' is a valid search char).
        let is_quit = ctrl_c
            || matches!(self.keymap.get(&combo), Some(Action::Quit));
        let prompt_open = matches!(self.overlay, Overlay::Prompt { .. });
        if is_quit && !prompt_open {
            if matches!(self.overlay, Overlay::Quit) {
                // Dialog already open — the dialog handles the key.
                self.handle_overlay_key(key);
            } else if ctrl_c || !self.search_mode {
                // Close any other overlay, then open the quit dialog.
                self.overlay = Overlay::Quit;
            }
            return;
        }

        if self.overlay.is_open() {
            self.handle_overlay_key(key);
            return;
        }

        if self.search_mode {
            match key.code {
                crossterm::event::KeyCode::Esc => {
                    self.search_mode = false;
                    self.nav.search.clear();
                    self.rebuild_view();
                }
                crossterm::event::KeyCode::Enter => { self.search_mode = false; }
                crossterm::event::KeyCode::Char('/') => { self.search_mode = false; }
                crossterm::event::KeyCode::Backspace => { self.nav.search.pop(); self.rebuild_view(); }
                crossterm::event::KeyCode::Char(c) => { self.nav.search.push(c); self.rebuild_view(); }
                _ => {}
            }
            return;
        }

        if let Some(a) = self.keymap.get(&combo) {
            // Any key other than the confirming x clears the two-step delete arm.
            if !(matches!(*a, Action::QueueRemove) && self.nav.section == Section::Playlists) {
                self.armed_delete = None;
            }
            self.dispatch(*a);
        }
    }

    /// One arm per `Action`, called by `handle_key`.
    pub fn dispatch(&mut self, a: Action) {
        self.needs_draw = true;
        match a {
            Action::Quit => { self.overlay = Overlay::Quit; }
            Action::MoveDown => self.move_selection(1),
            Action::MoveUp => self.move_selection(-1),
            Action::PageDown => self.move_selection_pages(1),
            Action::PageUp => self.move_selection_pages(-1),
            Action::Top => self.move_selection_extreme(true),
            Action::Bottom => self.move_selection_extreme(false),
            // Left / Right: back out of drill, clear search, or switch sections.
            Action::Left => {
                if self.nav.search.is_empty() && self.nav.drill.is_some() {
                    self.nav.drill = None;
                    self.rebuild_view();
                    self.selected = 0;
                } else if !self.nav.search.is_empty() {
                    self.nav.search.clear();
                    self.rebuild_view();
                } else {
                    self.nav.section = self.nav.section.prev();
                    self.rebuild_view();
                    self.selected = 0;
                    if self.nav.section == Section::Queue { self.sync_selection_to_current(); }
                }
            }
            Action::Right => {
                if !self.nav.search.is_empty() {
                    self.nav.search.clear();
                    self.rebuild_view();
                } else {
                    self.nav.section = self.nav.section.next();
                    self.nav.drill = None;
                    self.rebuild_view();
                    self.selected = 0;
                    if self.nav.section == Section::Queue { self.sync_selection_to_current(); }
                }
            }
            Action::Play => self.play_selected(),
            Action::TogglePause => self.toggle_pause(),
            Action::Next => self.next_item(),
            Action::Prev => self.prev_item(),
            Action::SeekBack => self.seek_delta(-10.0),
            Action::SeekForward => self.seek_delta(10.0),
            Action::CycleSort => {
                match self.nav.section {
                    Section::Songs => self.nav.song_sort = self.nav.song_sort.next(),
                    Section::Artists => self.nav.artists_sort = self.nav.artists_sort.next(),
                    Section::Albums => self.nav.albums_sort = self.nav.albums_sort.next(),
                    Section::Playlists | Section::Queue => {}
                }
                self.rebuild_view();
                self.selected = 0;
            }
            Action::ToggleShuffle => self.toggle_shuffle(),
            Action::CycleRepeat => self.cycle_repeat(),
            Action::ToggleVisualizer => { self.show_visualizer = !self.show_visualizer; }
            Action::ToggleLyrics => { self.show_lyrics = !self.show_lyrics; }
            Action::ToggleLock => {
                self.locked = !self.locked;
                self.last_input = std::time::Instant::now();
                self.status = if self.locked { "locked".to_string() } else { "unlocked".to_string() };
            }
            Action::AddToQueue => { self.add_to_queue(); }
            Action::PlayNext => { self.play_next(); }
            Action::QueueRemove => {
                if self.nav.section == Section::Playlists { self.playlist_remove(); } else { self.queue_remove(); }
            }
            Action::QueueMoveUp => { self.queue_move(-1); }
            Action::QueueMoveDown => { self.queue_move(1); }
            Action::SaveQueue => {
                if self.nav.section != crate::nav::Section::Queue {
                    self.status = "queue view only".to_string();
                } else {
                    self.open_prompt_save_queue();
                }
            }
            Action::SetAppleToken => { self.open_prompt_set_apple_token(); }
            Action::VolumeUp => self.adjust_volume(5),
            Action::VolumeDown => self.adjust_volume(-5),
            Action::ToggleMute => self.toggle_mute(),
            Action::Search => { self.search_mode = !self.search_mode; }
            Action::Index => {
                crate::picker_cache::clear(&mut self.db);
                if let Some((dirs, exclude, apple, cache)) = self.index_config.clone() {
                    self.start_index(dirs, exclude, apple, cache, false);
                } else {
                    self.status = "no index configuration".to_string();
                }
            }
            Action::ForceIndex => {
                if let Some((dirs, exclude, apple, cache)) = self.index_config.clone() {
                    self.start_index(dirs, exclude, apple, cache, true);
                } else {
                    self.status = "no index configuration".to_string();
                }
            }
            Action::Refresh => {
                self.status = "refreshing library".to_string();
                self.refresh_list();
            }
            Action::Help => { self.overlay = Overlay::Help { scroll: 0 }; }
            Action::Palette => { self.overlay = Overlay::Palette { query: String::new(), selected: 0 }; }
        }
    }

    /// Volume up/down ±5, clamp 0–100. Sends SetVolume to the driver,
    /// persists to meta.
    pub fn adjust_volume(&mut self, delta: i32) {
        let cur = self.volume as i32;
        self.volume = (cur + delta).clamp(0, 100) as u8;
        let _ = self.db.set_meta("volume", &self.volume.to_string());
        let _ = self.players.tx.send(crate::player::Command::SetVolume(self.volume));
        self.needs_draw = true;
    }

    pub fn toggle_mute(&mut self) {
        self.muted = !self.muted;
        let _ = self.players.tx.send(crate::player::Command::SetMute(self.muted));
        self.needs_draw = true;
    }

    /// Send SetVolume (+ SetMute if muted) after a load is confirmed.
    fn apply_volume_on_load(&self) {
        let _ = self.players.tx.send(crate::player::Command::SetVolume(self.volume));
        if self.muted {
            let _ = self.players.tx.send(crate::player::Command::SetMute(true));
        }
    }

    /// Move the selection by `delta` rows, skipping headers.
    fn move_selection(&mut self, delta: i32) {
        let len = self.view.len();
        if len == 0 { return; }
        let mut pos = self.selected as i32;
        for _ in 0..len {
            pos += delta;
            if pos < 0 || pos >= len as i32 { return; }
            let row = &self.view[pos as usize];
            if row.kind != RowKind::Header {
                self.selected = pos as usize;
                return;
            }
        }
    }

    /// Move by a page (list height).
    fn move_selection_pages(&mut self, pages: i32) {
        let page = self.list_height.max(1) as i32;
        self.move_selection(pages * page);
    }

    /// Jump to the first (`top == true`) or last non-header row.
    fn move_selection_extreme(&mut self, top: bool) {
        if self.view.is_empty() { return; }
        let mut pos = if top { 0usize } else { self.view.len() - 1 };
        while (top && pos < self.view.len()) || (!top && pos < self.view.len()) {
            let row = &self.view[pos];
            if row.kind != RowKind::Header {
                self.selected = pos;
                return;
            }
            if top { pos += 1; } else { if pos == 0 { return; } pos -= 1; }
        }
    }

}

fn source_label(s: SourceType) -> &'static str {
    match s {
        SourceType::AppleMusic => "\u{F8FF}",
        SourceType::Local => "\u{F01BC}",
    }
}

/// Column widths for the song table. Computed from the list area so columns
/// always fit the screen. Title gets the most room; artist and album share the
/// remainder; the duration column is fixed.
#[derive(Debug)]
pub struct TableCols {
    pub title: u16,
    pub artist: u16,
    pub album: u16,
}

impl TableCols {
    /// `total` is the full inner width available to the table (minus borders).
    /// Layout: 1 col marker + 4 gaps of 2 + 5 col duration. Title gets 40% of
    /// the remainder, artist gets 25%, album gets the rest. If the remainder
    /// when the remainder is smaller than 30 columns, the table falls back to
    /// a title-only layout (artist and album are hidden).
    pub fn from_width(total: u16) -> Self {
        let fixed = 9u16; // 1 marker + 4 gaps of 2
        let dur = 5u16;
        let rest = total.saturating_sub(fixed + dur);
        let artist = rest * 25 / 100;
        let title = rest * 40 / 100;
        let album = rest.saturating_sub(artist + title);
        if rest < 30 {
            return TableCols { title: rest, artist: 0, album: 0 };
        }
        TableCols { title, artist, album }
    }
}

/// Track count reported by a running Music.app; None if it isn't running
/// (never launches it) or the query fails.
fn music_track_count() -> Option<usize> {
    let running = std::process::Command::new("pgrep").args(["-x", "Music"]).status().ok()?.success();
    if !running { return None; }
    let out = std::process::Command::new("osascript")
        .args(["-l", "JavaScript", "-e", "Application('Music').libraryPlaylists[0].tracks.length"])
        .output().ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

fn fmt_secs(s: f64) -> String {
    let s = s.max(0.0) as u64;
    let m = s / 60;
    let sec = s % 60;
    format!("{}:{:02}", m, sec)
}

/// Wrapped line count of `text` at `width` columns: per source line,
/// max(1, ceil(unicode width / width)), summed.
fn wrapped_line_count(text: &str, width: u16) -> usize {
    let w = width as usize;
    if w == 0 { return text.lines().count(); }
    text.lines()
        .map(|l| {
            let line_w = unicode_width::UnicodeWidthStr::width(l);
            line_w.max(1).div_ceil(w).max(1)
        })
        .sum()
}

fn truncate_to_width(s: &str, width: u16) -> String {
    let w = width as usize;
    if w == 0 { return String::new(); }
    if unicode_width::UnicodeWidthStr::width(s) <= w {
        return s.to_string();
    }
    let limit = w.saturating_sub(1);
    let mut out = String::new();
    let mut used = 0usize;
    for ch in s.chars() {
        let cw = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(1);
        if used + cw > limit { break; }
        out.push(ch);
        used += cw;
    }
    out.push('…');
    out
}

fn truncate_chars(s: &str, max: usize) -> String {
    if max == 0 { return String::new(); }
    if unicode_width::UnicodeWidthStr::width(s) <= max { return s.to_string(); }
    let limit = max.saturating_sub(1);
    let mut out = String::new();
    let mut used = 0usize;
    for ch in s.chars() {
        let cw = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(1);
        if used + cw > limit { break; }
        out.push(ch);
        used += cw;
    }
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn table_cols_always_fits_screen() {
        for width in [30u16, 60, 80, 120, 200] {
            let cols = TableCols::from_width(width);
            if cols.artist > 0 {
                // Normal layout: total after truncation + gaps is within the frame.
                let total = cols.title as u32 + cols.artist as u32 + cols.album as u32 + 9;
                assert!(total <= width as u32, "width {width} too wide");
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
        let dir = std::env::temp_dir().join(format!("aurora-app-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.db");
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
        App::new(db, vec![item], db_path)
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
            app.pending_eof = false;
            let loaded = crate::player::Event::Loaded { item: item.clone(), position: 0.0, duration: 0.1 };
            let eof = crate::player::Event::TrackEnd { reason: "eof".to_string() };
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
                cmds.iter().any(|c| matches!(c, crate::player::Command::LoadAndPlay(_))),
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
        app.play_item(&item);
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
        // Apple current at its end, Apple next in the mirrored window: no
        // QueueSync/LoadInQueue — Music.app advances on its own.
        app.auto_advance_if_needed();
        let cmds: Vec<_> = cmd_rx.try_iter().collect();
        assert!(!cmds.iter().any(|c| matches!(c, crate::player::Command::QueueSync(_) | crate::player::Command::LoadInQueue(_))),
            "expected no QueueSync/LoadInQueue, sent: {:?}", cmds);
        // Watcher reports stopped: aurora must play the next track.
        app.last_watcher_state = Some("stopped".to_string());
        app.auto_advance_if_needed();
        let cmds: Vec<_> = cmd_rx.try_iter().collect();
        assert!(cmds.iter().any(|c| matches!(c, crate::player::Command::QueueSync(_))),
            "expected QueueSync, sent: {:?}", cmds);
        assert!(cmds.iter().any(|c| matches!(c, crate::player::Command::LoadInQueue(_))),
            "expected LoadInQueue, sent: {:?}", cmds);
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
        assert!(cmds.iter().any(|c| matches!(c, crate::player::Command::LoadInQueue(_))),
            "expected LoadInQueue, sent: {:?}", cmds);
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
        app.auto_advance_if_needed();
        assert!(app.apple_end_since.is_none(), "expected timer reset outside end zone");
        let cmds: Vec<_> = cmd_rx.try_iter().collect();
        assert!(cmds.is_empty(), "expected no commands, sent: {:?}", cmds);
        app.clock.hard_sync(179.9, 180.0);
        app.auto_advance_if_needed();
        let cmds: Vec<_> = cmd_rx.try_iter().collect();
        assert!(!cmds.iter().any(|c| matches!(c, crate::player::Command::QueueSync(_) | crate::player::Command::LoadInQueue(_))),
            "expected no QueueSync/LoadInQueue (timer restarted, not stuck), sent: {:?}", cmds);
    }

    #[test]
    fn truncates_to_exact_width() {
        assert_eq!(truncate_to_width("hello", 10), "hello");
        assert_eq!(truncate_to_width("0123456789012345", 5), "0123…");
        assert_eq!(truncate_to_width("12345", 5), "12345");
        assert_eq!(truncate_to_width("anything", 0), "");
    }
}
