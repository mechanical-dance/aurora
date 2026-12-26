//! Queue: an ordered list of tracks with shuffle and repeat semantics.
//!
//! The queue is derived from the *visible* song list when a track is played,
//! so next/prev respects the user's current view (filtered, sorted, drilled).
//!
//! Entries are *occurrences*, not library tracks: each entry is tracked by
//! its position and a unique `occ` token. The app never puts the same track
//! in the queue twice (adds reject, restore/build dedupe), so ids are
//! effectively unique — but occurrence machinery (positions, tokens) is what
//! tracks identity, never the id alone.

use crate::models::MediaItem;
use rand::seq::SliceRandom;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepeatMode {
    Off,
    All,
    One,
}

impl RepeatMode {
    pub fn next(&self) -> RepeatMode {
        match self {
            RepeatMode::Off => RepeatMode::All,
            RepeatMode::All => RepeatMode::One,
            RepeatMode::One => RepeatMode::Off,
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            RepeatMode::Off => "off",
            RepeatMode::All => "all",
            RepeatMode::One => "one",
        }
    }
}

/// Global monotonic source of occurrence tokens. Tokens only ever need to be
/// unique within a queue; they are assigned on queue construction/insertion.
static OCC_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn fresh_occ() -> u64 {
    OCC_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

#[derive(Debug, Clone)]
pub struct Queue {
    pub items: Vec<MediaItem>,
    /// Parallel to `items`: unique occurrence token per entry.
    occs: Vec<u64>,
    pub pos: usize,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    /// The pre-shuffle order (items + occurrence tokens), kept so toggling
    /// shuffle off restores it.
    original_order: Option<(Vec<MediaItem>, Vec<u64>)>,
}

impl Queue {
    /// Build a queue from the visible song items. `start` is the index into
    /// `items` of the currently-playing item.
    pub fn new(items: Vec<MediaItem>, start: usize) -> Self {
        let pos = start.min(items.len().saturating_sub(1));
        let occs = items.iter().map(|_| fresh_occ()).collect();
        Queue {
            items,
            occs,
            pos,
            shuffle: false,
            repeat: RepeatMode::Off,
            original_order: None,
        }
    }

    /// Build a queue from session-saved parts. `original` is the saved
    /// pre-shuffle order (as library ids); entries whose library item no
    /// longer exists are dropped. Fewer duplicate library items than saved
    /// occurrences are never merged — each saved id that survives becomes
    /// one occurrence.
    /// Build a queue from session-saved parts. `original` is the saved
    /// pre-shuffle order (as library ids). Entries whose library item no
    /// longer exists are dropped. Each surviving original id maps to the
    /// first not-yet-claimed live occurrence with that id — deterministic
    /// and occurrence-correct with duplicates (never a deduplicated view).
    pub fn from_parts(
        items: Vec<MediaItem>,
        original: Option<Vec<String>>,
        pos: usize,
        shuffle: bool,
        repeat: RepeatMode,
    ) -> Self {
        let occs: Vec<u64> = items.iter().map(|_| fresh_occ()).collect();
        let original_order = original.and_then(|ids| {
            let mut claimed: Vec<bool> = vec![false; items.len()];
            let mut v = Vec::new();
            let mut tokens = Vec::new();
            for id in ids {
                if let Some(idx) = items.iter().enumerate()
                    .find(|(i, it)| !claimed[*i] && it.id == id)
                    .map(|(i, _)| i)
                {
                    claimed[idx] = true;
                    v.push(items[idx].clone());
                    tokens.push(occs[idx]);
                }
            }
            if v.is_empty() { None } else { Some((v, tokens)) }
        });
        // If shuffle is on, keep the current order as-is but store original.
        let pos = pos.min(items.len().saturating_sub(1));
        Queue { items, occs, pos, shuffle, repeat, original_order }
    }

    pub fn current(&self) -> Option<&MediaItem> {
        self.items.get(self.pos)
    }

    /// Advance to the next entry whose source is not excluded.
    ///
    /// Excluded entries stay in the queue — they are skipped, not removed,
    /// and are re-included in place when the filter changes. With
    /// RepeatMode::One and an included current entry, replays the track.
    /// With RepeatMode::All every position is visited at most once (wrapping);
    /// with RepeatMode::Off only entries after the current one are visited.
    /// Returns the new current item, or None when no entry is included.
    pub fn next_skipping(&mut self, is_excluded: impl Fn(&MediaItem) -> bool) -> Option<&MediaItem> {
        if self.items.is_empty() { return None; }
        if self.repeat == RepeatMode::One {
            if let Some(cur) = self.current() {
                if !is_excluded(cur) {
                    return self.current();  // Replay.
                }
            }
            // The current entry is excluded — fall through and skip it.
        }
        let n = self.items.len();
        let wraps = self.repeat == RepeatMode::All || self.repeat == RepeatMode::One;
        let max_steps = if wraps { n } else { n - self.pos - 1 };
        for k in 1..=max_steps {
            let idx = (self.pos + k) % n;
            if !is_excluded(&self.items[idx]) {
                self.pos = idx;
                return self.current();
            }
        }
        None
    }

    /// Peak at the next entry whose source is not excluded (same semantics
    /// as `next_skipping`, without mutating the queue).
    pub fn peek_next_skipping(&self, is_excluded: impl Fn(&MediaItem) -> bool) -> Option<&MediaItem> {
        if self.items.is_empty() { return None; }
        if self.repeat == RepeatMode::One {
            if let Some(cur) = self.current() {
                if !is_excluded(cur) {
                    return Some(cur);
                }
            }
        }
        let n = self.items.len();
        let wraps = self.repeat == RepeatMode::All || self.repeat == RepeatMode::One;
        let max_steps = if wraps { n } else { n - self.pos - 1 };
        for k in 1..=max_steps {
            let idx = (self.pos + k) % n;
            if !is_excluded(&self.items[idx]) {
                return self.items.get(idx);
            }
        }
        None
    }

    /// Remaining upcoming entries, skipping excluded sources, using the
    /// same wrap semantics as `next_skipping`. Repeat One yields an empty
    /// list (the current track is replayed, so there is no "up next").
    /// Like `upcoming_items_skipping` but stops after `limit` entries —
    /// the Up Next section only shows a few rows.
    pub fn upcoming_refs_skipping_capped(&self, is_excluded: impl Fn(&MediaItem) -> bool, limit: usize) -> Vec<&MediaItem> {
        if self.items.is_empty() { return Vec::new(); }
        if self.repeat == RepeatMode::One { return Vec::new(); }
        if limit == 0 { return Vec::new(); }
        let n = self.items.len();
        let mut out = Vec::with_capacity(limit.min(n));
        if self.repeat == RepeatMode::All {
            for k in 1..n {
                let idx = (self.pos + k) % n;
                if !is_excluded(&self.items[idx]) {
                    out.push(&self.items[idx]);
                    if out.len() >= limit { return out; }
                }
            }
        } else {
            for it in self.items[self.pos + 1..].iter() {
                if !is_excluded(it) {
                    out.push(it);
                    if out.len() >= limit { return out; }
                }
            }
        }
        out
    }

    #[allow(dead_code)] // used by tests
    pub fn upcoming_items_skipping_capped(&self, is_excluded: impl Fn(&MediaItem) -> bool, limit: usize) -> Vec<MediaItem> {
        if self.items.is_empty() { return Vec::new(); }
        if self.repeat == RepeatMode::One { return Vec::new(); }
        if limit == 0 { return Vec::new(); }
        let n = self.items.len();
        let mut out = Vec::with_capacity(limit.min(n));
        if self.repeat == RepeatMode::All {
            for k in 1..n {
                let idx = (self.pos + k) % n;
                if !is_excluded(&self.items[idx]) {
                    out.push(self.items[idx].clone());
                    if out.len() >= limit { return out; }
                }
            }
        } else {
            for it in self.items[self.pos + 1..].iter() {
                if !is_excluded(it) {
                    out.push(it.clone());
                    if out.len() >= limit { return out; }
                }
            }
        }
        out
    }

    /// Back to the previous entry whose source is not excluded (same
    /// wrap semantics as `prev`). Excluded entries are skipped.
    pub fn prev_skipping(&mut self, is_excluded: impl Fn(&MediaItem) -> bool) -> Option<&MediaItem> {
        if self.items.is_empty() { return None; }
        let n = self.items.len();
        let wraps = self.repeat == RepeatMode::All || self.repeat == RepeatMode::One;
        let max_steps = if wraps { n } else { self.pos };
        for k in 1..=max_steps {
            let idx = (self.pos + n - k) % n;
            if !is_excluded(&self.items[idx]) {
                self.pos = idx;
                return self.current();
            }
        }
        None
    }

    /// Toggle shuffle. On: reshuffle the remaining items once (keeping the
    /// current item in place at position 0); history resets. Off: restore
    /// the original order and land on the same occurrence.
    pub fn toggle_shuffle(&mut self) {
        self.shuffle = !self.shuffle;
        if self.shuffle {
            // Remember the original order (with occurrence tokens) so we can
            // restore it exactly.
            self.original_order = Some((self.items.clone(), self.occs.clone()));
            // Keep the current item at position 0, shuffle the rest.
            let current = self.current().cloned();
            let current_occ = self.occs[self.pos];
            let mut others: Vec<(MediaItem, u64)> = self.items.iter()
                .zip(self.occs.iter())
                .enumerate()
                .filter(|(i, _)| *i != self.pos)
                .map(|(_, (it, occ))| (it.clone(), *occ))
                .collect();
            let mut rng = rand::rng();
            others.shuffle(&mut rng);
            let mut new_items = Vec::new();
            let mut new_occs = Vec::new();
            if let Some(cur) = current {
                new_items.push(cur);
                new_occs.push(current_occ);
            }
            for (it, occ) in others {
                new_items.push(it);
                new_occs.push(occ);
            }
            self.items = new_items;
            self.occs = new_occs;
            self.pos = 0;
        } else {
            // Restore the pre-shuffle order; land on the same occurrence.
            let current_occ = self.occs[self.pos];
            if let Some((orig_items, orig_occs)) = self.original_order.take() {
                let pos = orig_occs.iter().position(|o| *o == current_occ).unwrap_or(0);
                self.items = orig_items;
                self.occs = orig_occs;
                self.pos = pos;
            } else {
                // No original order recorded (should not happen after a
                // successful toggle) — keep the current list.
                let _ = current_occ;
            }
        }
    }

    pub fn original_ids(&self) -> Option<Vec<String>> {
        self.original_order.as_ref().map(|(items, _)| items.iter().map(|i| i.id.clone()).collect())
    }

    /// Cycle repeat mode off -> all -> one -> off.
    /// Number of non-current entries remaining after the playing position.
    /// `0` when nothing follows (or the queue is empty).
    pub fn remaining_from_pos(&self) -> usize {
        self.items.len().saturating_sub(self.pos + 1)
    }

    /// Append several freshly-fetched songs (N3 radio extension). Returns the
    /// number actually appended. The playing position never moves; shuffle /
    /// repeat semantics stay untouched.
    pub fn extend(&mut self, items: Vec<MediaItem>) -> usize {
        let n = items.len();
        for it in items { self.append(it); }
        n
    }

    /// Append an item to the end of the queue. In shuffle mode the item is
    /// also appended to the original order so restoring the order keeps it.
    pub fn append(&mut self, item: MediaItem) {
        self.items.push(item.clone());
        self.occs.push(fresh_occ());
        if let Some((orig_items, orig_occs)) = self.original_order.as_mut() {
            orig_items.push(item);
            orig_occs.push(fresh_occ());
        }
    }

    /// Insert an item right after the playing position. The original order
    /// (when shuffled) is updated to keep it consistent.
    pub fn insert_next(&mut self, item: MediaItem) {
        let insert_pos = (self.pos + 1).min(self.items.len());
        let current_occ = self.occs.get(self.pos).copied();
        self.items.insert(insert_pos, item.clone());
        self.occs.insert(insert_pos, fresh_occ());
        if let Some((orig_items, orig_occs)) = self.original_order.as_mut() {
            if let Some(occ) = current_occ {
                if let Some(idx) = orig_occs.iter().position(|o| *o == occ) {
                    orig_items.insert(idx + 1, item.clone());
                    orig_occs.insert(idx + 1, fresh_occ());
                    return;
                }
            }
            orig_items.push(item.clone());
            orig_occs.push(fresh_occ());
        }
    }

    /// Remove the row at `idx`. Fixes the playing position when a row before
    /// it is removed. Returns the removed item.
    pub fn remove_at(&mut self, idx: usize) -> Option<MediaItem> {
        if idx >= self.items.len() { return None; }
        let removed = self.items.remove(idx);
        let removed_occ = self.occs.remove(idx);
        if let Some((orig_items, orig_occs)) = self.original_order.as_mut() {
            if let Some(i) = orig_occs.iter().position(|o| *o == removed_occ) {
                orig_items.remove(i);
                orig_occs.remove(i);
            }
        }
        if idx < self.pos {
            self.pos -= 1;
        } else if idx == self.pos {
            self.pos = self.pos.min(self.items.len().saturating_sub(1));
        }
        Some(removed)
    }

    /// Move the item at `i` to `j` (one step). Keeps the playing position
    /// pointing at the playing occurrence.
    pub fn move_item(&mut self, i: usize, j: usize) {
        if i >= self.items.len() || j >= self.items.len() || i == j { return; }
        let occ_i = self.occs[i];
        let occ_j = self.occs[j];
        if let Some((orig_items, orig_occs)) = self.original_order.as_mut() {
            // The items that moved are found by occurrence token, never by
            // id — duplicates are preserved.
            let ai = orig_occs.iter().position(|o| *o == occ_i);
            let bi = orig_occs.iter().position(|o| *o == occ_j);
            if let (Some(a), Some(b)) = (ai, bi) {
                orig_items.swap(a, b);
                orig_occs.swap(a, b);
            }
        }
        self.items.swap(i, j);
        self.occs.swap(i, j);
        if self.pos == i { self.pos = j; }
        else if self.pos == j { self.pos = i; }
    }

    pub fn cycle_repeat(&mut self) {
        self.repeat = self.repeat.next();
    }

    /// Compact label like "3/12 · shuffle"
    pub fn label(&self) -> String {
        let cur = self.pos + 1;
        let total = self.items.len();
        let mut parts = vec![format!("{}/{}", cur, total)];
        if self.shuffle { parts.push("shuf".to_string()); }
        if self.repeat != RepeatMode::Off { parts.push(format!("loop:{}", self.repeat.label())); }
        parts.join(" · ")
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    fn item(title: &str) -> MediaItem {
        MediaItem {
            id: title.to_string(),
            title: title.to_string(),
            artist: "a".to_string(),
            album: "b".to_string(),
            duration_secs: 60,
            source_type: crate::models::SourceType::Local,
            file_path: None,
            art_path: None,
            music_id: None,
            catalog_id: None,
            disc_no: None,
            track_no: None,
            album_artist: None,
        yt_video_id: None,
        thumbnail_url: None,
        ytm_playback_url: None,
        link_id: None,
        year: None,
        group_sources: Vec::new(),
        }
    }

    fn queue3() -> Queue {
        Queue::new(vec![item("one"), item("two"), item("three")], 0)
    }

    #[test]
    fn remaining_and_extend_count_and_grow() {
        let mut q = queue3();
        assert_eq!(q.remaining_from_pos(), 2);
        let before = q.remaining_from_pos();
        let added = q.extend(vec![item("four"), item("five")]);
        assert_eq!(added, 2);
        assert_eq!(q.items.len(), 5);
        assert_eq!(q.remaining_from_pos(), before + 2);
        assert_eq!(q.items.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(),
                   vec!["one", "two", "three", "four", "five"]);
    }

    #[test]
    fn next_advances_and_stops_at_end() {
        let mut q = queue3();
        assert_eq!(q.next_skipping(|_| false).map(|i| i.title.as_str()), Some("two"));
        assert_eq!(q.next_skipping(|_| false).map(|i| i.title.as_str()), Some("three"));
        assert_eq!(q.next_skipping(|_| false).map(|i| i.title.as_str()), None);
    }

    #[test]
    fn repeat_all_wraps() {
        let mut q = queue3();
        q.repeat = RepeatMode::All;
        assert_eq!(q.next_skipping(|_| false).map(|i| i.title.as_str()), Some("two"));
        assert_eq!(q.next_skipping(|_| false).map(|i| i.title.as_str()), Some("three"));
        assert_eq!(q.next_skipping(|_| false).map(|i| i.title.as_str()), Some("one"));
    }

    #[test]
    fn repeat_one_replays() {
        let mut q = queue3();
        q.repeat = RepeatMode::One;
        assert_eq!(q.next_skipping(|_| false).map(|i| i.title.as_str()), Some("one"));
        assert_eq!(q.next_skipping(|_| false).map(|i| i.title.as_str()), Some("one"));
    }

    #[test]
    fn prev_goes_back_and_stops() {
        let mut q = queue3();
        q.pos = 1;
        assert_eq!(q.prev_skipping(|_| false).map(|i| i.title.as_str()), Some("one"));
        assert_eq!(q.prev_skipping(|_| false).map(|i| i.title.as_str()), None);
    }

    #[test]
    fn shuffle_toggles_position() {
        let mut q = queue3();
        q.toggle_shuffle();
        assert!(q.shuffle);
        assert_eq!(q.current().map(|i| i.title.as_str()), Some("one"));
        assert_eq!(q.items.len(), 3);
    }

    #[test]
    fn shuffle_off_restores_order() {
        let mut q = queue3();
        q.toggle_shuffle();
        // record current item id before toggling off
        let id = q.current().map(|i| i.id.clone());
        q.toggle_shuffle();
        assert!(!q.shuffle);
        assert_eq!(q.current().map(|i| i.id.clone()), id);
    }

    #[test]
    fn shuffle_walks_positions_like_normal_mode() {
        let mut q = queue3();
        q.toggle_shuffle();
        assert!(q.shuffle);
        assert_eq!(q.current().map(|i| i.title.as_str()), Some("one"));
        // 3 items; walk to positions 1 and 2, then wrap (repeat Off -> None)
        let (t1, t2) = (q.items[1].title.clone(), q.items[2].title.clone());
        assert_eq!(q.next_skipping(|_| false).map(|i| i.title.clone()), Some(t1));
        assert_eq!(q.next_skipping(|_| false).map(|i| i.title.clone()), Some(t2));
        assert_eq!(q.next_skipping(|_| false).map(|i| i.title.as_str()), None);
    }

    #[test]
    fn append_keeps_original_order_in_shuffle() {
        let mut q = queue3();
        q.toggle_shuffle();
        let extra = crate::models::MediaItem {
            id: "z".to_string(), title: "zed".to_string(), artist: "x".to_string(),
            album: "y".to_string(), duration_secs: 1, source_type: crate::models::SourceType::Local,
            file_path: None, art_path: None, music_id: None, catalog_id: None, disc_no: None, track_no: None, album_artist: None,
        yt_video_id: None,
        thumbnail_url: None,
        ytm_playback_url: None,
        link_id: None,
        year: None,
        group_sources: Vec::new(),
        };
        q.append(extra.clone());
        assert_eq!(q.items.len(), 4);
        assert_eq!(q.original_ids().unwrap().len(), 4);
        assert!(q.original_ids().unwrap().contains(&"z".to_string()));
    }

    #[test]
    fn insert_next_inserts_after_pos() {
        let mut q = queue3();
        let extra = crate::models::MediaItem {
            id: "z".to_string(), title: "zed".to_string(), artist: "x".to_string(),
            album: "y".to_string(), duration_secs: 1, source_type: crate::models::SourceType::Local,
            file_path: None, art_path: None, music_id: None, catalog_id: None, disc_no: None, track_no: None, album_artist: None,
        yt_video_id: None,
        thumbnail_url: None,
        ytm_playback_url: None,
        year: None,
        link_id: None,
        group_sources: Vec::new(),
        };
        let before = q.pos;
        q.insert_next(extra.clone());
        assert_eq!(q.items.len(), 4);
        assert_eq!(q.items[before + 1].id, "z");
        assert_eq!(q.current().unwrap().id, "one");
    }

    #[test]
    fn remove_at_fixes_pos() {
        let mut q = queue3(); // pos=0, items one/two/three
        // remove row 0 (before pos? no, pos=0 == idx). use a dedicated case:
        // move pos to 2 first by advancing twice
        let _ = q.next_skipping(|_| false).unwrap();
        let _ = q.next_skipping(|_| false).unwrap();
        assert_eq!(q.pos, 2);
        let removed = q.remove_at(0).unwrap(); // before pos
        assert_eq!(removed.title, "one");
        assert_eq!(q.pos, 1); // shifted down
        assert_eq!(q.items.len(), 2);
    }

    #[test]
    fn move_item_keeps_pos_on_playing_item() {
        let mut q = queue3(); // pos=0 (one)
        q.move_item(0, 1);
        assert_eq!(q.items[1].id, "one");
        assert_eq!(q.pos, 1);
        assert_eq!(q.current().unwrap().id, "one");
    }

    #[test]
    fn shuffle_prev_steps_back() {
        let mut q = queue3();
        q.toggle_shuffle();
        let (t1, t0) = (q.items[1].title.clone(), q.items[0].title.clone());
        assert_eq!(q.next_skipping(|_| false).map(|i| i.title.clone()), Some(t1));
        assert_eq!(q.prev_skipping(|_| false).map(|i| i.title.clone()), Some(t0));
    }

    fn dup_item(t: &str) -> MediaItem {
        MediaItem {
            id: "dup".to_string(),
            title: t.to_string(),
            artist: "a".to_string(),
            album: "b".to_string(),
            duration_secs: 60,
            source_type: crate::models::SourceType::Local,
            file_path: None,
            art_path: None,
            music_id: None,
            catalog_id: None,
            disc_no: None,
            track_no: None,
            album_artist: None,
        yt_video_id: None,
        thumbnail_url: None,
        ytm_playback_url: None,
        link_id: None,
        year: None,
        group_sources: Vec::new(),
        }
    }

    /// [A, B, A, C] — the two A occurrences share the same library id.
    fn dup_queue() -> Queue {
        let a1 = dup_item("A (first)");
        let a2 = dup_item("A (second)");
        let b = item("B");
        let c = item("C");
        Queue::new(vec![a1, b, a2, c], 0)
    }

    #[test]
    fn duplicate_occurrences_position_is_not_id_resolved() {
        let mut q = dup_queue();
        q.pos = 2; // second A
        assert_eq!(q.current().unwrap().title, "A (second)");
        assert_eq!(q.next_skipping(|_| false).unwrap().title, "C");
        assert_eq!(q.pos, 3);
    }

    #[test]
    fn duplicate_occurrences_shuffle_off_restores_same_occurrence() {
        let mut q = dup_queue();
        q.pos = 2; // second A
        q.toggle_shuffle();
        // The current occurrence is always at pos 0 in shuffled order.
        assert_eq!(q.current().unwrap().title, "A (second)");
        q.toggle_shuffle();
        assert!(!q.shuffle);
        // Restored: the same occurrence lands at its pre-shuffle position.
        assert_eq!(q.pos, 2);
        assert_eq!(q.current().unwrap().title, "A (second)");
    }

    #[test]
    fn duplicate_occurrences_removal_after_middle_keeps_occurrence() {
        let mut q = dup_queue();
        q.pos = 2; // second A
        let _ = q.remove_at(1); // remove B (before the second A)
        assert_eq!(q.pos, 1); // second A shifted down
        assert_eq!(q.current().unwrap().title, "A (second)");
        assert_eq!(q.peek_next_skipping(|_| false).unwrap().title, "C");
    }

    #[test]
    fn duplicate_occurrences_move_preserves_current() {
        let mut q = dup_queue();
        q.pos = 2; // second A
        q.move_item(2, 1); // move the second A up one
        assert_eq!(q.pos, 1);
        assert_eq!(q.current().unwrap().title, "A (second)");
    }

    #[test]
    fn duplicate_occurrences_remove_none_of_the_other_a() {
        let mut q = dup_queue();
        q.pos = 2; // second A
        let removed = q.remove_at(2).unwrap(); // remove the second A itself
        assert_eq!(removed.title, "A (second)");
        let ids: Vec<&str> = q.items.iter().map(|i| i.title.as_str()).collect();
        assert_eq!(ids, vec!["A (first)", "B", "C"]);
    }

    #[test]
    fn duplicate_occurrences_upcoming_skips_current_by_position() {
        let mut q = dup_queue();
        q.pos = 2; // second A
        let upcoming: Vec<String> = q.upcoming_items_skipping_capped(|_| false, 100).iter().map(|i| i.title.clone()).collect();
        assert_eq!(upcoming, vec!["C".to_string()]);
    }

    #[test]
    fn hist_prev_walks_back() {
        let mut q = queue3();
        // non-shuffle: play one->two->three
        assert_eq!(q.next_skipping(|_| false).map(|i| i.title.as_str()), Some("two"));
        assert_eq!(q.next_skipping(|_| false).map(|i| i.title.as_str()), Some("three"));
        assert_eq!(q.prev_skipping(|_| false).map(|i| i.title.as_str()), Some("two"));
        assert_eq!(q.prev_skipping(|_| false).map(|i| i.title.as_str()), Some("one"));
        assert_eq!(q.prev_skipping(|_| false).map(|i| i.title.as_str()), None);
    }
}
