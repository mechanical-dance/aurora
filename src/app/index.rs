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
    RemoveStaleYouTubeMusic(std::collections::HashSet<String>),
    SetMeta(String, String),
    ResetCatalogIds,
    /// Persist a catalog id for one media item (follow-up handled in memory
    /// by the caller; the writer does only the DB write).
    SetCatalogId { item_id: String, catalog_id: String },
    /// Create a playlist and add the given tracks; ships a reply with the
    /// result and the prompt replay payload so the caller can show/re-show
    /// the prompt when the write fails with "playlist exists".
    CreatePlaylist { name: String, ids: Vec<String>, replay: PlaylistPrompt, reply: std::sync::mpsc::Sender<WriterReply> },
    /// Delete a playlist; ships a reply with the delete count.
    DeletePlaylist { id: String, name: String, reply: std::sync::mpsc::Sender<WriterReply> },
    /// Append tracks to an existing playlist; ships a reply with the
    /// outcome.
    AppendToPlaylist { id: String, name: String, ids: Vec<String>, reply: std::sync::mpsc::Sender<WriterReply> },
    /// Replace the Apple Music playlists and add their tracks.
    ReplaceApplePlaylists { playlists: Vec<crate::db::ApplePlaylistImport>, reply: std::sync::mpsc::Sender<WriterReply> },
    /// Replace the YouTube Music playlists and add their tracks.
    ReplaceYtmPlaylists { playlists: Vec<crate::db::YtmPlaylistImport>, reply: std::sync::mpsc::Sender<WriterReply> },
    /// A2: persist YouTube Music artist credits (one entry per indexed song:
    /// (video_id, [(artist_id, artist_name)])). Artists are upserted first,
    /// then set as the track's credits; credits without a channel id are
    /// skipped (no FK target). No reply.
    RecordYtmCredits(Vec<(String, Vec<(String, String)>)>),
    /// A2: record that the given names are aliases of `artist_id` (the
    /// manual "merge two artists" command). No reply.
    SetArtistAliases { artist_id: String, names: Vec<String> },
    /// Delete one meta row (used by the picker-cache clear, which cannot
    /// write through the read-only UI handle).
    DeleteMeta(String),
    /// Persist (or, for `None`, delete) the session. Routed through the
    /// writer thread so the UI never opens a fresh write connection
    /// behind an in-flight writer; the caller waits on the reply.
    SaveSession { state: Option<crate::session::SessionState>, reply: std::sync::mpsc::Sender<Result<(), String>> },
}

/// What the App does when a CreatePlaylist write fails with "playlist
/// exists": re-show the prompt with the attempted name.
#[derive(Clone)]
pub enum PlaylistPrompt {
    /// "save queue as" prompt (save_queue flow).
    SaveQueue,
    /// "new playlist" prompt (menu flow).
    NewPlaylist(Vec<String>),
}

/// Result of a reply-carrying writer command, delivered on the channel the
/// caller attached. Consumed once in poll_messages.
pub enum WriterReply {
    PlaylistCreated { name: String, count: usize, result: Result<(), String>, replay: PlaylistPrompt },
    PlaylistDeleted { name: String, result: Result<usize, String> },
    PlaylistAppended { name: String, n: usize, result: Result<(), String> },
    ApplePlaylistsReplaced { n: usize, result: Result<usize, String> },
    YtmPlaylistsReplaced { n: usize, result: Result<usize, String> },
}

impl WriterCmd {
    fn describe(&self) -> &'static str {
        match self {
            WriterCmd::Upsert(_) => "upsert",
            WriterCmd::RemoveStaleLocal(_) => "remove-stale-local",
            WriterCmd::RemoveExcludedLocal { .. } => "remove-excluded-local",
            WriterCmd::RemoveStaleApple(_) => "remove-stale-apple",
            WriterCmd::RemoveStaleYouTubeMusic(_) => "remove-stale-ytm",
            WriterCmd::SetMeta(_, _) => "set-meta",
            WriterCmd::DeleteMeta(_) => "delete-meta",
            WriterCmd::ResetCatalogIds => "reset-catalog-ids",
            WriterCmd::SetCatalogId { .. } => "set-catalog-id",
            WriterCmd::CreatePlaylist { .. } => "create-playlist",
            WriterCmd::DeletePlaylist { .. } => "delete-playlist",
            WriterCmd::AppendToPlaylist { .. } => "append-to-playlist",
            WriterCmd::ReplaceApplePlaylists { .. } => "replace-apple-playlists",
            WriterCmd::ReplaceYtmPlaylists { .. } => "replace-ytm-playlists",
            WriterCmd::RecordYtmCredits(_) => "record-ytm-credits",
            WriterCmd::SetArtistAliases { .. } => "set-artist-aliases",
            WriterCmd::SaveSession { .. } => "save-session",
        }
    }
}

/// True for commands that carry a reply channel; their acks always report Ok
/// so the ack loop doesn't log a duplicate error — the real outcome is on the
/// reply channel.
fn describe_reply_ack(cmd: &WriterCmd) -> bool {
    matches!(
        cmd,
        WriterCmd::CreatePlaylist { .. }
            | WriterCmd::DeletePlaylist { .. }
            | WriterCmd::AppendToPlaylist { .. }
            | WriterCmd::ReplaceApplePlaylists { .. }
            | WriterCmd::ReplaceYtmPlaylists { .. }
            | WriterCmd::SaveSession { .. }
    )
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

/// Build a YouTube Music client. If `auth` is set, the parsed auth headers
/// are attached to the transport (the library endpoint works unauthenticated,
/// so a client is always constructed).
fn build_ytm_client(auth: Option<&str>) -> crate::ytm::client::YtmClient {
    crate::ytm::client::YtmClient::client_for_auth(auth)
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
        // handle for list/meta reads. One writer lives for the App's
        // lifetime so UI writes are routed through it too.
        self.ensure_writer();

        // The Apple re-scan only runs when stale or forced. The
        // YouTube Music job is independent of Apple and is always
        // spawned when enabled (it has no stale-check by design).
        let ytm_enabled = self.index_youtube_music;
        let expected = match (apple, ytm_enabled) {
            (true, true) => 3u8,
            (true, false) => 2u8,
            (false, true) => 2u8,
            (false, false) => 1u8,
        };
        self.expected_sources = expected;
        self.sources_done = 0;
        self.apple_ok_pending = false;
        self.ytm_ok_pending = false;
        self.ytm_import_rx = None;
        self.final_metas_queued = false;
        self.failure_note = None;

        let (tx, rx) = channel::<IndexMsg>();
        self.index_rx = Some(rx);
        self.index_status = String::new();
        let mut active = vec![crate::source_set::SourceId::Local];
        if apple {
            active.push(crate::source_set::SourceId::Apple);
        }
        if self.index_youtube_music {
            active.push(crate::source_set::SourceId::YouTubeMusic);
        }
        self.index_active = active;
        self.index_progress.clear();
        self.index_cycle_index = 0;
        self.index_cycle_at = Some(std::time::Instant::now());
        self.record("index-start", &format!("force={} incremental={} apple={} ytm={}", force, !force, apple, self.index_youtube_music));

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
                        indexer::IndexEvent::Progress { source, done, total } => IndexMsg::Progress { source, done, total },
                        indexer::IndexEvent::Batch { source, items } => IndexMsg::Batch { source, items },
                        indexer::IndexEvent::Status { .. } => continue,
                        indexer::IndexEvent::Done { source, live_paths, apple_ok, apple_ids, ytm_ids } => {
                            IndexMsg::Done { source, live_paths, apple_ok, apple_ids, ytm_ids }
                        }
                        indexer::IndexEvent::YtmCredits { credits } => IndexMsg::YtmCredits { credits },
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
                        ytm_ids: None,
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
                            indexer::IndexEvent::Progress { source, done, total } => IndexMsg::Progress { source, done, total },
                            indexer::IndexEvent::Batch { source, items } => IndexMsg::Batch { source, items },
                            indexer::IndexEvent::Status { .. } => continue,
                            indexer::IndexEvent::Done { source, live_paths, apple_ok, apple_ids, ytm_ids } => {
                                IndexMsg::Done { source, live_paths, apple_ok, apple_ids, ytm_ids }
                            }
                            indexer::IndexEvent::YtmCredits { credits } => IndexMsg::YtmCredits { credits },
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
                            ytm_ids: None,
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

        // YouTube Music job (independent; skipped unless enabled).
        if self.index_youtube_music {
            let tx_ytm = tx.clone();
            let ytm_auth = self.ytm_auth.clone();
            std::thread::spawn(move || {
                let tx2 = tx_ytm.clone();
                let (events_tx, events_rx) = channel();
                let fwd = std::thread::spawn(move || {
                    while let Ok(ev) = events_rx.recv() {
                        let msg = match ev {
                            indexer::IndexEvent::Progress { source, done, total } => IndexMsg::Progress { source, done, total },
                            indexer::IndexEvent::Batch { source, items } => IndexMsg::Batch { source, items },
                            indexer::IndexEvent::Status { .. } => continue,
                            indexer::IndexEvent::Done { source, live_paths, apple_ok, apple_ids, ytm_ids } => {
                                IndexMsg::Done { source, live_paths, apple_ok, apple_ids, ytm_ids }
                            }
                            indexer::IndexEvent::YtmCredits { credits } => IndexMsg::YtmCredits { credits },
                        };
                        if tx2.send(msg).is_err() { return; }
                    }
                });
                let client = build_ytm_client(ytm_auth.as_deref());
                match indexer::run_ytm_job(&client, Some(events_tx.clone())) {
                    Ok(ids) => {
                        let _ = events_tx.send(indexer::IndexEvent::Done {
                            source: indexer::IndexSource::YouTubeMusic,
                            live_paths: std::collections::HashSet::new(),
                            apple_ok: false,
                            apple_ids: None,
                            ytm_ids: Some(ids),
                        });
                    }
                    Err(e) => {
                        let _ = tx_ytm.send(IndexMsg::Failed { source: indexer::IndexSource::YouTubeMusic, error: e.to_string() });
                    }
                }
                drop(events_tx);
                fwd.join().ok();
            });
        }
    }

    /// Lazily spawn the App's one writer thread (if it is not already
    /// alive). The writer owns the write connection; the UI keeps a
    /// read-only handle. The thread lives for the App's lifetime so UI
    /// writes and index writes share it.
    pub(super) fn ensure_writer(&mut self) {
        if self.writer_cmd_tx.is_some() { return; }
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel::<WriterCmd>();
        let (ack_tx, ack_rx) = std::sync::mpsc::channel::<(&'static str, Result<(), String>)>();
        let db_path = self.db_path.clone();
        std::thread::spawn(move || {
            let mut db = match crate::db::Db::open_migrated(&db_path) {
                Ok(d) => d,
                Err(e) => {
                    let _ = ack_tx.send(("writer-open", Err(e.to_string())));
                    return;
                }
            };
            while let Ok(cmd) = cmd_rx.recv() {
                let label = cmd.describe();
                // Reply-carrying commands always ack Ok — the real outcome
                // travels on the reply channel, so the ack loop neither
                // double-logs nor mistakes a failed write for a clean one.
                let reply_ack = describe_reply_ack(&cmd);
                // After media writes land, re-derive the canonical song
                // groups so the library view stays in sync.
                let relink_after = matches!(
                    cmd,
                    WriterCmd::Upsert(_)
                        | WriterCmd::RemoveStaleLocal(_)
                        | WriterCmd::RemoveExcludedLocal { .. }
                        | WriterCmd::RemoveStaleApple(_)
                        | WriterCmd::RemoveStaleYouTubeMusic(_)
                );
                let r_raw: Result<(), String> = match &cmd {
                    WriterCmd::Upsert(items) => db.upsert_many(items).map(|_| ()).map_err(|e| e.to_string()),
                    WriterCmd::RemoveStaleLocal(paths) => db.remove_stale_local(paths).map(|_| ()).map_err(|e| e.to_string()),
                    WriterCmd::RemoveExcludedLocal { dirs, excludes } => {
                        db.remove_excluded_local(dirs, excludes).map(|_| ()).map_err(|e| e.to_string())
                    }
                    WriterCmd::RemoveStaleApple(ids) => db.remove_stale_apple(ids).map(|_| ()).map_err(|e| e.to_string()),
                    WriterCmd::RemoveStaleYouTubeMusic(ids) => db.remove_stale_youtube_music(ids).map(|_| ()).map_err(|e| e.to_string()),
                    WriterCmd::SetMeta(k, v) => db.set_meta(k, v).map_err(|e| e.to_string()),
                    WriterCmd::DeleteMeta(k) => db.delete_meta(k).map_err(|e| e.to_string()),
                    WriterCmd::ResetCatalogIds => db.reset_empty_catalog_ids().map_err(|e| e.to_string()),
                    WriterCmd::SetCatalogId { item_id, catalog_id } => {
                        db.set_catalog_id(item_id, catalog_id).map_err(|e| e.to_string())
                    }
                    WriterCmd::CreatePlaylist { name, ids, replay, reply } => {
                        let result = db.create_playlist(name, ids).map(|_| ()).map_err(|e| e.to_string());
                        let _ = reply.send(WriterReply::PlaylistCreated {
                            name: name.clone(),
                            count: ids.len(),
                            result: result.clone(),
                            replay: replay.clone(),
                        });
                        result
                    }
                    WriterCmd::DeletePlaylist { id, name, reply } => {
                        let result = db.delete_playlist(id).map_err(|e| e.to_string());
                        let _ = reply.send(WriterReply::PlaylistDeleted {
                            name: name.clone(),
                            result: result.clone(),
                        });
                        result.map(|_| ())
                    }
                    WriterCmd::AppendToPlaylist { id, name, ids, reply } => {
                        let result = db.append_tracks_to_playlist(id, ids).map(|_| ()).map_err(|e| e.to_string());
                        let _ = reply.send(WriterReply::PlaylistAppended {
                            name: name.clone(),
                            n: ids.len(),
                            result: result.clone(),
                        });
                        result
                    }
                    WriterCmd::RecordYtmCredits(credits) => {
                        let mut result: Result<(), String> = Ok(());
                        for (video_id, artists) in credits {
                            if result.is_err() { break; }
                            let media_id = format!("yt:{}", video_id);
                            let creds: Vec<(String, String)> = artists
                                .iter()
                                .filter(|(id, _)| !id.is_empty())
                                .cloned()
                                .collect();
                            if creds.is_empty() { continue; }
                            if let Err(e) = db.set_track_artists(&media_id, &creds) {
                                result = Err(e.to_string());
                            }
                        }
                        result
                    }
                    WriterCmd::SetArtistAliases { artist_id, names } => {
                        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
                        db.set_artist_aliases(artist_id, &refs).map(|_| ()).map_err(|e| e.to_string())
                    }
                    WriterCmd::SaveSession { state, reply } => {
                        let r = match state {
                            Some(state) => crate::session::save(&mut db, state).map_err(|e| e.to_string()),
                            None => crate::session::delete(&mut db).map_err(|e| e.to_string()),
                        };
                        let _ = reply.send(r.clone());
                        r
                    }
                    WriterCmd::ReplaceApplePlaylists { playlists, reply } => {
                        let result = db.replace_apple_playlists(playlists).map_err(|e| e.to_string());
                        let _ = reply.send(WriterReply::ApplePlaylistsReplaced {
                            n: playlists.len(),
                            result: result.clone(),
                        });
                        result.map(|_| ())
                    }
                    WriterCmd::ReplaceYtmPlaylists { playlists, reply } => {
                        let result = db.replace_ytm_playlists(playlists).map_err(|e| e.to_string());
                        let _ = reply.send(WriterReply::YtmPlaylistsReplaced {
                            n: playlists.len(),
                            result: result.clone(),
                        });
                        result.map(|_| ())
                    }
                };
                let r = if relink_after {
                    r_raw.and_then(|()| db.relink().map_err(|e| e.to_string()))
                } else {
                    r_raw
                };
                let ack_result = if reply_ack { Ok(()) } else { r };
                let _ = ack_tx.send((label, ack_result));
            }
        });
        self.writer_cmd_tx = Some(cmd_tx);
        self.writer_ack_rx = Some(ack_rx);
    }

    /// Queue a meta write through the writer thread. Only safe for the
    /// session store and the picker cache — the App's own handle is
    /// read-only, so direct writes there are silent no-ops.
    pub fn queue_set_meta(&mut self, key: String, value: String) {
        self.queue_writer(WriterCmd::SetMeta(key, value));
    }

    /// Queue a meta delete through the writer thread (same read-only
    /// rationale as `queue_set_meta`).
    pub fn queue_delete_meta(&mut self, key: String) {
        self.queue_writer(WriterCmd::DeleteMeta(key));
    }

    /// Send a reply-carrying command. The reply travels on a channel stored
    /// in `pending_replies`; poll_messages consumes it exactly once and runs
    /// the follow-up (status, reload, select).
    pub(super) fn queue_reply(&mut self, make_cmd: impl FnOnce(std::sync::mpsc::Sender<WriterReply>) -> WriterCmd) {
        let (tx, rx) = std::sync::mpsc::channel::<WriterReply>();
        self.pending_replies.push(rx);
        self.queue_writer(make_cmd(tx));
    }

    /// Send a command to the writer thread. Awaits via acks in poll_messages.
    pub(super) fn queue_writer(&mut self, cmd: WriterCmd) {
        self.ensure_writer();
        match self.writer_cmd_tx.as_ref().unwrap().send(cmd) {
            Ok(()) => self.pending_writer += 1,
            Err(send_error) => {
                // The writer thread is dead: respawn it and retry once.
                self.writer_cmd_tx = None;
                self.writer_ack_rx = None;
                self.pending_writer = 0;
                self.ensure_writer();
                if let Some(tx) = self.writer_cmd_tx.as_ref() {
                    if tx.send(send_error.0).is_ok() { self.pending_writer += 1; }
                }
            }
        }
    }

    /// True when the stored "apple_indexed_at" is missing, older than 24h, or
    /// Music.app's track count differs from the DB's. Used to skip a fresh
    /// Apple re-scan on `i`.
    pub(super) fn apple_scan_stale(&self) -> bool {
        if let Some(n) = music_track_count() {
            if n != self.db.count_by_source().unwrap_or_default().iter().find(|(s, _)| s == "apple_music").map(|(_, n)| *n).unwrap_or(0) { return true; }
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
        if self.ytm_ok_pending && self.index_youtube_music {
            let auth = self.ytm_auth.clone();
            let (tx, rx) = channel();
            self.ytm_import_rx = Some(rx);
            std::thread::spawn(move || {
                let client = build_ytm_client(auth.as_deref());
                let _ = tx.send(indexer::fetch_ytm_playlists(&client));
            });
        }

        self.refresh_list();
        self.index_progress.clear();
        self.index_active.clear();
        self.index_cycle_at = None;
        self.index_cycle_index = 0;
        self.index_status = match self.failure_note.take() {
            Some(note) => format!("{} ({} items)", note, self.items.len()),
            None => format!("indexed {} items (just now)", self.items.len()),
        };
        self.status = self.index_status.clone();
        self.record("index-done", &format!("{} items", self.items.len()));
        crate::publish_library_stats(&self.db_path);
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
            IndexMsg::Progress { source, done, total } => {
                self.index_progress.insert(source_id(source), (done, total));
            }
            IndexMsg::Batch { source: _src, items } => {
                if !items.is_empty() {
                    self.queue_writer(WriterCmd::Upsert(items));
                }
            }
            IndexMsg::YtmCredits { credits } => {
                if !credits.is_empty() {
                    self.queue_writer(WriterCmd::RecordYtmCredits(credits));
                }
            }
            IndexMsg::Done { source, live_paths, apple_ok, apple_ids, ytm_ids } => {
                self.sources_done += 1;
                let sid = source_id(source);
                self.index_active.retain(|s| *s != sid);
                match source {
                    indexer::IndexSource::Local => {
                        self.queue_writer(WriterCmd::RemoveStaleLocal(live_paths));
                    }
                    indexer::IndexSource::Apple => {
                        self.handle_apple_done(apple_ok, apple_ids);
                    }
                    indexer::IndexSource::YouTubeMusic => {
                        if let Some(ids) = ytm_ids {
                            self.ytm_ok_pending = true;
                            self.queue_writer(WriterCmd::RemoveStaleYouTubeMusic(ids));
                        }
                    }
                }
                self.queue_final_metas();
                self.maybe_finish();
            }
            IndexMsg::Failed { source, error } => {
                self.sources_done += 1;
                let sid = source_id(source);
                self.index_active.retain(|s| *s != sid);
                self.failure_note = Some(format!("{} failed: {}", source_label(source), error));
                self.record("index-failed", &format!("{}: {}", source_label(source), error));
                self.index_status = format!("{} failed: {}", source_label(source), error);
                // A rejected YTM session (401/403/auth) means the saved auth
                // is dead — surface the re-auth gate now, even though the
                // startup probe already ran and already cleared it.
                if source == indexer::IndexSource::YouTubeMusic && ytm_auth_dead_error(&error) {
                    self.record("auth-dead", "youtube music rejected a runtime request");
                    self.apply_auth_probe(crate::auth_probe::AuthProbeMsg {
                        apple: None,
                        ytm: Some(crate::auth_probe::Verdict::Dead),
                    });
                }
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

    pub(super) fn toggle_favorite(&mut self) {
        let Some(row) = self.view.get(self.selected).cloned() else { return };
        if !matches!(row.kind, crate::nav::RowKind::Song) {
            self.status = "select a song first".to_string();
            self.needs_draw = true;
            return;
        }
        let Some(item) = self.row_item(&row) else { return };
        let id = item.id.clone();
        self.toggle_favorite_id(&id);
    }

    pub(super) fn toggle_favorite_id(&mut self, id: &str) {
        let id = id.to_string();
        let now_fav = !self.favorites.contains(&id);
        // The UI's db handle is read-only in the live app; writes go through
        // a short-lived migrated handle, like other UI-side writes.
        let mut w = match crate::db::Db::open_migrated(&self.db_path) {
            Ok(w) => w,
            Err(e) => {
                self.status = format!("favorite: {}", e);
                self.needs_draw = true;
                return;
            }
        };
        if let Err(e) = w.set_favorite(&id, now_fav) {
            self.status = format!("favorite: {}", e);
            self.needs_draw = true;
            return;
        }
        if now_fav { self.favorites.insert(id.clone()); } else { self.favorites.remove(&id); }
        // Maintain the Favorites playlist in library order.
        let ids: Vec<String> = self.items.iter()
            .filter(|it| self.favorites.contains(&it.id))
            .map(|it| it.id.clone())
            .collect();
        if let Err(e) = w.sync_favorites_playlist(&ids) {
            self.status = format!("favorite playlist: {}", e);
            self.needs_draw = true;
            return;
        }
        self.reload_playlists();
        self.counts_dirty = true;
        self.status = if now_fav { "favorited".to_string() } else { "unfavorited".to_string() };
        self.needs_draw = true;
    }

    pub(super) fn refresh_list(&mut self) {
        let items = match self.db.list_songs("") {
            Ok(v) => v,
            Err(e) => {
                self.set_error("index", &format!("refresh failed: {}", e));
                self.items.clear();
                return;
            }
        };
        self.items = items;
        self.favorites = self.db.favorite_ids().unwrap_or_default().into_iter().collect();
        self.counts_dirty = true;
        self.rebuild_view();
    }
}

/// True when an index-failure error string looks like a rejected YTM session.
fn ytm_auth_dead_error(error: &str) -> bool {
    error.starts_with("http 401")
        || error.starts_with("http 403")
        || error.starts_with("auth error")
}
