//! Discrete navigation: sections (Songs / Artists / Albums), sorting,
//! drill-down and search.

use std::collections::HashMap;
use crate::models::MediaItem;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section { Songs, Artists, Albums }

impl Section {
    pub const ALL: [Section; 3] = [Section::Songs, Section::Artists, Section::Albums];
    pub fn label(&self) -> &'static str {
        match self {
            Section::Songs => "songs",
            Section::Artists => "artists",
            Section::Albums => "albums",
        }
    }
    pub fn next(&self) -> Section {
        let i = Section::ALL.iter().position(|s| s == self).unwrap_or(0);
        Section::ALL[(i + 1) % 3]
    }
    pub fn prev(&self) -> Section {
        let i = Section::ALL.iter().position(|s| s == self).unwrap_or(0);
        Section::ALL[(i + 2) % 3]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SongSort { Title, Artist, Album, Duration }
impl SongSort {
    pub const ALL: [SongSort; 4] = [SongSort::Title, SongSort::Artist, SongSort::Album, SongSort::Duration];
    pub fn next(&self) -> SongSort {
        let i = SongSort::ALL.iter().position(|s| s == self).unwrap_or(0);
        SongSort::ALL[(i + 1) % 4]
    }
    pub fn label(&self) -> &'static str {
        match self {
            SongSort::Title => "title",
            SongSort::Artist => "artist",
            SongSort::Album => "album",
            SongSort::Duration => "duration",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameOnlySort { Name, TrackCount }
impl NameOnlySort {
    pub const ALL: [NameOnlySort; 2] = [NameOnlySort::Name, NameOnlySort::TrackCount];
    pub fn next(&self) -> NameOnlySort {
        let i = NameOnlySort::ALL.iter().position(|s| s == self).unwrap_or(0);
        NameOnlySort::ALL[(i + 1) % 2]
    }
    pub fn label(&self) -> &'static str {
        match self {
            NameOnlySort::Name => "name",
            NameOnlySort::TrackCount => "tracks",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Drill {
    Artist(String), // canonical artist (lowercase, trimmed)
    Album(String),  // canonical album (lowercase, trimmed)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind { Header, Song, Artist, Album }

#[derive(Debug, Clone)]
pub struct ViewRow {
    pub kind: RowKind,
    pub label: String,
    pub detail: String,
    pub item_idx: Option<usize>,
    pub drill: Option<Drill>,
}

fn needle_matches_song(it: &MediaItem, needle: &str) -> bool {
    format!("{} {} {}", it.title, it.artist, it.album).to_lowercase().contains(needle)
}

fn canon_artist(it: &MediaItem) -> String { it.artist.trim().to_lowercase() }
fn canon_album(it: &MediaItem) -> String { it.album.trim().to_lowercase() }

fn album_display(it: &MediaItem) -> String {
    let a = it.album.trim();
    if a.is_empty() { "(unknown album)".to_string() } else { a.to_string() }
}

fn artist_display(it: &MediaItem) -> String {
    let a = it.artist.trim();
    if a.is_empty() { "(unknown artist)".to_string() } else { a.to_string() }
}

#[derive(Debug, Clone)]
pub struct Nav {
    pub section: Section,
    pub song_sort: SongSort,
    pub artists_sort: NameOnlySort,
    pub albums_sort: NameOnlySort,
    pub drill: Option<Drill>,
    pub search: String,
}

impl Default for Nav {
    fn default() -> Nav {
        Nav {
            section: Section::Songs,
            song_sort: SongSort::Title,
            artists_sort: NameOnlySort::Name,
            albums_sort: NameOnlySort::Name,
            drill: None,
            search: String::new(),
        }
    }
}

struct Grouped { label: String, count: usize, canonical: String }

fn group_by_artist(items: &[MediaItem], needle: &str) -> Vec<Grouped> {
    let mut map: HashMap<String, (String, usize)> = HashMap::new();
    for it in items {
        let canon = canon_artist(it);
        if canon.is_empty() { continue; }
        let entry = map.entry(canon.clone()).or_insert((artist_display(it), 0));
        entry.1 += 1;
    }
    let mut out: Vec<Grouped> = map.into_iter()
        .filter(|(_, (d, _))| needle.is_empty() || d.to_lowercase().contains(needle))
        .map(|(canon, (display, count))| Grouped { label: display, count, canonical: canon })
        .collect();
    out.sort_by(|a, b| a.label.to_lowercase().cmp(&b.label.to_lowercase()));
    out
}

fn group_by_album(items: &[MediaItem], needle: &str) -> Vec<Grouped> {
    let mut map: HashMap<String, (String, usize)> = HashMap::new();
    for it in items {
        let canon = canon_album(it);
        if canon.is_empty() { continue; }
        let entry = map.entry(canon.clone()).or_insert((album_display(it), 0));
        entry.1 += 1;
    }
    let mut out: Vec<Grouped> = map.into_iter()
        .filter(|(_, (d, _))| needle.is_empty() || d.to_lowercase().contains(needle))
        .map(|(canon, (display, count))| Grouped { label: display, count, canonical: canon })
        .collect();
    out.sort_by(|a, b| a.label.to_lowercase().cmp(&b.label.to_lowercase()));
    out
}

pub fn view(items: &[MediaItem], nav: &Nav) -> Vec<ViewRow> {
    let needle = nav.search.trim().to_lowercase();
    if !needle.is_empty() {
        return search_view(items, &needle);
    }
    match nav.section {
        Section::Songs => song_view(items, nav),
        Section::Artists => {
            let mut groups = group_by_artist(items, "");
            match nav.artists_sort {
                NameOnlySort::Name => {}
                NameOnlySort::TrackCount => groups.sort_by(|a, b| b.count.cmp(&a.count).then(a.label.to_lowercase().cmp(&b.label.to_lowercase()))),
            }
            groups.into_iter().map(|g| ViewRow {
                kind: RowKind::Artist,
                label: g.label,
                detail: format!("{} tracks", g.count),
                item_idx: None,
                drill: Some(Drill::Artist(g.canonical)),
            }).collect()
        }
        Section::Albums => {
            let mut groups = group_by_album(items, "");
            match nav.albums_sort {
                NameOnlySort::Name => {}
                NameOnlySort::TrackCount => groups.sort_by(|a, b| b.count.cmp(&a.count).then(a.label.to_lowercase().cmp(&b.label.to_lowercase()))),
            }
            groups.into_iter().map(|g| ViewRow {
                kind: RowKind::Album,
                label: g.label,
                detail: format!("{} tracks", g.count),
                item_idx: None,
                drill: Some(Drill::Album(g.canonical)),
            }).collect()
        }
    }
}

fn search_view(items: &[MediaItem], needle: &str) -> Vec<ViewRow> {
    let mut rows = Vec::new();

    let song_idxs: Vec<usize> = items.iter().enumerate()
        .filter(|(_, it)| needle_matches_song(it, needle))
        .map(|(i, _)| i)
        .collect();
    rows.push(ViewRow { kind: RowKind::Header, label: format!("songs ({})", song_idxs.len()), detail: String::new(), item_idx: None, drill: None });
    for i in song_idxs {
        let it = &items[i];
        rows.push(ViewRow {
            kind: RowKind::Song,
            label: it.title.clone(),
            detail: format!("{} · {}", artist_display(it), album_display(it)),
            item_idx: Some(i),
            drill: None,
        });
    }

    let artists = group_by_artist(items, needle);
    rows.push(ViewRow { kind: RowKind::Header, label: format!("artists ({})", artists.len()), detail: String::new(), item_idx: None, drill: None });
    for g in artists {
        rows.push(ViewRow {
            kind: RowKind::Artist,
            label: g.label,
            detail: format!("{} tracks", g.count),
            item_idx: None,
            drill: Some(Drill::Artist(g.canonical)),
        });
    }

    let albums = group_by_album(items, needle);
    rows.push(ViewRow { kind: RowKind::Header, label: format!("albums ({})", albums.len()), detail: String::new(), item_idx: None, drill: None });
    for g in albums {
        rows.push(ViewRow {
            kind: RowKind::Album,
            label: g.label,
            detail: format!("{} tracks", g.count),
            item_idx: None,
            drill: Some(Drill::Album(g.canonical)),
        });
    }
    rows
}

fn song_view(items: &[MediaItem], nav: &Nav) -> Vec<ViewRow> {
    let mut idxs: Vec<usize> = (0..items.len()).collect();
    match nav.song_sort {
        SongSort::Title => idxs.sort_by(|&a, &b| items[a].title.to_lowercase().cmp(&items[b].title.to_lowercase())),
        SongSort::Artist => idxs.sort_by(|&a, &b| {
            let (ia, ib) = (&items[a], &items[b]);
            ia.artist.to_lowercase().cmp(&ib.artist.to_lowercase())
                .then(ia.title.to_lowercase().cmp(&ib.title.to_lowercase()))
        }),
        SongSort::Album => idxs.sort_by(|&a, &b| {
            let (ia, ib) = (&items[a], &items[b]);
            ia.album.to_lowercase().cmp(&ib.album.to_lowercase())
                .then(ia.title.to_lowercase().cmp(&ib.title.to_lowercase()))
        }),
        SongSort::Duration => idxs.sort_by(|&a, &b| items[a].duration_secs.cmp(&items[b].duration_secs)),
    }
    if let Some(Drill::Artist(a)) = &nav.drill {
        idxs.retain(|&i| canon_artist(&items[i]) == *a);
    } else if let Some(Drill::Album(al)) = &nav.drill {
        idxs.retain(|&i| canon_album(&items[i]) == *al);
    }

    let mut rows = Vec::new();
    if let Some(dr) = &nav.drill {
        let name = match dr {
            Drill::Artist(a) => a,
            Drill::Album(a) => a,
        };
        let _ = name;
        rows.push(ViewRow {
            kind: RowKind::Header,
            label: "◂ back".to_string(),
            detail: drill_detail(dr),
            item_idx: None,
            drill: None,
        });
    }
    for &i in &idxs {
        let it = &items[i];
        rows.push(ViewRow {
            kind: RowKind::Song,
            label: it.title.clone(),
            detail: format!("{} · {}", artist_display(it), album_display(it)),
            item_idx: Some(i),
            drill: None,
        });
    }
    rows
}

fn drill_detail(dr: &Drill) -> String {
    match dr {
        Drill::Artist(a) => a.clone(),
        Drill::Album(a) => a.clone(),
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::MediaItem;

    fn item(title: &str, artist: &str, album: &str, dur: i64) -> MediaItem {
        MediaItem {
            id: title.to_string(), title: title.to_string(), artist: artist.to_string(),
            album: album.to_string(), duration_secs: dur, source_type: crate::models::SourceType::AppleMusic,
            file_path: None, art_path: None, music_id: None,
        }
    }

    #[test]
    fn groups_artists_with_counts() {
        let items = vec![
            item("a", "Artist One", "A", 10),
            item("b", "Artist One", "B", 20),
            item("c", "Artist Two", "C", 30),
        ];
        let nav = Nav::default();
        let rows = view(&items, &nav);
        assert_eq!(rows.len(), 3);
    }

    #[test]
    fn artist_section_sort_and_drill() {
        let items = vec![
            item("a", "Zeta", "A", 10),
            item("b", "Alpha", "B", 20),
            item("c", "Alpha", "C", 30),
        ];
        let nav = Nav { section: Section::Artists, ..Nav::default() };
        let rows = view(&items, &nav);
        let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, vec!["Alpha", "Zeta"]);

        let drill_nav = Nav { section: Section::Songs, drill: Some(Drill::Artist("alpha".to_string())), ..Nav::default() };
        let drilled = view(&items, &drill_nav);
        assert_eq!(drilled[0].kind, RowKind::Header);
        assert_eq!(drilled[1].label, "b");
        assert_eq!(drilled[2].label, "c");
    }

    #[test]
    fn search_divides_by_kind() {
        let items = vec![
            item("Hello World", "Some Artist", "Album X", 1),
            item("Other", "Hello Artist", "Y", 1),
            item("Third", "Z", "Hello Album", 1),
        ];
        let nav = Nav { search: "hello".to_string(), ..Nav::default() };
        let rows = view(&items, &nav);
        let headers: Vec<&str> = rows.iter().filter(|r| r.kind == RowKind::Header).map(|r| r.label.as_str()).collect();
        assert_eq!(headers, vec!["songs (3)", "artists (1)", "albums (1)"]);
    }
}
