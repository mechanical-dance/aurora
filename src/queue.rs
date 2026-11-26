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
}

impl Queue {
    /// Build a queue from the visible song items. `start` is the index into
    /// `items` of the currently-playing item.
    pub fn new(items: Vec<MediaItem>, start: usize) -> Self {
        let pos = start.min(items.len().saturating_sub(1));
        Queue { items, pos, shuffle: false, repeat: RepeatMode::Off }
    }

    pub fn current(&self) -> Option<&MediaItem> {
        self.items.get(self.pos)
    }

    pub fn len(&self) -> usize { self.items.len() }

    /// Advance to the next track. Returns the new current item (or None when
    /// the queue is exhausted with repeat=Off).
    pub fn next(&mut self) -> Option<&MediaItem> {
        if self.items.is_empty() { return None; }
        if self.repeat == RepeatMode::One {
            // Replay the same track.
            return self.current();
        }
        let next_pos = if self.shuffle {
            self.random_pos(self.pos)
        } else {
            self.pos + 1
        };
        if next_pos >= self.items.len() {
            if self.repeat == RepeatMode::All {
                self.pos = 0;
            } else {
                return None;
            }
        } else {
            self.pos = next_pos;
        }
        self.current()
    }

    /// Back to the previous track. Returns the new current item (or None
    /// when at the start with repeat=Off).
    pub fn prev(&mut self) -> Option<&MediaItem> {
        if self.items.is_empty() { return None; }
        if self.repeat == RepeatMode::All {
            self.pos = if self.pos == 0 { self.items.len() - 1 } else { self.pos - 1 };
        } else if self.pos > 0 {
            self.pos -= 1;
        } else {
            return None;
        }
        self.current()
    }

    pub fn toggle_shuffle(&mut self) {
        self.shuffle = !self.shuffle;
        // Fisher-Yates on remaining items keeping current in place
        if self.shuffle && self.items.len() > 1 {
            let mut rng = rand::rng();
            let mut others: Vec<MediaItem> = self.items.iter()
                .enumerate()
                .filter(|(i, _)| *i != self.pos)
                .map(|(_, it)| it.clone())
                .collect();
            others.shuffle(&mut rng);
            let current = self.items[self.pos].clone();
            let mut new_items = vec![current.clone()];
            new_items.extend(others);
            self.pos = 0;
            self.items = new_items;
        }
    }

    pub fn cycle_repeat(&mut self) {
        self.repeat = self.repeat.next();
    }

    fn random_pos(&mut self, current: usize) -> usize {
        if self.items.len() <= 1 { return current; }
        let mut rng = rand::rng();
        loop {
            let p = rng.random_range(0..self.items.len());
            if p != current { return p; }
        }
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
        assert_eq!(q.prev().map(|i| i.title.as_str()), Some("one"));
        assert_eq!(q.prev().map(|i| i.title.as_str()), None);
    }

    #[test]
    fn shuffle_toggles_position() {
        let mut q = queue3();
        q.toggle_shuffle();
        assert!(q.shuffle);
        // current item preserved
        assert_eq!(q.current().map(|i| i.title.as_str()), Some("one"));
        assert_eq!(q.len(), 3);
    }
}
