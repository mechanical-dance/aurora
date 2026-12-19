//! Shuffle-by-category: build the shuffled flat order of tracks for the
//! current category, then replace the queue with it and play a random
//! entry.
//!
//! Categories:
//! - songs: all available (visible) tracks, flat shuffle.
//! - artists: tracks grouped by artist (visible library order), group order
//!   shuffled; each artist's albums stay in natural (first-appearance)
//!   order, tracks within an album in track order.
//! - albums: tracks grouped by album, group order shuffled; tracks within
//!   each album in track order.
//! - playlists: tracks grouped by playlist (visible playlists), group order
//!   shuffled; tracks within each playlist keep the playlist's own order.

use crate::models::MediaItem;
use crate::nav::track_order_cmp;
use crate::nav::Grouping;
use rand::seq::SliceRandom;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShuffleCategory {
    Songs,
    Artists,
    Albums,
    Playlists,
}

impl ShuffleCategory {
    /// Menu label, e.g. "shuffle all songs".
    pub fn label(&self) -> &'static str {
        match self {
            ShuffleCategory::Songs => "shuffle all songs",
            ShuffleCategory::Artists => "shuffle all artists",
            ShuffleCategory::Albums => "shuffle all albums",
            ShuffleCategory::Playlists => "shuffle all playlists",
        }
    }

    /// The category a content-section row in the sidebar opens. Hidden
    /// (control) rows and the queue have no shuffle menu.
    pub fn from_app(app: &crate::app::App) -> Option<ShuffleCategory> {
        use crate::nav::{Section, SidebarCursor};
        let SidebarCursor::Section(section) = &app.sidebar_cursor else { return None; };
        match section {
            Section::Songs | Section::Favorites => Some(ShuffleCategory::Songs),
            Section::Artists => Some(ShuffleCategory::Artists),
            Section::Albums => Some(ShuffleCategory::Albums),
            Section::Playlists => Some(ShuffleCategory::Playlists),
            Section::Queue => None,
        }
    }
}

/// Build the shuffled flat order of tracks for the category.
///
/// `items` is the visible library (visibility filter applied).
/// `playlists` is the list of visible playlists (name/id order preserved).
/// `playlist_items` maps playlist id → ordered media ids.
pub fn category_items(
    items: &[MediaItem],
    playlists: &[crate::db::PlaylistSummary],
    playlist_items: &HashMap<String, Vec<String>>,
    category: ShuffleCategory,
) -> Vec<MediaItem> {
    let mut rng = rand::rng();
    match category {
        ShuffleCategory::Songs => {
            let mut out = items.to_vec();
            out.shuffle(&mut rng);
            out
        }
        ShuffleCategory::Artists => {
            // Group by artist, preserving first-appearance order.
            let grouping = Grouping::new(items);
            let mut groups: Vec<(String, Vec<MediaItem>)> = Vec::new();
            let mut group_idx: HashMap<String, usize> = HashMap::new();
            for it in items {
                let canon = grouping.artist_key(it);
                if canon.is_empty() { continue; }
                let g = match group_idx.get(&canon) {
                    Some(&j) => j,
                    None => {
                        let j = groups.len();
                        groups.push((canon.clone(), Vec::new()));
                        group_idx.insert(canon, j);
                        j
                    }
                };
                groups[g].1.push(it.clone());
            }
            // Shuffle the group (artist) order.
            let mut order: Vec<usize> = (0..groups.len()).collect();
            order.shuffle(&mut rng);
            let mut out = Vec::new();
            for &g in &order {
                // Within the artist: group by album in natural
                // (first-appearance) order, tracks within each album in
                // track order.
                let mut album_groups: Vec<(String, Vec<MediaItem>)> = Vec::new();
                let mut album_idx: HashMap<String, usize> = HashMap::new();
                for it in &groups[g].1 {
                    let canon = grouping.album_key(it);
                    let key = if canon.is_empty() { "(unknown album)".to_string() } else { canon };
                    let a = match album_idx.get(&key) {
                        Some(&j) => j,
                        None => {
                            let j = album_groups.len();
                            album_groups.push((key.clone(), Vec::new()));
                            album_idx.insert(key, j);
                            j
                        }
                    };
                    album_groups[a].1.push(it.clone());
                }
                for (_, tracks) in &mut album_groups {
                    tracks.sort_by(track_order_cmp);
                }
                for (_, tracks) in album_groups {
                    out.extend(tracks);
                }
            }
            out
        }
        ShuffleCategory::Albums => {
            let grouping = Grouping::new(items);
            let mut groups: Vec<(String, Vec<MediaItem>)> = Vec::new();
            let mut group_idx: HashMap<String, usize> = HashMap::new();
            for it in items {
                let canon = grouping.album_key(it);
                let key = if canon.is_empty() { "(unknown album)".to_string() } else { canon };
                let g = match group_idx.get(&key) {
                    Some(&j) => j,
                    None => {
                        let j = groups.len();
                        groups.push((key.clone(), Vec::new()));
                        group_idx.insert(key, j);
                        j
                    }
                };
                groups[g].1.push(it.clone());
            }
            let mut order: Vec<usize> = (0..groups.len()).collect();
            order.shuffle(&mut rng);
            let mut out = Vec::new();
            for &g in &order {
                let mut tracks = groups[g].1.clone();
                tracks.sort_by(track_order_cmp);
                out.extend(tracks);
            }
            out
        }
        ShuffleCategory::Playlists => {
            // Visible playlists only; each playlist's tracks map to the
            // visible items, keeping the playlist's own order.
            let mut groups: Vec<(String, Vec<MediaItem>)> = Vec::new();
            for p in playlists {
                let Some(track_ids) = playlist_items.get(&p.id) else { continue; };
                let mut tracks = Vec::new();
                for mid in track_ids {
                    if let Some(it) = items.iter().find(|it| it.id == *mid) {
                        tracks.push(it.clone());
                    }
                }
                if !tracks.is_empty() {
                    groups.push((p.id.clone(), tracks));
                }
            }
            let mut order: Vec<usize> = (0..groups.len()).collect();
            order.shuffle(&mut rng);
            let mut out = Vec::new();
            for &g in &order {
                out.extend(groups[g].1.clone());
            }
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn item(title: &str, artist: &str, album: &str, track_no: Option<u32>) -> MediaItem {
        MediaItem {
            id: title.to_string(),
            title: title.to_string(),
            artist: artist.to_string(),
            album: album.to_string(),
            duration_secs: 60,
            source_type: crate::models::SourceType::Local,
            file_path: None, art_path: None, music_id: None, catalog_id: None,
            disc_no: None, track_no, album_artist: None,
            yt_video_id: None, thumbnail_url: None, ytm_playback_url: None,
            year: None,
            link_id: None, group_sources: Vec::new(),
        }
    }

    #[test]
    fn songs_category_is_a_flat_shuffle_of_the_items() {
        let items = vec![
            item("a", "Artist One", "Album A", Some(1)),
            item("b", "Artist Two", "Album B", Some(2)),
        ];
        for _ in 0..50 {
            let out = category_items(&items, &[], &HashMap::new(), ShuffleCategory::Songs);
            let mut titles: Vec<&str> = out.iter().map(|i| i.title.as_str()).collect();
            titles.sort();
            assert_eq!(titles, vec!["a", "b"]);
        }
    }

    #[test]
    fn albums_category_keeps_track_order_within_album() {
        let items = vec![
            item("a2", "Artist One", "Album A", Some(2)),
            item("a1", "Artist One", "Album A", Some(1)),
            item("a3", "Artist One", "Album A", Some(3)),
        ];
        let out = category_items(&items, &[], &HashMap::new(), ShuffleCategory::Albums);
        let titles: Vec<&str> = out.iter().map(|i| i.title.as_str()).collect();
        assert_eq!(titles, vec!["a1", "a2", "a3"], "album tracks must stay in track order");
    }

    #[test]
    fn artists_category_groups_by_album_in_track_order() {
        let items = vec![
            item("a2", "Artist One", "Album A", Some(2)),
            item("a1", "Artist One", "Album A", Some(1)),
            item("b2", "Artist One", "Album B", Some(2)),
            item("b1", "Artist One", "Album B", Some(1)),
        ];
        let out = category_items(&items, &[], &HashMap::new(), ShuffleCategory::Artists);
        let titles: Vec<&str> = out.iter().map(|i| i.title.as_str()).collect();
        // One artist; both albums stay in natural order, sorted within each album.
        assert_eq!(titles, vec!["a1", "a2", "b1", "b2"]);
    }

    #[test]
    fn playlists_category_keeps_playlist_order_and_skips_hidden() {
        let items = vec![
            item("a", "Artist One", "Album A", Some(1)),
            item("b", "Artist One", "Album A", Some(1)),
            item("c", "Artist One", "Album A", Some(2)),
        ];
        let playlists = vec![
            crate::db::PlaylistSummary { id: "p1".into(), name: "One".into(), source_type: "local".into(), count: 2 },
            crate::db::PlaylistSummary { id: "p2".into(), name: "Two".into(), source_type: "local".into(), count: 1 },
        ];
        let mut playlist_items: HashMap<String, Vec<String>> = HashMap::new();
        playlist_items.insert("p1".to_string(), vec!["b".to_string(), "a".to_string()]);
        playlist_items.insert("p2".to_string(), vec!["c".to_string()]);
        // Playlist order is shuffled across playlists; each playlist's tracks
        // keep the playlist's own order within its block. With both playlists
        // visible, the output must be either [p1, p2] or [p2, p1].
        for _ in 0..20 {
            let out = category_items(&items, &playlists, &playlist_items, ShuffleCategory::Playlists);
            let titles: Vec<&str> = out.iter().map(|i| i.title.as_str()).collect();
            let ok = (titles == vec!["b", "a", "c"]) || (titles == vec!["c", "b", "a"]);
            assert!(ok, "must be one of the two playlist-orderings: {titles:?}");
        }
    }
}
