//! Queue: an ordered list of tracks with shuffle and repeat semantics.
//!
//! The queue is derived from the *visible* song list when a track is played,
//! so next/prev respects the user's current view (filtered, sorted, drilled).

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

#[derive(Debug, Clone)]
pub struct Queue {
    pub items: Vec<MediaItem>,
    pub pos: usize,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    /// The pre-shuffle order, kept so toggling shuffle off restores it.
    /// Items in `original_order` are the same MediaItems as in `items`.
    original_order: Option<Vec<MediaItem>>,
}

impl Queue {
    /// Build a queue from the visible song items. `start` is the index into
    /// `items` of the currently-playing item.
    pub fn new(items: Vec<MediaItem>, start: usize) -> Self {
        let pos = start.min(items.len().saturating_sub(1));
        Queue {
            items,
            pos,
            shuffle: false,
            repeat: RepeatMode::Off,
            original_order: None,
        }
    }

    pub fn current(&self) -> Option<&MediaItem> {
        self.items.get(self.pos)
    }

    /// Peek at the next track without mutating the queue (same repeat/shuffle
    /// logic as `next`). Returns None when the queue is exhausted with
    /// repeat=Off.
    pub fn peek_next(&self) -> Option<&MediaItem> {
        if self.items.is_empty() { return None; }
        if self.repeat == RepeatMode::One {
            // Replay the same track.
            return self.current();
        }
        if self.pos + 1 >= self.items.len() {
            if self.repeat == RepeatMode::All {
                return self.items.first();
            } else {
                return None;
            }
        } else {
            return self.items.get(self.pos + 1);
        }
    }

    /// Advance to the next track. Returns the new current item (or None when
    /// the queue is exhausted with repeat=Off).
    pub fn next(&mut self) -> Option<&MediaItem> {
        if self.items.is_empty() { return None; }
        if self.repeat == RepeatMode::One {
            // Replay the same track.
            return self.current();
        }
        if self.pos + 1 >= self.items.len() {
            if self.repeat == RepeatMode::All {
                self.pos = 0;
            } else {
                return None;
            }
        } else {
            self.pos += 1;
        }
        self.current()
    }

    /// Back to the previous track. Returns the new current item (or None
    /// when at the start of history with repeat=Off).
    pub fn prev(&mut self) -> Option<&MediaItem> {
        if self.items.is_empty() { return None; }
        if self.pos > 0 { self.pos -= 1; }
        else if self.repeat == RepeatMode::All {
            self.pos = self.items.len() - 1;
        } else {
            return None;
        }
        self.current()
    }

    /// Toggle shuffle. On: reshuffle the remaining items once (keeping the
    /// current item in place at position 0); history resets. Off: restore
    /// the original order and find the current item's new position.
    pub fn toggle_shuffle(&mut self) {
        self.shuffle = !self.shuffle;
        if self.shuffle {
            // Remember the original order so we can restore it.
            self.original_order = Some(self.items.clone());
            // Keep the current item at position 0, shuffle the rest.
            let current = self.current().cloned();
            let mut others: Vec<MediaItem> = self.items.iter()
                .enumerate()
                .filter(|(i, _)| *i != self.pos)
                .map(|(_, it)| it.clone())
                .collect();
            let mut rng = rand::rng();
            others.shuffle(&mut rng);
            let mut new_items = Vec::new();
            if let Some(cur) = current { new_items.push(cur); }
            new_items.extend(others);
            self.items = new_items;
            self.pos = 0;
        } else {
            // Restore the pre-shuffle order; land on the current item.
            let current_id = self.current().map(|i| i.id.clone());
            if let Some(orig) = self.original_order.take() {
                self.items = orig;
            }
            self.pos = current_id
                .and_then(|id| self.items.iter().position(|it| it.id == id))
                .unwrap_or(0);
        }
    }

    pub fn original_ids(&self) -> Option<Vec<String>> {
        self.original_order.as_ref().map(|v| v.iter().map(|i| i.id.clone()).collect())
    }

    /// Rebuild a queue from session-saved parts.
    pub fn from_parts(
        items: Vec<MediaItem>,
        original: Option<Vec<String>>,
        pos: usize,
        shuffle: bool,
        repeat: RepeatMode,
    ) -> Self {
        let original_order = original.and_then(|ids| {
            let mut v = Vec::new();
            for id in ids {
                if let Some(it) = items.iter().find(|i| i.id == id) {
                    v.push(it.clone());
                }
            }
            if v.is_empty() { None } else { Some(v) }
        });
        // If shuffle is on, keep the current order as-is but store original.
        let pos = pos.min(items.len().saturating_sub(1));
        Queue { items, pos, shuffle, repeat, original_order }
    }

    /// Cycle repeat mode off -> all -> one -> off.
    /// Append an item to the end of the queue. In shuffle mode the item is
    /// also appended to the original order so restoring the order keeps it.
    pub fn append(&mut self, item: MediaItem) {
        self.items.push(item.clone());
        if let Some(orig) = self.original_order.as_mut() {
            orig.push(item);
        }
    }

    /// Insert an item right after the playing position. The original order
    /// (when shuffled) is updated to keep it consistent.
    pub fn insert_next(&mut self, item: MediaItem) {
        let insert_pos = (self.pos + 1).min(self.items.len());
        let current_id = self.current().map(|i| i.id.clone());
        self.items.insert(insert_pos, item.clone());
        if let Some(orig) = self.original_order.as_mut() {
            if let Some(cur_id) = current_id {
                if let Some(idx) = orig.iter().position(|i| i.id == cur_id) {
                    orig.insert(idx + 1, item.clone());
                    return;
                }
            }
            orig.push(item.clone());
        }
    }

    /// Remove the row at `idx`. Fixes the playing position when a row before
    /// it is removed. Returns the removed item.
    pub fn remove_at(&mut self, idx: usize) -> Option<MediaItem> {
        if idx >= self.items.len() { return None; }
        let removed = self.items.remove(idx);
        if let Some(orig) = self.original_order.as_mut() {
            if let Some(i) = orig.iter().position(|i| i.id == removed.id) {
                orig.remove(i);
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
    /// pointing at the playing item.
    pub fn move_item(&mut self, i: usize, j: usize) {
        if i >= self.items.len() || j >= self.items.len() || i == j { return; }
        let id_a = self.items[i].id.clone();
        let id_b = self.items[j].id.clone();
        self.items.swap(i, j);
        if let Some(orig) = self.original_order.as_mut() {
            let ai = orig.iter().position(|it| it.id == id_a);
            let bi = orig.iter().position(|it| it.id == id_b);
            if let (Some(a), Some(b)) = (ai, bi) {
                orig.swap(a, b);
            }
        }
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
        }
    }

    fn queue3() -> Queue {
        Queue::new(vec![item("one"), item("two"), item("three")], 0)
    }

    #[test]
    fn next_advances_and_stops_at_end() {
        let mut q = queue3();
        assert_eq!(q.next().map(|i| i.title.as_str()), Some("two"));
        assert_eq!(q.next().map(|i| i.title.as_str()), Some("three"));
        assert_eq!(q.next().map(|i| i.title.as_str()), None);
    }

    #[test]
    fn repeat_all_wraps() {
        let mut q = queue3();
        q.repeat = RepeatMode::All;
        assert_eq!(q.next().map(|i| i.title.as_str()), Some("two"));
        assert_eq!(q.next().map(|i| i.title.as_str()), Some("three"));
        assert_eq!(q.next().map(|i| i.title.as_str()), Some("one"));
    }

    #[test]
    fn repeat_one_replays() {
        let mut q = queue3();
        q.repeat = RepeatMode::One;
        assert_eq!(q.next().map(|i| i.title.as_str()), Some("one"));
        assert_eq!(q.next().map(|i| i.title.as_str()), Some("one"));
    }

    #[test]
    fn prev_goes_back_and_stops() {
        let mut q = queue3();
        q.pos = 1;
        assert_eq!(q.prev().map(|i| i.title.as_str()), Some("one"));
        assert_eq!(q.prev().map(|i| i.title.as_str()), None);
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
        assert_eq!(q.next().map(|i| i.title.clone()), Some(t1));
        assert_eq!(q.next().map(|i| i.title.clone()), Some(t2));
        assert_eq!(q.next().map(|i| i.title.as_str()), None);
    }

    #[test]
    fn append_keeps_original_order_in_shuffle() {
        let mut q = queue3();
        q.toggle_shuffle();
        let extra = crate::models::MediaItem {
            id: "z".to_string(), title: "zed".to_string(), artist: "x".to_string(),
            album: "y".to_string(), duration_secs: 1, source_type: crate::models::SourceType::Local,
            file_path: None, art_path: None, music_id: None, catalog_id: None,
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
            file_path: None, art_path: None, music_id: None, catalog_id: None,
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
        let _ = q.next().unwrap();
        let _ = q.next().unwrap();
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
        assert_eq!(q.next().map(|i| i.title.clone()), Some(t1));
        assert_eq!(q.prev().map(|i| i.title.clone()), Some(t0));
    }

    #[test]
    fn hist_prev_walks_back() {
        let mut q = queue3();
        // non-shuffle: play one->two->three
        assert_eq!(q.next().map(|i| i.title.as_str()), Some("two"));
        assert_eq!(q.next().map(|i| i.title.as_str()), Some("three"));
        assert_eq!(q.prev().map(|i| i.title.as_str()), Some("two"));
        assert_eq!(q.prev().map(|i| i.title.as_str()), Some("one"));
        assert_eq!(q.prev().map(|i| i.title.as_str()), None);
    }
}
