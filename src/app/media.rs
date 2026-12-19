//! Media: art pipeline, lyrics, kitty graphics, resize.
use super::*;

impl App {
    /// Drop any in-flight art fetch and the previously rendered cover so a
    /// new track can't inherit a stale image. The visualizer fallback
    /// (media space) takes over until the new cover arrives. The kitty
    /// placement/transmission bookkeeping is deliberately left alone: the
    /// flush hides and frees the old placement (free() on the image plus a
    /// hide on the rectangle) the first time the cover is gone.
    pub(crate) fn clear_art_pipeline(&mut self) {
        self.art_rx = None; // drop the in-flight load — its result is ignored
        self.art = None;
        self.art_image = None;
        self.kitty_want = None;
    }

    pub fn ensure_art(&mut self) {
        let Some(current) = self.current.as_ref() else {
            self.clear_art_pipeline();
            self.art_key = None;
            self.art_failed_key = None;
            self.art_ensured_track = None;
            return;
        };
        // Fast path: stable track, pipeline already ensured. The expensive
        // parts (pgrep, db probes, spawns) are all skipped.
        if self.art_ensured_track.as_deref() == Some(current.item.id.as_str()) { return; }
        let item = current.item.clone();
        // Tracked once the pipeline is settled; see the early returns.
        let mut art_path = item.art_path.clone();
        // No local artwork? Fall back to Apple Music's cached artwork.
        let pid = if item.source_type == SourceType::AppleMusic { item.music_id.clone() } else { None };
        // YouTube Music has no local artwork: the thumbnail comes from the
        // library row, cached under the video id. Failures fall back to the
        // visualizer (never a retry loop — the failure is recorded).
        if art_path.is_none() && item.source_type == SourceType::YouTubeMusic {
            if let Some(url) = item.thumbnail_url.clone() {
                let video_id = item.yt_video_id.clone().unwrap_or_else(|| item.id.clone());
                let cache_file = self.art_cache_dir.join(format!("ytm-{video_id}.img"));
                if cache_file.exists() {
                    art_path = Some(cache_file);
                } else {
                    let pending = format!("ytm-pending:{video_id}");
                    let none = format!("ytm-none:{video_id}");
                    if matches!(self.art_key.as_deref(), Some(k) if k == pending || k == none) {
                        self.art_ensured_track = Some(item.id.clone());
                        return;
                    }
                    let pending2 = pending.clone();
                    self.clear_art_pipeline();
                    self.art_rx = Some(crate::art::spawn_ytm_art(cache_file.clone(), url, pending2));
                    self.art_key = Some(pending);
                    self.art_ensured_track = Some(item.id.clone());
                    return;
                }
            }
        }
        if let (true, Some(pid)) = (art_path.is_none(), pid) {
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
                let catalog_id = item
                    .catalog_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from);
                let song_file = catalog_id.as_ref().map(|cid| self.art_cache_dir.join(format!("apple-song-{cid}.img")));
                let song_pending = catalog_id.as_ref().map(|cid| format!("apple-song-pending:{cid}"));
                let song_none = catalog_id.as_ref().map(|cid| format!("apple-song-none:{cid}"));
                // No second request while any fetch is in flight (album or
                // song) or already recorded as failed: return with art untouched.
                if matches!(self.art_key.as_deref(), Some(k) if k == pending
                    || song_pending.as_deref() == Some(k)
                    || song_none.as_deref() == Some(k)
                    || (catalog_id.is_none() && k == none))
                {
                    self.art_ensured_track = Some(item.id.clone());
                    return;
                }
                match crate::art::try_music_is_running() {
                    // Draw path must not block on the mirror edit's JXA_LOCK.
                    // The album fetch goes through the lock and is skipped;
                    // the song fallback needs no lock (HTTP), so a cached
                    // song file is still applied. A missing one leaves the
                    // caller to retry on the next draw.
                    None => {
                        if let Some(f) = song_file.as_ref().filter(|f| f.exists()) {
                            art_path = Some(f.clone());
                        } else {
                            return;
                        }
                    }
                    Some(true) => {
                        // Album fetch already failed for this album? Fall
                        // through to the song fallback instead of respawning.
                        if !matches!(self.art_key.as_deref(), Some(k) if k == none) {
                            let pid2 = pid.clone();
                            let album_file2 = album_file.clone();
                            let pending2 = pending.clone();
                            // Stale cover must not linger behind the new track.
                            self.clear_art_pipeline();
                            self.art_rx = Some(spawn_apple_art(album_file2.clone(), pid2, pending2));
                            self.art_key = Some(pending);
                            self.art_ensured_track = Some(item.id.clone());
                            return;
                        }
                        // fall through to the song fallback below
                    }
                    Some(false) => {}
                }
                // Music.app is absent, or the album fetch had already failed:
                // try the song artwork fallback. No catalog id (or no usable
                // result) leaves the existing visualizer fallback.
                if let (Some(cid), Some(song_file), Some(song_pending)) =
                    (catalog_id, song_file, song_pending)
                {
                    if song_file.exists() {
                        art_path = Some(song_file);
                        self.art_ensured_track = Some(item.id.clone());
                    } else {
                        let token = self.db.get_meta("amp_token");
                        self.clear_art_pipeline();
                        self.art_rx = Some(spawn_song_art(song_file.clone(), cid, token, song_pending.clone()));
                        self.art_key = Some(song_pending);
                        self.art_ensured_track = Some(item.id.clone());
                        return;
                    }
                }
            }
        }
        let key = art_path.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| "_none_".into());
        if self.art_key.as_deref() == Some(key.as_str()) && (self.art.is_some() || self.art_image.is_some()) {
            self.art_ensured_track = Some(item.id.clone());
            return;
        }
        // An in-flight load for this key must not be replaced — the result
        // will land through poll_messages.
        if self.art_key.as_deref() == Some(key.as_str()) && self.art_rx.is_some() {
            self.art_ensured_track = Some(item.id.clone());
            return;
        }
        // A failed decode for this key must not be retried every frame.
        if self.art_failed_key.as_deref() == Some(key.as_str()) {
            self.art_ensured_track = Some(item.id.clone());
            return;
        }
        // A different track (or a missing cover) means the old cover is
        // stale: drop it now so the visualizer fallback takes over, and any
        // recorded failure for the previous key is stale too.
        if self.art_key.as_deref() != Some(key.as_str()) { self.art_failed_key = None; }
        self.clear_art_pipeline();
        self.art_key = Some(key.clone());
        self.art_ensured_track = Some(item.id.clone());
        match art_path {
            Some(p) => { self.art_rx = Some(spawn_load(p, key)); }
            None => { self.art_rx = None; }
        }
    }

    /// F5: one album-level lookup per album that still has a track with
    /// `catalog_id` NULL, then a per-track match against the album's track
    /// list. Resumable (only NULL rows); force resets "" to NULL first.
    pub fn spawn_catalog_pass(&mut self) {
        if self.catalog_rx.is_some() { return; }
        let rows = match self.db.untried_catalog_rows() {
            Ok(r) => r,
            Err(e) => { self.index_status = format!("catalog ids: {}", e); return; }
        };
        if rows.is_empty() { return; }
        let token = self.db.get_meta("amp_token");
        let rx = catalog::spawn_catalog_pass(rows, token, std::sync::Arc::new(catalog::CurlCatalogTransport));
        self.catalog_rx = Some(rx);
    }

    /// One image per album that has no file yet; one at a time, using the
    /// first track's pid. Progress lines go to index_status; the thread is
    /// stopped by `prefetch_cancel` when the app quits.
    pub(super) fn spawn_art_prefetch(&mut self) {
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
            self.lyrics_request_id = None;
            return;
        };
        let id = current.item.id.clone();
        if self.lyrics_last_id.as_deref() != Some(id.as_str()) {
            // Track change: drop the stale lyrics/rx and the manual view —
            // the pane detaches and falls back to the list until we know
            // this track's lyrics.
            self.lyrics = None;
            self.lyrics_rx = None;
            self.lyrics_scroll = 0;
            self.lyrics_scroll_max = 0;
            self.lyrics_manual_scroll = false;
            self.lyrics_last_id = Some(id.clone());
            self.lyrics_detached = true;
            // A pending explicit request was for the previous track — stale.
            self.lyrics_request_id = None;
        }
        if self.lyrics_cache.contains_key(&id) {
            self.lyrics = self.lyrics_cache.get(&id).cloned().unwrap_or(None);
            self.lyrics_detached = self.lyrics.is_none();
            return;
        }
        if self.lyrics_rx.is_some() {
            // In-flight load for this exact item.
            return;
        }
        let rx = lyrics::spawn_load(current.item.clone(), self.db_path.clone(), self.ytm_auth.clone());
        self.lyrics_rx = Some(rx);
    }

    // ---------- kitty-classic graphics ----------

    /// Write any pending kitty escape sequences and flush. Called after every
    /// `terminal.draw` in the interactive loop. No-op for Ratatui backend.
    pub fn flush_kitty(&mut self, out: &mut dyn std::io::Write) -> std::io::Result<()> {
        if self.art_backend != ArtBackend::KittyClassic { return Ok(()); }
        // Overlay up: hide everything only when the overlay box actually
        // intersects the art (it would flash behind the box). The box rect is
        // stored by draw_fade_overlay; when unknown, keep the art placed.
        if let Some(box_area) = self.fade_overlay_rect {
            let intersects = self.kitty_want.map(|r| r.intersects(box_area)).unwrap_or(false)
                || self.aurora_want.map(|r| r.intersects(box_area)).unwrap_or(false);
            if intersects {
                self.kitty_want = None;
                if self.kitty_placed.is_some() {
                    write!(out, "{}", crate::kitty::hide())?;
                    self.kitty_placed = None;
                }
                self.aurora_want = None;
                if self.aurora_placed.is_some() {
                    write!(out, "{}", crate::kitty::hide_id(crate::kitty::ID_AURORA))?;
                    self.aurora_placed = None;
                }
                self.aurora_last_place = None;
                out.flush()?;
                return Ok(());
            }
        }
        // Periodic re-place safety net: Ghostty/Zellij are known to drop the
        // image without firing a resize (phase 6e item 15). The image is
        // re-placed (not re-transmitted) at most once per second; other
        // events (art key change, resize, full redraw) force an immediate
        // re-place via kitty_placed = None above.
        if self.kitty_sent_key.is_some() && self.kitty_placed.is_some()
            && self.kitty_last_place.map(|t| t.elapsed() >= std::time::Duration::from_secs(1)).unwrap_or(true)
        {
            self.kitty_placed = None;
        }
        if self.aurora_sent_key.is_some() && self.aurora_placed.is_some()
            && self.aurora_last_place.map(|t| t.elapsed() >= std::time::Duration::from_secs(1)).unwrap_or(true)
        {
            self.aurora_placed = None;
        }
        // Image gone (track cleared / art dropped)? Release the transmission.
        if self.art_image.is_none() && self.kitty_sent_key.is_some() {
            write!(out, "{}", crate::kitty::free())?;
            self.kitty_sent_key = None;
            self.kitty_placed = None;
        }
        if self.kitty_want.is_some() {
            if let Some(img) = self.art_image.as_ref() {
                if self.kitty_sent_key.as_deref() != self.art_key.as_deref() {
                    write!(out, "{}", crate::kitty::free())?;
                    write!(out, "{}", crate::kitty::transmit(img))?;
                    self.kitty_sent_key = self.art_key.clone();
                    self.kitty_placed = None; // force re-place
                }
            }
        }
        if self.kitty_want != self.kitty_placed {
            match self.kitty_want {
                Some(r) => {
                    // A prior placement must not linger: some terminals
                    // (Ghostty + Zellij) keep the old copy when a same-id
                    // placement is replaced, so hide it first — one placement
                    // must remain at the new position.
                    if self.kitty_placed.is_some() {
                        write!(out, "{}", crate::kitty::hide())?;
                    }
                    write!(out, "{}", crate::kitty::place(r))?;
                    self.kitty_last_place = Some(std::time::Instant::now());
                }
                None => {
                    if self.kitty_placed.is_some() {
                        write!(out, "{}", crate::kitty::hide())?;
                    }
                    self.kitty_last_place = None;
                }
            }
            self.kitty_placed = self.kitty_want;
        }

        // ---- high-resolution aurora (image id 8) ----
        if self.visualizer_style != "highres" {
            // Style switched away: release the aurora image entirely.
            if self.aurora_placed.is_some() || self.aurora_sent_key.is_some() {
                write!(out, "{}", crate::kitty::free_id(crate::kitty::ID_AURORA))?;
                self.aurora_placed = None;
                self.aurora_last_place = None;
                self.aurora_sent_key = None;
                self.aurora_image = None;
                self.aurora_dirty = false;
            }
        } else {
            // Aurora image gone (visualizer off / art dropped)? Release.
            if self.aurora_image.is_none() && self.aurora_sent_key.is_some() {
                write!(out, "{}", crate::kitty::free_id(crate::kitty::ID_AURORA))?;
                self.aurora_sent_key = None;
                self.aurora_placed = None;
                self.aurora_last_place = None;
            }
            // (Re)transmit when fresh.
            if self.aurora_dirty {
                if let Some(img) = self.aurora_image.as_ref() {
                    // kitty replaces the data for an existing id — no free
                    // needed on a re-render (the release paths keep free_id).
                    // Re-transmitting deletes all placements of the id (per
                    // the kitty graphics protocol), so the image must be
                    // re-placed in the same flush — mark the placement stale.
                    write!(out, "{}", crate::kitty::transmit_id(img, crate::kitty::ID_AURORA))?;
                    self.aurora_sent_key = Some(format!("{}x{}", img.width(), img.height()));
                    self.aurora_dirty = false;
                    self.aurora_placed = None;
                    self.aurora_last_place = None;
                }
            }
            if self.aurora_want != self.aurora_placed {
                match self.aurora_want {
                    Some(r) => {
                        // A prior placement must not linger (see above).
                        if self.aurora_placed.is_some() {
                            write!(out, "{}", crate::kitty::hide_id(crate::kitty::ID_AURORA))?;
                        }
                        write!(out, "{}", crate::kitty::place_id(r, crate::kitty::ID_AURORA))?;
                        self.aurora_last_place = Some(std::time::Instant::now());
                    }
                    None => {
                        if self.aurora_placed.is_some() {
                            write!(out, "{}", crate::kitty::hide_id(crate::kitty::ID_AURORA))?;
                        }
                        self.aurora_last_place = None;
                    }
                }
                self.aurora_placed = self.aurora_want;
            }
        }
        out.flush()?;
        Ok(())
    }

    /// Free the kitty image transmission (used on quit/panic paths).
    pub fn kitty_cleanup(&mut self, out: &mut dyn std::io::Write) -> std::io::Result<()> {
        if self.art_backend != ArtBackend::KittyClassic { return Ok(()); }
        if self.kitty_sent_key.is_some() {
            write!(out, "{}", crate::kitty::free())?;
            self.kitty_sent_key = None;
            self.kitty_placed = None;
        }
        if self.aurora_sent_key.is_some() || self.aurora_placed.is_some() {
            write!(out, "{}", crate::kitty::free_id(crate::kitty::ID_AURORA))?;
            self.aurora_sent_key = None;
            self.aurora_placed = None;
        }
        out.flush()?;
        Ok(())
    }

    /// Force the next flush to re-place the image (terminal resized). The
    /// viewport is re-clamped in the next draw.
    pub fn note_resize(&mut self) {
        self.kitty_placed = None;
        self.kitty_last_place = None;
        // Zellij drops the image on resize — force re-transmit (not just
        // re-place) on the next flush_kitty.
        self.kitty_sent_key = None;
        self.aurora_placed = None;
        self.aurora_last_place = None;
        self.aurora_dirty = true;
        self.needs_draw = true;
    }

}
