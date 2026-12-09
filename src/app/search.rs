//! Catalog search overlay: background search spawn, key handling and the
//! add-to-library path.
//!
//! The overlay is driven by the palette `search` command; results are
//! returned by `catalog_search::spawn_search`. Song hits add immediately;
//! album hits spawn a background fetch and are upserted when it lands.
use super::*;
use crate::catalog_search::{CatalogHit, HitKind};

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
        if at.elapsed() < std::time::Duration::from_millis(350) {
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
            self.ytm_auth.clone(),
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
            Ok(crate::catalog_search::CatalogAddMsg::Items { label, items, notes }) => {
                self.catalog_add_rx = None;
                self.apply_added_items(items, &label, notes);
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
    /// the status line.
    pub(super) fn apply_added_items(&mut self, items: Vec<MediaItem>, label: &str, notes: Vec<String>) {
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
            return;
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
                let item = crate::catalog_search::apple_song_item(&hit, &hit.id, &hit.title);
                let notes = vec!["added (catalog only — not in Music.app)".to_string()];
                self.apply_added_items(vec![item], &hit.title, notes);
            }
            (SourceType::YouTubeMusic, HitKind::Album) => {
                self.spawn_album_add(hit);
            }
            (SourceType::AppleMusic, HitKind::Album) => {
                self.spawn_album_add(hit);
            }
            _ => {
                self.set_catalog_search_notes(vec!["artist hits can't be added — use song or album hits".to_string()]);
            }
        }
    }

    /// Spawn a background album-add fetch.
    pub(super) fn spawn_album_add(&mut self, hit: CatalogHit) {
        if self.catalog_add_rx.is_some() {
            self.set_catalog_search_notes(vec!["another album add is already in flight".to_string()]);
            return;
        }
        let label = hit.title.clone();
        self.catalog_add_rx = Some(crate::catalog_search::spawn_album_add(
            hit,
            self.ytm_auth.clone(),
            self.db.get_meta("amp_token"),
        ));
        self.set_catalog_search_notes(vec![format!("fetching album tracks: {label}")]);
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
        match key.code {
            crossterm::event::KeyCode::Enter => {
                if key.modifiers.intersects(crossterm::event::KeyModifiers::SHIFT) {
                    // Shift+Enter opens the hit context menu.
                    self.open_hit_menu(query, hits, selected, searching, notes, filter);
                    return;
                }
                self.set_catalog_search(query, hits, selected, searching, notes, filter);
                self.add_catalog_hit();
                return;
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
        let mut entries: Vec<crate::overlay::HitMenuEntry> = vec![
            crate::overlay::HitMenuEntry::AddToLibrary,
        ];
        let artist = hit.artist.as_deref().unwrap_or("");
        if !artist.trim().is_empty() {
            entries.push(crate::overlay::HitMenuEntry::ViewArtist);
        }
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
            crossterm::event::KeyCode::Esc => { self.close_hit_menu(); return; }
            crossterm::event::KeyCode::Enter => {
                let entry = entries.get(menu_selected).cloned();
                self.close_hit_menu();
                match entry {
                    Some(crate::overlay::HitMenuEntry::AddToLibrary) => self.add_catalog_hit(),
                    Some(crate::overlay::HitMenuEntry::ViewArtist) => self.view_hit_artist(&hit),
                    None => {}
                }
                return;
            }
            _ => {}
        }
    }

    /// Navigate the library to the hit's artist (renders in the library view;
    /// the hit context menu is closed and the search state is discarded).
    pub(super) fn view_hit_artist(&mut self, hit: &CatalogHit) {
        let artist_name = hit.artist.as_deref().unwrap_or("").trim().to_string();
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
