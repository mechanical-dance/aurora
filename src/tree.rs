//! Hierarchical library model: Artist -> Album -> Track.
//!
//! The flat `items` list remains the source of truth (for playback order);
//! this module derives the tree and the visible rows (with collapse state).

use std::collections::{HashMap, HashSet};
use crate::models::MediaItem;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    Artist,
    Album,
    Track,
}

#[derive(Debug, Clone)]
pub struct TreeNode {
    /// Stable unique key (used for collapse state).
    pub key: String,
    pub kind: NodeKind,
    pub title: String,
    /// Index into the flat items list (Some only for kind == Track).
    pub item_idx: Option<usize>,
    pub children: Vec<TreeNode>,
}

impl TreeNode {
    /// First track item index in this subtree (for "play this album").
    pub fn first_track(&self) -> Option<usize> {
        match self.kind {
            NodeKind::Track => self.item_idx,
            _ => {
                for c in &self.children {
                    if let Some(i) = c.first_track() { return Some(i); }
                }
                None
            }
        }
    }

    pub fn track_count(&self) -> usize {
        match self.kind {
            NodeKind::Track => 1,
            _ => self.children.iter().map(|c| c.track_count()).sum(),
        }
    }
}

/// Build artist -> album -> track tree from an already-sorted item list.
/// Works even if items are not perfectly contiguous (uses explicit indices).
pub fn build_tree(items: &[MediaItem]) -> Vec<TreeNode> {
    let mut artists: Vec<TreeNode> = Vec::new();
    let mut artist_idx: HashMap<String, usize> = HashMap::new();
    // (artist_key, album_key) -> album position in artists[artist_idx].children
    let mut album_idx: HashMap<(String, String), usize> = HashMap::new();

    for (idx, it) in items.iter().enumerate() {
        let artist_key = it.artist.trim().to_lowercase();
        let album_key = (it.artist.trim().to_lowercase(), it.album.trim().to_lowercase());

        if !artist_idx.contains_key(&artist_key) {
            artist_idx.insert(artist_key.clone(), artists.len());
            artists.push(TreeNode {
                key: format!("artist:{}", artist_key),
                kind: NodeKind::Artist,
                title: if it.artist.trim().is_empty() { "Unknown artist".into() } else { it.artist.clone() },
                item_idx: None,
                children: Vec::new(),
            });
        }
        let a_idx = artist_idx[&artist_key];

        if !album_idx.contains_key(&album_key) {
            album_idx.insert(album_key.clone(), artists[a_idx].children.len());
            artists[a_idx].children.push(TreeNode {
                key: format!("artist:{}|album:{}", artist_key, album_key.1),
                kind: NodeKind::Album,
                title: if it.album.trim().is_empty() { "Unknown album".into() } else { it.album.clone() },
                item_idx: None,
                children: Vec::new(),
            });
        }
        let album_i = album_idx[&album_key];

        artists[a_idx].children[album_i].children.push(TreeNode {
            key: format!("track:{}", it.id),
            kind: NodeKind::Track,
            title: it.title.clone(),
            item_idx: Some(idx),
            children: Vec::new(),
        });
    }
    artists
}

/// A row in the flattened, collapse-aware visible list.
#[derive(Debug, Clone)]
pub struct VisibleRow {
    pub kind: NodeKind,
    pub key: String,
    pub title: String,
    pub depth: usize,
    pub collapsed: bool,
    pub track_count: usize,
    pub item_idx: Option<usize>,
}

pub fn visible_rows(tree: &[TreeNode], collapsed: &HashSet<String>) -> Vec<VisibleRow> {
    let mut out = Vec::new();
    for node in tree {
        walk(node, 0, collapsed, &mut out);
    }
    out
}

fn walk(node: &TreeNode, depth: usize, collapsed: &HashSet<String>, out: &mut Vec<VisibleRow>) {
    let is_collapsed = collapsed.contains(&node.key);
    out.push(VisibleRow {
        kind: node.kind,
        key: node.key.clone(),
        title: node.title.clone(),
        depth,
        collapsed: is_collapsed,
        track_count: node.track_count(),
        item_idx: node.item_idx,
    });
    if !is_collapsed {
        for child in &node.children {
            walk(child, depth + 1, collapsed, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::SourceType;
    use std::path::PathBuf;

    fn item(artist: &str, album: &str, title: &str) -> MediaItem {
        MediaItem::new(
            title.into(), artist.into(), album.into(), 60,
            SourceType::Local, Some(PathBuf::from(format!("/tmp/{title}.mp3"))),
        )
    }

    #[test]
    fn tree_groups_artist_album_track() {
        let items = vec![
            item("Metallica", "Black", "Enter Sandman"),
            item("Metallica", "Black", "Fade to Black"),
            item("Metallica", "Ride", "Creeping Death"),
            item("Nirvana", "Nevermind", "Smells Like"),
        ];
        let tree = build_tree(&items);
        assert_eq!(tree.len(), 2);
        assert_eq!(tree[0].title, "Metallica");
        assert_eq!(tree[0].children.len(), 2);
        assert_eq!(tree[0].children[0].children.len(), 2);
        assert_eq!(tree[0].track_count(), 3);
        assert_eq!(tree[1].track_count(), 1);
    }

    #[test]
    fn collapsed_hides_descendants() {
        let items = vec![
            item("A", "Al", "T1"),
            item("A", "Al", "T2"),
            item("B", "Al2", "T3"),
        ];
        let tree = build_tree(&items);
        let mut collapsed = HashSet::new();
        collapsed.insert(tree[0].key.clone());
        let rows = visible_rows(&tree, &collapsed);
        let keys: Vec<&str> = rows.iter().map(|r| r.title.as_str()).collect();
        assert!(keys.contains(&"A"));
        assert!(!keys.contains(&"T1"));
        assert!(!keys.contains(&"Al"));
        assert!(keys.contains(&"B"));
    }
}
