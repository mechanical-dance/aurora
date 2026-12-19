//! Events: Apple sync, message polling, auto-advance.
use super::*;

/// Parse the pass's "catalog ids: albums N/M" progress line into
/// (done, total) for the lyrics pane.
fn parse_catalog_progress(s: &str) -> Option<(usize, usize)> {
    let rest = s.strip_prefix("catalog ids: albums ")?;
    let (done, total) = rest.split_once('/')?;
    Some((done.parse().ok()?, total.parse().ok()?))
}

/// Durable marker so the Accessibility dialog only ever opens once per
/// grant: cleared when media keys actually arrive, written when the dialog
/// opens. Lives next to the telemetry log (no new config field needed).
fn accessibility_prompt_marker_path(app: &App) -> std::path::PathBuf {
    let base = app.telemetry_path.parent().map(|p| p.to_path_buf())
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    base.join("accessibility-prompt.flag")
}
fn accessibility_prompt_marker_exists(app: &App) -> bool {
    accessibility_prompt_marker_path(app).exists()
}
fn accessibility_prompt_marker_write(app: &App) {
    let _ = std::fs::write(accessibility_prompt_marker_path(app), "");
}
fn accessibility_prompt_marker_clear(app: &App) {
    let _ = std::fs::remove_file(accessibility_prompt_marker_path(app));
}

impl App {
    /// Run the follow-up for a reply-carrying writer command exactly once.
    fn apply_writer_reply(&mut self, reply: crate::app::index::WriterReply) {
        use crate::app::index::PlaylistPrompt;
        use crate::overlay::PromptAction;
        match reply {
            crate::app::index::WriterReply::PlaylistCreated { name, count, result, replay } => {
                match result {
                    Ok(()) => {
                        match replay {
                            PlaylistPrompt::SaveQueue => {
                                self.status = format!("saved playlist {} ({} tracks)", name, count);
                            }
                            PlaylistPrompt::NewPlaylist(_) => {
                                self.status = format!("created playlist {} ({} track{})", name, count, if count == 1 { "" } else { "s" });
                            }
                        }
                        self.reload_playlists();
                        self.rebuild_view();
                    }
                    Err(msg) if msg.contains("playlist exists") => {
                        self.status = format!("playlist exists: {}", name);
                        let (label, on_enter) = match replay {
                            PlaylistPrompt::SaveQueue => ("save queue as".to_string(), PromptAction::SaveQueue),
                            PlaylistPrompt::NewPlaylist(batch) => ("new playlist".to_string(), PromptAction::NewPlaylist(batch)),
                        };
                        self.overlay = Overlay::Prompt { label, text: name, on_enter };
                    }
                    Err(msg) => {
                        self.status = format!("save failed: {}", msg);
                        self.overlay = Overlay::None;
                    }
                }
            }
            crate::app::index::WriterReply::PlaylistDeleted { name, result } => {
                match result {
                    Ok(_n) => {
                        self.status = format!("deleted playlist {}", name);
                        self.reload_playlists();
                        self.rebuild_view();
                    }
                    Err(msg) => self.status = format!("delete failed: {}", msg),
                }
            }
            crate::app::index::WriterReply::PlaylistAppended { name, n, result } => {
                match result {
                    Ok(()) => {
                        self.status = format!("added {} track{} to {}", n, if n == 1 { "" } else { "s" }, name);
                        self.reload_playlists();
                        self.rebuild_view();
                    }
                    Err(msg) => self.status = format!("add failed: {}", msg),
                }
            }
            crate::app::index::WriterReply::ApplePlaylistsReplaced { n, result } => {
                match result {
                    Ok(matched) => {
                        self.record("apple-playlists-indexed", &format!("{} playlists, {} tracks", n, matched));
                        self.reload_playlists();
                        self.rebuild_view();
                        self.needs_draw = true;
                    }
                    Err(e) => self.record("apple-playlists-failed", &e),
                }
            }
            crate::app::index::WriterReply::YtmPlaylistsReplaced { n, result } => {
                match result {
                    Ok(matched) => {
                        self.record("ytm-playlists-indexed", &format!("{} playlists, {} tracks", n, matched));
                        self.reload_playlists();
                        self.rebuild_view();
                        self.needs_draw = true;
                    }
                    Err(e) => self.record("ytm-playlists-failed", &e),
                }
            }
        }
    }

    /// First Apple watcher tick after a load confirms playback; later
    /// ticks update the clock like a hard sync.
    pub(super) fn handle_apple_state(&mut self, position: f64, duration: f64, state: String, paused: bool, persistent_id: String) {
        // A tick carrying a superseded load's identity belongs to a dead
        // load: drop it entirely — never follow it, confirm it or count it
        // toward the pending load's attempts.
        if !persistent_id.is_empty()
            && self.superseded_ids.iter().any(|id| id.eq_ignore_ascii_case(&persistent_id))
        {
            return;
        }
        // A late `stopped` tick whose payload does not match the current
        // track is stale — it belongs to a superseded load, never to the
        // track that replaced it. Drop it without arming the advance.
        if state == "stopped" {
            if let Some(c) = self.current.as_ref() {
                let cur_id = c.item.music_id.as_deref().unwrap_or("");
                if !cur_id.is_empty()
                    && !persistent_id.is_empty()
                    && !persistent_id.eq_ignore_ascii_case(cur_id)
                {
                    return;
                }
            }
        }
        self.last_watcher_state = Some(state.clone());
        self.last_watcher_tick_at = Some(std::time::Instant::now());
        // A6: Music.app is not running — freeze the clock, send Detach.
        if state == "notrunning" {
            if let Some(c) = self.current.as_ref() {
                if c.item.source_type == SourceType::AppleMusic {
                    let pos = self.clock.estimated_position();
                    self.clock.set_running(false);
                    self.pending_seek = None;
                    self.seek_in_flight = None;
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
                self.play_failed = false;
                self.pending_load = None;
                self.pending_confirm_attempts = 0;
                self.record(
                    "confirm",
                    &format!("state={} pos={:.1}s dur={:.1}s for: {} (persistent id {})", state, position, duration, item.title, persistent_id),
                );
                self.clock.on_load(position, duration);
                self.current = Some(CurrentPlay { item: item.clone(), paused, resume_from: None });
                self.last_watcher_state = None;
                // Do NOT clear pending_load_seq here — the real Loaded event
                // (which carries the mirror report) arrives after this tick.
                // It must stay armed so the load is not dropped as stale.
                self.current_load_seq = self.pending_load_seq;
                self.confirmed_position = Some(position);
                self.status = format!("playing: {}", item.title);
                if let Some(pos) = self.pending_seek.take() {
                    let _ = self.players.tx.send(crate::player::Command::Seek(pos));
                    self.clock.hard_sync(pos, duration);
                }
                // No redundant sync here: the Loaded event from the
                // LoadInQueue command carries the mirror report and sets
                // mirror_sync_key once the window is verified.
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
                    self.pending_load_seq = None;
                    self.pending_confirm_attempts = 0;
                    self.set_error(
                        "play",
                        &format!("Music.app is playing a different track (state: {}, id: {})", state, persistent_id),
                    );
                    self.play_failed = true;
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
                    // instead of erroring. Never guess which duplicate
                    // played: only follow when the id is unique in the queue.
                    let new_id = persistent_id.trim().to_string();
                    let match_qi = self.unique_queue_occurrence(&new_id);
                    let dup_count = if match_qi.is_none() {
                        self.queue.as_ref().map(|q| {
                            q.items.iter().filter(|it| {
                                it.music_id.as_deref()
                                    .map(|m| m.trim().eq_ignore_ascii_case(&new_id))
                                    .unwrap_or(false)
                            }).count()
                        }).unwrap_or(0)
                    } else { 0 };
                    if dup_count > 1 {
                        self.record("follow", &format!("ambiguous: {} ({} occurrences — not following)", new_id, dup_count));
                        self.status = format!("{}: {} occurrences in queue — not following", new_id, dup_count);
                        self.needs_draw = true;
                        return;
                    }
                    if let Some(qi) = match_qi {
                        // Never follow through an unverified mirror window:
                        // the native order is only proof when the playlist
                        // was verified against the queue. An unverified
                        // order must not move the queue cursor.
                        let verified = self.mirror_sync_key.as_ref()
                            .map(|v| v.contains(&new_id))
                            .unwrap_or(false);
                        if !verified {
                            // The recovery ladder owns the status line while
                            // a loss episode is active — don't repeat the
                            // dead-end line per tick.
                            if self.loss.is_none() {
                                self.record("follow", &format!("unverified: {} (not in verified mirror — not following)", new_id));
                                self.status = format!("Music.app moved to {} — order unverified — not following", new_id);
                                self.needs_draw = true;
                            } else {
                                self.record("follow", &format!("unverified while ladder engaged: {} — not following", new_id));
                            }
                            return;
                        }
                        let (item, _) = {
                            let q = self.queue.as_mut().unwrap();
                            q.pos = qi;
                            (q.items[qi].clone(), qi)
                        };
                        self.play_failed = false;
                        self.current = Some(CurrentPlay { item: item.clone(), paused, resume_from: None });
                        self.confirmed_position = Some(position);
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
            // already playing that aurora lost track of. Never guess which
            // duplicate played — only adopt when the id occurs exactly once.
            let new_id = persistent_id.trim().to_string();
            let dup_count = self.queue.as_ref().map(|q| {
                q.items.iter().filter(|it| {
                    it.music_id.as_deref()
                        .map(|m| m.trim().eq_ignore_ascii_case(&new_id))
                        .unwrap_or(false)
                }).count()
            }).unwrap_or(0);
            if dup_count > 1 {
                self.record("follow", &format!("ambiguous: {} ({} occurrences — not adopting)", new_id, dup_count));
                self.status = format!("{}: {} occurrences in queue — not adopting", new_id, dup_count);
                self.needs_draw = true;
                return;
            }
            let match_qi = self.unique_queue_occurrence(&new_id);
            // Adopt only when the native order is verified against the queue
            // — an unverified active order is not proof that Music.app will
            // follow the mirrored window.
            let verified = match_qi.is_some()
                && self.mirror_sync_key.as_ref()
                    .map(|v| v.contains(&new_id))
                    .unwrap_or(false);
            let item = if !verified {
                // The recovery ladder owns the status line while a loss
                // episode is active.
                if self.loss.is_none() {
                    self.record("adopt", &format!("unverified: {} — not adopting (order unproven)", new_id));
                    self.status = format!("Music.app is playing {} — order unverified — not adopting", new_id);
                    self.needs_draw = true;
                } else {
                    self.record("adopt", &format!("unverified while ladder engaged: {} — not adopting", new_id));
                }
                None
            } else {
                match match_qi {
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
                }
            };
            if let Some(item) = item {
                self.play_failed = false;
                self.current = Some(CurrentPlay { item: item.clone(), paused, resume_from: None });
                self.confirmed_position = Some(position);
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
        // Position tick for the old spot — the seek hasn't landed yet.
        // Ignore it; the clock waits for Music.app.
        if let Some(target) = self.seek_in_flight {
            if (position - target).abs() > 1.0 {
                return;
            }
            self.seek_in_flight = None;
        }
        self.confirmed_position = Some(position);
        self.clock.hard_sync(position, duration);
        // Pause/play intent (item 13): a fresh intent beats Music.app's
        // stale paused; past 1 s of disagreement, re-send Pause/Resume
        // (max 3, once per second), then accept Music.app's state.
        let effective_paused = self.effective_paused(paused);
        if let Some(c) = self.current.as_mut() {
            c.paused = effective_paused;
        }
        self.clock.set_running(!effective_paused);
        let sec = self.clock.estimated_position() as u64;
        if self.last_drawn_second != Some(sec) {
            self.last_drawn_second = Some(sec);
            self.needs_draw = true;
        }
    }

    /// Resolve the paused value to apply after an Apple watcher tick.
    ///
    /// Returns the intent's paused state while it is fresh (< 2 s, unresolved,
    /// Music.app disagrees); otherwise returns Music.app's value. A resend is
    /// sent when the intent is older than 1 s and Music.app still disagrees
    /// (max 3, once per second); after the budget is exhausted the intent is
    /// cleared and Music.app's state is accepted.
    fn effective_paused(&mut self, stale: bool) -> bool {
        let Some(intent) = self.pause_intent.clone() else {
            return stale;
        };
        let age = intent.since.elapsed();
        if age >= std::time::Duration::from_secs(2) || intent.resent >= 3 {
            // Window passed or resend budget exhausted — accept Music.app's state.
            self.pause_intent = None;
            return stale;
        }
        if stale == intent.paused {
            // Music.app agrees — clear the intent.
            self.pause_intent = None;
            return stale;
        }
        // Disagreement while fresh — ignore Music.app's value, and re-send
        // Pause/Resume once a second past 1 s.
        let can_resend = age >= std::time::Duration::from_secs(1)
            && intent.last_resend_at.map(|t| t.elapsed() >= std::time::Duration::from_secs(1)).unwrap_or(true);
        if can_resend {
            let cmd = if intent.paused {
                crate::player::Command::Pause
            } else {
                crate::player::Command::Resume
            };
            let _ = self.players.tx.send(cmd);
            self.record("pause-intent-resend", &format!("resend {}/3", intent.resent + 1));
            self.pause_intent = Some(crate::app::PauseIntent {
                resent: intent.resent + 1,
                last_resend_at: Some(std::time::Instant::now()),
                ..intent
            });
        }
        intent.paused
    }

    /// Re-create the media-key tap after a failure once the retry instant passes.
    fn retry_media_key_tap(&mut self) {
        if !self.media_key_enabled { return; }
        if self.media_key_rx.is_some() { return; }
        let due = self.media_key_retry_at.map(|at| std::time::Instant::now() >= at).unwrap_or(false);
        if !due { return; }
        self.media_key_retry_at = None;
        let (tap, rx) = crate::media_keys::MediaKeyTap::start();
        self.media_key_tap = Some(tap);
        self.media_key_rx = Some(rx);
        self.record("media-keys", "re-trying tap");
    }

    // ---------- shared messages ----------

    pub fn poll_messages(&mut self) {
        // System media-key tap: drain key events; a tap that can no longer
        // deliver (died, or failed to start) is dropped and reported once.
        self.retry_media_key_tap();
        let mut key_msgs = Vec::new();
        let mut failed_reason: Option<String> = None;
        if let Some(rx) = self.media_key_rx.as_ref() {
            loop {
                match rx.try_recv() {
                    Ok(crate::media_keys::TapMsg::Key(key)) => key_msgs.push(key),
                    Ok(crate::media_keys::TapMsg::Failed(reason)) => {
                        failed_reason = Some(reason);
                        break;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    // Tap thread exited without a Failed message (disconnect).
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        failed_reason = Some("tap thread ended".to_string());
                        break;
                    }
                }
            }
        }
        if let Some(reason) = failed_reason {
            self.media_key_rx = None;
            self.media_key_tap = None;
            self.media_key_retry_at = Some(std::time::Instant::now() + std::time::Duration::from_secs(2));
            self.record("media-keys", &reason);
            self.status = format!("media keys unavailable: {reason}");
            if !self.media_key_settings_opened && !accessibility_prompt_marker_exists(self) {
                self.media_key_settings_opened = true;
                crate::media_keys::open_accessibility_settings();
                accessibility_prompt_marker_write(self);
            }
            self.needs_draw = true;
        }
        if !key_msgs.is_empty() {
            self.media_key_settings_opened = false;
            accessibility_prompt_marker_clear(self);
        }
        for key in key_msgs {
            self.handle_media_key(key);
        }
        // Catalog search: debounce-spawn, drain in-flight results, drain
        // album-add results.
        self.spawn_catalog_search_if_due();
        self.poll_catalog_search();
        self.poll_catalog_add();
        self.poll_apple_lookup();
        self.poll_library_add();
        // Live auth probe: once it lands, apply the verdicts (a dead
        // side forces re-auth; a live side changes nothing the gate
        // already shows).
        self.poll_auth_probe();
        self.poll_catalog_artist();
        // One-shot library-add notice auto-dismisses after a few seconds.
        if let Some(at) = self.library_add_notice_at {
            if at.elapsed() >= std::time::Duration::from_secs(8) {
                self.library_add_notice = None;
                self.library_add_notice_at = None;
                self.needs_draw = true;
            }
        }
        // Auto-lock after the configured idle time.
        if self.auto_lock_secs > 0 && !self.locked
            && self.last_input.elapsed() >= std::time::Duration::from_secs(self.auto_lock_secs)
        {
            self.locked = true;
            self.status = "locked".to_string();
            self.needs_draw = true;
        }
        // indexer: drain all pending messages (per-source jobs). The run
        // completes when every source is accounted for and the writer has
        // applied everything (maybe_finish).
        while self.index_rx.is_some() {
            match self.index_rx.as_ref().unwrap().try_recv() {
                Ok(msg) => self.handle_index_msg(msg),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                // disconnected: the jobs exited, but writes may still be
                // in flight. Keep index_rx for maybe_finish to clear once
                // the writer drains — clearing it here would silently skip
                // the index-done record and the playlists import.
                Err(_) => break,
            }
        }
        // writer acks: decrement pending; a lost writer thread means
        // pending writes never landed — drop them and finish the run.
        while self.writer_ack_rx.is_some() {
            match self.writer_ack_rx.as_ref().unwrap().try_recv() {
                Ok((label, result)) => self.handle_writer_ack(label, result),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(_) => {
                    self.record("index", "DB writer thread ended");
                    self.pending_writer = 0;
                    self.maybe_finish();
                    break;
                }
            }
        }
        // Reply-carrying writer commands: consume each reply exactly once
        // and run its follow-up.
        let mut drained_idx: Vec<usize> = Vec::new();
        let mut replies: Vec<crate::app::index::WriterReply> = Vec::new();
        for (i, rx) in self.pending_replies.iter().enumerate() {
            match rx.try_recv() {
                Ok(r) => { replies.push(r); drained_idx.push(i); }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(_) => drained_idx.push(i), // lost reply — drop the receiver
            }
        }
        if !drained_idx.is_empty() {
            let mut kept = Vec::new();
            for (i, rx) in self.pending_replies.drain(..).enumerate() {
                if !drained_idx.contains(&i) { kept.push(rx); }
            }
            self.pending_replies = kept;
            for reply in replies {
                self.apply_writer_reply(reply);
            }
        }
        // Apple playlist import in flight (spawned at index Done)
        if let Some(rx) = self.apple_import_rx.as_ref() {
            match rx.try_recv() {
                Ok(Ok(plist)) => {
                    self.apple_import_rx = None;
                    self.queue_reply(|tx| crate::app::index::WriterCmd::ReplaceApplePlaylists { playlists: plist, reply: tx });
                }
                Ok(Err(e)) => {
                    self.apple_import_rx = None;
                    self.record("apple-playlists-failed", &e.to_string());
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(_) => { self.apple_import_rx = None; }
            }
        }
        // YouTube Music playlist import in flight (spawned at index Done)
        if let Some(rx) = self.ytm_import_rx.as_ref() {
            match rx.try_recv() {
                Ok(Ok(plist)) => {
                    self.ytm_import_rx = None;
                    self.queue_reply(|tx| crate::app::index::WriterCmd::ReplaceYtmPlaylists { playlists: plist, reply: tx });
                }
                Ok(Err(e)) => {
                    self.ytm_import_rx = None;
                    self.record("ytm-playlists-failed", &e.to_string());
                    let err = e.to_string();
                    if err.starts_with("http 401") || err.starts_with("http 403") || err.starts_with("auth error") {
                        self.record("auth-dead", "youtube music rejected a playlists fetch");
                        self.apply_auth_probe(crate::auth_probe::AuthProbeMsg {
                            apple: None,
                            ytm: Some(crate::auth_probe::Verdict::Dead),
                        });
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(_) => { self.ytm_import_rx = None; }
            }
        }
        // art renderer
        if let Some(rx) = self.art_rx.as_ref() {
            if let Ok((tagged_key, res)) = rx.try_recv() {
                self.art_rx = None;
                // Out-of-order: a result from a track that is no longer current.
                if self.art_key.as_deref() != Some(tagged_key.as_str()) {
                    // stale result — leave the app unchanged
                } else {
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
                            } else if let Some(cid) = key.strip_prefix("apple-song-pending:") {
                                let cache_file = self.art_cache_dir.join(format!("apple-song-{cid}.img"));
                                self.art_key = Some(cache_file.to_string_lossy().into_owned());
                            } else if let Some(video_id) = key.strip_prefix("ytm-pending:") {
                                let cache_file = self.art_cache_dir.join(format!("ytm-{video_id}.img"));
                                self.art_key = Some(cache_file.to_string_lossy().into_owned());
                            }
                        }
                        self.needs_draw = true;
                    }
                    Err(_) => {
                        // A failed decode must not be retried every frame; remember the key.
                        self.art_failed_key = Some(tagged_key.clone());
                        // A failed Apple fetch marks this track as art-less so ensure_art doesn't respawn osascript every frame.
                        if let Some(ref key) = self.art_key {
                            if let Some(album_key) = key.strip_prefix("apple-album-pending:") {
                                self.art_key = Some(format!("apple-album-none:{album_key}"));
                            } else if let Some(pid) = key.strip_prefix("apple-pending:") {
                                self.art_key = Some(format!("apple-none:{pid}"));
                            } else if let Some(cid) = key.strip_prefix("apple-song-pending:") {
                                self.art_key = Some(format!("apple-song-none:{cid}"));
                            } else if let Some(video_id) = key.strip_prefix("ytm-pending:") {
                                self.art_key = Some(format!("ytm-none:{video_id}"));
                            }
                        }
                        /* keep previous art */
                    }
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
        if self.catalog_rx.is_some() {
            let mut catalog_cmds = Vec::new();
            let mut catalog_disconnected = false;
            loop {
                match self.catalog_rx.as_ref().unwrap().try_recv() {
                    Ok(msg) => catalog_cmds.push(msg),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => { catalog_disconnected = true; break; }
                }
            }
            if catalog_disconnected { self.catalog_rx = None; self.catalog_progress = None; }
            for msg in catalog_cmds {
                match msg {
                        CatalogMsg::Status(s) => {
                            self.index_status = s.clone();
                            if let Some((d, t)) = parse_catalog_progress(&s) {
                                self.catalog_progress = Some((d, t));
                            }
                            self.needs_draw = true;
                        }
                        CatalogMsg::Token(t) => {
                            self.queue_writer(crate::app::index::WriterCmd::SetMeta("amp_token".to_string(), t));
                        }
                        CatalogMsg::AlbumDone { catalog_id, assignments } => {
                            for (item_id, cid) in &assignments {
                                self.queue_writer(crate::app::index::WriterCmd::SetCatalogId {
                                    item_id: item_id.clone(),
                                    catalog_id: cid.clone(),
                                });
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
                                self.lyrics_status.remove(item_id);
                                if self.current.as_ref().map(|c| c.item.id.as_str()) == Some(item_id.as_str()) {
                                    self.lyrics = None;
                                }
                            }
                            self.index_status = format!("catalog ids: album {}", catalog_id);
                        }
                }
            }
        }
        self.poll_player_events();
        // track info: drain an in-flight load
        if let Some(rx) = self.track_info_rx.as_ref() {
            loop {
                match rx.try_recv() {
                    Ok(crate::trackinfo::TrackInfoMsg::Props(id, result)) => {
                        if self.track_info.as_ref().map(|ti| ti.item.id.as_str()) == Some(id.as_str()) {
                            if let Some(ti) = self.track_info.as_mut() {
                                ti.props = Some(result);
                            }
                            self.needs_draw = true;
                        }
                    }
                    Ok(crate::trackinfo::TrackInfoMsg::Credits(id, result)) => {
                        if self.track_info.as_ref().map(|ti| ti.item.id.as_str()) == Some(id.as_str()) {
                            if let Ok(groups) = &result {
                                self.credits_cache.insert(id.clone(), groups.clone());
                            }
                            if let Some(ti) = self.track_info.as_mut() {
                                ti.credits = Some(result);
                            }
                            self.needs_draw = true;
                        }
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(_) => { self.track_info_rx = None; break; }
                }
            }
        }
        // lyrics: drain an in-flight load
        if let Some(rx) = self.lyrics_rx.as_ref() {
            if let Ok((id, lyrics, status)) = rx.try_recv() {
                self.lyrics_rx = None;
                self.lyrics_cache.insert(id.clone(), lyrics.clone());
                self.record("lyrics", &format!("{}: {:?}", id, status));
                let explicit = self.lyrics_request_id.as_deref() == Some(id.as_str());
                let is_current = self.current.as_ref().map(|c| c.item.id.as_str()) == Some(id.as_str());
                // Consume the explicit request exactly once, whichever way
                // the result lands.
                if explicit { self.lyrics_request_id = None; }
                // An explicit `y` for a track that turns out to have lyrics
                // must open them — the press must not be lost.
                if explicit && is_current && lyrics.is_some() && self.lyrics_mode == crate::app::LyricsMode::Off {
                    self.lyrics_mode = self.lyrics_mode.next();
                    self.needs_draw = true;
                }
                match status {
                    Some(line) => {
                        if line == "lyrics unavailable" {
                            // Show it as a transient overlay (~5 s) only after an
                            // explicit `y` press for this track, while it is playing.
                            if explicit && is_current {
                                // the pane falls back to the default empty-state message.
                                self.lyrics_status.remove(&id);
                                self.show_lyrics_unavailable();
                            }
                        } else {
                            self.lyrics_status.insert(id.clone(), line.clone());
                            if line.contains("set-apple-token") && !self.apple_token_hint_shown {
                                self.apple_token_hint_shown = true;
                                self.status = line;
                                self.needs_draw = true;
                            }
                        }
                    }
                    None => { self.lyrics_status.remove(&id); }
                }
                if is_current {
                    self.lyrics = lyrics;
                    // The result landed — detach only holds until then.
                    // Lyrics reattach (mode restored); without lyrics the
                    // pane stays detached and the library shows instead.
                    if self.lyrics.is_some() {
                        self.lyrics_detached = false;
                        self.lyrics_manual_scroll = false;
                    }
                    self.needs_draw = true;
                }
            }
        }
        self.ensure_lyrics();
        self.maybe_refresh_position();
        self.auto_advance_if_needed();
        self.end_of_update();
    }

    /// Drain the background live-auth probe (spawned at startup).
    pub(crate) fn poll_auth_probe(&mut self) {
        let Some(rx) = self.auth_probe_rx.as_ref() else { return };
        match rx.try_recv() {
            Ok(msg) => {
                self.auth_probe_rx = None;
                self.record("auth-probe", &format!("apple={:?} ytm={:?}", msg.apple, msg.ytm));
                self.apply_auth_probe(msg);
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.record("auth-probe", "worker ended without a verdict");
                self.auth_probe_rx = None;
            }
        }
    }

    /// Apply the live probe verdicts. A confirmed-dead side is treated as
    /// missing: the apple hint hides the lyrics pane's re-auth marker and
    /// the gate overlay is (re)shown. Never stomps an open menu/search —
    /// those get a status line instead.
    pub(crate) fn apply_auth_probe(&mut self, msg: crate::auth_probe::AuthProbeMsg) {
        let apple_dead = matches!(msg.apple, Some(crate::auth_probe::Verdict::Dead));
        if apple_dead {
            self.has_apple_token = false;
            self.record("auth-probe", "apple token rejected by the live probe");
        }
        let ytm_dead = matches!(msg.ytm, Some(crate::auth_probe::Verdict::Dead));
        if ytm_dead {
            self.record("auth-probe", "youtube music session rejected by the live probe");
        }
        let apple = self.auth_missing_apple || apple_dead;
        let ytm = self.auth_missing_ytm || ytm_dead;
        if !apple && !ytm {
            return; // every probed side verified alive — nothing to show
        }
        if matches!(
            self.overlay,
            crate::overlay::Overlay::None | crate::overlay::Overlay::AuthGate { .. }
        ) {
            self.overlay = crate::overlay::Overlay::AuthGate { apple, ytm };
            self.needs_draw = true;
        } else {
            self.status = match (apple, ytm) {
                (true, true) => "auth probe: both tokens rejected — re-auth needed".to_string(),
                (true, false) => "auth probe: apple token rejected — re-auth needed".to_string(),
                (false, true) => {
                    "auth probe: youtube music session rejected — re-auth needed".to_string()
                }
                (false, false) => return,
            };
            self.needs_draw = true;
        }
    }

    /// Handle the deferred play-confirmation after load_and_play.
    /// Auto-advance at track end.
    pub(super) fn auto_advance_if_needed(&mut self) {
        // Local advance is driven by the end-file event; keep the estimated-
        // clock heuristic for Apple only (no event stream there).
        if self.pending_load.is_some() { return; }

        // A stopped tick is the authoritative end of the current track —
        // advance exactly once, even when the payload carries no current
        // track or position info. Consume it so a late/repeat stopped tick
        // cannot re-arm the advance. Natural ends must advance once.
        let stopped_tick = self.last_watcher_state.as_deref() == Some("stopped");
        if stopped_tick {
            let seq = self.current_load_seq;
            self.last_watcher_state = None;
            if seq.is_some() && self.apple_end_consumed_for == seq {
                return;  // already advanced once for this track
            }
            if seq.is_some() {
                self.apple_end_consumed_for = seq;
            }
            self.auto_next();
            return;
        }

        let Some(c) = &self.current else { return };
        if !matches!(c.item.source_type, SourceType::AppleMusic) { return; }
        // Controlled playback: no native advance — the track ends on
        // Aurora's own authoritative `stopped` tick, above.
        if self.controlled_mode { return; }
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
            let next = self.queue.as_ref().and_then(|q| q.peek_next_skipping(|it| !self.library_sources.contains_item(it)).cloned());
            if let Some(item) = next {
                if item.source_type == SourceType::AppleMusic {
                    let pid = item.music_id.clone().unwrap_or_default();
                    // Native advance is trusted only when the last VERIFIED
                    // mirror window (the reply-confirmed mirror) contains
                    // the track — an unverified or stale window never
                    // counts as proof that Music.app will follow it.
                    let verified = self.mirror_sync_key.as_ref()
                        .map(|v| v.contains(&pid))
                        .unwrap_or(false);
                    if !pid.is_empty() && verified {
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

    /// C3: drain the background restart outcome, then check the loss ladder.
    fn drain_restart_outcome(&mut self) {
        if let Some(rx) = self.restart_rx.as_ref() {
            match rx.try_recv() {
                Ok(outcome) => {
                    self.restart_rx = None;
                    self.apply_restart_outcome(outcome.ok);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(_) => {
                    // Thread died without sending — treat as failure.
                    self.restart_rx = None;
                    self.apply_restart_outcome(false);
                }
            }
        }
    }

    pub(crate) fn end_of_update(&mut self) {
        self.drain_restart_outcome();
        if self.session_save_pending && self.last_session_save.map(|t| t.elapsed() >= std::time::Duration::from_secs(5)).unwrap_or(true) {
            self.save_session("autosave (deferred)");
        }
        self.maybe_check_loss();
    }

}
