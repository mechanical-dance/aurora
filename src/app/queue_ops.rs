//! Queue ops: build queues, mirror windows, playlist management.
use super::*;

impl App {
    /// True when two items are the same track (music_id match, id fallback).
    pub(super) fn same_track(&self, a: &MediaItem, b: &MediaItem) -> bool {
        match (&a.music_id, &b.music_id) {
            (Some(x), Some(y)) => x.trim().eq_ignore_ascii_case(y.trim()),
            _ => a.id == b.id,
        }
    }

    /// Used by --shot to exercise the playing pipeline without playing sound.
    pub fn play_item_for_shot(&mut self, item: &MediaItem) {
        self.build_queue_for(&item.id, None);
    }

    /// Build a queue from the currently visible song rows. `current_item_id`
    /// is the track that was just pressed.
    pub(super) fn build_queue_for(&mut self, current_item_id: &str, start_item_idx: Option<usize>) {
        let mut rows: Vec<MediaItem> = Vec::new();
        let mut start = 0usize;
        let mut start_seen = false;
        for row in self.view.iter() {
            if row.kind != RowKind::Song { continue; }
            if let Some(idx) = row.item_idx {
                if let Some(it) = self.view_items().get(idx).cloned() {
                    let matches = match start_item_idx {
                        Some(si) => idx == si,
                        None => it.id == current_item_id,
                    };
                    if matches { start = rows.len(); start_seen = true; }
                    rows.push(it);
                }
            }
        }
        if rows.is_empty() {
            // Fallback: queue = full library
            rows = self.items.clone();
            start = rows.iter().position(|it| it.id == current_item_id).unwrap_or(0);
            start_seen = true;
        }
        // Duplicates never enter the queue (adoption ambiguity depends on it).
        let start_item = rows.get(start).cloned();
        let mut deduped: Vec<MediaItem> = Vec::with_capacity(rows.len());
        for it in rows {
            if !deduped.iter().any(|x| self.same_track(x, &it)) { deduped.push(it); }
        }
        let start = start_item.as_ref()
            .and_then(|it| deduped.iter().position(|x| self.same_track(x, it)))
            .unwrap_or(0);
        let _ = start_seen;
        self.queue_cleared = false;
        self.queue = Some(crate::queue::Queue::new(deduped, start));
    }

    /// Resolve the MediaItem a view row currently points at.
    pub(super) fn row_item(&self, row: &nav::ViewRow) -> Option<MediaItem> {
        if let Some(qi) = row.queue_idx {
            return self.queue.as_ref().and_then(|q| q.items.get(qi).cloned());
        }
        if let Some(idx) = row.item_idx {
            return self.view_items().get(idx).cloned();
        }
        None
    }

    /// Id-only lookup for a view row (no MediaItem clone) — for selection
    /// span resolution, which must stay cheap on every keypress.
    pub(super) fn row_item_id(&self, row: &nav::ViewRow) -> Option<&str> {
        if let Some(qi) = row.queue_idx {
            return self.queue.as_ref().and_then(|q| q.items.get(qi)).map(|it| it.id.as_str());
        }
        if let Some(idx) = row.item_idx {
            return self.view_items().get(idx).map(|it| it.id.as_str());
        }
        None
    }

    /// Apple queue window for mirroring into Music.app: up to 10 Apple
    /// items before the current pos, plus the Apple items from pos forward
    /// (stopping at the first non-Apple item, max 50).
    pub(super) fn mirrored_window(&self) -> Vec<(usize, MediaItem)> {
        let Some(q) = self.queue.as_ref() else { return Vec::new() };
        let pos = q.pos;
        // Excluded-source entries stay in the queue but never reach the
        // mirror — Music.app's active order follows only included entries.
        let included = |it: &MediaItem| self.library_sources.contains_item(it);
        let mut out: Vec<(usize, MediaItem)> = Vec::new();
        let mut before = 0usize;
        for (i, it) in q.items.iter().enumerate().take(pos).rev() {
            if before >= 10 { break; }
            if !included(it) { continue; }
            if it.source_type != SourceType::AppleMusic { continue; }
            out.push((i, it.clone()));
            before += 1;
        }
        for (i, it) in q.items.iter().enumerate().skip(pos).take(50) {
            if !included(it) { continue; }
            if it.source_type != SourceType::AppleMusic { break; }
            out.push((i, it.clone()));
        }
        out.sort_by_key(|(i, _)| *i);
        out
    }

    pub(super) fn mirrored_window_pids(&self) -> Vec<String> {
        self.mirrored_window()
            .into_iter()
            .filter_map(|(_, it)| it.music_id.clone())
            .collect()
    }

    /// Apple pids from `start_idx` forward (stopping at the first non-Apple
    /// item, max 50) — the window to start a playlist play at a target.
    pub(super) fn mirrored_window_from(&self, start_idx: usize) -> Vec<String> {
        let Some(q) = self.queue.as_ref() else { return Vec::new() };
        let mut out = Vec::new();
        for it in q.items.iter().skip(start_idx).take(50) {
            if !self.library_sources.contains_item(it) { continue; }
            if it.source_type != SourceType::AppleMusic { break; }
            if let Some(pid) = it.music_id.clone() { out.push(pid); }
        }
        out
    }

    /// Queue the mirror sync for the current Apple window. Called after any
    /// queue change while an Apple item is current (spec M3).
    pub(super) fn queue_sync_window(&mut self) {
        let pids = self.mirrored_window_pids();
        if pids.is_empty() {
            self.mirror_sync_key = None;
            return;
        }
        // Supersede any in-flight mirror for an older window. Verification
        // happens in poll_player_events on QueueSyncOk.
        let epoch = self.bump_mirror_epoch();
        // The old window's verified key is now stale — it must not read as
        // verified for the new window (or anything else) until QueueSyncOk
        // lands. This window is also why loss checks are exempted for a
        // few seconds.
        self.mirror_sync_key = None;
        self.queue_sync_in_flight = true;
        let _ = self.players.tx.send(crate::player::Command::QueueSync(pids, epoch));
    }

    /// Queue the mirror sync only when an Apple item is current (spec M3).
    pub(super) fn queue_sync_window_if_current_apple(&mut self) {
        let is_apple = self.current.as_ref()
            .map(|c| c.item.source_type == SourceType::AppleMusic)
            .unwrap_or(false);
        if !is_apple { return; }
        self.queue_sync_window();
    }

    /// True when `item` is already in the queue (music_id match, id fallback).
    pub(super) fn queue_contains(&self, item: &MediaItem) -> bool {
        self.queue.as_ref().map(|q| q.items.iter().any(|it| self.same_track(it, item))).unwrap_or(false)
    }

    /// Insert `item` immediately after the current track (or play it when
    /// the queue is empty). The menu passes its captured song; the `A` /
    /// `enter` paths pass the current cursor song.
    pub(super) fn play_next_item(&mut self, item: &MediaItem) {
        if self.queue.as_ref().map(|q| q.items.is_empty()).unwrap_or(true) {
            self.play_item(item, None);
            return;
        }
        if self.queue_contains(item) {
            self.status = format!("already in queue: {}", item.title);
            self.needs_draw = true;
            return;
        }
        if let Some(q) = self.queue.as_mut() {
            q.insert_next(item.clone());
        }
        self.status = format!("playing next: {}", item.title);
        self.rebuild_view();
        self.queue_sync_window_if_current_apple();
        self.maybe_save_session_throttled("queue-change");
    }

    /// Append `item` to the current queue (or play it when the queue is
    /// empty). Shares the same insertion path contract as `play_next_item`.
    pub(super) fn add_to_queue_item(&mut self, item: &MediaItem) {
        if self.queue.as_ref().map(|q| q.items.is_empty()).unwrap_or(true) {
            self.play_item(item, None);
            return;
        }
        if self.queue_contains(item) {
            self.status = format!("already in queue: {}", item.title);
            self.needs_draw = true;
            return;
        }
        if let Some(q) = self.queue.as_mut() {
            q.append(item.clone());
        }
        self.status = format!("added to queue: {}", item.title);
        self.rebuild_view();
        self.queue_sync_window_if_current_apple();
        self.maybe_save_session_throttled("queue-change");
    }

    /// N3 — radio low-queue threshold: the auto-advance trigger fires the
    /// radio fetch once fewer than this many entries remain (including
    /// zero — the end of the queue). Four songs is far enough ahead of the
    /// end that the fetched songs are already queued before the listener
    /// runs out.
    pub(super) const RADIO_LOW_THRESHOLD: usize = 4;

    /// True when the queue has fewer than RADIO_LOW_THRESHOLD entries
    /// remaining. The caller (auto-advance) is responsible for the fetch.
    pub(super) fn queue_low(&self) -> bool {
        self.queue_remaining() < Self::RADIO_LOW_THRESHOLD
    }

    /// Remaining non-current entries in the current queue (0 when the queue
    /// is gone). N3: the caller fetches radio songs from `next` when this is
    /// below its threshold.
    pub(super) fn queue_remaining(&self) -> usize {
        self.queue.as_ref().map(|q| q.remaining_from_pos()).unwrap_or(0)
    }

    /// Append freshly-fetched radio songs to the queue. The fetch itself
    /// (network, auth, parsing) is the caller's responsibility — this keeps
    /// the queue mechanics and the UI-state update in one place. Returns the
    /// number appended.
    /// One-shot test seam. When `radio_stub` is set (tests only) it returns
    /// the stub and consumes it; production fetches the radio playlist for
    /// the current YouTube Music track via the `next` endpoint.
    fn radio_fetch_songs(&mut self) -> Vec<crate::models::MediaItem> {
        if let Some(stub) = self.radio_stub.take() {
            return stub;
        }
        self.fetch_radio_for_current()
    }

    /// Fetch the radio playlist for the currently playing YouTube Music
    /// track and return it as queue suffix. Sessions without a YouTube
    /// Music track or a video id short-circuit to an empty list (the
    /// trigger then falls through to the end of queue). Otherwise one
    /// synchronous `next` request is made here — on a short call when the
    /// queue runs low, this is at most one network round-trip per queued
    /// track.
    fn fetch_radio_for_current(&mut self) -> Vec<crate::models::MediaItem> {
        let Some(current) = self.current.as_ref() else { return Vec::new() };
        let Some(video_id) = current.item.yt_video_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            return Vec::new();
        };
        let client = crate::ytm::client::YtmClient::client_for_auth(self.ytm_auth.as_deref());
        self.fetch_radio_with(&client, video_id)
    }

    /// The fetch with the client injected (production: real, tests: fake).
    /// Excludes the current track itself — radio continues it.
    pub(crate) fn fetch_radio_with(&self, client: &crate::ytm::client::YtmClient, video_id: &str) -> Vec<crate::models::MediaItem> {
        let items = match crate::ytm::radio::fetch_radio_songs(client, video_id) {
            Ok(items) => items,
            Err(_) => return Vec::new(),
        };
        items
            .into_iter()
            .filter(|it| it.yt_video_id.as_deref() != Some(video_id))
            .collect()
    }

    /// N3 — radio trigger. When the queue runs low, fire the radio fetch
    /// (seam) and append whatever it returns. Returns the number appended.
    /// No-op when the queue is not low, and whenever the radio autoplay
    /// feature is disabled (`radio_autoplay` in config, default off).
    pub(super) fn extend_radio_queue(&mut self) -> usize {
        if !self.radio_autoplay { return 0; }
        if !self.queue_low() { return 0; }
        let songs = self.radio_fetch_songs();
        self.extend_queue(songs)
    }

    pub(super) fn extend_queue(&mut self, songs: Vec<crate::models::MediaItem>) -> usize {
        if songs.is_empty() { return 0; }
        let mut n = 0;
        let fresh: Vec<_> = songs.into_iter().filter(|it| !self.queue_contains(it)).collect();
        if let Some(q) = self.queue.as_mut() {
            n = q.extend(fresh);
        }
        if n == 0 { return 0; }
        self.status = format!("queue extended: {}", n);
        self.rebuild_view();
        self.queue_sync_window_if_current_apple();
        self.maybe_save_session_throttled("queue-change");
        n
    }

    pub(super) fn queue_remove(&mut self) {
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
        self.maybe_save_session_throttled("queue-change");
    }

    pub(super) fn queue_move(&mut self, delta: isize) {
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
        self.maybe_save_session_throttled("queue-change");
    }

    pub(super) fn open_prompt_save_queue(&mut self) {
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

    /// Open the confirmation for the `clear-queue` action (destructive).
    /// No confirmation is shown when the queue is already empty.
    pub(super) fn open_confirm_clear_queue(&mut self) {
        if self.queue.as_ref().map(|q| q.items.is_empty()).unwrap_or(true) {
            self.status = "queue is empty".to_string();
            return;
        }
        self.overlay = crate::overlay::Overlay::ClearQueueConfirm;
    }

    /// Confirm `clear-queue`: empty the queue without interrupting the
    /// current track (it keeps playing). The Music.app mirror playlist is
    /// emptied once playback has started.
    pub(super) fn confirm_clear_queue(&mut self) {
        self.overlay = crate::overlay::Overlay::None;
        if self.queue.as_ref().map(|q| q.items.is_empty()).unwrap_or(true) {
            self.status = "queue is empty".to_string();
            return;
        }
        let started = self.current.as_ref()
            .map(|c| c.item.source_type == SourceType::AppleMusic)
            .unwrap_or(false);
        // A pending load belonged to the order the user just discarded —
        // cancel it so it cannot confirm/advance into a stale queue.
        self.pending_load = None;
        self.pending_load_seq = None;
        self.superseded_ids.clear();
        self.queue = None;
        self.queue_cleared = true;
        if started {
            let epoch = self.bump_mirror_epoch();
            self.mirror_sync_key = None;
            self.queue_sync_in_flight = true;
            let _ = self.players.tx.send(crate::player::Command::QueueSync(Vec::new(), epoch));
        }
        self.rebuild_view();
        self.status = "queue cleared".to_string();
        // A cleared queue must delete the saved session immediately — a
        // throttled auto-save would leave the stale queue behind.
        self.save_session("autosave (clear)");
    }

    /// Kick off the auth flow from the help menu: Apple token prompt when
    /// missing (YTM needs config/CLI), otherwise the auth-gate popup.
    pub(crate) fn kick_auth_flow(&mut self) {
        self.overlay = Overlay::None;
        if crate::catalog::apple_token().is_none() {
            self.open_prompt_set_apple_token();
            return;
        }
        let ytm = self.ytm_auth.as_deref().is_some_and(|spec| !spec.trim().is_empty() && crate::ytm::client::ytm_auth_usable(Some(spec)));
        self.overlay = Overlay::AuthGate { apple: false, ytm: !ytm };
    }

    /// Open the Accessibility settings pane from the help menu.
    pub(crate) fn open_accessibility_from_menu(&mut self) {
        self.overlay = Overlay::None;
        crate::media_keys::open_accessibility_settings();
        self.accessibility_prompt_marker_write();
        self.record("accessibility", "opened Accessibility settings from the help menu");
    }

    /// Open the masked "apple token:" prompt (palette-only).
    pub(super) fn open_prompt_set_apple_token(&mut self) {
        self.overlay = crate::overlay::Overlay::Prompt {
            label: "apple token".to_string(),
            text: String::new(),
            on_enter: crate::overlay::PromptAction::SetAppleToken,
        };
    }

    /// Drop cached lyrics and stale status lines for every song whose status
    /// line names a missing token, plus the current track as today.
    pub(super) fn drop_token_lyrics_status(&mut self) {
        let mut ids: Vec<String> = self.lyrics_status.iter()
            .filter(|(_, line)| line.contains("set-apple-token"))
            .map(|(id, _)| id.clone())
            .collect();
        if let Some(c) = self.current.as_ref() {
            let id = c.item.id.clone();
            if !ids.contains(&id) { ids.push(id); }
        }
        for id in ids {
            self.lyrics_cache.remove(&id);
            self.lyrics_status.remove(&id);
        }
    }

    /// Save the media-user-token in the macOS Keychain, then re-check the
    /// current track's lyrics.
    pub(super) fn save_apple_token(&mut self, text: String) {
        let token = text.trim().to_string();
        if token.is_empty() {
            self.show_fade("token required".to_string());
            return;
        }
        match crate::catalog::set_apple_token(&token) {
            Ok(()) => {
                self.has_apple_token = true;
                self.show_fade("apple token saved".to_string());
                // Match untried rows now that a token exists.
                self.spawn_catalog_pass();
                // Refresh the current track's lyrics now that a token exists.
                self.drop_token_lyrics_status();
                if self.current.is_some() {
                    self.lyrics = None;
                }
                self.ensure_lyrics();
            }
            Err(e) => {
                self.show_fade(format!("token save failed: {}", e));
            }
        }
    }

    /// Save the current queue as a local playlist (Q4).
    pub(super) fn save_queue(&mut self, text: String) {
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
        self.queue_reply(|tx| crate::app::index::WriterCmd::CreatePlaylist {
            name: name.clone(),
            ids,
            replay: crate::app::index::PlaylistPrompt::SaveQueue,
            reply: tx,
        });
    }

    /// Delete a local playlist via the two-step x-again flow (P4).
    pub(super) fn playlist_remove(&mut self) {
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
            self.status = "apple playlists are read-only".to_string();
            return;
        }
        if self.armed_delete.as_ref().map(|(aid, _)| aid.as_str()) == Some(id.as_str()) {
            self.armed_delete = None;
            self.queue_reply(|tx| crate::app::index::WriterCmd::DeletePlaylist {
                id: id.clone(),
                name: summary.name.clone(),
                reply: tx,
            });
            return;
        }
        self.armed_delete = Some((id.clone(), summary.name.clone()));
        self.status = format!("x again to delete {}", summary.name);
    }

}
