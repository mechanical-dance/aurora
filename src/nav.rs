//! Discrete navigation: sections (Songs / Artists / Albums), sorting,
//! drill-down and search.

use nucleo_matcher::{Matcher, Config, Utf32Str};
use nucleo_matcher::pattern::{Pattern, CaseMatching, Normalization};

/// Score `hay` against `needle`; None = no match. Higher = better.
pub fn fuzzy_score(m: &mut Matcher, p: &Pattern, hay: &str, buf: &mut Vec<char>) -> Option<u32> {
    p.score(Utf32Str::new(hay, buf), m)
}

use std::collections::HashMap;
use crate::models::MediaItem;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section { Songs, Artists, Albums, Playlists, Queue }

impl Section {
    pub const ALL: [Section; 5] = [Section::Songs, Section::Artists, Section::Albums, Section::Playlists, Section::Queue];
    pub fn label(&self) -> &'static str {
        match self {
            Section::Songs => "songs",
            Section::Artists => "artists",
            Section::Albums => "albums",
            Section::Playlists => "playlists",
            Section::Queue => "queue",
        }
    }
    pub fn next(&self) -> Section {
        let i = Section::ALL.iter().position(|s| s == self).unwrap_or(0);
        Section::ALL[(i + 1) % 5]
    }
    pub fn prev(&self) -> Section {
        let i = Section::ALL.iter().position(|s| s == self).unwrap_or(0);
        Section::ALL[(i + 4) % 5]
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
    Playlist(String), // playlist id
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind { Header, Song, Artist, Album, Playlist }

#[derive(Debug, Clone)]
pub struct ViewRow {
    pub kind: RowKind,
    pub label: String,
    pub detail: String,
    pub item_idx: Option<usize>,
    pub queue_idx: Option<usize>,
    pub drill: Option<Drill>,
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


/// Score a display-name (artist/album) group name against the needle.
/// Match songs against the needle: returns (index, score), best first.
fn fuzzy_song_matches(items: &[MediaItem], needle: &str) -> Vec<(usize, u32)> {
    if needle.is_empty() {
        return items.iter().enumerate().map(|(i, _)| (i, 0)).collect();
    }
    let mut m = Matcher::new(Config::DEFAULT);
    let p = Pattern::parse(needle, CaseMatching::Ignore, Normalization::Smart);
    let mut buf: Vec<char> = Vec::new();
    let mut out = Vec::new();
    for (i, it) in items.iter().enumerate() {
        let hay = format!("{} {} {}", it.title, it.artist, it.album);
        if let Some(score) = fuzzy_score(&mut m, &p, &hay, &mut buf) {
            out.push((i, score));
        }
    }
    out
}

fn display_score(needle: &str, display: &str, canonical: &str) -> u32 {
    if needle.is_empty() { return 0; }
    let mut m = Matcher::new(Config::DEFAULT);
    let p = Pattern::parse(needle, CaseMatching::Ignore, Normalization::Smart);
    let mut buf: Vec<char> = Vec::new();
    let sd = fuzzy_score(&mut m, &p, display, &mut buf).unwrap_or(0);
    let sc = fuzzy_score(&mut m, &p, canonical, &mut buf).unwrap_or(0);
    sd.max(sc)
}

fn fuzzy_display_matches(needle: &str, display: &str, canonical: &str) -> bool {
    if needle.is_empty() { return true; }
    display_score(needle, display, canonical) > 0
}

fn group_by_artist(items: &[MediaItem], needle: &str) -> Vec<Grouped> {
    let mut map: HashMap<String, (String, usize)> = HashMap::new();
    for it in items {
        let canon = canon_artist(it);
        if canon.is_empty() { continue; }
        let entry = map.entry(canon.clone()).or_insert((artist_display(it), 0));
        entry.1 += 1;
    }
    let mut out: Vec<Grouped> = map.into_iter()
        .filter(|(canon, (d, _))| needle.is_empty() || fuzzy_display_matches(needle, d, canon))
        .map(|(canon, (display, count))| Grouped { label: display, count, canonical: canon })
        .collect();
    if needle.is_empty() {
        out.sort_by_key(|a| a.label.to_lowercase());
    } else {
        out.sort_by(|a, b| {
            let sa = display_score(needle, a.label.as_str(), a.canonical.as_str());
            let sb = display_score(needle, b.label.as_str(), b.canonical.as_str());
            sb.cmp(&sa).then(a.label.to_lowercase().cmp(&b.label.to_lowercase()))
        });
    }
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
        .filter(|(canon, (d, _))| needle.is_empty() || fuzzy_display_matches(needle, d, canon))
        .map(|(canon, (display, count))| Grouped { label: display, count, canonical: canon })
        .collect();
    if needle.is_empty() {
        out.sort_by_key(|a| a.label.to_lowercase());
    } else {
        out.sort_by(|a, b| {
            let sa = display_score(needle, a.label.as_str(), a.canonical.as_str());
            let sb = display_score(needle, b.label.as_str(), b.canonical.as_str());
            sb.cmp(&sa).then(a.label.to_lowercase().cmp(&b.label.to_lowercase()))
        });
    }
    out
}

/// Rows for a section-scoped search: only artists or only albums, best
/// match first; one header row when nothing matches.
fn group_rows(groups: Vec<Grouped>, kind: RowKind) -> Vec<ViewRow> {
    if groups.is_empty() {
        let what = if kind == RowKind::Artist { "artists" } else { "albums" };
        return vec![ViewRow { kind: RowKind::Header, label: format!("no matching {what}"),
            detail: String::new(), item_idx: None, queue_idx: None, drill: None }];
    }
    groups.into_iter().map(|g| ViewRow {
        kind,
        label: g.label,
        detail: format!("{} tracks", g.count),
        item_idx: None,
        queue_idx: None,
        drill: Some(if kind == RowKind::Artist { Drill::Artist(g.canonical) } else { Drill::Album(g.canonical) }),
    }).collect()
}

fn queue_view(queue: Option<&crate::queue::Queue>) -> Vec<ViewRow> {
    let Some(q) = queue else {
        return vec![ViewRow {
            kind: RowKind::Header,
            label: "queue is empty — a adds the selected song".to_string(),
            detail: String::new(),
            item_idx: None,
            queue_idx: None,
            drill: None,
        }];
    };
    let rows: Vec<ViewRow> = q
        .items
        .iter()
        .enumerate()
        .map(|(i, it)| {
            let detail = format!("{} · {}", artist_display(it), album_display(it));
            ViewRow {
                kind: RowKind::Song,
                label: it.title.clone(),
                detail,
                item_idx: None,
                queue_idx: Some(i),
                drill: None,
            }
        })
        .collect();
    if rows.is_empty() {
        return vec![ViewRow {
            kind: RowKind::Header,
            label: "queue is empty — a adds the selected song".to_string(),
            detail: String::new(),
            item_idx: None,
            queue_idx: None,
            drill: None,
        }];
    }
    rows
}

pub fn view(
    items: &[MediaItem],
    nav: &Nav,
    queue: Option<&crate::queue::Queue>,
    playlists: &[crate::db::PlaylistSummary],
    playlist_items: &std::collections::HashMap<String, Vec<String>>,
) -> Vec<ViewRow> {
    if nav.section == Section::Queue {
        return queue_view(queue);
    }
    if nav.section == Section::Playlists {
        return playlist_view(items, nav, playlists, playlist_items);
    }
    let needle = nav.search.trim().to_lowercase();
    // The search runs inside the current section (not drilled): artists
    // or albums only, so Enter opens the match instead of playing a song.
    if !needle.is_empty() && nav.drill.is_none() {
        match nav.section {
            Section::Artists => return group_rows(group_by_artist(items, &needle), RowKind::Artist),
            Section::Albums => return group_rows(group_by_album(items, &needle), RowKind::Album),
            _ => {}
        }
    }
    if !needle.is_empty() {
        return search_view(items, &needle);
    }
    if matches!(nav.drill, Some(Drill::Artist(_)) | Some(Drill::Album(_))) {
        return song_view(items, nav);
    }
    match nav.section {
        Section::Songs => song_view(items, nav),
        Section::Queue => unreachable!("handled above"),
        Section::Playlists => unreachable!("handled above"),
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
                queue_idx: None,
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
                queue_idx: None,
                drill: Some(Drill::Album(g.canonical)),
            }).collect()
        }
    }
}

fn search_view(items: &[MediaItem], needle: &str) -> Vec<ViewRow> {
    let mut rows = Vec::new();

    let mut scored: Vec<(usize, u32)> = fuzzy_song_matches(items, needle);
    let song_title = |i: usize| items[i].title.to_lowercase();
    if !needle.is_empty() {
        scored.sort_by(|(a, sa), (b, sb)| sb.cmp(sa).then(song_title(*a).cmp(&song_title(*b))));
    }
    let song_idxs: Vec<usize> = scored.into_iter().map(|(i, _)| i).collect();
    rows.push(ViewRow { kind: RowKind::Header, label: format!("songs ({})", song_idxs.len()), detail: String::new(), item_idx: None, queue_idx: None, drill: None });
    for i in song_idxs {
        let it = &items[i];
        rows.push(ViewRow {
            kind: RowKind::Song,
            label: it.title.clone(),
            detail: format!("{} · {}", artist_display(it), album_display(it)),
            item_idx: Some(i),
            queue_idx: None,
            drill: None,
        });
    }

    let artists = group_by_artist(items, needle);
    rows.push(ViewRow { kind: RowKind::Header, label: format!("artists ({})", artists.len()), detail: String::new(), item_idx: None, queue_idx: None, drill: None });
    for g in artists {
        rows.push(ViewRow {
            kind: RowKind::Artist,
            label: g.label,
            detail: format!("{} tracks", g.count),
            item_idx: None,
            queue_idx: None,
            drill: Some(Drill::Artist(g.canonical)),
        });
    }

    let albums = group_by_album(items, needle);
    rows.push(ViewRow { kind: RowKind::Header, label: format!("albums ({})", albums.len()), detail: String::new(), item_idx: None, queue_idx: None, drill: None });
    for g in albums {
        rows.push(ViewRow {
            kind: RowKind::Album,
            label: g.label,
            detail: format!("{} tracks", g.count),
            item_idx: None,
            queue_idx: None,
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
            Drill::Playlist(id) => id,
        };
        let _ = name;
        rows.push(ViewRow {
            kind: RowKind::Header,
            label: "◂ back".to_string(),
            detail: drill_detail(dr),
            item_idx: None,
            queue_idx: None,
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
            queue_idx: None,
            drill: None,
        });
    }
    rows
}

fn playlist_source_label(source_type: &str) -> &'static str {
    if source_type == "apple_music" { "apple" } else { "local" }
}

fn playlist_view(
    items: &[MediaItem],
    nav: &Nav,
    playlists: &[crate::db::PlaylistSummary],
    playlist_items: &std::collections::HashMap<String, Vec<String>>,
) -> Vec<ViewRow> {
    if let Some(Drill::Playlist(id)) = &nav.drill {
        let Some(track_ids) = playlist_items.get(id) else {
            return vec![ViewRow {
                kind: RowKind::Header,
                label: "playlist not found".to_string(),
                detail: String::new(),
                item_idx: None, queue_idx: None, drill: None,
            }];
        };
        let mut rows = Vec::new();
        let by_id: std::collections::HashMap<&str, usize> = items.iter().enumerate()
            .map(|(i, it)| (it.id.as_str(), i))
            .collect();
        for mid in track_ids {
            if let Some(&idx) = by_id.get(mid.as_str()) {
                let it = &items[idx];
                rows.push(ViewRow {
                    kind: RowKind::Song,
                    label: it.title.clone(),
                    detail: format!("{} · {}", artist_display(it), album_display(it)),
                    item_idx: Some(idx), queue_idx: None, drill: None,
                });
            }
        }
        if rows.is_empty() {
            return vec![ViewRow {
                kind: RowKind::Header,
                label: "empty playlist".to_string(),
                detail: String::new(),
                item_idx: None, queue_idx: None, drill: None,
            }];
        }
        return rows;
    }
    let needle = nav.search.trim().to_lowercase();
    let mut rows: Vec<ViewRow> = playlists
        .iter()
        .filter(|p| needle.is_empty() || fuzzy_display_matches(needle.as_str(), p.name.as_str(), p.name.as_str()))
        .map(|p| ViewRow {
            kind: RowKind::Playlist,
            label: p.name.clone(),
            detail: format!("{} track{} · {}", p.count, if p.count == 1 { "" } else { "s" }, playlist_source_label(&p.source_type)),
            item_idx: None, queue_idx: None,
            drill: Some(Drill::Playlist(p.id.clone())),
        })
        .collect();
    rows.sort_by_key(|a| a.label.to_lowercase());
    if rows.is_empty() && needle.is_empty() {
        return vec![ViewRow {
            kind: RowKind::Header,
            label: "no playlists yet — save the queue with w".to_string(),
            detail: String::new(),
            item_idx: None, queue_idx: None, drill: None,
        }];
    }
    rows
}

fn drill_detail(dr: &Drill) -> String {
    match dr {
        Drill::Artist(a) => a.clone(),
        Drill::Album(a) => a.clone(),
        Drill::Playlist(id) => id.clone(),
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
            file_path: None, art_path: None, music_id: None, catalog_id: None,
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
        let rows = view(&items, &nav, None, &[], &std::collections::HashMap::new());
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
        let rows = view(&items, &nav, None, &[], &std::collections::HashMap::new());
        let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, vec!["Alpha", "Zeta"]);

        let drill_nav = Nav { section: Section::Songs, drill: Some(Drill::Artist("alpha".to_string())), ..Nav::default() };
        let drilled = view(&items, &drill_nav, None, &[], &std::collections::HashMap::new());
        assert_eq!(drilled[0].kind, RowKind::Header);
        assert_eq!(drilled[1].label, "b");
        assert_eq!(drilled[2].label, "c");
    }

    #[test]
    fn artist_album_section_drill_shows_songs() {
        let items = vec![
            item("a", "Zeta", "A", 10),
            item("b", "Alpha", "B", 20),
            item("c", "Alpha", "C", 30),
        ];
        let nav = Nav { section: Section::Artists, drill: Some(Drill::Artist("alpha".into())), ..Nav::default() };
        let rows = view(&items, &nav, None, &[], &std::collections::HashMap::new());
        assert_eq!(rows[0].kind, RowKind::Header);
        assert_eq!(rows[1].label, "b");
        assert_eq!(rows[2].label, "c");

        let nav = Nav { section: Section::Albums, drill: Some(Drill::Album("b".into())), ..Nav::default() };
        let rows = view(&items, &nav, None, &[], &std::collections::HashMap::new());
        assert_eq!(rows[0].kind, RowKind::Header);
        assert_eq!(rows[1].label, "b");
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn search_in_a_group_section_lists_only_that_kind() {
        let items = vec![
            item("Hello World", "Some Artist", "Album X", 1),
            item("Other", "Hello Artist", "Y", 1),
            item("Third", "Z", "Hello Album", 1),
        ];
        let hm = std::collections::HashMap::new();
        let nav = Nav { section: Section::Albums, search: "hello".to_string(), ..Nav::default() };
        let rows = view(&items, &nav, None, &[], &hm);
        assert_eq!(rows.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(), vec!["Hello Album"]);
        assert_eq!(rows[0].kind, RowKind::Album);
        let nav = Nav { section: Section::Artists, search: "hello".to_string(), ..Nav::default() };
        let rows = view(&items, &nav, None, &[], &hm);
        assert_eq!(rows.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(), vec!["Hello Artist"]);
    }

    #[test]
    fn search_divides_by_kind() {
        let items = vec![
            item("Hello World", "Some Artist", "Album X", 1),
            item("Other", "Hello Artist", "Y", 1),
            item("Third", "Z", "Hello Album", 1),
        ];
        let nav = Nav { search: "hello".to_string(), ..Nav::default() };
        let rows = view(&items, &nav, None, &[], &std::collections::HashMap::new());
        let headers: Vec<&str> = rows.iter().filter(|r| r.kind == RowKind::Header).map(|r| r.label.as_str()).collect();
        assert_eq!(headers, vec!["songs (3)", "artists (1)", "albums (1)"]);
    }
}

#[cfg(test)]
mod queue_view_tests {
    use super::*;
    use crate::models::MediaItem;

    fn item(title: &str, artist: &str, album: &str, dur: i64) -> MediaItem {
        MediaItem {
            id: title.to_string(), title: title.to_string(), artist: artist.to_string(),
            album: album.to_string(), duration_secs: dur, source_type: crate::models::SourceType::Local,
            file_path: None, art_path: None, music_id: None, catalog_id: None,
        }
    }

    #[test]
    fn empty_queue_shows_header() {
        let items = vec![item("a", "x", "y", 1)];
        let nav = Nav { section: Section::Queue, ..Nav::default() };
        let rows = view(&items, &nav, None, &[], &std::collections::HashMap::new());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].kind, RowKind::Header);
        assert!(rows[0].label.contains("queue is empty"));
    }

    #[test]
    fn queue_lists_items_in_order_with_queue_idx() {
        let items = vec![item("a", "x", "y", 1), item("b", "x", "y", 2)];
        let queue = crate::queue::Queue::new(items.clone(), 1);
        let nav = Nav { section: Section::Queue, ..Nav::default() };
        let rows = view(&items, &nav, Some(&queue), &[], &std::collections::HashMap::new());
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].queue_idx, Some(0));
        assert_eq!(rows[1].queue_idx, Some(1));
        assert_eq!(rows[0].label, "a");
        assert_eq!(rows[1].label, "b");
    }
}
