//! Indexing: background scan, refresh of the visible list.
use super::*;

impl App {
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
        self.start_index_inner(dirs, exclude_dirs, apple, cache_dir, skip_existing, force);
    }

    /// Re-read the library after a schema migration — all existing rows
    /// (local files and Apple Music) are re-scanned without the user
    /// pressing I. Uses the same single-shot path as a full index but
    /// skips the force path's catalog-id reset.
    pub fn start_reindex(&mut self, dirs: Vec<PathBuf>, exclude_dirs: Vec<PathBuf>, apple: bool, cache_dir: PathBuf) {
        if self.index_rx.is_some() {
            self.index_status = "indexing…".to_string();
            return;
        }
        self.start_index_inner(dirs, exclude_dirs, apple, cache_dir, None, false);
    }

    fn start_index_inner(
        &mut self,
        dirs: Vec<PathBuf>,
        exclude_dirs: Vec<PathBuf>,
        apple: bool,
        cache_dir: PathBuf,
        skip_existing: Option<std::collections::HashMap<PathBuf, (i64, i64)>>,
        force: bool,
    ) {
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
            let msg = indexer::run_index_incremental(dirs, apple, cache_dir, exclude_dirs, skip_existing, Some(events_tx)).err();
            fwd.join().ok();
            if let Some(e) = msg {
                let _ = tx.send(IndexMsg::Failed(e.to_string()));
            }
        });
    }

    /// True when the stored "apple_indexed_at" is missing, older than 24h, or
    /// Music.app's track count differs from the DB's. Used to skip a fresh
    /// Apple re-scan on `i`.
    pub(super) fn apple_scan_stale(&self) -> bool {
        if let Some(n) = music_track_count() {
            if n != self.db.count_apple().unwrap_or(0) { return true; }
        }
        let Some(ts) = self.db.get_meta("apple_indexed_at") else { return true; };
        let Some(epoch) = ts.parse::<u64>().ok() else { return true; };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
        now.saturating_sub(epoch) > 24 * 60 * 60
    }

    pub(super) fn apply_index_batch(&mut self, items: Vec<MediaItem>) {
        let _ = self.db.upsert_many(&items);
        self.index_status = "indexing…".to_string();
        self.refresh_list();
    }

    pub(super) fn handle_index_msg(&mut self, msg: IndexMsg) {
        self.needs_draw = true;
        match msg {
            IndexMsg::Status(s) => { self.index_status = s;}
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

    pub(super) fn refresh_list(&mut self) {
        self.items = self.db.list("").unwrap_or_default();
        self.rebuild_view();
    }

}
