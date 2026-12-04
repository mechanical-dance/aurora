//! Indexing: background scan (per-source jobs), progress, refresh of the visible list.
//!
//! Local and Apple Music are two independent jobs running on their own
//! threads; a single DB writer thread owns the write connection. The UI
//! thread performs no DB writes during a run — batches and the post-run
//! cleanup are queued to the writer thread, and the list refreshes only
//! when writes are applied.
use super::*;

/// Commands the UI sends to the writer thread. FIFO: the writer applies
/// them in send order, so batches are always applied before the
/// stale-removal cleanup.
pub enum WriterCmd {
    Upsert(Vec<MediaItem>),
    RemoveStaleLocal(std::collections::HashSet<std::path::PathBuf>),
    RemoveExcludedLocal { dirs: Vec<std::path::PathBuf>, excludes: Vec<std::path::PathBuf> },
    RemoveStaleApple(std::collections::HashSet<String>),
    SetMeta(String, String),
    ResetCatalogIds,
}

impl WriterCmd {
    fn describe(&self) -> &'static str {
        match self {
            WriterCmd::Upsert(_) => "upsert",
            WriterCmd::RemoveStaleLocal(_) => "remove-stale-local",
            WriterCmd::RemoveExcludedLocal { .. } => "remove-excluded-local",
            WriterCmd::RemoveStaleApple(_) => "remove-stale-apple",
            WriterCmd::SetMeta(_, _) => "set-meta",
            WriterCmd::ResetCatalogIds => "reset-catalog-ids",
        }
    }
}

fn source_id(source: indexer::IndexSource) -> crate::source_set::SourceId {
    match source {
        indexer::IndexSource::Local => crate::source_set::SourceId::Local,
        indexer::IndexSource::Apple => crate::source_set::SourceId::Apple,
        indexer::IndexSource::YouTubeMusic => crate::source_set::SourceId::YouTubeMusic,
    }
}

fn source_label(source: indexer::IndexSource) -> &'static str {
    match source {
        indexer::IndexSource::Local => "local",
        indexer::IndexSource::Apple => "apple",
        indexer::IndexSource::YouTubeMusic => "yt music",
    }
}

impl App {
    pub fn start_index(&mut self, dirs: Vec<PathBuf>, exclude_dirs: Vec<PathBuf>, apple: bool, cache_dir: PathBuf, force: bool) {
        if self.index_rx.is_some() {
            self.index_status = "indexing…".to_string();
            return;
        }
        let skip_existing = if force { None } else { Some(self.db.existing_local_files()) };
        let apple_stale = self.apple_scan_stale();
        let apple = apple && (force || apple_stale);
        self.start_index_inner(dirs, exclude_dirs, apple, cache_dir, skip_existing, force);
    }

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
        // The writer thread owns all DB writes; the UI keeps its own read
        // handle for list/meta reads.
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel::<WriterCmd>();
        let (ack_tx, ack_rx) = std::sync::mpsc::channel::<(&'static str, Result<(), String>)>();
        let db_path = self.db_path.clone();
        std::thread::spawn(move || {
            let mut db = match crate::db::Db::open(&db_path) {
                Ok(d) => d,
                Err(e) => {
                    let _ = ack_tx.send(("writer-open", Err(e.to_string())));
                    return;
                }
            };
            while let Ok(cmd) = cmd_rx.recv() {
                let label = cmd.describe();
                let r = match &cmd {
                    WriterCmd::Upsert(items) => db.upsert_many(items).map(|_| ()),
                    WriterCmd::RemoveStaleLocal(paths) => db.remove_stale_local(paths).map(|_| ()),
                    WriterCmd::RemoveExcludedLocal { dirs, excludes } => {
                        db.remove_excluded_local(dirs, excludes).map(|_| ())
                    }
                    WriterCmd::RemoveStaleApple(ids) => db.remove_stale_apple(ids).map(|_| ()),
                    WriterCmd::SetMeta(k, v) => db.set_meta(k, v),
                    WriterCmd::ResetCatalogIds => db.reset_empty_catalog_ids(),
                };
                let _ = ack_tx.send((label, r.map_err(|e| e.to_string())));
            }
        });
        self.writer_cmd_tx = Some(cmd_tx);
        self.writer_ack_rx = Some(ack_rx);
        self.pending_writer = 0;

        // Apple re-scan only when stale or forced.
        let expected = if apple { 2u8 } else { 1u8 };
        self.expected_sources = expected;
        self.sources_done = 0;
        self.apple_ok_pending = false;
        self.final_metas_queued = false;
        self.failure_note = None;

        let (tx, rx) = channel::<IndexMsg>();
        self.index_rx = Some(rx);
        self.index_status = "indexing…".to_string();
        self.record("index-start", &format!("force={} incremental={} apple={}", force, !force, apple));

        if force {
            self.queue_writer(WriterCmd::ResetCatalogIds);
        }

        // Local job.
        let tx_local = tx.clone();
        let local_cache = cache_dir.clone();
        let local_dirs = dirs.clone();
        let local_exclude = exclude_dirs.clone();
        std::thread::spawn(move || {
            let tx2 = tx_local.clone();
            let (events_tx, events_rx) = channel();
            let fwd = std::thread::spawn(move || {
                while let Ok(ev) = events_rx.recv() {
                    let msg = match ev {
                        indexer::IndexEvent::Batch { source, items } => IndexMsg::Batch { source, items },
                        indexer::IndexEvent::Status { source, line } => IndexMsg::Status { source, line },
                        indexer::IndexEvent::Done { source, live_paths, apple_ok, apple_ids } => {
                            IndexMsg::Done { source, live_paths, apple_ok, apple_ids }
                        }
                    };
                    if tx2.send(msg).is_err() { return; }
                }
            });
            match indexer::run_local_job(local_dirs, local_exclude, local_cache, skip_existing, Some(events_tx.clone())) {
                Ok(live_paths) => {
                    let _ = events_tx.send(indexer::IndexEvent::Done {
                        source: indexer::IndexSource::Local,
                        live_paths,
                        apple_ok: false,
                        apple_ids: None,
                    });
                }
                Err(e) => {
                    let _ = tx_local.send(IndexMsg::Failed { source: indexer::IndexSource::Local, error: e.to_string() });
                }
            }
            drop(events_tx);
            fwd.join().ok();
        });

        // Apple job (independent; a failure does not stop the local job).
        if apple {
            let tx_apple = tx.clone();
            std::thread::spawn(move || {
                let tx2 = tx_apple.clone();
                let (events_tx, events_rx) = channel();
                let fwd = std::thread::spawn(move || {
                    while let Ok(ev) = events_rx.recv() {
                        let msg = match ev {
                            indexer::IndexEvent::Batch { source, items } => IndexMsg::Batch { source, items },
                            indexer::IndexEvent::Status { source, line } => IndexMsg::Status { source, line },
                            indexer::IndexEvent::Done { source, live_paths, apple_ok, apple_ids } => {
                                IndexMsg::Done { source, live_paths, apple_ok, apple_ids }
                            }
                            };
                        if tx2.send(msg).is_err() { return; }
                    }
                });
                match indexer::run_apple_job(Some(events_tx.clone())) {
                    Ok(ids) => {
                        let _ = events_tx.send(indexer::IndexEvent::Done {
                            source: indexer::IndexSource::Apple,
                            live_paths: std::collections::HashSet::new(),
                            apple_ok: true,
                            apple_ids: ids,
                        });
                    }
                    Err(e) => {
                        let _ = tx_apple.send(IndexMsg::Failed { source: indexer::IndexSource::Apple, error: e.to_string() });
                    }
                }
                drop(events_tx);
                fwd.join().ok();
            });
        }
    }

    /// Send a command to the writer thread. Awaits via acks in poll_messages.
    fn queue_writer(&mut self, cmd: WriterCmd) {
        self.pending_writer += 1;
        if let Some(tx) = self.writer_cmd_tx.as_ref() {
            let _ = tx.send(cmd);
        }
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

    /// Handle one writer ack: decrement the pending count, then finish the
    /// run (refresh, follow-ups, record) when all sources are done and all
    /// writes are applied.
    pub(super) fn handle_writer_ack(&mut self, label: &'static str, result: Result<(), String>) {
        self.pending_writer = self.pending_writer.saturating_sub(1);
        if let Err(e) = result {
            use std::borrow::Cow;
            let msg: Cow<'_, str> = match label {
                "writer-open" => Cow::Borrowed("DB writer failed to open"),
                "upsert" => Cow::Owned(format!("upsert failed: {}", e)),
                "remove-stale-local" => Cow::Owned(format!("remove-stale-local failed: {}", e)),
                "remove-excluded-local" => Cow::Owned(format!("remove-excluded-local failed: {}", e)),
                "remove-stale-apple" => Cow::Owned(format!("remove-stale-apple failed: {}", e)),
                "set-meta" => Cow::Owned(format!("set-meta failed: {}", e)),
                "reset-catalog-ids" => Cow::Owned(format!("reset-catalog-ids failed: {}", e)),
                _ => Cow::Owned(format!("writer command {} failed: {}", label, e)),
            };
            self.set_error("index", &msg);
            self.record("index", &msg);
        }
        self.maybe_finish();
    }

    /// Finish the index run once every source has been accounted for and
    /// every writer command has been applied.
    pub(super) fn maybe_finish(&mut self) {
        if self.index_rx.is_none() { return; }
        if self.sources_done < self.expected_sources || self.pending_writer > 0 { return; }
        let _ = self.index_rx.take();
        let _ = self.writer_cmd_tx.take();
        let _ = self.writer_ack_rx.take();

        // Final follow-ups (Apple import, art prefetch, catalog pass) run
        // on a complete Apple scan.
        if self.apple_ok_pending {
            let (tx, rx) = channel();
            self.apple_import_rx = Some(rx);
            std::thread::spawn(move || {
                let _ = tx.send(indexer::fetch_apple_playlists());
            });
            self.spawn_art_prefetch();
            self.spawn_catalog_pass();
        }

        self.refresh_list();
        self.index_status = match self.failure_note.take() {
            Some(note) => format!("{} ({} items)", note, self.items.len()),
            None => format!("indexed {} items (just now)", self.items.len()),
        };
        self.status = self.index_status.clone();
        self.record("index-done", &format!("{} items", self.items.len()));
    }

    /// Queue the final meta writes when the last source is accounted for;
    /// the run completes when they are applied.
    fn queue_final_metas(&mut self) {
        if self.sources_done < self.expected_sources || self.final_metas_queued { return; }
        self.final_metas_queued = true;
        self.refresh_list();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
        self.queue_writer(WriterCmd::SetMeta(
            "last_index_completed_at".to_string(),
            now.to_string(),
        ));
        self.queue_writer(WriterCmd::SetMeta(
            "last_index_count".to_string(),
            self.items.len().to_string(),
        ));
    }

    pub(super) fn handle_index_msg(&mut self, msg: IndexMsg) {
        self.needs_draw = true;
        match msg {
            IndexMsg::Status { source, line } => {
                self.index_status = line.clone();
                self.child_status.insert(source_id(source), line);
            }
            IndexMsg::Batch { source: _src, items } => {
                if !items.is_empty() {
                    self.queue_writer(WriterCmd::Upsert(items));
                }
            }
            IndexMsg::Done { source, live_paths, apple_ok, apple_ids } => {
                self.sources_done += 1;
                self.child_status.remove(&source_id(source));
                match source {
                    indexer::IndexSource::Local => {
                        self.queue_writer(WriterCmd::RemoveStaleLocal(live_paths));
                    }
                    indexer::IndexSource::Apple => {
                        self.handle_apple_done(apple_ok, apple_ids);
                    }
                    indexer::IndexSource::YouTubeMusic => {}
                }
                self.queue_final_metas();
                self.maybe_finish();
            }
            IndexMsg::Failed { source, error } => {
                self.sources_done += 1;
                self.child_status.remove(&source_id(source));
                self.failure_note = Some(format!("{} failed: {}", source_label(source), error));
                self.record("index-failed", &format!("{}: {}", source_label(source), error));
                self.index_status = format!("{} failed: {}", source_label(source), error);
                self.queue_final_metas();
                self.maybe_finish();
            }
        }
    }

    /// Apple job finished. Cleanup + follow-ups on success; failure is
    /// recorded, not fatal to local.
    fn handle_apple_done(&mut self, apple_ok: bool, apple_ids: Option<std::collections::HashSet<String>>) {
        if !apple_ok {
            self.apple_unavailable = true;
            self.failure_note = Some("apple music scan failed".to_string());
            self.index_status = "apple music scan failed — local index still applied".to_string();
            return;
        }
        self.apple_ok_pending = true;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
        if let Some(ids) = apple_ids {
            self.queue_writer(WriterCmd::RemoveStaleApple(ids));
        }
        self.queue_writer(WriterCmd::SetMeta("apple_indexed_at".to_string(), now.to_string()));
        if let Some(cfg) = self.index_config.clone() {
            let (dirs, exclude, _apple, _cache) = cfg;
            self.queue_writer(WriterCmd::RemoveExcludedLocal { dirs, excludes: exclude });
        }
    }

    pub(super) fn refresh_list(&mut self) {
        let items = match self.db.list("") {
            Ok(v) => v,
            Err(e) => {
                self.set_error("index", &format!("refresh failed: {}", e));
                self.items.clear();
                return;
            }
        };
        self.items = items;
        self.rebuild_view();
        self.recompute_counts();
    }
}
