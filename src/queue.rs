//! Queue: an ordered list of tracks with shuffle and repeat semantics.
//!
//! The queue is derived from the *visible* song list when a track is played,
//! so next/prev respects the user's current view (filtered, sorted, drilled).

use crate::models::MediaItem;
use rand::seq::SliceRandom;
use rand::RngExt;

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
    /// Indices played in this session, in order; current item is the last entry.
    pub history: Vec<usize>,
    /// The pre-shuffle order, kept so toggling shuffle off restores it.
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
            history: vec![pos],
            original_order: None,
        }
    }

    pub fn current(&self) -> Option<&MediaItem> {
        self.items.get(self.pos)
    }

    /// Advance to the next track. Returns the new current item (or None when
    /// the queue is exhausted with repeat=Off).
    pub fn next(&mut self) -> Option<&MediaItem> {
        if self.items.is_empty() { return None; }
        if self.repeat == RepeatMode::One {
            // Replay the same track.
            return self.current();
        }
        let next_pos = if self.shuffle {
            let mut rng = rand::rng();
            let candidates: Vec<usize> = (0..self.items.len())
                .filter(|p| !self.history.contains(p))
                .collect();
            if candidates.is_empty() {
                // Everyone already played this session. Wrap only under repeat::All.
                if self.repeat == RepeatMode::All {
                    self.history.clear();
                    0
                } else {
                    return None;
                }
            } else {
                let pick = rng.random_range(0..candidates.len());
                candidates[pick]
            }
        } else {
            if self.pos + 1 >= self.items.len() {
                if self.repeat == RepeatMode::All {
                    self.history.clear();
                    0
                } else {
                    return None;
                }
            } else {
                self.pos + 1
            }
        };
        self.pos = next_pos;
        self.history.push(next_pos);
        self.current()
    }

    /// Back to the previous track. Returns the new current item (or None
    /// when at the start of history with repeat=Off).
    pub fn prev(&mut self) -> Option<&MediaItem> {
        if self.items.is_empty() { return None; }
        if self.shuffle {
            // Walk play history backwards.
            if self.history.len() > 1 {
                self.history.pop(); // drop current
                self.pos = *self.history.last().unwrap();
                return self.current();
            }
            return None;
        }
        // Non-shuffle: walk positions back, wrapping under repeat::All.
        if self.pos > 0 { self.pos -= 1; }
        else if self.repeat == RepeatMode::All { self.pos = self.items.len() - 1; }
        else { return None; }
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
            self.history = vec![0];
        } else {
            // Restore the pre-shuffle order; land on the current item.
            let current_id = self.current().map(|i| i.id.clone());
            if let Some(orig) = self.original_order.take() {
                self.items = orig;
            }
            self.pos = current_id
                .and_then(|id| self.items.iter().position(|it| it.id == id))
                .unwrap_or(0);
            self.history = vec![self.pos];
        }
    }

    /// Cycle repeat mode off -> all -> one -> off.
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
        q.history = vec![0, 1];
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
    fn shuffle_next_stops_when_exhausted() {
        let mut q = queue3();
        q.toggle_shuffle();
        // keep advancing; must terminate without wrapping to 0 after all played
        let mut seen = std::collections::HashSet::new();
        seen.insert(q.current().map(|i| i.title.clone()).unwrap());
        loop {
            match q.next() {
                Some(it) => {
                    if seen.contains(&it.title) { panic!("repeated track: {}", it.title); }
                    seen.insert(it.title.clone());
                }
                None => break,
            }
            if seen.len() > 10 { panic!("never terminated"); }
        }
        assert_eq!(seen.len(), 3);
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
