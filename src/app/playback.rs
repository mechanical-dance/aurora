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
        // --no-apple: never touch Music.app, even for an Apple item.
        if self.no_apple && item.source_type == SourceType::AppleMusic {
            remove_apple_marker();
            self.status = "apple disabled (--no-apple)".to_string();
            return;
        }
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
        if item.source_type == SourceType::AppleMusic && !self.controlled_mode {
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
        // YouTube Music: ride the play on the account's history — a fresh
        // `get_song` fetch, then the documented history ping. Best-effort:
        // failures never surface to the UI. Only logged in users get the
        // ping; no auth, no ping.
        if item.source_type == SourceType::YouTubeMusic {
            if let Some(video_id) = item.yt_video_id.clone() {
                if let Some(auth) = self.ytm_auth.clone() {
                    std::thread::spawn(move || {
                        let client = crate::ytm::client::YtmClient::client_for_auth(Some(&auth));
                        if let Ok(song) = crate::ytm::endpoints::get_song(&client, &video_id) {
                            let _ = crate::ytm::endpoints::history_ping(
                                &client,
                                &song,
                                &crate::ytm::auth::random_cpn(),
                            );
                        }
                    });
                }
            }
        }
        self.play_failed = false;
        self.pending_load = Some(item.clone());
        self.pending_load_started = Some(std::time::Instant::now());
        self.pending_load_seq = Some(seq);
        self.pending_since = Some(std::time::Instant::now());
        self.seek_in_flight = None;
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
                crate::player::Event::Warning { message } => self.record("driver-note", message),
                crate::player::Event::Error { message, .. } => self.record("event-error", message),
                crate::player::Event::QueueSyncFailed { message, .. } => self.record("event-error", message),
                _ => {}
            }
            match evt {
                crate::player::Event::Warning { message } => {
                    self.status = message;
                    self.needs_draw = true;
                }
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
                            self.mirror_failure = None;
                            self.consecutive_timeouts = 0;
                            self.record("mirror", "applied");
                        } else {
                            self.mirror_sync_key = None;
                            self.mirror_failure = Some(format!("partial: {} requested, {} mirrored, missing {:?}", pids.len(), report.actual.len(), report.missing));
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
                    if let Some(started) = self.pending_load_started.take() {
                        let source = item.source_type.to_string();
                        let label: [(&str, &str); 1] = [("source", source.as_str())];
                        crate::metrics::histogram_observe(
                            "aurora_load_seconds",
                            &label,
                            started.elapsed().as_secs_f64(),
                            &[0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0],
                        );
                    }
                    // Local playback: trust the player's reported position.
                    let mut dur = item.duration_secs as f64;
                    if duration > 0.0 { dur = duration; }
                    if item.source_type == SourceType::YouTubeMusic {
                        // YouTube Music streams only once the URL resolves —
                        // the Loaded event fires before playback starts.
                        // Hold the clock (no wall-clock estimate) until the
                        // first real time-pos event starts the bar.
                        self.clock.hold(position, dur);
                    } else {
                        self.clock.on_load(position, dur);
                    }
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
                    // A seek is in flight: a snapshot reporting the old
                    // spot is stale — ignore it until Music.app reports
                    // near the target (mirrors the TimePos guard below).
                    if let Some(target) = self.seek_in_flight {
                        if (position - target).abs() > 1.0 {
                            self.needs_draw = true;
                            continue;
                        }
                        self.seek_in_flight = None;
                    }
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
                    // Position tick for the old spot — the seek hasn't landed
                    // yet. Ignore it; the clock waits for Music.app.
                    if let Some(target) = self.seek_in_flight {
                        if (position - target).abs() > 1.0 { continue; }
                        self.seek_in_flight = None;
                    }
                    let dur = self.clock.duration();
                    self.clock.hard_sync(position, dur);
                    // YouTube Music: the first real position means the
                    // stream actually started — start the estimate clock
                    // from here. Until then the bar holds at the load.
                    let ytm_started = self.current.as_ref()
                        .map(|c| c.item.source_type == SourceType::YouTubeMusic && !c.paused)
                        .unwrap_or(false);
                    if ytm_started && !self.clock.is_running() {
                        self.clock.set_running(true);
                    }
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
                        self.record("track-end-skipped", &format!("superseded seq={} reason={}", seq, reason));
                        continue;
                    }
                    // A sub-second local file can hit end-file before the
                    // Loaded event lands: remember it; the Loaded handler
                    // below advances the queue once the load is confirmed.
                    if reason == "eof" && self.pending_load.as_ref().map(|i| i.source_type != SourceType::AppleMusic).unwrap_or(false) {
                        self.pending_eof = Some(seq);
                        continue;
                    }
                    if self.pending_load.is_some() {
                        self.record("track-end-skipped", &format!("pending load seq={} reason={}", seq, reason));
                        continue;
                    }
                    if self.current.is_none() {
                        self.record("track-end-skipped", &format!("no current track seq={} reason={}", seq, reason));
                        continue;
                    }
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
                        _ => {
                            self.record("track-end-skipped", &format!("unknown reason={:?} seq={}", reason, seq));
                        }
                    }
                }
                crate::player::Event::MediaKey(key) => self.handle_media_key(key),
                crate::player::Event::AppleState { position, duration, state, paused, persistent_id } => {
                    self.handle_apple_state(position, duration, state, paused, persistent_id);
                }
                crate::player::Event::QueueSyncOk { epoch, pids, actual, missing } => {
                    if epoch < self.mirror_epoch {
                        // Discard work superseded by a newer edit/load/clear.
                        continue;
                    }
                    self.queue_sync_in_flight = false;
                    if actual == pids && missing.is_empty() {
                        self.mirror_sync_key = Some(pids.clone());
                        self.mirror_failure = None;
                        self.consecutive_timeouts = 0;
                        self.record("mirror", "applied");
                    } else {
                        self.mirror_sync_key = None;
                        self.mirror_failure = Some(format!("partial: {} requested, {} mirrored, missing {:?}", pids.len(), actual.len(), missing));
                        self.record("mirror", &format!("partial: {} requested, {} mirrored, missing {:?}", pids.len(), actual.len(), missing));
                        self.status = format!("queue mirror incomplete: {} requested, {} mirrored, missing {:?}", pids.len(), actual.len(), missing);
                        self.needs_draw = true;
                    }
                }
                crate::player::Event::QueueSyncFailed { epoch, pids: _pids, message } => {
                    if epoch < self.mirror_epoch {
                        continue;
                    }
                    self.queue_sync_in_flight = false;
                    self.mirror_sync_key = None;
                    self.mirror_failure = Some(message.clone());
                    if message.contains("JXA did not answer") {
                        self.consecutive_timeouts += 1;
                    }
                    if message.contains("Message not understood") {
                        self.record("mirror-protocol", &format!("helper is stale or incompatible: {}", message));
                    }
                    self.record("mirror", &format!("failed: {}", message));
                    self.status = "queue mirror failed — playlist may not reflect the queue".to_string();
                    self.needs_draw = true;
                }
                crate::player::Event::Error { message, context } => {
                    self.needs_draw = true;
                    if message.contains("JXA did not answer") {
                        self.consecutive_timeouts += 1;
                    } else {
                        self.consecutive_timeouts = 0;
                    }
                    if context == "load_and_play" {
                        self.pending_load = None;
                    }
                    self.pending_snapshot = false;
                    self.record("play", &format!("FAILED ({}): {}", context, message));
                    self.set_error(
                        if context == "mpv reader" { "mpv" } else { "play" },
                        &message,
                    );
                    if context == "load_and_play" {
                        self.play_failed = true;
                        self.clear_current_belief();
                    }
                    if context == "apple watcher" {
                        // The watcher is dead — freeze the clock and keep the
                        // belief armed so the loss ladder engages (it
                        // re-issues the play request for the cursor track).
                        // Dropping the belief here would leave nothing for
                        // the ladder to react to and nothing would retry.
                        self.clock.set_running(false);
                    }
                    // C1: local track whose mpv reader died — freeze clock,
                    // allow space-to-resume (same mode as A6 notrunning).
                    if context == "mpv reader" && self.current.is_some() {
                        if let Some(c) = self.current.as_ref() {
                            if matches!(c.item.source_type, SourceType::Local | SourceType::YouTubeMusic) {
                                let pos = self.clock.estimated_position();
                                self.clock.set_running(false);
                                self.pending_seek = None;
                                self.seek_in_flight = None;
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
        // Catalog (artist explore) view: a song row adds the track to the
        // library (it is not a library row), and the back header closes the
        // view. Nothing else is playable here.
        if self.catalog_artist.is_some() {
            match row.kind {
                RowKind::Song => {
                    if let Some(idx) = row.item_idx {
                        self.add_catalog_row_to_library(idx);
                    }
                    self.needs_draw = true;
                    return;
                }
                RowKind::Header => {
                    if row.label.starts_with("◂") {
                        self.close_catalog_artist();
                        return;
                    }
                    // Collapsible album header: toggle the collapse.
                    if self.nav.collapsed_albums.contains(&row.label) {
                        self.nav.collapsed_albums.remove(&row.label);
                    } else {
                        self.nav.collapsed_albums.insert(row.label.clone());
                    }
                    self.rebuild_view();
                    self.needs_draw = true;
                    return;
                }
                _ => {}
            }
        }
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
                    if let Some(item) = self.view_items().get(idx).cloned() {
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
                    match self.nav.drill {
                        Some(Drill::Album(_)) => self.nav.song_sort = crate::nav::SongSort::Track,
                        Some(Drill::Artist(_)) => self.nav.song_sort = crate::nav::SongSort::Track,
                        _ => {}
                    }
                    self.nav.search.clear();
                    self.search_mode = false;
                    self.selected = 0;
                    self.sidebar_cursor = crate::nav::SidebarCursor::Section(self.nav.section);
                    self.rebuild_view();
                }
            }
            RowKind::Header => {
                // An album header in the artist drill toggles the album's
                // collapse; the back header ("◂ back") backs out of the drill.
                if self.nav.drill.is_some() && !row.label.starts_with("◂") {
                    if self.nav.collapsed_albums.contains(&row.label) {
                        self.nav.collapsed_albums.remove(&row.label);
                    } else {
                        self.nav.collapsed_albums.insert(row.label.clone());
                    }
                    self.rebuild_view();
                    // Keep the cursor on the same header row.
                    return;
                }
                if self.nav.drill.is_some() {
                    if self.catalog_artist.is_some() {
                        self.close_catalog_artist();
                        return;
                    }
                    self.nav.drill = None;
                    self.reset_drill_sort();
                    self.selected = 0;
                    self.rebuild_view();
                }
            }
        }
    }

    

    /// Restore the session saved on quit (R3): rebuild the queue from the
    /// saved ids and re-attach to Music.app when it is playing an
    /// in-queue track at or after the saved cursor, otherwise take control
    /// (stop it when it is foreign, restore the queue paused, re-load at the
    /// cursor when the saved state was playing). Skips silently when the
    /// session is missing or unparsable or the playing entry is gone from
    /// the library.
    ///
    /// The saved queue is an ordered list of occurrences, so entries are
    /// kept in saved order and the playing occurrence (the saved position)
    /// is mapped through the surviving-entry filter — earlier entries that
    /// vanished from the library do not lose the saved occurrence. Duplicate
    /// ids are never merged or resolved by id.
    /// Restore the saved queue on startup. Prefers re-attaching to the
    /// native track Music.app is currently playing; takes control otherwise.
    pub fn restore_session(&mut self) {
        let Some(state) = crate::session::load(&self.db) else {
            // No saved session: if Music.app is playing the mirror playlist
            // after an unclean exit, take control instead of leaving it
            // running.
            let running = crate::art::music_is_running();
            let mirror_playing = running
                && crate::art::apple_current_playlist().as_deref() == Some("aurora queue");
            self.restore_session_with(None, running, None, mirror_playing);
            return;
        };
        let state = self.remap_session_ids(state);
        // Local-file sessions never involve Music.app; skip the live queries.
        let item_source = Some(state.item_id.as_str())
            .and_then(|id| self.items.iter().find(|i| i.id == id))
            .map(|i| i.source_type.clone());
        if item_source == Some(crate::models::SourceType::AppleMusic) {
            let running = crate::art::music_is_running();
            let current_pid = if running { crate::art::apple_current_track_pid() } else { None };
            self.restore_session_with(Some(state), running, current_pid, false);
        } else {
            self.restore_session_with(Some(state), false, None, false);
        }
    }

    /// Sessions saved before the cross-source song grouping (raw occurrence
    /// ids like `apple:<music_id>`) never match the grouped display ids the
    /// app now loads, so the restore would silently drop every queued entry.
    /// Remap each saved id through the raw → song group → display path and
    /// restore the queue instead. Ids that already match pass through
    /// unchanged; the remap is in-memory, and the next save rewrites the
    /// session with normalized ids.
    fn remap_session_ids(&self, state: crate::session::SessionState) -> crate::session::SessionState {
        let raw_ids: Vec<&str> = [state.item_id.as_str()].into_iter()
            .chain(state.queue_ids.iter().map(|s| s.as_str()))
            .chain(state.selected_item_id.as_deref())
            .chain(state.original_ids.as_deref().into_iter().flatten().map(|s| s.as_str()))
            .collect();
        let mut any_unmatched = false;
        for id in &raw_ids {
            if !self.items.iter().any(|it| it.id == *id) { any_unmatched = true; break; }
        }
        if !any_unmatched { return state; }
        let raw = self.db.list("").unwrap_or_default();
        let grouped_by_link: std::collections::HashMap<i64, &str> = self.items.iter()
            .filter_map(|it| it.link_id.map(|lid| (lid, it.id.as_str())))
            .collect();
        let raw_to_display: std::collections::HashMap<&str, &str> = raw.iter()
            .filter_map(|it| it.link_id.and_then(|lid| grouped_by_link.get(&lid).map(|&disp| (it.id.as_str(), disp))))
            .collect();
        let items_by_id: std::collections::HashMap<&str, ()> = self.items.iter().map(|it| (it.id.as_str(), ())).collect();
        let remap = |id: &str| -> String {
            if items_by_id.contains_key(id) { id.to_string() }
            else { raw_to_display.get(id).map(|&s| s.to_string()).unwrap_or_else(|| id.to_string()) }
        };
        let mut s = state;
        s.item_id = remap(&s.item_id);
        s.queue_ids = s.queue_ids.iter().map(|id| remap(id)).collect();
        s.selected_item_id = s.selected_item_id.as_deref().map(&remap);
        s.original_ids = s.original_ids.as_deref().map(|v| v.iter().map(|id| remap(id)).collect::<Vec<_>>());
        s
    }

    /// The testable core of restore_session: `music_running` /
    /// `current_pid` / `mirror_playlist_playing` are the scratch driver
    /// inputs (real values come from src/art.rs on the live path).
    pub(super) fn restore_session_with(
        &mut self,
        state: Option<crate::session::SessionState>,
        music_running: bool,
        current_pid: Option<String>,
        mirror_playlist_playing: bool,
    ) {
        let Some(state) = state else {
            if !mirror_playlist_playing { return; }
            // The mirror playlist survived an unclean exit. Take control.
            self.record("session-restore", "no session, mirror playlist playing - stopping Music.app");
            let _ = self.players.tx.send(crate::player::Command::Pause);
            let _ = self.players.tx.send(crate::player::Command::Detach);
            self.status = "stopped aurora queue from Music.app".to_string();
            return;
        };

        // Restore the source filters from the saved session.
        self.library_sources = state.library_sources;
        self.counts_dirty = true;

        // Surviving entries, keeping their saved position alongside them.
        // Resolve every id through a map, not a per-id scan — a 20k queue
        // must not do O(n^2) lookups at startup.
        let items_by_id: std::collections::HashMap<&str, &MediaItem> = self.items
            .iter()
            .map(|i| (i.id.as_str(), i))
            .collect();
        let mut surviving: Vec<(usize, MediaItem)> = Vec::new();
        for (saved_idx, id) in state.queue_ids.iter().enumerate() {
            if let Some(it) = items_by_id.get(id.as_str()) {
                // Duplicates never enter the queue — keep the first occurrence.
                if surviving.iter().any(|(_, prev)| self.same_track(prev, it)) { continue; }
                surviving.push((saved_idx, (*it).clone()));
            }
        }
        // Whether the saved session is an Apple Music session: local sessions
        // never own Music.app.
        let is_apple_session = Some(state.item_id.as_str())
            .and_then(|id| items_by_id.get(id))
            .map(|i| i.source_type == crate::models::SourceType::AppleMusic)
            .unwrap_or(false);
        if surviving.is_empty() {
            // Everything vanished; take control instead of leaving Music.app
            // playing something Aurora cannot account for.
            if music_running && is_apple_session {
                self.record("session-restore", "queue empty - stopping Music.app");
                let _ = self.players.tx.send(crate::player::Command::Pause);
                let _ = self.players.tx.send(crate::player::Command::Detach);
                self.status = "queue vanished - stopped Music.app".to_string();
            }
            return;
        }

        // The saved playing occurrence: its saved position must survive.
        // After dedupe the saved occurrence may be gone — fall back to the
        // surviving entry matching the saved playing track's identity.
        let saved_play_idx = state.pos.min(state.queue_ids.len().saturating_sub(1));
        let playing = surviving.iter().find(|(saved_idx, _)| *saved_idx == saved_play_idx)
            .or_else(|| surviving.iter().find(|(_, it)| it.id == state.item_id))
            .map(|(_, it)| it.clone());
        let Some(playing) = playing else { return };
        let saved_play_idx = surviving.iter().find(|(_, it)| it.id == playing.id)
            .map(|(saved_idx, _)| *saved_idx).unwrap_or(saved_play_idx);

        let restored_len = surviving.len();
        let items: Vec<MediaItem> = surviving.iter().map(|(_, it)| it.clone()).collect();
        let live_of_saved: std::collections::HashMap<usize, usize> = surviving.iter()
            .enumerate()
            .map(|(live_idx, (saved_idx, _))| (*saved_idx, live_idx))
            .collect();
        let saved_cursor_live = live_of_saved[&saved_play_idx];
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
        self.mirror_sync_key = None;
        let mut queue = crate::queue::Queue::from_parts(
            items.clone(), original_ids, saved_cursor_live, state.shuffle, repeat,
        );
        queue.pos = saved_cursor_live;
        self.queue_cleared = false;
        self.queue = Some(queue);

        // Keep the selected row pointed at the restored track.
        self.selected = 0;
        self.rebuild_view();
        let saved_cursor_row = state.selected_item_id.as_deref().and_then(|id| {
            self.view.iter().position(|r| self.row_item_id(r) == Some(id))
        });

        let is_apple = is_apple_session;

        // Native track at-or-after the saved cursor. Duplicates are never
        // resolved by id alone — the first occurrence at/after the cursor wins.
        let native_match = if is_apple && music_running && !self.no_apple {
            current_pid.as_deref().filter(|p| !p.trim().is_empty()).and_then(|pid| {
                let matches: Vec<usize> = items.iter().enumerate()
                    .filter(|(live_idx, it)| {
                        *live_idx >= saved_cursor_live && it.music_id.as_deref() == Some(pid)
                    })
                    .map(|(live_idx, _)| live_idx)
                    .collect();
                // First at/after the saved cursor — never resolved by id alone.
                matches.first().copied()
            })
        } else { None };

        if let Some(live_match) = native_match {
            // Music.app is playing an in-queue track at or after the saved
            // cursor — re-attach to that occurrence. Move the cursor there and
            // leave the clock stopped; the watcher corrects the position.
            if let Some(q) = self.queue.as_mut() { q.pos = live_match; }
            let matched = items[live_match].clone();
            self.record("session-restore", &format!(
                "queue={} pos={} (reattach, live pos {live_match})",
                restored_len,
                live_match,
            ));
            self.current = Some(CurrentPlay { item: matched.clone(), paused: true, resume_from: None });
            self.clock.hard_sync(state.position, state.duration);
            self.clock.set_running(false);
            let _ = self.players.tx.send(crate::player::Command::Attach(matched));
            // The queue was already mirrored before the session was saved;
            // reattach does not re-verify. Mark the window verified so the
            // loss ladder does not mistake it for an unverified mirror and
            // reload the cursor track.
            let pids = self.mirrored_window_pids();
            self.mirror_sync_key = if pids.is_empty() { None } else { Some(pids) };
            self.mirror_failure = None;
            self.status = "reattached to Music.app".to_string();
            self.locked = state.locked;
            self.last_input = std::time::Instant::now();
            self.apply_saved_cursor(saved_cursor_row);
            return;
        }

        // Music.app is not resuming/re-attaching to a known in-queue track:
        // take control. If it is playing something foreign, stop it — never
        // leave it running. Local sessions never own Music.app.
        let take_control = music_running && is_apple && !self.no_apple;
        if take_control {
            self.record("session-restore", &format!(
                "queue={} pos={} (take control: stopping Music.app)",
                restored_len,
                saved_cursor_live,
            ));
            let _ = self.players.tx.send(crate::player::Command::Pause);
            let _ = self.players.tx.send(crate::player::Command::Detach);
        }

        let was_playing = !state.paused;
        if was_playing {
            // Re-load at the cursor; seek back to the saved position.
            let cursor_item = items[saved_cursor_live].clone();
            self.pending_seek = Some(state.position);
            self.record("session-restore", &format!(
                "queue={} pos={} (re-load at cursor)",
                restored_len,
                saved_cursor_live,
            ));
            self.play_item(&cursor_item, Some(saved_cursor_live));
            self.locked = state.locked;
            self.last_input = std::time::Instant::now();
            self.apply_saved_cursor(saved_cursor_row);
            return;
        }

        // Paused restore: stop tracking Music.app and show the saved track,
        // waiting to resume from the saved position.
        self.record("session-restore", &format!(
            "queue={} pos={} (take control: paused)",
            restored_len,
            saved_cursor_live,
        ));
        self.current = Some(CurrentPlay { item: item.clone(), paused: true, resume_from: Some(state.position) });
        self.clock.hard_sync(state.position, state.duration);
        self.clock.set_running(false);
        self.status = if take_control {
            "stopped Music.app — restored queue".to_string()
        } else {
            "restored — space to resume".to_string()
        };
        self.locked = state.locked;
        self.last_input = std::time::Instant::now();
        self.apply_saved_cursor(saved_cursor_row);
    }
}

impl App {
    /// Restore the cursor: when the saved session recorded a selected row,
    /// put the list back on that row; otherwise fall back to the playing
    /// track (the pre-existing behavior).
    pub(super) fn apply_saved_cursor(&mut self, saved_row: Option<usize>) {
        if let Some(i) = saved_row {
            self.selected = i;
            self.ensure_selection_visible();
            return;
        }
        self.sync_selection_to_current();
    }

    /// Persist (or, for `None`, delete) the session through a short-lived
    /// write connection — the App's own handle is read-only.
    /// Session saves are routed through the shared writer thread and wait
    /// for the ack, so the UI never blocks on a fresh write connection.
    /// Bounded writer-ack wait — the shutdown path uses a short cap so a
    /// wedged writer cannot hold the terminal (and the pane) hostage.
    fn save_session_write_bounded(&mut self, state: Option<&crate::session::SessionState>, cap: std::time::Duration) -> anyhow::Result<()> {
        let (tx, rx) = std::sync::mpsc::channel();
        self.queue_writer(crate::app::index::WriterCmd::SaveSession { state: state.cloned(), reply: tx });
        match rx.recv_timeout(cap) {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(anyhow::anyhow!("session write failed: {}", e)),
            Err(_) => Err(anyhow::anyhow!("session write timed out")),
        }
    }

    /// Save the queue (and, when possible, the playing item) to the session
    /// meta store. A pending load survives the empty `current`: the pending
    /// item is used so the queue does not vanish when the user quits while
    /// the load is still in flight. The session is deleted only when there
    /// is no queue or the queue was cleared. `reason` is logged to telemetry
    /// so a report can tell ‘quit’ from ‘autosave’ from ‘signal’.
    pub(super) fn save_session(&mut self, reason: &str) {
        self.save_session_bounded(reason, std::time::Duration::from_secs(5))
    }

    /// Save the session with an explicit cap on the writer-ack wait — the
    /// shutdown path uses a short cap so a wedged writer cannot hold the
    /// terminal (and the pane) hostage on exit.
    pub(super) fn save_session_bounded(&mut self, reason: &str, cap: std::time::Duration) {
        self.session_save_pending = false;
        let queue_ids: Vec<String> = self.queue.as_ref().map(|q| q.items.iter().map(|i| i.id.clone()).collect()).unwrap_or_default();
        // No queue, or the user cleared it: the session is gone. The App's
        // handle is read-only, so this critical write goes through the
        // shared writer thread like every other.
        if self.queue_cleared || queue_ids.is_empty() {
            let _ = self.save_session_write_bounded(None, cap);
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
            self.session_save_pending = false;
            let _ = self.save_session_write_bounded(None, cap);
            self.record("session-save", &format!("removed ({})", reason));
            return;
        };
        let original_ids = self.queue.as_ref().and_then(|q| q.original_ids());
        let pos = self.queue.as_ref().map(|q| q.pos).unwrap_or(0);
        let shuffle = self.queue.as_ref().map(|q| q.shuffle).unwrap_or(false);
        let repeat = self.queue.as_ref().map(|q| q.repeat.label().to_string()).unwrap_or_else(|| "off".to_string());
        // Pending load means the user intent is to keep playing; otherwise
        // trust the current belief; otherwise assume paused.
        let paused = if self.pending_load.is_some() {
            false
        } else {
            self.current.as_ref().map(|c| c.paused).unwrap_or(true)
        };
        let selected_item_id = self.view.get(self.selected)
            .and_then(|r| self.row_item_id(r).map(|id| id.to_string()));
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
            paused,
            library_sources: self.library_sources,
            selected_item_id,
        };
        self.session_save_pending = false;
        if self.save_session_write_bounded(Some(&state), cap).is_ok() {
            self.last_session_save = Some(std::time::Instant::now());
            self.record("session-save", &format!("{} (queue={} pos={})", reason, state.queue_ids.len(), state.pos));
        } else {
            // Writer busy/wedged — leave the session dirty and let the
            // deferred autosave retry instead of losing the save.
            self.session_save_pending = true;
            self.record("session-save", &format!("FAILED ({}) — deferred", reason));
        }
    }

    /// Throttled auto-save for queue changes and track changes (at most one
    /// save per 5 s): a kill, crash or terminal close loses at most seconds.
    pub(super) fn maybe_save_session_throttled(&mut self, reason: &str) {
        let elapsed = self.last_session_save
            .map(|t| t.elapsed())
            .unwrap_or(std::time::Duration::from_secs(60));
        if elapsed < std::time::Duration::from_secs(5) {
            self.session_save_pending = true;
            return;
        }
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
                .unwrap_or_else(|| r.item_idx.map(|idx| self.view_items().get(idx).map(|it| it.id == cur.item.id).unwrap_or(false)).unwrap_or(false))
        }) {
            self.selected = i;
            self.ensure_selection_visible();
        }
    }

    /// Shared handler for hardware/system media keys: the player stream
    /// (mpv keybinds) and the system tap (see src/media_keys.rs) both funnel
    /// through here.
    pub fn handle_media_key(&mut self, key: crate::player::MediaKey) {
        self.needs_draw = true;
        match key {
            crate::player::MediaKey::Next => self.next_item(),
            crate::player::MediaKey::Prev => self.prev_item(),
            crate::player::MediaKey::TogglePause => self.toggle_pause(),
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
        let next = self.queue.as_mut().and_then(|q| q.next_skipping(|it| !self.library_sources.contains_item(it)).cloned());
        let pos = self.queue.as_ref().map(|q| q.pos);
        match next {
            Some(item) => {
                // The mirrored-window skip is decided by the caller
                // (auto_advance_if_needed); auto_next always plays the next.
                crate::metrics::counter_inc("aurora_auto_advance_total", &[("result", "next")], 1.0);
                self.play_item(&item, pos);
                self.sync_selection_to_current();
            }
            None => {
                // N3 — the queue ran out. Let the radio trigger top it up
                // from the current track's `next` before declaring the end.
                // The trigger is a no-op when disabled in config
                // (`radio_autoplay = false`, the default), and for
                // local/Apple Music sessions and for sessions without
                // YouTube Music auth — the queue then simply ends.
                self.extend_radio_queue();
                let next = self.queue.as_mut().and_then(|q| q.next_skipping(|it| !self.library_sources.contains_item(it)).cloned());
                if let Some(item) = next {
                    let pos = self.queue.as_ref().map(|q| q.pos);
                    self.play_item(&item, pos);
                    self.sync_selection_to_current();
                    return;
                }
                crate::metrics::counter_inc("aurora_auto_advance_total", &[("result", "end")], 1.0);
                let _ = self.players.tx.send(crate::player::Command::Detach);
                self.clear_current_belief();
                self.status = "end of queue".to_string();
            }
        }
    }

    pub fn next_item(&mut self) {
        if let Some(q) = self.queue.as_mut() {
            if let Some(item) = q.next_skipping(|it| !self.library_sources.contains_item(it)) {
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
            if let Some(item) = q.prev_skipping(|it| !self.library_sources.contains_item(it)) {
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
        if self.pending_load.is_some() {
            // Load in flight: a direct seek command would land on the wrong
            // track. Queue the seek for after the load confirms instead.
            self.pending_seek = Some(pos);
            return;
        }
        self.record("cmd-seek", &format!("pos={:.1}", pos));
        let _ = self.players.tx.send(crate::player::Command::Seek(pos));
        // Jump the bar to the target right away — a stale position tick
        // must not snap the bar back to the old spot, and the position
        // Music.app reports is filtered until it lands near the target.
        self.clock.hard_sync(pos, self.clock.duration());
        self.seek_in_flight = Some(pos);
    }

}
