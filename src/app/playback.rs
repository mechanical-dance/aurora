//! Playback: play/pause/next/prev, session, selection sync.
use super::*;

impl App {
    /// Play `item`. `queue_idx` is the queue occurrence (row position) the
    /// caller resolved — duplicate library tracks are never resolved by id.
    pub(super) fn play_item(&mut self, item: &MediaItem, queue_idx: Option<usize>) {
        self.record("play", &format!("target: {} | music_id: {:?}", item.title, item.music_id));
        // Build the queue only when the item isn't in the current queue —
        // otherwise keep shuffle order and play history (next/prev/repeat
        // were driven by the queue, which already knows the right position).
        let in_queue = self.queue.as_ref()
            .map(|q| q.items.iter().any(|it| it.id == item.id))
            .unwrap_or(false);
        if !in_queue {
            self.build_queue_for(&item.id, None);
        }
        if let Some(qi) = queue_idx {
            if let Some(q) = self.queue.as_mut() {
                if qi < q.items.len() { q.pos = qi; }
            }
        } else if let Some(q) = self.queue.as_mut() {
            if q.current().map(|c| c.id.as_str()) != Some(item.id.as_str()) {
                // No explicit occurrence and the item is already in the queue:
                // land on the first matching occurrence by id — a last-resort
                // for call sites that don't resolve the occurrence (insertion,
                // shots, resume). Row-based playback resolves positions.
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
        // Direct load: start playing the item now. For Apple items the
        // mirrored queue is synced to the window from the target inside
        // LoadInQueue, then the playlist is played — the native hardware
        // keys advance within the mirrored window (spec M3). Local items
        // keep the direct load path.
        self.record("cmd-load-play", &format!("{} ({})", item.title, item.source_type));
        // A monotonic per-load sequence token: any Loaded/TrackEnd event
        // carrying an older seq is stale and is discarded.
        let seq = self.bump_load_seq();
        // Capture the identity of the load this dispatch supersedes. A tick
        // carrying it belongs to a dead load — it must be discarded, never
        // followed, confirmed or counted toward the new pending load.
        let superseded_id = self.pending_load.as_ref().and_then(|i| i.music_id.clone());
        if item.source_type == SourceType::AppleMusic {
            // A new load supersedes any in-flight mirror of an older window —
            // the sync waits for the load, even though the load itself
            // mirrors the window before playing it.
            self.bump_mirror_epoch();
            let start = self.queue.as_ref().map(|q| q.pos).unwrap_or(0);
            let window = self.mirrored_window_from(start);
            let _ = self.players.tx.send(crate::player::Command::LoadInQueue(item.clone(), window, seq));
        } else {
            let _ = self.players.tx.send(crate::player::Command::LoadAndPlay(item.clone(), seq));
        }
        self.pending_load = Some(item.clone());
        self.pending_load_seq = Some(seq);
        self.last_watcher_state = None;
        self.apple_end_consumed_for = None;
        self.apple_end_since = None;
        self.pending_confirm_attempts = 0;
        self.pending_snapshot = false;
        self.clear_current_belief();
        // clear_current_belief() cleared the superseded-identity record;
        // restore the identity this dispatch superseded.
        if let Some(id) = superseded_id {
            self.superseded_ids = vec![id];
        }
        // Track change: persist shortly after (throttled to at most once
        // per 5 s) so a kill during the load loses at most seconds.
        self.maybe_save_session_throttled("track-change");
    }

    /// Apply an event from the player-core thread.
    pub(super) fn poll_player_events(&mut self) {
        while let Ok(evt) = self.players.rx.try_recv() {
            match &evt {
                crate::player::Event::Loaded { .. } => self.record("event-loaded", ""),
                crate::player::Event::TrackEnd { .. } => self.record("event-track-end", ""),
                crate::player::Event::Error { message, .. } => self.record("event-error", message),
                crate::player::Event::QueueSyncFailed { message, .. } => self.record("event-error", message),
                _ => {}
            }
            match evt {
                crate::player::Event::Loaded { seq, item, position, duration, mirror } => {
                    // Superseded load — the load is older than the newest
                    // in-flight one, so its Loaded event is discarded.
                    if self.pending_load_seq != Some(seq) { continue; }
                    self.needs_draw = true;
                    self.record("play", &format!("load_and_play ok: {}", item.title));
                    // The load mirrored the window inside Music.app before
                    // playing it. Verify what the playlist actually contains
                    // — never trust the command — before the window may be
                    // relied on (e.g. native advance).
                    if let Some((pids, report)) = mirror {
                        if report.missing.is_empty() && report.actual == pids {
                            self.mirror_sync_key = Some(pids.clone());
                            self.record("mirror", "applied");
                        } else {
                            self.mirror_sync_key = None;
                            self.record("mirror", &format!("partial: {} requested, {} mirrored, missing {:?}", pids.len(), report.actual.len(), report.missing));
                            self.status = format!("queue mirror incomplete: {} requested, {} mirrored, missing {:?}", pids.len(), report.actual.len(), report.missing);
                        }
                    }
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
                    self.pending_load_seq = None;
                    self.current_load_seq = Some(seq);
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
                    if let Some(eof_seq) = self.pending_eof {
                        self.pending_eof = None;
                        if eof_seq == seq {
                            self.auto_next();
                        }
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
                        self.clear_art_pipeline();
                        self.art_key = None;
                        self.art_failed_key = None;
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
                crate::player::Event::TrackEnd { reason, seq } => {
                    // Superseded event — the load it belongs to is older than
                    // the newest in-flight load (or no longer current).
                    if self.pending_load_seq != Some(seq) && self.current_load_seq != Some(seq) {
                        continue;
                    }
                    // A sub-second local file can hit end-file before the
                    // Loaded event lands: remember it; the Loaded handler
                    // below advances the queue once the load is confirmed.
                    if reason == "eof" && self.pending_load.as_ref().map(|i| i.source_type != SourceType::AppleMusic).unwrap_or(false) {
                        self.pending_eof = Some(seq);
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
                crate::player::Event::QueueSyncOk { epoch, pids, actual, missing } => {
                    if epoch < self.mirror_epoch {
                        // Discard work superseded by a newer edit/load/clear.
                        continue;
                    }
                    if actual == pids && missing.is_empty() {
                        self.mirror_sync_key = Some(pids.clone());
                        self.record("mirror", "applied");
                    } else {
                        self.mirror_sync_key = None;
                        self.record("mirror", &format!("partial: {} requested, {} mirrored, missing {:?}", pids.len(), actual.len(), missing));
                        self.status = format!("queue mirror incomplete: {} requested, {} mirrored, missing {:?}", pids.len(), actual.len(), missing);
                        self.needs_draw = true;
                    }
                }
                crate::player::Event::QueueSyncFailed { epoch, pids: _pids, message } => {
                    if epoch < self.mirror_epoch {
                        continue;
                    }
                    self.mirror_sync_key = None;
                    self.record("mirror", &format!("failed: {}", message));
                    self.status = "queue mirror failed — playlist may not reflect the queue".to_string();
                    self.needs_draw = true;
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
    pub(super) fn handle_player_disconnect(&mut self) {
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
                            self.play_item(&item, Some(qi));
                            self.sync_selection_to_current();
                        }
                    }
                } else if let Some(idx) = row.item_idx {
                    if let Some(item) = self.items.get(idx).cloned() {
                        // Views other than the queue: replace the queue with
                        // the visible (filtered) rows, starting at the chosen
                        // song.
                        self.build_queue_for(&item.id, Some(idx));
                        let pos = self.queue.as_ref().map(|q| q.pos);
                        self.play_item(&item, pos);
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
                    self.selected = 0;
                    self.rebuild_view();
                }
            }
            RowKind::Header => {
                if self.nav.drill.is_some() {
                    self.nav.drill = None;
                    self.selected = 0;
                    self.rebuild_view();
                }
            }
        }
    }

    

    // R2: write session state to meta (or delete it when nothing is playing).
    /// Restore the session saved on quit (R3): rebuild the queue from the
    /// saved ids and either re-attach to Music.app or set the current track
    /// paused with `resume_from`. Skips silently when the session is missing
    /// or unparsable or the playing entry is gone from the library.
    ///
    /// The saved queue is an ordered list of occurrences, so entries are
    /// kept in saved order and the playing occurrence (the saved position)
    /// is mapped through the surviving-entry filter — earlier entries that
    /// vanished from the library do not lose the saved occurrence. Duplicate
    /// ids are never merged or resolved by id.
    pub fn restore_session(&mut self) {
        let Some(state) = crate::session::load(&self.db) else { return };

        // Surviving entries, keeping their saved position alongside them.
        let mut surviving: Vec<(usize, MediaItem)> = Vec::new();
        for (saved_idx, id) in state.queue_ids.iter().enumerate() {
            if let Some(it) = self.items.iter().find(|i| &i.id == id) {
                surviving.push((saved_idx, it.clone()));
            }
        }
        if surviving.is_empty() { return; }

        // The saved playing occurrence: its saved position must survive.
        let saved_play_idx = state.pos.min(state.queue_ids.len().saturating_sub(1));
        let Some((_, playing)) = surviving.iter().find(|(saved_idx, _)| *saved_idx == saved_play_idx).cloned() else { return };

        let restored_len = surviving.len();
        let items: Vec<MediaItem> = surviving.iter().map(|(_, it)| it.clone()).collect();
        let live_of_saved: std::collections::HashMap<usize, usize> = surviving.iter()
            .enumerate()
            .map(|(live_idx, (saved_idx, _))| (*saved_idx, live_idx))
            .collect();
        let pos = live_of_saved[&saved_play_idx];
        let item = playing.clone();
        let original_ids = state.original_ids.as_ref().map(|v| v.to_vec());
        let repeat = match state.repeat.as_str() {
            "all" => crate::queue::RepeatMode::All,
            "one" => crate::queue::RepeatMode::One,
            _ => crate::queue::RepeatMode::Off,
        };
        // A restored session supersedes any in-flight mirror of a previous
        // window and clears the verified key — the queue sent by the resume
        // path must be re-verified.
        self.bump_mirror_epoch();
        let mut queue = crate::queue::Queue::from_parts(
            items, original_ids, pos, state.shuffle, repeat,
        );
        queue.pos = pos;
        self.queue_cleared = false;
        self.queue = Some(queue);

        // Keep the selected row pointed at the restored track.
        self.selected = 0;
        self.rebuild_view();

        let apple_pid = item.music_id.clone();
        let reattach = item.source_type == crate::models::SourceType::AppleMusic
            && crate::art::music_is_running()
            && apple_pid.as_deref().and_then(|p| crate::art::apple_current_track_pid().map(|cur| cur == p)).unwrap_or(false);

        self.record("session-restore", &format!(
            "queue={} pos={} ({})",
            restored_len,
            pos,
            if reattach { "reattach" } else { "paused" },
        ));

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

    /// Save the queue (and, when possible, the playing item) to the session
    /// meta store. A pending load survives the empty `current`: the pending
    /// item is used so the queue does not vanish when the user quits while
    /// the load is still in flight. The session is deleted only when there
    /// is no queue or the queue was cleared. `reason` is logged to telemetry
    /// so a report can tell ‘quit’ from ‘autosave’ from ‘signal’.
    pub(super) fn save_session(&mut self, reason: &str) {
        let queue_ids: Vec<String> = self.queue.as_ref().map(|q| q.items.iter().map(|i| i.id.clone()).collect()).unwrap_or_default();
        // No queue, or the user cleared it: the session is gone.
        if self.queue_cleared || queue_ids.is_empty() {
            let _ = crate::session::delete(&mut self.db);
            self.record("session-save", &format!("removed ({})", reason));
            return;
        }
        // The item to persist: `pending_load` first (a dispatched load makes
        // the stale `current` the previous track), then the current belief,
        // then the queue cursor's item.
        let item = self.pending_load.clone()
            .or_else(|| self.current.as_ref().map(|c| c.item.clone()))
            .or_else(|| self.queue.as_ref().and_then(|q| q.items.get(q.pos)).cloned());
        let Some(item) = item else {
            let _ = crate::session::delete(&mut self.db);
            self.record("session-save", &format!("removed ({})", reason));
            return;
        };
        let original_ids = self.queue.as_ref().and_then(|q| q.original_ids());
        let pos = self.queue.as_ref().map(|q| q.pos).unwrap_or(0);
        let shuffle = self.queue.as_ref().map(|q| q.shuffle).unwrap_or(false);
        let repeat = self.queue.as_ref().map(|q| q.repeat.label().to_string()).unwrap_or_else(|| "off".to_string());
        let state = crate::session::SessionState {
            item_id: item.id.clone(),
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
        if crate::session::save(&mut self.db, &state).is_ok() {
            self.last_session_save = Some(std::time::Instant::now());
            self.record("session-save", &format!("{} (queue={} pos={})", reason, state.queue_ids.len(), state.pos));
        } else {
            self.record("session-save", &format!("FAILED ({})", reason));
        }
    }

    /// Throttled auto-save for queue changes and track changes (at most one
    /// save per 5 s): a kill, crash or terminal close loses at most seconds.
    pub(super) fn maybe_save_session_throttled(&mut self, reason: &str) {
        let elapsed = self.last_session_save
            .map(|t| t.elapsed())
            .unwrap_or(std::time::Duration::from_secs(60));
        if elapsed < std::time::Duration::from_secs(5) { return; }
        // Telemetry reason is always "autosave" — the sub-reason names the
        // trigger (queue-change, track-change, position).
        self.save_session(&format!("autosave ({})", reason));
    }

    /// Refresh the saved position every 15 s while playing.
    pub(super) fn maybe_refresh_position(&mut self) {
        let Some(c) = self.current.as_ref() else { return };
        if c.paused && self.pending_load.is_none() { return; }
        let elapsed = self.last_position_save
            .map(|t| t.elapsed())
            .unwrap_or(std::time::Duration::from_secs(60));
        if elapsed < std::time::Duration::from_secs(15) { return; }
        self.last_position_save = Some(std::time::Instant::now());
        self.save_session("autosave (position)");
    }


    /// Keep the selection on the currently playing track (Song row).
    /// Resolves the playing occurrence positionally (the row that mirrors
    /// the current queue position), falling back to library-row matching
    /// only when the queue row is not visible.
    pub(super) fn sync_selection_to_current(&mut self) {
        let Some(cur) = self.current.clone() else { return; };
        if let Some(q) = self.queue.as_ref() {
            if let Some(i) = self.view.iter().position(|r| r.queue_idx == Some(q.pos)) {
                self.selected = i;
                self.ensure_selection_visible();
                return;
            }
        }
        if let Some(i) = self.view.iter().position(|r| {
            r.queue_idx
                .map(|_| false) // queue rows resolved positionally above
                .unwrap_or_else(|| r.item_idx.map(|idx| self.items.get(idx).map(|it| it.id == cur.item.id).unwrap_or(false)).unwrap_or(false))
        }) {
            self.selected = i;
            self.ensure_selection_visible();
        }
    }

    pub fn toggle_pause(&mut self) {
        // A6: if the clock was frozen because the driver stopped, resume into
        // it: re-load the track and seek back.
        if let Some(c) = &self.current {
            if let Some(pos) = c.resume_from {
                let item = c.item.clone();
                self.pending_seek = Some(pos);
                self.play_item(&item, Some(self.queue.as_ref().map(|q| q.pos).unwrap_or(0)));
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
        self.pause_intent = Some(crate::app::PauseIntent {
            paused: !paused,
            since: std::time::Instant::now(),
            resent: 0,
            last_resend_at: None,
        });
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
    pub(super) fn auto_next(&mut self) {
        let next = self.queue.as_mut().and_then(|q| q.next().cloned());
        let pos = self.queue.as_ref().map(|q| q.pos);
        match next {
            Some(item) => {
                // The mirrored-window skip is decided by the caller
                // (auto_advance_if_needed); auto_next always plays the next.
                self.play_item(&item, pos);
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
                let pos = self.queue.as_ref().map(|q| q.pos);
                self.play_item(&item, pos);
                self.sync_selection_to_current();
            } else {
                self.status = "end of queue".to_string();
            }
            return;
        }
        // Fallback: no queue — wrap through full library. A cleared queue
        // is not a "nothing loaded" state: the user explicitly discarded
        // the order, so do not resurrect stale entries through the fallback.
        if self.queue_cleared {
            self.status = "queue cleared".to_string();
            return;
        }
        if self.items.is_empty() { return; }
        let pos = match &self.current {
            Some(c) => self.items.iter().position(|i| i.id == c.item.id).unwrap_or(0),
            None => 0,
        };
        let next = self.items[(pos + 1) % self.items.len()].clone();
        self.play_item(&next, None);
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
                let pos = self.queue.as_ref().map(|q| q.pos);
                self.play_item(&item, pos);
                self.sync_selection_to_current();
            }
            return;
        }
        if self.queue_cleared {
            self.status = "queue cleared".to_string();
            return;
        }
        if self.items.is_empty() { return; }
        let pos = match &self.current {
            Some(c) => self.items.iter().position(|i| i.id == c.item.id).unwrap_or(0),
            None => 0,
        };
        let prev = self.items[(pos + self.items.len() - 1) % self.items.len()].clone();
        self.play_item(&prev, None);
        self.sync_selection_to_current();
    }

    /// Toggle shuffle on the active queue.
    pub fn toggle_shuffle(&mut self) {
        if let Some(q) = self.queue.as_mut() {
            q.toggle_shuffle();
            self.status = format!("queue: {}", q.label());
            self.queue_sync_window_if_current_apple();
            self.maybe_save_session_throttled("queue-change");
        } else {
            self.status = "nothing loaded".to_string();
        }
    }

    /// Cycle repeat mode on the active queue.
    pub fn cycle_repeat(&mut self) {
        if let Some(q) = self.queue.as_mut() {
            q.cycle_repeat();
            self.status = format!("repeat: {}", q.repeat.label());
            self.maybe_save_session_throttled("queue-change");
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

}
