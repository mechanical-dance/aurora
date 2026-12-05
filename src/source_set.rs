//! Library source filter — a persisted bitset over the library sources.
//!
//! Controls which items the library views read (songs, artists, albums,
//! their counts, search, jump-to-letter and builds derived from the visible
//! song list). Persisted in the session. It never touches the queue: a
//! queued track stays queued, even when its source is excluded.
//!
//! An excluded source's playlists are hidden from the playlist list; a
//! local playlist (which may hold tracks from any source) always keeps all
//! its contents. A fully-disabled filter shows an empty list with a hint.

use serde::{Deserialize, Serialize};

/// Identifies a library source, in its canonical string form too.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SourceId {
    Apple,
    Local,
    YouTubeMusic,
}

impl SourceId {
    /// All source ids, in sidebar order.
    pub const ALL: [SourceId; 3] = [SourceId::Apple, SourceId::Local, SourceId::YouTubeMusic];

    pub fn label(self) -> &'static str {
        match self {
            SourceId::Apple => "apple music",
            SourceId::Local => "local",
            SourceId::YouTubeMusic => "youtube music",
        }
    }

    /// Parse the canonical `source_type` string ("apple_music", "local",
    /// "youtube_music").
    pub fn from_source_type(s: &str) -> Option<SourceId> {
        match s {
            "apple_music" => Some(SourceId::Apple),
            "local" => Some(SourceId::Local),
            "youtube_music" => Some(SourceId::YouTubeMusic),
            _ => None,
        }
    }
}

fn default_source_enabled() -> bool { true }

/// Which library sources are enabled. All three on by default; later
/// sessions saved from older versions gain missing fields as on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceSet {
    #[serde(default = "default_source_enabled")]
    pub apple: bool,
    #[serde(default = "default_source_enabled")]
    pub local: bool,
    #[serde(default = "default_source_enabled")]
    pub youtube_music: bool,
}

impl Default for SourceSet {
    fn default() -> Self { Self::ALL }
}

impl SourceSet {
    /// Every source enabled.
    pub const ALL: SourceSet = SourceSet { apple: true, local: true, youtube_music: true };
    /// Every source disabled.
    #[allow(dead_code)]
    pub const EMPTY: SourceSet = SourceSet { apple: false, local: false, youtube_music: false };

    pub fn contains(&self, id: SourceId) -> bool {
        match id {
            SourceId::Apple => self.apple,
            SourceId::Local => self.local,
            SourceId::YouTubeMusic => self.youtube_music,
        }
    }

    pub fn toggle(&self, id: SourceId) -> SourceSet {
        let mut next = *self;
        match id {
            SourceId::Apple => next.apple = !next.apple,
            SourceId::Local => next.local = !next.local,
            SourceId::YouTubeMusic => next.youtube_music = !next.youtube_music,
        }
        next
    }

    /// Does this item pass the filter? Unknown/future source types fail
    /// open — the filter has no bit for them yet, and hiding them would
    /// silently drop data.
    pub fn contains_item(&self, it: &crate::models::MediaItem) -> bool {
        match it.source_type {
            crate::models::SourceType::AppleMusic => self.apple,
            crate::models::SourceType::Local => self.local,
            crate::models::SourceType::YouTubeMusic => self.youtube_music,
        }
    }

    /// Is this canonical source string enabled? Unknown source types fail
    /// open — the filter has no bit for them yet.
    pub fn contains_source(&self, source_type: &str) -> bool {
        match SourceId::from_source_type(source_type) {
            Some(id) => self.contains(id),
            None => true,
        }
    }

    /// Group-aware visibility: a song group is visible if any of its
    /// members' source types is enabled. Falls back to `contains_item`
    /// for unlinked items (empty group_sources).
    pub fn contains_group(&self, item: &crate::models::MediaItem) -> bool {
        if item.group_sources.is_empty() {
            return self.contains_item(item);
        }
        item.group_sources.iter().any(|s| self.contains_source(s))
    }

    /// Is a playlist with this canonical source type visible? A local
    /// playlist always is — it may hold tracks from any source, and
    /// hiding it would lose whatever it points at.
    pub fn playlist_visible(&self, source_type: &str) -> bool {
        match SourceId::from_source_type(source_type) {
            Some(SourceId::Local) => true,
            Some(id) => self.contains(id),
            None => true,
        }
    }

    pub fn is_empty(&self) -> bool { !self.apple && !self.local && !self.youtube_music }


    /// Compact human rendering, e.g. "apple music · local".
    #[allow(dead_code)]
    pub fn label(&self) -> String {
        SourceId::ALL.iter()
            .filter(|id| self.contains(**id))
            .map(|id| id.label())
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apple() -> crate::models::MediaItem {
        crate::models::MediaItem::new(
            "t".to_string(), "a".to_string(), "al".to_string(), 100,
            crate::models::SourceType::AppleMusic, None,
        )
    }

    fn local() -> crate::models::MediaItem {
        crate::models::MediaItem::new(
            "t".to_string(), "a".to_string(), "al".to_string(), 100,
            crate::models::SourceType::Local, None,
        )
    }

    #[test]
    fn all_is_enabled_by_default() {
        let s = SourceSet::default();
        assert!(s.contains(SourceId::Apple) && s.contains(SourceId::Local) && s.contains(SourceId::YouTubeMusic));
        assert!(!s.is_empty());
    }

    #[test]
    fn empty_hides_everything_visible_to_the_filter() {
        let s = SourceSet::EMPTY;
        assert!(s.is_empty());
        assert!(!s.contains_item(&apple()));
        assert!(!s.contains_item(&local()));
    }

    #[test]
    fn toggle_flips_one_source() {
        let s = SourceSet::ALL.toggle(SourceId::Local);
        assert!(!s.contains(SourceId::Local));
        assert!(s.contains(SourceId::Apple) && s.contains(SourceId::YouTubeMusic));
        assert_eq!(SourceSet::ALL.toggle(SourceId::Local).toggle(SourceId::Local), SourceSet::ALL);
    }

    #[test]
    fn playlist_visible_rules() {
        // Local playlists are always visible.
        assert!(SourceSet::EMPTY.playlist_visible("local"));
        // Excluded-source playlists are hidden.
        assert!(!SourceSet::EMPTY.playlist_visible("apple_music"));
        assert!(SourceSet::ALL.playlist_visible("apple_music"));
        // Unknown source types fail open.
        assert!(SourceSet::EMPTY.playlist_visible("future_music"));
    }

    #[test]
    fn label_lists_enabled_sources() {
        let s = SourceSet::ALL.toggle(SourceId::YouTubeMusic);
        assert_eq!(s.label(), "apple music · local");
        assert_eq!(SourceSet::EMPTY.label(), "");
        assert_eq!(SourceSet::ALL.label(), "apple music · local · youtube music");
    }

    #[test]
    fn round_trips_through_json() {
        let s = SourceSet::ALL.toggle(SourceId::Apple);
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<SourceSet>(&json).unwrap(), s);
    }

    #[test]
    fn missing_fields_in_json_restore_as_enabled() {
        let s: SourceSet = serde_json::from_str(r#"{"local": false}"#).unwrap();
        assert!(s.apple, "missing apple must default to on");
        assert!(!s.local);
        assert!(s.youtube_music, "missing youtube_music must default to on");
    }

    #[test]
    fn contains_group_matches_any_member_source() {
        use crate::models::SourceType;
        let mut it = crate::models::MediaItem::new("t".into(), "a".into(), "al".into(), 100, SourceType::AppleMusic, None);
        it.group_sources = vec!["apple_music".into(), "local".into()];
        let s = SourceSet::ALL.toggle(SourceId::Apple);
        assert!(s.contains_group(&it), "group visible via its surviving local member");
        let s = SourceSet::ALL.toggle(SourceId::Apple).toggle(SourceId::Local);
        assert!(!s.contains_group(&it), "no surviving member source → hidden");
        // Unlinked items keep the plain source-type check.
        let it2 = crate::models::MediaItem::new("t".into(), "a".into(), "al".into(), 100, SourceType::YouTubeMusic, None);
        assert!(!SourceSet::ALL.toggle(SourceId::YouTubeMusic).contains_group(&it2));
        let mut it3 = crate::models::MediaItem::new("t".into(), "a".into(), "al".into(), 100, SourceType::YouTubeMusic, None);
        it3.group_sources = vec!["unknown_source".into()];
        assert!(SourceSet::ALL.toggle(SourceId::YouTubeMusic).contains_group(&it3), "unknown sources fail open");
    }
}
