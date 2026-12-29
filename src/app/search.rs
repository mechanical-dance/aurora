//! Catalog search overlay: background search spawn, key handling and the
//! add-to-library path.
//!
//! The overlay is driven by the palette `search` command; results are
//! returned by `catalog_search::spawn_search`. Song hits add immediately;
//! album hits spawn a background fetch and are upserted when it lands.
use super::*;
use crate::catalog_search::{CatalogHit, HitKind};

/// One in-flight batched Apple-library resolution. The result comes from
/// the player thread (one `Command::FindTracks` per lookup, batches
/// tracked by (title, artist)).
pub(crate) struct PendingAppleLookup {
    pub(super) rx: std::sync::mpsc::Receiver<Result<Vec<Option<String>>, String>>,
    pub(super) tracks: Vec<(String, String)>,
    pub(super) kind: AppleLookupKind,
}

/// What happens when a pending Apple lookup lands.
#[derive(Clone)]
pub(crate) enum AppleLookupKind {
    /// A single-song add (search-overlay or context-menu path).
    Song { hit: crate::catalog_search::CatalogHit },
    /// An album-add completion (worker items, AppleMusic).
    AlbumAdd { label: String, items: Vec<MediaItem>, notes: Vec<String> },
}

impl App {
    /// Open the catalog search overlay. Called from the palette's `search`
    /// command (with the parsed filter) and the menu's catalog entries
    /// (without a filter); the user types the query directly into the box.
    pub fn open_catalog_search(&mut self, query: String, filter: Option<HitKind>) {
        self.overlay = Overlay::CatalogSearch {
            query: query.clone(),
            hits: Vec::new(),
            selected: 0,
            searching: !query.trim().is_empty(),
            notes: Vec::new(),
            filter,
        };
        self.catalog_search_dirty_at = Some(std::time::Instant::now());
        self.needs_draw = true;
    }

    /// Close the catalog search overlay, dropping any in-flight search.
    pub(crate) fn close_catalog_search(&mut self) {
        self.catalog_search_rx = None;
        self.catalog_search_dirty_at = None;
        self.overlay = Overlay::None;
        self.needs_draw = true;
    }

    /// Play a catalog song just added (or already in the library). Apple
    /// songs are played by finish_apple_lookup once the Music.app
    /// resolution lands; everything else plays synchronously here.
    /// Find the library item corresponding to a catalog song hit, if it
    /// already exists (YouTube Music by video id; Apple Music by catalog id).
    pub(super) fn catalog_hit_library_item(&self, hit: &CatalogHit) -> Option<MediaItem> {
        match hit.source {
            SourceType::YouTubeMusic => self.items.iter().find(|i| {
                i.source_type == SourceType::YouTubeMusic
                    && i.yt_video_id.as_deref() == Some(hit.id.as_str())
            }).cloned(),
            SourceType::AppleMusic => self.items.iter().find(|i| {
                i.source_type == SourceType::AppleMusic
                    && i.catalog_id.as_deref() == Some(hit.id.as_str())
            }).cloned(),
            _ => None,
        }
    }

    /// Reveal a library item: select its row and scroll it into view.
    pub(super) fn reveal_item_in_library(&mut self, item: &MediaItem) {
        self.rebuild_view();
        for (i, row) in self.view.iter().enumerate() {
            if self.row_item_id(row) == Some(item.id.as_str()) {
                self.selected = i;
                self.ensure_selection_visible();
                return;
            }
        }
    }

    pub(super) fn play_catalog_song(&mut self, hit: &CatalogHit) {
        if hit.source != SourceType::YouTubeMusic {
            return;
        }
        let Some(item) = self.items.iter().find(|i| {
            i.source_type == SourceType::YouTubeMusic
                && i.yt_video_id.as_deref() == Some(hit.id.as_str())
        }).cloned() else { return };
        self.play_item(&item, None);
    }

    /// Set the overlay state in one shot (the key handler re-assigns).
    pub(crate) fn set_catalog_search(
        &mut self,
        query: String,
        hits: Vec<CatalogHit>,
        selected: usize,
        searching: bool,
        notes: Vec<String>,
        filter: Option<HitKind>,
    ) {
        self.overlay = Overlay::CatalogSearch { query, hits, selected, searching, notes, filter };
        self.needs_draw = true;
    }

    /// The currently selected hit, if any.
    pub(super) fn current_hit(&self) -> Option<CatalogHit> {
        match &self.overlay {
            Overlay::CatalogSearch { hits, selected, .. } => hits.get(*selected).cloned(),
            _ => None,
        }
    }

    /// Spawn the background search once the debounce elapsed since the
    /// last query change. A new query replaces any in-flight search.
    pub(crate) fn spawn_catalog_search_if_due(&mut self) {
        let Some(at) = self.catalog_search_dirty_at else { return };
        if at.elapsed() < std::time::Duration::from_millis(120) {
            return;
        }
        self.catalog_search_dirty_at = None;
        let query = match &self.overlay {
            Overlay::CatalogSearch { query, .. } => query.trim().to_string(),
            _ => return,
        };
        if query.len() < 2 {
            // Drop the in-flight search and reset the overlay.
            self.catalog_search_rx = None;
            if let Overlay::CatalogSearch { searching, hits, notes, .. } = &mut self.overlay {
                *searching = false;
                hits.clear();
                notes.clear();
                notes.push("type at least 2 characters".to_string());
            }
            self.needs_draw = true;
            return;
        }
        self.catalog_search_seq += 1;
        let seq = self.catalog_search_seq;
        self.catalog_search_rx = Some(crate::catalog_search::spawn_search(
            seq,
            query,
            crate::ytm::client::YtmClient::client_for_auth(self.ytm_auth.as_deref()),
            std::sync::Arc::new(crate::catalog::CurlCatalogTransport),
            self.db.get_meta("amp_token"),
        ));
        if let Overlay::CatalogSearch { searching, notes, .. } = &mut self.overlay {
            *searching = true;
            notes.clear();
        }
        self.needs_draw = true;
    }

    /// Drain one search result into the overlay. Stale results (a search
    /// that was superseded by a newer one) are dropped without touching
    /// the overlay.
    pub(crate) fn poll_catalog_search(&mut self) {
        let Some(rx) = self.catalog_search_rx.take() else { return };
        let seq = self.catalog_search_seq;
        let mut latest: Option<(u64, Vec<CatalogHit>, Vec<String>)> = None;
        let mut rx = Some(rx);
        let mut worker_died = false;
        while let Some(r) = rx.as_ref() {
            match r.try_recv() {
                Ok(crate::catalog_search::CatalogSearchMsg::Hits { seq: msg_seq, hits, notes }) => {
                    if msg_seq == seq {
                        latest = Some((msg_seq, hits, notes));
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    rx = None;
                    worker_died = true;
                    break;
                }
            }
        }
        if let Some(r) = rx {
            // No result yet (still in flight): keep waiting.
            self.catalog_search_rx = Some(r);
        }
        if worker_died && latest.is_none() {
            // The search worker ended without a result.
            self.catalog_search_rx = None;
            if let Overlay::CatalogSearch { searching, notes, .. } = &mut self.overlay {
                *searching = false;
                notes.clear();
                notes.push("search failed (worker ended)".to_string());
                self.needs_draw = true;
            }
            return;
        }
        let Some((_seq, hits, notes)) = latest else { return };
        // Mark in-library badges: only the exact keys the indexer/add path
        // dedups on (YouTube videoId for YTM, catalog id for Apple songs).
        let (yt_ids, apple_ids) = self.library_marker_sets();
        let mut hits = hits;
        for h in hits.iter_mut() {
            h.in_library = hit_in_library(h, &yt_ids, &apple_ids);
        }
        let (query, selected, filter) = match &self.overlay {
            Overlay::CatalogSearch { query, selected, filter, .. } => (query.clone(), *selected, *filter),
            _ => return,
        };
        // Apply the kind filter from the palette flag (e.g. "-album"):
        // hits of the filtered kinds are dropped before they are stored
        // and displayed.
        if let Some(kind) = filter {
            hits.retain(|h| h.kind == kind);
        }
        let selected = selected.min(hits.len().saturating_sub(1));
        self.set_catalog_search(query, hits, selected, false, notes, filter);
    }

    /// Drain background album-add results; upsert and refresh.
    pub(crate) fn poll_catalog_add(&mut self) {
        let Some(rx) = self.catalog_add_rx.take() else { return };
        // Non-blocking drain (one message per add).
        match rx.try_recv() {
            Ok(crate::catalog_search::CatalogAddMsg::Items { label, items, notes, album_id, album_source }) => {
                self.catalog_add_rx = None;
                let (apple_items, other_items): (Vec<MediaItem>, Vec<MediaItem>) = items
                    .into_iter()
                    .partition(|i| i.source_type == SourceType::AppleMusic);
                if !other_items.is_empty() {
                    // Non-Apple items (YouTube Music) go straight through.
                    let label_clone = label.clone();
                    let added = self.apply_added_items(other_items, &label, notes.clone());
                    if added == 0 {
                        self.open_album_in_library(&label_clone);
                    }
                }
                if !apple_items.is_empty() {
                    // Apple items can only be added once they are resolved
                    // against Music.app's library — defer to the library
                    // resolution (songs the library doesn't hold are never
                    // added).
                    let tracks: Vec<(String, String)> = apple_items
                        .iter()
                        .map(|i| (i.title.clone(), i.artist.clone()))
                        .collect();
                    self.start_apple_lookup(tracks, AppleLookupKind::AlbumAdd { label: label.clone(), items: apple_items, notes });
                }
                // Write the resolved album into the external library as
                // well (Apple only — YouTube Music has no cloud library).
                if let (Some(album_id), Some(SourceType::AppleMusic)) = (album_id, album_source) {
                    self.spawn_library_add(
                        crate::library_add::ExternalLibrary::AppleMusic,
                        crate::library_add::AddKind::Album,
                        album_id,
                        label,
                    );
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                self.catalog_add_rx = Some(rx);
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                // Worker died before sending: give up.
                self.catalog_add_rx = None;
                self.status = "album add failed: worker ended".to_string();
            }
        }
    }

    /// Start a batched Apple-library resolution (one `FindTracks` command
    /// on the player thread) — either a single song add or an album-add
    /// completion. Honest status while in flight; current catalog in the
    /// overlay gets replaced by the final note when it lands.
    pub(super) fn start_apple_lookup(&mut self, tracks: Vec<(String, String)>, kind: AppleLookupKind) {
        if self.apple_lookup.is_some() {
            // A lookup is already in flight — queue this one and let it start
            // when the current one lands, so the add is never silently dropped.
            self.apple_lookup_pending.push((tracks, kind));
            return;
        }
        if tracks.is_empty() {
            // Nothing to resolve — finish the lookup with nothing found.
            self.finish_apple_lookup(tracks, kind, Ok(Vec::new()));
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        #[cfg(not(test))]
        let _ = self.players.tx.send(crate::player::Command::FindTracks(tracks.clone(), tx));
        #[cfg(test)]
        {
            let result = self.apple_lookup_stub.clone().unwrap_or_else(|| Ok(vec![None; tracks.len()]));
            let _ = tx.send(result);
        }
        self.apple_lookup = Some(PendingAppleLookup { rx, tracks, kind });
        self.status = "checking Music.app…".to_string();
        self.set_catalog_search_notes(vec!["checking Music.app…".to_string()]);
    }

    /// Drain the in-flight Apple resolution and apply the result.
    pub(crate) fn poll_apple_lookup(&mut self) {
        let Some(pend) = self.apple_lookup.take() else { return };
        match pend.rx.try_recv() {
            Ok(result) => {
                self.apple_lookup = None;
                self.finish_apple_lookup(pend.tracks, pend.kind, result);
                self.drain_pending_apple_lookup();
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                self.apple_lookup = Some(pend);
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.apple_lookup = None;
                self.status = "Music.app lookup failed — not added".to_string();
                self.set_catalog_search_notes(vec!["Music.app lookup failed — not added".to_string()]);
                self.drain_pending_apple_lookup();
            }
        }
    }

    /// Start the next queued Apple lookup, if any. Called after the in-flight
    /// one lands (or dies) so queued adds are never silently dropped.
    fn drain_pending_apple_lookup(&mut self) {
        if self.apple_lookup.is_some() { return; }
        if let Some((tracks, kind)) = self.apple_lookup_pending.first().cloned() {
            self.apple_lookup_pending.remove(0);
            self.start_apple_lookup(tracks, kind);
        }
    }

    /// Apply a completed Apple lookup: build the items with their real
    /// Music.app persistent ids (or honest notes when they are not in the
    /// library), then hand them to the shared add path.
    fn finish_apple_lookup(
        &mut self,
        tracks: Vec<(String, String)>,
        kind: AppleLookupKind,
        result: Result<Vec<Option<String>>, String>,
    ) {
        let lookup_failed = result.is_err();
        let ids: Vec<Option<String>> = match result {
            Ok(ids) => ids,
            Err(_) => vec![None; tracks.len()],
        };
        match kind {
            AppleLookupKind::Song { hit } => {
                let title = hit.title.clone();
                let pid = ids.into_iter().next().flatten();
                match pid {
                    Some(pid) => {
                        let mut item = crate::catalog_search::apple_song_item(&hit, &hit.id, &title, None, Some(pid.clone()));
                        // Key the item by the same persistent id the JXA scan
                        // uses, so the catalog-added row dedups against the
                        // scan row instead of showing twice.
                        if !pid.trim().is_empty() {
                            item.id = format!("apple:{}", pid.trim());
                        }
                        self.apply_added_items(
                            vec![item],
                            &title,
                            vec!["added from Apple Music (via Music.app)".to_string()],
                        );
                        // The song was added to the library: start playing it.
                        if let Some(it) = self.items.iter().find(|i| {
                            i.source_type == SourceType::AppleMusic
                                && i.catalog_id.as_deref() == Some(hit.id.as_str())
                        }).cloned() {
                            self.play_item(&it, None);
                        }
                    }
                    None => {
                        let msg = if lookup_failed {
                            "Music.app lookup failed — not added".to_string()
                        } else {
                            "not in Music.app — not added (add it in Music.app first)".to_string()
                        };
                        self.status = msg.clone();
                        self.set_catalog_search_notes(vec![msg]);
                    }
                }
            }
            AppleLookupKind::AlbumAdd { label, items, notes } => {
                let mut resolved: Vec<MediaItem> = Vec::new();
                let mut skipped = 0usize;
                for (item, pid) in items.into_iter().zip(ids) {
                    match pid {
                        Some(pid) => {
                            let mut it = item;
                            if !pid.trim().is_empty() {
                                it.id = format!("apple:{}", pid.trim());
                                it.music_id = Some(pid.clone());
                            }
                            resolved.push(it);
                        }
                        None => skipped += 1,
                    }
                }
                let mut notes = notes;
                if lookup_failed {
                    notes.push("Music.app lookup failed — nothing added".to_string());
                } else if skipped > 0 {
                    notes.push(format!("not in Music.app — skipped {} track(s)", skipped));
                }
                let added = self.apply_added_items(resolved, &label, notes);
                if added == 0 && skipped == 0 {
                    // Everything was already in the library — open the album.
                    self.open_album_in_library(&label);
                }
            }
        }
    }

    /// Library markers for in-library badges and dedup: video ids for
    /// YouTube Music songs, catalog ids for Apple items.
    pub(super) fn library_marker_sets(&self) -> (std::collections::HashSet<String>, std::collections::HashSet<String>) {
        let yt: std::collections::HashSet<String> = self
            .items
            .iter()
            .filter(|i| i.source_type == SourceType::YouTubeMusic)
            .filter_map(|i| i.yt_video_id.clone())
            .collect();
        let apple: std::collections::HashSet<String> = self
            .items
            .iter()
            .filter(|i| i.source_type == SourceType::AppleMusic)
            .filter_map(|i| i.catalog_id.clone())
            .collect();
        (yt, apple)
    }

    /// Append new items to the library (deduped by item id), queue the
    /// writer and refresh the view. `notes` are shown in the overlay and
    /// the status line. Returns the number of items actually added.
    pub(super) fn apply_added_items(&mut self, items: Vec<MediaItem>, label: &str, notes: Vec<String>) -> usize {
        // Dedup against the library and between batches (by id).
        let existing: std::collections::HashSet<String> =
            self.items.iter().map(|i| i.id.clone()).collect();
        let mut new_items = Vec::new();
        let mut skipped = 0usize;
        let mut seen_in_batch = std::collections::HashSet::new();
        for item in items {
            if !seen_in_batch.insert(item.id.clone()) {
                skipped += 1;
                continue;
            }
            if existing.contains(&item.id) {
                skipped += 1;
                continue;
            }
            new_items.push(item);
        }
        let mut notes = notes;
        if skipped > 0 {
            notes.push(format!("{skipped} track(s) already in library (skipped)"));
        }
        if new_items.is_empty() {
            self.status = format!("nothing new added from {}", label);
            self.set_catalog_search_notes(notes);
            return 0;
        }
        let n = new_items.len();
        self.queue_writer(crate::app::index::WriterCmd::Upsert(new_items.clone()));
        for item in &new_items {
            self.items.push(item.clone());
        }
        self.counts_dirty = true;
        self.rebuild_view();
        self.status = format!("added {n} track(s) from {label}");
        self.set_catalog_search_notes(notes);
        self.needs_draw = true;
        n
    }

    /// Show `notes` as the overlay's note lines (and the status line).
    pub(super) fn set_catalog_search_notes(&mut self, notes: Vec<String>) {
        if let Overlay::CatalogSearch { notes: overlay_notes, .. } = &mut self.overlay {
            *overlay_notes = notes.clone();
        }
        if let Some(first) = notes.first() {
            self.status = first.clone();
        }
        self.needs_draw = true;
    }

    /// Add the selected hit to the library.
    pub(super) fn add_catalog_hit(&mut self) {
        let Some(hit) = self.current_hit() else { return };
        let (yt_ids, apple_ids) = self.library_marker_sets();
        let src = hit.source.clone();
        match (src, hit.kind) {
            (SourceType::YouTubeMusic, HitKind::Song) => {
                if yt_ids.contains(&hit.id) {
                    self.set_catalog_search_notes(vec![format!("already in library: {}", hit.title)]);
                    return;
                }
                let item = crate::catalog_search::ytm_song_hit_item(&hit);
                self.apply_added_items(vec![item], &hit.title, vec![]);
            }
            (SourceType::AppleMusic, HitKind::Song) => {
                if apple_ids.contains(&hit.id) {
                    self.set_catalog_search_notes(vec![format!("already in library: {}", hit.title)]);
                    return;
                }
                // Write the song into the user's real Apple Music library
                // (the external library) — independent of the local
                // Music.app resolution below.
                self.spawn_library_add(
                    crate::library_add::ExternalLibrary::AppleMusic,
                    crate::library_add::AddKind::Song,
                    hit.id.clone(),
                    hit.title.clone(),
                );
                // Resolve against Music.app's library — the song is only
                // added when it is there (playable).
                let tracks = vec![(hit.title.clone(), hit.artist.clone().unwrap_or_default())];
                self.start_apple_lookup(tracks, AppleLookupKind::Song { hit: hit.clone() });
            }
            (SourceType::YouTubeMusic, HitKind::Album) => {
                self.spawn_album_add(hit);
            }
            (SourceType::AppleMusic, HitKind::Album) => {
                self.spawn_album_add(hit);
            }
            (SourceType::YouTubeMusic, HitKind::Artist) | (SourceType::AppleMusic, HitKind::Artist) => {
                self.close_catalog_search();
                self.open_catalog_artist(hit.title.clone());
            }
            _ => {
                self.set_catalog_search_notes(vec!["unsupported hit type".to_string()]);
            }
        }
    }

    /// Spawn a background external-library add (one at a time). The add is
    /// independent of the local Music.app resolution: it writes the song or
    /// album into the user's real Apple Music library (and, in the future,
    /// other backends). No-op in unit tests — tests inject the receiver
    /// directly.
    pub(super) fn spawn_library_add(
        &mut self,
        library: crate::library_add::ExternalLibrary,
        kind: crate::library_add::AddKind,
        id: String,
        label: String,
    ) {
        #[cfg(not(test))]
        {
            if self.library_add_rx.is_some() {
                self.set_catalog_search_notes(vec!["another library add is already in flight".to_string()]);
                return;
            }
            self.library_add_notice = None;
            self.status = format!("adding to {} library…", library.label());
            self.library_add_rx = Some(crate::library_add::spawn(
                crate::library_add::Request { library, kind, id, label },
                self.db_path.clone(),
            ));
            self.needs_draw = true;
        }
        #[cfg(test)]
        {
            // Tests never spawn the worker: record the intent instead.
            self.library_add_notice = None;
            self.status = format!("adding to {} library…", library.label());
            self.library_add_stub = Some((library, kind, id, label));
        }
    }

    /// Drain a finished external-library add: report it on the title bar
    /// (and the status line + overlay notes), honestly covering failure.
    pub(crate) fn poll_library_add(&mut self) {
        let Some(rx) = self.library_add_rx.take() else { return };
        match rx.try_recv() {
            Ok(crate::library_add::Msg::Done { library, kind, label, outcome }) => {
                let _ = kind; // recorded for callers that want per-kind wording
                self.library_add_rx = None;
                let added = matches!(outcome, crate::library_add::Outcome::Added);
                let msg = match outcome {
                    crate::library_add::Outcome::Added => {
                        format!("{} added to {} library", label, library.label())
                    }
                    crate::library_add::Outcome::Failed(reason) => {
                        format!("could not add {} to {} library: {}", label, library.label(), reason)
                    }
                };
                self.library_add_notice = Some(msg.clone());
                self.library_add_notice_at = Some(std::time::Instant::now());
                self.set_catalog_search_notes(vec![msg]);
                // The real library changed: re-scan so the added album shows
                // up in the library view without a restart or manual index.
                if added {
                    if let Some((dirs, exclude, apple, cache)) = self.index_config.clone() {
                        self.start_index(dirs, exclude, apple, cache, false);
                    }
                }
                self.needs_draw = true;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                self.library_add_rx = Some(rx);
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.library_add_rx = None;
                self.library_add_notice = None;
                self.library_add_notice_at = None;
                self.status = "library add failed — worker ended".to_string();
                self.needs_draw = true;
            }
        }
    }

    /// Spawn a background album-add fetch. Skipped in unit tests (tests
    /// inject the receiver directly).
    pub(super) fn spawn_album_add(&mut self, hit: CatalogHit) {
        #[cfg(not(test))]
        {
            if self.catalog_add_rx.is_some() {
                self.set_catalog_search_notes(vec!["another album add is already in flight".to_string()]);
                return;
            }
            let label = hit.title.clone();
            self.catalog_add_rx = Some(crate::catalog_search::spawn_album_add(
                hit,
                crate::ytm::client::YtmClient::client_for_auth(self.ytm_auth.as_deref()),
                std::sync::Arc::new(crate::catalog::CurlCatalogTransport),
                self.db.get_meta("amp_token"),
            ));
            self.set_catalog_search_notes(vec![format!("fetching album tracks: {label}")]);
        }
        #[cfg(test)]
        let _ = hit;
    }

    /// Key handling for the catalog search overlay.
    pub(super) fn handle_catalog_search_key(&mut self, key: crossterm::event::KeyEvent) {
        let (mut query, hits, mut selected, mut searching, mut notes, filter) = match &self.overlay {
            Overlay::CatalogSearch { query, hits, selected, searching, notes, filter } => {
                (query.clone(), hits.clone(), *selected, *searching, notes.clone(), *filter)
            }
            _ => return,
        };
        // Escape closes the overlay entirely.
        if key.code == crossterm::event::KeyCode::Esc {
            self.close_catalog_search();
            return;
        }
        let max = hits.len().saturating_sub(1);
        // Navigation runs through the configured actions; Enter/Esc and
        // text entry stay conventional. Plain printable chars type.
        let plain_printable = matches!(key.code, crossterm::event::KeyCode::Char(_))
            && !key.modifiers.intersects(crossterm::event::KeyModifiers::CONTROL | crossterm::event::KeyModifiers::ALT);
        let combo = crate::action::combo_from_event(key.code, key.modifiers);
        let action = if plain_printable { None } else { self.keymap.get(&combo).copied() };
        match action {
            Some(Action::MoveDown) => selected = (selected + 1).min(max),
            Some(Action::MoveUp) => selected = selected.saturating_sub(1),
            Some(Action::PageDown) => selected = (selected + 8).min(max),
            Some(Action::PageUp) => selected = selected.saturating_sub(8),
            _ => {}
        }
        // Command+Up/Down scrolls the hit list (lines).
        if key.modifiers.contains(crossterm::event::KeyModifiers::CONTROL)
            && matches!(key.code, crossterm::event::KeyCode::Up | crossterm::event::KeyCode::Down)
        {
            if key.code == crossterm::event::KeyCode::Down { selected = (selected + 1).min(max); }
            else { selected = selected.saturating_sub(1); }
        }
        match key.code {
            crossterm::event::KeyCode::Delete
                if key.modifiers.contains(crossterm::event::KeyModifiers::ALT) =>
            {
                crate::app::input::delete_word_back(&mut query);
                selected = 0;
                searching = true;
                notes.clear();
                self.catalog_search_dirty_at = Some(std::time::Instant::now());
                self.catalog_search_rx = None;
            }
            crossterm::event::KeyCode::Enter => {
                if key.modifiers.intersects(crossterm::event::KeyModifiers::SHIFT) {
                    // Shift+Enter opens the hit context menu.
                    self.open_hit_menu(query, hits, selected, searching, notes, filter);
                    return;
                }
                let enter_hit = hits.get(selected).cloned();
                // Song already in the library: close, jump to the song in
                // the library and play it — no add, no lookup.
                if let Some(hit) = enter_hit.clone().filter(|h| h.kind == HitKind::Song) {
                    if let Some(item) = self.catalog_hit_library_item(&hit) {
                        self.close_catalog_search();
                        self.reveal_item_in_library(&item);
                        self.play_item(&item, None);
                        return;
                    }
                }
                self.set_catalog_search(query, hits, selected, searching, notes, filter);
                self.add_catalog_hit();
                // Songs close the overlay, add to the library and start
                // playing immediately.
                if let Some(hit) = enter_hit.filter(|h| h.kind == HitKind::Song) {
                    self.close_catalog_search();
                    self.play_catalog_song(&hit);
                }
                return;
            }
            crossterm::event::KeyCode::Backspace
                if key.modifiers.contains(crossterm::event::KeyModifiers::ALT) =>
            {
                crate::app::input::delete_word_back(&mut query);
                selected = 0;
                searching = true;
                notes.clear();
                self.catalog_search_dirty_at = Some(std::time::Instant::now());
                self.catalog_search_rx = None;
            }
            crossterm::event::KeyCode::Backspace => {
                query.pop();
                selected = 0;
                searching = true;
                notes.clear();
                self.catalog_search_dirty_at = Some(std::time::Instant::now());
                self.catalog_search_rx = None;
            }
            crossterm::event::KeyCode::Char(c)
                if !key.modifiers.intersects(crossterm::event::KeyModifiers::CONTROL | crossterm::event::KeyModifiers::ALT) =>
            {
                query.push(c);
                selected = 0;
                searching = true;
                notes.clear();
                self.catalog_search_dirty_at = Some(std::time::Instant::now());
                self.catalog_search_rx = None;
            }
            _ => {}
        }
        // Selection may have gone stale (new search re-selected 0) — clamp.
        selected = selected.min(hits.len().saturating_sub(1));
        self.set_catalog_search(query, hits, selected, searching, notes, filter);
    }

    /// Open the hit context menu for the current catalog hit (shift+enter).
    pub(super) fn open_hit_menu(
        &mut self,
        query: String,
        hits: Vec<CatalogHit>,
        selected: usize,
        searching: bool,
        notes: Vec<String>,
        filter: Option<HitKind>,
    ) {
        if selected >= hits.len() { return; }
        self.overlay = Overlay::HitMenu {
            search: crate::overlay::CatalogSearchSnapshot {
                query, hits, selected, searching, notes, filter,
            },
            selected: 0,
        };
    }

    /// Restore the search overlay that was backgrounded by the hit menu.
    pub(super) fn close_hit_menu(&mut self) {
        let Some(snapshot) = (match &self.overlay {
            Overlay::HitMenu { search, .. } => Some(search.clone()),
            _ => None,
        }) else { return };
        self.overlay = Overlay::CatalogSearch {
            query: snapshot.query,
            hits: snapshot.hits,
            selected: snapshot.selected,
            searching: snapshot.searching,
            notes: snapshot.notes,
            filter: snapshot.filter,
        };
    }

    /// Key handling for the hit context menu.
    pub(super) fn handle_hit_menu_key(&mut self, key: crossterm::event::KeyEvent) {
        let (snapshot, menu_selected) = match &self.overlay {
            Overlay::HitMenu { search, selected } => (search.clone(), *selected),
            _ => return,
        };
        let hit = match snapshot.hits.get(snapshot.selected) {
            Some(h) => h.clone(),
            None => { self.close_hit_menu(); return; }
        };
        // Single source of truth for the menu: the draw and this handler
        // must agree on the entries.
        let entries: Vec<crate::overlay::HitMenuEntry> =
            crate::overlay::hit_menu_entries(&hit).into_iter().map(|(e, _)| e).collect();
        let max = entries.len().saturating_sub(1);
        let combo = crate::action::combo_from_event(key.code, key.modifiers);
        let action = self.keymap.get(&combo).copied();
        match action {
            Some(Action::MoveDown) => {
                let sel = (menu_selected + 1).min(max);
                if let Overlay::HitMenu { search, .. } = &mut self.overlay {
                    self.overlay = Overlay::HitMenu { search: search.clone(), selected: sel };
                }
            }
            Some(Action::MoveUp) => {
                let sel = menu_selected.saturating_sub(1);
                if let Overlay::HitMenu { search, .. } = &mut self.overlay {
                    self.overlay = Overlay::HitMenu { search: search.clone(), selected: sel };
                }
            }
            _ => {}
        }
        match key.code {
            crossterm::event::KeyCode::Esc => { self.close_hit_menu(); }
            crossterm::event::KeyCode::Enter => {
                let entry = entries.get(menu_selected).cloned();
                self.close_hit_menu();
                match entry {
                    Some(crate::overlay::HitMenuEntry::AddToLibrary) => self.add_catalog_hit(),
                    Some(crate::overlay::HitMenuEntry::AddAlbum) => self.add_album_from_hit(&hit),
                    Some(crate::overlay::HitMenuEntry::ExploreArtist) => {
                        self.close_catalog_search();
                        self.open_catalog_artist(hit.artist.clone().unwrap_or(hit.title.clone()));
                    }
                    Some(crate::overlay::HitMenuEntry::ViewArtist) => self.view_hit_artist(&hit),
                    None => {}
                }
            }
            _ => {}
        }
    }

    /// Open the artist-explore catalog view: the library navigates to the
    /// Artists section in a drill, and the catalog view (backed by the
    /// background worker) populates the track list. Enter/Shift+Enter
    /// entry points in the search overlay both land here.
    pub(super) fn open_catalog_artist(&mut self, artist: String) {
        self.set_catalog_artist_view(artist);
        self.spawn_catalog_artist_fetch();
    }

    /// Set the artist-explore navigation state and view without spawning
    /// the worker (tests exercise this; the worker is injected separately).
    pub(super) fn set_catalog_artist_view(&mut self, artist: String) {
        let artist_trim = artist.trim().to_string();
        if artist_trim.is_empty() {
            self.status = "no artist name".to_string();
            return;
        }
        self.exit_selection();
        self.search_mode = false;
        self.nav.search.clear();
        self.nav.section = nav::Section::Artists;
        self.nav.drill = Some(nav::Drill::Artist(crate::catalog_search::normalized_artist_key(&artist_trim)));
        self.nav.song_sort = crate::nav::SongSort::Track;
        self.sidebar_cursor = crate::nav::SidebarCursor::Section(nav::Section::Artists);
        self.selected = 0;
        self.catalog_artist = Some(crate::app::CatalogArtistView {
            artist: artist_trim.clone(),
            items: Vec::new(),
            notes: vec![format!("searching Apple Music + YouTube Music for {artist_trim}…")],
            loading: true,
            rx: None,
        });
        self.counts_dirty = true;
        if let Some(v) = self.catalog_artist.as_ref() {
            if let Some(first) = v.notes.first() {
                self.status = first.clone();
            }
        }
        self.rebuild_view();
        self.needs_draw = true;
    }

    /// Spawn the artist-explore worker and attach the receiver.
    /// Skipped in unit tests (tests inject the receiver directly).
    pub(super) fn spawn_catalog_artist_fetch(&mut self) {
        #[cfg(not(test))]
        {
            let Some(view) = self.catalog_artist.as_ref() else { return };
            if view.rx.is_some() { return; }
            let artist_trim = view.artist.clone();
            if artist_trim.is_empty() { return; }
            let rx = crate::catalog_search::spawn_artist_explore(
                artist_trim,
                crate::ytm::client::YtmClient::client_for_auth(self.ytm_auth.as_deref()),
                std::sync::Arc::new(crate::catalog::CurlCatalogTransport),
                self.db.get_meta("amp_token"),
                6,
            );
            if let Some(v) = self.catalog_artist.as_mut() {
                v.rx = Some(rx);
            }
        }
    }

    /// Close the artist-explore catalog view, restoring the library
    /// navigation state (Artists section, no drill).
    pub(super) fn close_catalog_artist(&mut self) {
        self.catalog_artist = None;
        self.nav.drill = None;
        self.nav.search.clear();
        self.nav.section = nav::Section::Artists;
        self.reset_drill_sort();
        self.selected = 0;
        self.sidebar_cursor = crate::nav::SidebarCursor::Section(nav::Section::Artists);
        self.rebuild_view();
        self.needs_draw = true;
    }

    /// Drain the artist-explore worker; on completion the view re-renders
    /// with the artist's tracks.
    pub(super) fn poll_catalog_artist(&mut self) {
        let Some(view) = self.catalog_artist.as_ref() else { return };
        let Some(rx) = view.rx.as_ref() else { return };
        match rx.try_recv() {
            Ok(crate::catalog_search::ArtistExploreMsg::Ready { items, notes }) => {
                if let Some(v) = self.catalog_artist.as_mut() {
                    v.loading = false;
                    v.items = items;
                    v.notes = notes;
                    v.rx = None;
                    // Re-canonicalize the drill key against the fetched
                    // items so the grouping filter matches the catalog rows
                    // (the raw artist string can differ from the stored
                    // artist key).
                    if !v.items.is_empty() {
                        let grouping = crate::nav::Grouping::new(&v.items);
                        let canonical = grouping.artist_key(&v.items[0]);
                        if !canonical.is_empty() {
                            self.nav.drill = Some(nav::Drill::Artist(canonical));
                        }
                    }
                }
                if let Some(v) = self.catalog_artist.as_ref() {
                    if let Some(first) = v.notes.first() {
                        self.status = first.clone();
                    }
                }
                self.counts_dirty = true;
                self.rebuild_view();
                self.needs_draw = true;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                if let Some(v) = self.catalog_artist.as_mut() {
                    v.loading = false;
                    v.rx = None;
                    v.notes.push("artist explore failed (worker ended)".to_string());
                }
                self.rebuild_view();
                self.needs_draw = true;
            }
        }
    }

    /// Build a single-song CatalogHit from a resolved catalog MediaItem
    /// (used to add one of the artist-explore rows to the library).
    pub(super) fn catalog_song_hit_from_item(&self, item: &crate::models::MediaItem) -> Option<crate::catalog_search::CatalogHit> {
        match item.source_type {
            crate::models::SourceType::YouTubeMusic => {
                let id = item.yt_video_id.clone().or_else(|| item.id.split(':').nth(1).map(String::from))?;
                Some(crate::catalog_search::CatalogHit {
                    source: crate::models::SourceType::YouTubeMusic,
                    kind: crate::catalog_search::HitKind::Song,
                    id,
                    title: item.title.clone(),
                    artist: Some(item.artist.clone()).filter(|s| !s.is_empty()),
                    album: Some(item.album.clone()).filter(|s| !s.is_empty()),
                    duration_secs: item.duration_secs,
                    artwork_url: item.thumbnail_url.clone(),
                    track_count: None,
                    year: item.year,
                    album_id: None,
                    in_library: false,
                })
            }
            crate::models::SourceType::AppleMusic => {
                let id = item.catalog_id.clone()
                    .or_else(|| item.id.rsplit('|').next().map(String::from))?;
                Some(crate::catalog_search::CatalogHit {
                    source: crate::models::SourceType::AppleMusic,
                    kind: crate::catalog_search::HitKind::Song,
                    id,
                    title: item.title.clone(),
                    artist: Some(item.artist.clone()).filter(|s| !s.is_empty()),
                    album: Some(item.album.clone()).filter(|s| !s.is_empty()),
                    duration_secs: item.duration_secs,
                    artwork_url: None,
                    track_count: None,
                    year: item.year,
                    album_id: None,
                    in_library: false,
                })
            }
            _ => None,
        }
    }

    /// Add the selected catalog view song to the library (same path as the
    /// search overlay's add-to-library).
    pub(super) fn add_catalog_row_to_library(&mut self, item_idx: usize) {
        let Some(item) = self.view_items().get(item_idx).cloned() else { return };
        let Some(hit) = self.catalog_song_hit_from_item(&item) else {
            self.status = "cannot identify this track for the catalog".to_string();
            return;
        };
        let (yt_ids, apple_ids) = self.library_marker_sets();
        match (hit.source.clone(), hit.kind) {
            (SourceType::YouTubeMusic, crate::catalog_search::HitKind::Song) => {
                if yt_ids.contains(&hit.id) {
                    self.status = format!("already in library: {}", hit.title);
                    return;
                }
                let item = crate::catalog_search::ytm_song_hit_item(&hit);
                self.apply_added_items(vec![item], &hit.title, vec![]);
            }
            (SourceType::AppleMusic, crate::catalog_search::HitKind::Song) => {
                if apple_ids.contains(&hit.id) {
                    self.status = format!("already in library: {}", hit.title);
                    return;
                }
                // Write the song into the user's real Apple Music library
                // (the external library) — independent of the local
                // Music.app resolution below.
                self.spawn_library_add(
                    crate::library_add::ExternalLibrary::AppleMusic,
                    crate::library_add::AddKind::Song,
                    hit.id.clone(),
                    hit.title.clone(),
                );
                // Resolve against Music.app's library — the song is only
                // added when it is there (playable).
                let tracks = vec![(hit.title.clone(), hit.artist.clone().unwrap_or_default())];
                self.start_apple_lookup(tracks, AppleLookupKind::Song { hit: hit.clone() });
            }
            _ => {
                self.status = "cannot add this track from the catalog view".to_string();
            }
        }
    }

    /// Add an album to the library from a single-song hit (via the hit
    /// context menu). The album is resolved (song → album) and fetched in
    /// the background.
    pub(super) fn add_album_from_hit(&mut self, hit: &CatalogHit) {
        if hit.kind != HitKind::Song {
            self.add_catalog_hit();
            return;
        }
        if hit.album.as_deref().map(|s| s.trim().is_empty()).unwrap_or(true) {
            self.set_catalog_search_notes(vec!["hit has no album — cannot add the album".to_string()]);
            return;
        }
        self.spawn_album_add(hit.clone());
    }

    /// Navigate the library to the album of the given label. Used when an
    /// album add lands and every track was already in the library: the
    /// library opens the album instead of just skipping.
    fn open_album_in_library(&mut self, label: &str) {
        let key = {
            let g = crate::nav::Grouping::new(&self.items);
            self.items
                .iter()
                .find(|it| g.album_display(it).trim().eq_ignore_ascii_case(label.trim()))
                .map(|it| g.album_key(it))
        };
        let Some(key) = key else { return };
        self.close_catalog_search();
        self.nav.section = nav::Section::Albums;
        self.nav.drill = Some(nav::Drill::Album(key));
        self.nav.song_sort = crate::nav::SongSort::Track;
        self.nav.search.clear();
        self.search_mode = false;
        self.selected = 0;
        self.sidebar_cursor = crate::nav::SidebarCursor::Section(nav::Section::Albums);
        self.rebuild_view();
        self.ensure_selection_visible();
        self.status = format!("album: {label}");
    }

    /// Navigate the library to the hit's artist (renders in the library view;
    /// the hit context menu is closed and the search state is discarded).
    pub(super) fn view_hit_artist(&mut self, hit: &CatalogHit) {
        let artist_name = hit.artist.as_deref().unwrap_or("").trim().to_string();
        // Artist hits carry no separate artist field — the title is the artist.
        let artist_name = if artist_name.is_empty() {
            hit.title.trim().to_string()
        } else {
            artist_name
        };
        if artist_name.is_empty() {
            self.status = "hit has no artist".to_string();
            return;
        }
        let key = artist_name.to_lowercase();
        let grouping = crate::nav::Grouping::new(&self.items);
        let in_library = self.items.iter().any(|it| grouping.artist_key(it) == key);
        if !in_library {
            // Keep the search overlay open and let the note explain why.
            self.set_catalog_search_notes(vec!["artist not in library yet — add some tracks first".to_string()]);
            return;
        }
        // Navigate the library the same way the context menu's artist drill does.
        self.close_catalog_search();
        self.nav.section = nav::Section::Artists;
        self.nav.drill = Some(nav::Drill::Artist(key));
        self.nav.song_sort = crate::nav::SongSort::Track;
        self.nav.search.clear();
        self.search_mode = false;
        self.selected = 0;
        self.sidebar_cursor = crate::nav::SidebarCursor::Section(nav::Section::Artists);
        self.rebuild_view();
        self.ensure_selection_visible();
        self.status = format!("artist: {}", artist_name);
    }
}

/// Mark a hit in-library: exact keys the indexer/add path dedups on.
fn hit_in_library(
    hit: &CatalogHit,
    yt_ids: &std::collections::HashSet<String>,
    apple_ids: &std::collections::HashSet<String>,
) -> bool {
    match (&hit.source, hit.kind) {
        (SourceType::YouTubeMusic, HitKind::Song) => yt_ids.contains(&hit.id),
        (SourceType::AppleMusic, HitKind::Song) => apple_ids.contains(&hit.id),
        _ => false,
    }
}
