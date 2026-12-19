//! Discrete navigation: sections (Songs / Artists / Albums), sorting,
//! drill-down and search.

use nucleo_matcher::{Matcher, Config, Utf32Str};
use nucleo_matcher::pattern::{Pattern, CaseMatching, Normalization};

/// Score `hay` against `needle`; None = no match. Higher = better.
pub fn fuzzy_score(m: &mut Matcher, p: &Pattern, hay: &str, buf: &mut Vec<char>) -> Option<u32> {
    p.score(Utf32Str::new(hay, buf), m)
}

use std::cmp::Ordering;
use std::collections::HashMap;
use crate::models::MediaItem;
use crate::source_set::{SourceId, SourceSet};

/// What the sidebar cursor is on: the library filter row, one of its
/// source children, the playlists row's playlist children (when the
/// playlists row is expanded), or one of the five content sections.
/// Control rows (library + source children + playlist children) are not
/// list views in themselves — the pane keeps the last content section
/// while the cursor is on them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidebarCursor {
    Library,
    LibraryChild(SourceId),
    /// One individual playlist, shown as a child of the playlists row when
    /// it is expanded. Control-only: no per-playlist action.
    PlaylistChild(String),
    Section(Section),
}

impl SidebarCursor {
    /// The visible sidebar rows, in order. The library children appear only
    /// while the library row is expanded; the playlist children only while
    /// the playlists row is expanded. When the sidebar is hidden (compact or
    /// collapsed), only the content sections are walked.
    pub fn visible_rows(
        library_expanded: bool,
        playlists_expanded: bool,
        playlist_ids: &[String],
        with_sidebar: bool,
    ) -> Vec<SidebarCursor> {
        if !with_sidebar {
            return Section::ALL.iter().map(|s| SidebarCursor::Section(*s)).collect();
        }
        let mut rows = vec![SidebarCursor::Library];
        if library_expanded {
            rows.extend(SourceId::ALL.iter().map(|id| SidebarCursor::LibraryChild(*id)));
        }
        // The playlist children sit directly below the playlists row.
        for section in Section::ALL {
            rows.push(SidebarCursor::Section(section));
            if section == Section::Playlists && playlists_expanded {
                rows.extend(playlist_ids.iter().map(|id| SidebarCursor::PlaylistChild(id.clone())));
            }
        }
        rows
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section { Songs, Artists, Albums, Favorites, Playlists, Queue }

impl Section {
    pub const ALL: [Section; 6] = [Section::Songs, Section::Artists, Section::Albums, Section::Favorites, Section::Playlists, Section::Queue];
    pub fn label(&self) -> &'static str {
        match self {
            Section::Songs => "songs",
            Section::Artists => "artists",
            Section::Albums => "albums",
            Section::Playlists => "playlists",
            Section::Favorites => "favorites",
            Section::Queue => "queue",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SongSort { Title, Track, Artist, Album, Duration }
impl SongSort {
    /// Order offered outside an album drill.
    pub const ALL: [SongSort; 4] = [SongSort::Title, SongSort::Artist, SongSort::Album, SongSort::Duration];
    /// Order offered inside an album drill.
    pub const ALL_DRILL: [SongSort; 4] = [SongSort::Track, SongSort::Title, SongSort::Artist, SongSort::Duration];
    pub fn next(&self) -> SongSort {
        Self::next_from(Self::ALL, self)
    }
    /// Cycle inside a drill (album or artist): track → title → artist → duration → track.
    pub fn next_in_drill(&self) -> SongSort {
        Self::next_from(Self::ALL_DRILL, self)
    }
    fn next_from(all: [SongSort; 4], current: &SongSort) -> SongSort {
        let i = all.iter().position(|s| s == current).unwrap_or(0);
        all[(i + 1) % 4]
    }
    pub fn label(&self) -> &'static str {
        match self {
            SongSort::Title => "title",
            SongSort::Track => "track",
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

/// True when the cursor may land on this row. Headers are label-only rows
/// the cursor skips, except album headers in the artist drill, which are
/// the collapse toggles and must be landable. The back header ("◂ back")
/// is never landable.
pub fn row_selectable(row: &ViewRow, nav: &Nav) -> bool {
    if row.kind != RowKind::Header {
        return true;
    }
    matches!(nav.drill, Some(Drill::Artist(_))) && !row.label.starts_with("◂")
}

/// falls back to the track artist. Case-insensitive exact match.
const VARIOUS_ARTIST_MARKERS: [&str; 4] = ["various artists", "various", "va", "v.a."];

/// Rightmost case-insensitive ASCII match on the ORIGINAL string, byte
/// indices. The markers are all ASCII, so char = byte here and the index
/// is safe to slice on; case-folding is used only for comparison.
fn rfind_ci(hay: &str, marker: &str) -> Option<usize> {
    let hay_b = hay.as_bytes();
    let m_b = marker.as_bytes();
    if m_b.is_empty() || hay_b.len() < m_b.len() { return None; }
    let n = m_b.len();
    let mut i = hay_b.len() - n;
    loop {
        if hay_b[i..i + n].iter().zip(m_b.iter()).all(|(a, b)| a.eq_ignore_ascii_case(b)) {
            return Some(i);
        }
        if i == 0 { break; }
        i -= 1;
    }
    None
}

/// Strip a trailing disc/CD/part marker from an album name — "BT (Disc 1)"
/// → "BT", "Album - Disc 2 of 2" → "Album", "Turandot (…) CD 2" →
/// "Turandot (…)". Grouping-time only; the raw name is kept for display.
/// Trailing parenthesized suffixes that are NOT disc markers ("(Deluxe
/// Edition)", "(Amazon Exclusive)") are kept.
fn strip_disc_suffix(name: &str) -> String {
    let mut s = name.trim().to_string();
    loop {
        let mut cut: Option<usize> = None;
        // Trailing parenthesized disc marker, e.g. "(Disc 4 ~ Kingdom
        // Hearts II)".
        if let Some(close) = s.rfind(')') {
            if let Some(open) = s.rfind('(') {
                if open < close {
                    let cand = s[open + 1..close].to_lowercase();
                    let is_marker = cand.starts_with("disc") || cand.starts_with("cd") || cand.starts_with("part");
                    if is_marker && cand.chars().any(|c| c.is_numeric()) {
                        cut = Some(open);
                    }
                }
            }
        }
        // Trailing " - Disc N" / " - CD N" segment.
        if cut.is_none() {
            if let Some(idx) = rfind_ci(&s, " - ") {
                let suffix = s[idx + 3..].trim().to_lowercase();
                let is_marker = suffix.starts_with("disc") || suffix.starts_with("cd") || suffix.starts_with("part");
                if is_marker && suffix.chars().any(|c| c.is_numeric()) {
                    cut = Some(idx);
                }
            }
        }
        // Trailing " CD N" / " Disc N" / " Part N" — "Turandot (…) CD 2".
        if cut.is_none() {
            for marker in [" cd ", " disc ", " part "] {
                if let Some(idx) = rfind_ci(&s, marker) {
                    let rest = s[idx + marker.len()..].trim().to_lowercase();
                    let first = rest.split_whitespace().next().unwrap_or("");
                    if !first.is_empty() && first.chars().all(|c| c.is_numeric()) {
                        cut = Some(idx);
                        break;
                    }
                }
            }
        }
        match cut {
            Some(idx) => { s = s[..idx].trim_end().to_string(); }
            None => break,
        }
    }
    s
}

/// The canonical album name used for grouping: trim, disc-suffix-stripped,
/// whitespace-collapsed, lowercased.
fn normalize_album(name: &str) -> String {
    let stripped = strip_disc_suffix(name);
    let mut out = String::new();
    let mut in_space = false;
    for c in stripped.trim().to_lowercase().chars() {
        if c.is_whitespace() {
            if !in_space && !out.is_empty() { out.push(' '); in_space = true; }
        } else {
            out.push(c); in_space = false;
        }
    }
    out
}

/// View-level grouping context over the visible items. Precomputes the
/// modal track-artist per album so the effective artist is O(1) per track.
pub(crate) struct Grouping {
    /// normalized album key -> (artist key, artist display)
    modal: HashMap<String, (String, String)>,
}

/// Punctuation-insensitive token-fold of a track-artist string, for the
/// coherence test against an album's modal artist.
fn artist_fold(s: &str) -> String {
    let mut out = String::new();
    let mut in_space = false;
    for c in s.trim().to_lowercase().chars() {
        if c.is_alphanumeric() {
            out.push(c); in_space = false;
        } else if !in_space && !out.is_empty() {
            out.push(' '); in_space = true;
        }
    }
    out.trim().to_string()
}

impl Grouping {
    pub(crate) fn new(items: &[MediaItem]) -> Self {
        let mut counts: HashMap<String, HashMap<String, (usize, String)>> = HashMap::new();
        for it in items {
            let album = normalize_album(&it.album);
            if album.is_empty() { continue; }
            let artist = it.artist.trim().to_lowercase();
            if artist.is_empty() { continue; }
            let entry = counts.entry(album).or_default()
                .entry(artist.clone())
                .or_insert((0, it.artist.trim().to_string()));
            entry.0 += 1;
        }
        let mut modal = HashMap::new();
        for (album, artists) in counts {
            let mut best: Option<(String, String, usize)> = None;
            for (k, (c, d)) in &artists {
                // Most common wins; ties break to the smaller key (a
                // deterministic total order, independent of iteration
                // order).
                let better = match &best {
                    None => true,
                    Some((bk, _, bc)) => (*c) > *bc || ((*c) == *bc && k.as_str() < bk.as_str()),
                };
                if better { best = Some((k.clone(), d.clone(), *c)); }
            }
            let Some((k, d, _)) = best else { continue };
            // The modal may only stand in for the album's artist when the
            // album's track artists are one lineage: every track-artist is
            // a substring of the modal or vice versa (punctuation-insensitive).
            // "2 Chainz & Lil Wayne" vs "2 Chainz, Lil Wayne & 21 Savage"
            // collapse; "Ada Artist" vs "Bo Band" do not.
            let modal_fold = artist_fold(&k);
            if modal_fold.is_empty() { continue; }
            let coherent = artists.keys().all(|other| {
                let of = artist_fold(other);
                !of.is_empty() && (of == modal_fold || modal_fold.contains(&of) || of.contains(&modal_fold))
            });
            if !coherent { continue; }
            modal.insert(album, (k, d));
        }
        Self { modal }
    }

    /// The effective artist for a track: the album artist tag wins (when
    /// present and not a various-artists marker); otherwise the album's
    /// modal track-artist when the album's tracks are one lineage; otherwise
    /// the track artist. A various-artists tag is an explicit compositional
    /// fact: tracks keep their own identity, no modal fallback.
    pub(crate) fn artist_key(&self, it: &MediaItem) -> String {
        if let Some(a) = it.album_artist.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let l = a.to_lowercase();
            if !VARIOUS_ARTIST_MARKERS.contains(&l.as_str()) {
                return l;
            }
            // various markers: per-track identity, no fallback
            return it.artist.trim().to_lowercase();
        }
        let album = normalize_album(&it.album);
        if !album.is_empty() {
            if let Some((key, _)) = self.modal.get(&album) {
                return key.clone();
            }
        }
        it.artist.trim().to_lowercase()
    }

    /// The display name matching `artist_key`: the album artist's stored
    /// case when it is used as the key; otherwise the modal album artist's
    /// stored case; otherwise the track artist.
    pub(crate) fn artist_display(&self, it: &MediaItem) -> String {
        let tag = it.album_artist.as_deref().map(str::trim).filter(|s| !s.is_empty());
        if let Some(a) = tag {
            let l = a.to_lowercase();
            if !VARIOUS_ARTIST_MARKERS.contains(&l.as_str()) {
                return a.to_string();
            }
            return artist_display(it);
        }
        let album = normalize_album(&it.album);
        if !album.is_empty() {
            if let Some((_, d)) = self.modal.get(&album) {
                return d.clone();
            }
        }
        artist_display(it)
    }

    /// The grouping key for albums: the album name AND the artist, so two
    /// artists releasing the same album name stay separate rows. The artist
    /// MUST be part of the key — album names collide across artists ("Live",
    /// "Greatest Hits", "Classics") and would otherwise be merged.
    pub(crate) fn album_key(&self, it: &MediaItem) -> String {
        let album = normalize_album(&it.album);
        if album.is_empty() { return String::new(); }
        let artist = self.artist_key(it);
        if artist.is_empty() { album } else { format!("{}\u{1f}{}", album, artist) }
    }

    /// The display name for an album row: the raw name with the disc
    /// marker stripped. "(unknown album)" when empty.
    pub(crate) fn album_display(&self, it: &MediaItem) -> String {
        let a = it.album.trim();
        if a.is_empty() { "(unknown album)".to_string() } else { strip_disc_suffix(a) }
    }
}

/// The raw album name used on per-song rows. Kept verbatim (disc markers
/// included) so a track reads as its own file.
fn album_display_raw(it: &MediaItem) -> String {
    let a = it.album.trim();
    if a.is_empty() { "(unknown album)".to_string() } else { a.to_string() }
}

/// The raw track artist name used on per-song rows.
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
    /// Album display labels ("Diamond Life (1984)") collapsed in the artist drill.
    pub collapsed_albums: std::collections::HashSet<String>,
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
            collapsed_albums: std::collections::HashSet::new(),
        }
    }
}

#[derive(Clone)]
pub(crate) struct Grouped { label: String, count: usize, canonical: String, artist: Option<String>, year: Option<i32> }

/// Album display label with its year in parentheses, e.g. "Diamond Life (1984)".
fn album_label(display: &str, year: Option<i32>) -> String {
    match year {
        Some(y) => format!("{display} ({y})"),
        None => display.to_string(),
    }
}

/// Row detail for a group: album rows show their artist so two same-named
/// albums under different artists are visually distinct.
fn row_detail(g: &Grouped) -> String {
    match &g.artist {
        Some(artist) => format!("{} tracks · {}", g.count, artist),
        None => format!("{} tracks", g.count),
    }
}

/// Normalize a display name for comparison: trim, lowercase, strip a
/// trailing parenthesized suffix (e.g. "(2018 Remaster)"), strip a trailing
/// " - suffix", and strip a leading article ("the/a/an").
fn normalize_name(name: &str) -> String {
    let mut s = name.trim().to_lowercase();
    loop {
        if !s.is_empty() && s.ends_with(')') {
            if let Some(close) = s.rfind(')') {
                if let Some(open) = s.rfind('(') {
                    if open < close {
                        s = s[..open].trim_end().to_string();
                        continue;
                    }
                }
            }
        }
        break;
    }
    if let Some(idx) = s.rfind(" - ") {
        s = s[..idx].trim_end().to_string();
    }
    for a in ["the ", "a ", "an "] {
        if let Some(rest) = s.strip_prefix(a) {
            s = rest.trim_start().to_string();
            break;
        }
    }
    s
}

/// Strength of a name's match against the normalized needle:
/// 2 = equal, 1 = starts with (query of 2+ characters), None = no match.
fn name_match_strength(name: &str, needle: &str) -> Option<u8> {
    if needle.is_empty() { return None; }
    let n = normalize_name(name);
    if n.is_empty() { return None; }
    if n == needle { return Some(2); }
    if needle.chars().count() >= 2 && n.starts_with(needle) { return Some(1); }
    None
}


/// Score a display-name (artist/album) group name against the needle.
/// Match songs against the needle: returns (index, score), best first.
fn fuzzy_song_matches_cached(items: &[MediaItem], needle: &str, haystacks: &[String]) -> Vec<(usize, u32)> {
    if needle.is_empty() {
        return items.iter().enumerate().map(|(i, _)| (i, 0)).collect();
    }
    let mut m = Matcher::new(Config::DEFAULT);
    let p = Pattern::parse(needle, CaseMatching::Ignore, Normalization::Smart);
    let mut buf: Vec<char> = Vec::new();
    let mut out = Vec::new();
    for (i, hay) in haystacks.iter().enumerate() {
        if let Some(score) = fuzzy_score(&mut m, &p, hay, &mut buf) {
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

fn group_by_artist(items: &[MediaItem], g: &Grouping, needle: &str) -> Vec<Grouped> {
    let mut map: HashMap<String, (String, usize)> = HashMap::new();
    for it in items {
        let canon = g.artist_key(it);
        if canon.is_empty() { continue; }
        let entry = map.entry(canon.clone()).or_insert((g.artist_display(it), 0));
        entry.1 += 1;
    }
    let mut out: Vec<Grouped> = map.into_iter()
        .filter(|(canon, (d, _))| needle.is_empty() || fuzzy_display_matches(needle, d, canon))
        .map(|(canon, (display, count))| Grouped { label: display, count, canonical: canon, artist: None, year: None })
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

fn group_by_album(items: &[MediaItem], g: &Grouping, needle: &str) -> Vec<Grouped> {
    let mut map: HashMap<String, (String, String, usize, Option<i32>)> = HashMap::new();
    for it in items {
        let canon = g.album_key(it);
        if canon.is_empty() { continue; }
        let entry = map.entry(canon.clone()).or_insert((g.album_display(it), g.artist_display(it), 0, None));
        entry.2 += 1;
        if let Some(y) = it.year {
            entry.3 = Some(match entry.3 { Some(best) => best.min(y), None => y });
        }
    }
    let mut out: Vec<Grouped> = map.into_iter()
        // Match/score the album NAME only: the composite canon contains the
        // artist, which must not make an unrelated album "match".
        .filter(|(_, (d, _, _, _))| needle.is_empty() || fuzzy_display_matches(needle, d, d))
        .map(|(canon, (display, artist, count, year))| Grouped { label: display, count, canonical: canon, artist: Some(artist), year })
        .collect();
    if needle.is_empty() {
        // Chronological: dated albums first, oldest first; undated last.
        out.sort_by(|a, b| a.year.unwrap_or(i32::MAX).cmp(&b.year.unwrap_or(i32::MAX))
            .then(a.label.to_lowercase().cmp(&b.label.to_lowercase())));
    } else {
        out.sort_by(|a, b| {
            let sa = display_score(needle, a.label.as_str(), a.label.as_str());
            let sb = display_score(needle, b.label.as_str(), b.label.as_str());
            sb.cmp(&sa).then(a.label.to_lowercase().cmp(&b.label.to_lowercase()))
        });
    }
    out
}

fn queue_view(queue: Option<&crate::queue::Queue>, source_filter: &SourceSet, needle: &str) -> Vec<ViewRow> {
    let needle = needle.trim().to_lowercase();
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
        .filter(|(_, it)| source_filter.contains_item(it))
        .filter(|(_, it)| {
            needle.is_empty() || it.title.to_lowercase().contains(&needle)
                || it.artist.to_lowercase().contains(&needle)
                || it.album.to_lowercase().contains(&needle)
        })
        .map(|(i, it)| {
            let detail = format!("{} · {}", artist_display(it), album_display_raw(it));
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
        // Every entry is excluded or filtered out — show the hint instead of an empty pane.
        if q.items.is_empty() {
            return vec![ViewRow {
                kind: RowKind::Header,
                label: "queue is empty — a adds the selected song".to_string(),
                detail: String::new(),
                item_idx: None,
                queue_idx: None,
                drill: None,
            }];
        }
        if !needle.is_empty() {
            return vec![ViewRow {
                kind: RowKind::Header,
                label: format!("no queued tracks match '{needle}'"),
                detail: String::new(),
                item_idx: None,
                queue_idx: None,
                drill: None,
            }];
        }
        return vec![ViewRow {
            kind: RowKind::Header,
            label: "no queued sources selected — Tab the library row to restore".to_string(),
            detail: String::new(),
            item_idx: None,
            queue_idx: None,
            drill: None,
        }];
    }
    rows
}

/// The library's visible items and the grouping over them, plus the
/// mapping back to positions in the full item list. Cached across
/// keystrokes by `App` — the content only changes when the library does,
/// not when the needle moves.
pub(crate) struct Prepared {
    pub keep: Vec<usize>,
    pub items: Vec<MediaItem>,
    pub grouping: Grouping,
    pub artists: Vec<Grouped>,
    pub albums: Vec<Grouped>,
    pub songs_haystack: Vec<String>,
    pub source_filter: crate::source_set::SourceSet,
    pub favorites_only: bool,
    pub favorites: std::collections::HashSet<String>,
}

pub(crate) fn prepare(
    items: &[MediaItem],
    filter: &SourceSet,
    favorites_only: bool,
    favorites: &std::collections::HashSet<String>,
) -> Prepared {
    let keep: Vec<usize> = items.iter().enumerate()
        .filter(|(_, it)| filter.contains_item(it))
        .map(|(i, _)| i)
        .collect();
    let keep: Vec<usize> = if favorites_only {
        keep.into_iter().filter(|&i| favorites.contains(&items[i].id)).collect()
    } else { keep };
    let keep = if filter.is_empty() { Vec::new() } else { keep };
    let prepared_items: Vec<MediaItem> = keep.iter().map(|&i| items[i].clone()).collect();
    let grouping = Grouping::new(&prepared_items);
    let artists = group_by_artist(&prepared_items, &grouping, "");
    let albums = group_by_album(&prepared_items, &grouping, "");
    let songs_haystack = prepared_items.iter()
        .map(|it| format!("{} {} {}", it.title, it.artist, it.album))
        .collect();
    Prepared { keep, items: prepared_items, grouping, artists, albums, songs_haystack, source_filter: *filter, favorites_only, favorites: favorites.clone() }
}

#[cfg(test)]
pub fn view(
    items: &[MediaItem],
    nav: &Nav,
    queue: Option<&crate::queue::Queue>,
    playlists: &[crate::db::PlaylistSummary],
    playlist_items: &std::collections::HashMap<String, Vec<String>>,
    filter: &SourceSet,
    favorites: &std::collections::HashSet<String>,
) -> Vec<ViewRow> {
    let prep = prepare(items, filter, nav.section == Section::Favorites, favorites);
    rows(&prep, items, nav, queue, playlists, playlist_items, filter)
}

pub(crate) fn rows(
    prep: &Prepared,
    full_items: &[MediaItem],
    nav: &Nav,
    queue: Option<&crate::queue::Queue>,
    playlists: &[crate::db::PlaylistSummary],
    playlist_items: &std::collections::HashMap<String, Vec<String>>,
    filter: &SourceSet,
) -> Vec<ViewRow> {
    if nav.section == Section::Queue {
        let needle = nav.search.trim().to_lowercase();
        return queue_view(queue, filter, &needle);
    }
    if filter.is_empty() {
        return vec![ViewRow {
            kind: RowKind::Header,
            label: "no sources selected — Tab the library row to restore".to_string(),
            detail: String::new(), item_idx: None, queue_idx: None, drill: None,
        }];
    }
    let visible_playlists: Vec<crate::db::PlaylistSummary> = playlists.iter()
        .filter(|p| filter.playlist_visible(&p.source_type))
        .cloned()
        .collect();
    if nav.section == Section::Playlists && nav.search.trim().is_empty() {
        return playlist_view(full_items, nav, &visible_playlists, playlist_items);
    }
    let mut rows = build_rows(prep, nav, &visible_playlists);
    for row in rows.iter_mut() {
        if let Some(i) = row.item_idx.take() {
            row.item_idx = prep.keep.get(i).copied();
        }
    }
    rows
}

/// Build the non-queue rows for the given (filtered) items.
fn build_rows(
    prep: &Prepared,
    nav: &Nav,
    playlists: &[crate::db::PlaylistSummary],
) -> Vec<ViewRow> {
    let needle = nav.search.trim().to_lowercase();
    // Search is global: every section shows every category, with the top
    // matches ranked artist/album first and songs included everywhere.
    if !needle.is_empty() {
        return search_view(&prep.items, &prep.grouping, &needle, playlists, &prep.artists, &prep.albums, &prep.songs_haystack);
    }
    if matches!(nav.drill, Some(Drill::Artist(_)) | Some(Drill::Album(_))) {
        return song_view(&prep.items, &prep.grouping, nav);
    }
    match nav.section {
        Section::Songs | Section::Favorites => song_view(&prep.items, &prep.grouping, nav),
        Section::Queue => unreachable!("handled above"),
        Section::Playlists => unreachable!("handled above"),
        Section::Artists => {
            let mut groups = prep.artists.clone();
            match nav.artists_sort {
                NameOnlySort::Name => {}
                NameOnlySort::TrackCount => groups.sort_by(|a, b| b.count.cmp(&a.count).then(a.label.to_lowercase().cmp(&b.label.to_lowercase()))),
            }
            groups.into_iter().map(|g| {
                let detail = row_detail(&g);
                ViewRow {
                kind: RowKind::Artist,
                label: g.label,
                detail,
                item_idx: None,
                queue_idx: None,
                drill: Some(Drill::Artist(g.canonical)),
                }
            }).collect()
        }
        Section::Albums => {
            let mut groups = prep.albums.clone();
            match nav.albums_sort {
                NameOnlySort::Name => {}
                NameOnlySort::TrackCount => groups.sort_by(|a, b| b.count.cmp(&a.count).then(a.label.to_lowercase().cmp(&b.label.to_lowercase()))),
            }
            groups.into_iter().map(|g| {
                let detail = row_detail(&g);
                ViewRow {
                kind: RowKind::Album,
                label: album_label(&g.label, g.year),
                detail,
                item_idx: None,
                queue_idx: None,
                drill: Some(Drill::Album(g.canonical)),
                }
            }).collect()
        }
    }
}


fn search_view(items: &[MediaItem], _grouping: &Grouping, needle_raw: &str, playlists: &[crate::db::PlaylistSummary], artists_all: &[Grouped], albums_all: &[Grouped], songs_haystack: &[String]) -> Vec<ViewRow> {
    let needle = normalize_name(needle_raw);
    let mut rows: Vec<ViewRow> = Vec::new();

    // Top matches: rows whose own name equals the query (ignoring case,
    // a trailing "(...)" / " - suffix" and a leading article) or starts
    // with it (queries of 2+ characters). Capped at 8 and ordered by
    // match strength, then artist, album, playlist, song on ties.
    let mut tops: Vec<(u8, u8, String, ViewRow)> = Vec::new(); // (strength, kind_order, tie_label, row)
    {
        // Artists
        for g in artists_all {
            if let Some(s) = name_match_strength(&g.label, &needle) {
                tops.push((s, 0, g.label.to_lowercase(), ViewRow {
                    kind: RowKind::Artist,
                    label: g.label.clone(),
                    detail: row_detail(g),
                    item_idx: None, queue_idx: None,
                    drill: Some(Drill::Artist(g.canonical.clone())),
                }));
            }
        }
        // Albums
        for g in albums_all {
            if let Some(s) = name_match_strength(&g.label, &needle) {
                tops.push((s, 1, g.label.to_lowercase(), ViewRow {
                    kind: RowKind::Album,
                    label: album_label(&g.label, g.year),
                    detail: row_detail(g),
                    item_idx: None, queue_idx: None,
                    drill: Some(Drill::Album(g.canonical.clone())),
                }));
            }
        }
        // Playlists
        for p in playlists {
            if let Some(s) = name_match_strength(&p.name, &needle) {
                tops.push((s, 2, p.name.to_lowercase(), ViewRow {
                    kind: RowKind::Playlist,
                    label: p.name.clone(),
                    detail: format!("{} track{} · {}", p.count, if p.count == 1 { "" } else { "s" }, playlist_source_label(&p.source_type)),
                    item_idx: None, queue_idx: None,
                    drill: Some(Drill::Playlist(p.id.clone())),
                }));
            }
        }
        // Songs
        for (i, it) in items.iter().enumerate() {
            if let Some(s) = name_match_strength(&it.title, &needle) {
                tops.push((s, 3, it.title.to_lowercase(), ViewRow {
                    kind: RowKind::Song,
                    label: it.title.clone(),
                    detail: format!("{} · {}", artist_display(it), album_display_raw(it)),
                    item_idx: Some(i), queue_idx: None,
                    drill: None,
                }));
            }
        }
    }
    tops.sort_by(|(sa, ka, la, _), (sb, kb, lb, _)| sb.cmp(sa).then(ka.cmp(kb)).then(la.cmp(lb)));
    let top_count = tops.len().min(8);
    let mut top_song_idxs = std::collections::HashSet::new();
    let mut top_artist_canons = std::collections::HashSet::new();
    let mut top_album_canons = std::collections::HashSet::new();
    let mut top_playlist_ids = std::collections::HashSet::new();
    if top_count > 0 {
        rows.push(ViewRow { kind: RowKind::Header, label: "top matches".to_string(), detail: String::new(), item_idx: None, queue_idx: None, drill: None });
        for (_, _, _, row) in tops.iter().take(top_count) {
            match row.kind {
                RowKind::Song => { if let Some(i) = row.item_idx { top_song_idxs.insert(i); } }
                RowKind::Artist => { if let Some(Drill::Artist(c)) = &row.drill { top_artist_canons.insert(c.clone()); } }
                RowKind::Album => { if let Some(Drill::Album(c)) = &row.drill { top_album_canons.insert(c.clone()); } }
                RowKind::Playlist => { if let Some(Drill::Playlist(id)) = &row.drill { top_playlist_ids.insert(id.clone()); } }
                _ => {}
            }
            rows.push(row.clone());
        }
    }
    let top_exists = top_count > 0;

    // Songs section (fuzzy matches not already in the top block).
    let scored = fuzzy_song_matches_cached(items, &needle, songs_haystack);
    let song_title = |i: usize| items[i].title.to_lowercase();
    let mut scored: Vec<(usize, u32)> = scored;
    if !needle.is_empty() {
        scored.sort_by(|(a, sa), (b, sb)| sb.cmp(sa).then(song_title(*a).cmp(&song_title(*b))));
    }
    let song_idxs: Vec<usize> = scored.into_iter().map(|(i, _)| i).filter(|i| !top_song_idxs.contains(i)).collect();
    if !(top_exists && song_idxs.is_empty()) {
        rows.push(ViewRow { kind: RowKind::Header, label: format!("songs ({})", song_idxs.len()), detail: String::new(), item_idx: None, queue_idx: None, drill: None });
        for i in song_idxs {
            let it = &items[i];
            rows.push(ViewRow {
                kind: RowKind::Song,
                label: it.title.clone(),
                detail: format!("{} · {}", artist_display(it), album_display_raw(it)),
                item_idx: Some(i), queue_idx: None, drill: None,
            });
        }
    }

    // Artists section (not already in the top block).
    let mut artists: Vec<Grouped> = artists_all.iter()
        .filter(|g| !top_artist_canons.contains(&g.canonical))
        .filter(|g| needle.is_empty() || fuzzy_display_matches(&needle, &g.label, &g.canonical))
        .cloned()
        .collect();
    artists.sort_by(|a, b| {
        let sa = display_score(&needle, a.label.as_str(), a.canonical.as_str());
        let sb = display_score(&needle, b.label.as_str(), b.canonical.as_str());
        sb.cmp(&sa).then(a.label.to_lowercase().cmp(&b.label.to_lowercase()))
    });
    if !(top_exists && artists.is_empty()) {
        rows.push(ViewRow { kind: RowKind::Header, label: format!("artists ({})", artists.len()), detail: String::new(), item_idx: None, queue_idx: None, drill: None });
        for g in artists {
            let detail = row_detail(&g);
            rows.push(ViewRow {
                kind: RowKind::Artist,
                label: g.label,
                detail,
                item_idx: None, queue_idx: None,
                drill: Some(Drill::Artist(g.canonical)),
            });
        }
    }

    // Albums section (not already in the top block).
    let mut albums: Vec<Grouped> = albums_all.iter()
        .filter(|g| !top_album_canons.contains(&g.canonical))
        .filter(|g| needle.is_empty() || fuzzy_display_matches(&needle, &g.label, &g.label))
        .cloned()
        .collect();
    albums.sort_by(|a, b| {
        let sa = display_score(&needle, a.label.as_str(), a.label.as_str());
        let sb = display_score(&needle, b.label.as_str(), b.label.as_str());
        sb.cmp(&sa).then(a.label.to_lowercase().cmp(&b.label.to_lowercase()))
    });
    if !(top_exists && albums.is_empty()) {
        rows.push(ViewRow { kind: RowKind::Header, label: format!("albums ({})", albums.len()), detail: String::new(), item_idx: None, queue_idx: None, drill: None });
        for g in albums {
            let detail = row_detail(&g);
            rows.push(ViewRow {
                kind: RowKind::Album,
                label: album_label(&g.label, g.year),
                detail,
                item_idx: None, queue_idx: None,
                drill: Some(Drill::Album(g.canonical)),
            });
        }
    }

    // Playlists section (searchable; not already in the top block).
    let mut playlist_matches: Vec<(&crate::db::PlaylistSummary, u32)> = playlists.iter()
        .filter(|p| fuzzy_display_matches(&needle, p.name.as_str(), p.name.as_str()))
        .map(|p| (p, display_score(&needle, p.name.as_str(), p.name.as_str())))
        .filter(|(p, _)| !top_playlist_ids.contains(&p.id))
        .collect();
    playlist_matches.sort_by(|(a, sa), (b, sb)| sb.cmp(sa).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    if !(top_exists && playlist_matches.is_empty()) {
        rows.push(ViewRow { kind: RowKind::Header, label: format!("playlists ({})", playlist_matches.len()), detail: String::new(), item_idx: None, queue_idx: None, drill: None });
        for (p, _) in playlist_matches {
            rows.push(ViewRow {
                kind: RowKind::Playlist,
                label: p.name.clone(),
                detail: format!("{} track{} · {}", p.count, if p.count == 1 { "" } else { "s" }, playlist_source_label(&p.source_type)),
                item_idx: None, queue_idx: None,
                drill: Some(Drill::Playlist(p.id.clone())),
            });
        }
    }

    rows
}

/// Order tracks within a group by the effective sort (the drill's chosen
/// sort, with the album-drill track default). Extracted so the flat song
/// view and the artist-drill group sort agree exactly.
pub(crate) fn sort_cmp(effective_sort: SongSort, ia: &MediaItem, ib: &MediaItem) -> Ordering {
    match effective_sort {
        SongSort::Title => ia.title.to_lowercase().cmp(&ib.title.to_lowercase()),
        SongSort::Track => track_order_cmp(ia, ib),
        SongSort::Artist => ia.artist.to_lowercase().cmp(&ib.artist.to_lowercase())
            .then(ia.title.to_lowercase().cmp(&ib.title.to_lowercase())),
        SongSort::Album => ia.album.to_lowercase().cmp(&ib.album.to_lowercase())
            .then(ia.title.to_lowercase().cmp(&ib.title.to_lowercase())),
        SongSort::Duration => ia.duration_secs.cmp(&ib.duration_secs),
    }
}

/// Numbered tracks sort first by disc then track (missing disc counts as 1);
/// unnumbered tracks follow, each by title.
pub(crate) fn track_order_cmp(ia: &MediaItem, ib: &MediaItem) -> Ordering {
    let rank = |it: &MediaItem| if it.disc_no.is_some() || it.track_no.is_some() { 0u8 } else { 1u8 };
    rank(ia).cmp(&rank(ib))
        .then((ia.disc_no.unwrap_or(1), ia.track_no.unwrap_or(1))
            .cmp(&(ib.disc_no.unwrap_or(1), ib.track_no.unwrap_or(1))))
        .then(ia.title.to_lowercase().cmp(&ib.title.to_lowercase()))
}

fn song_view(items: &[MediaItem], grouping: &Grouping, nav: &Nav) -> Vec<ViewRow> {
    let in_drill = matches!(nav.drill, Some(Drill::Album(_)) | Some(Drill::Artist(_)));
    // In a drill the effective order is the drill's chosen sort;
    // outside it, Track is never offered and Title is the default.
    let effective_sort = if !in_drill && matches!(nav.song_sort, SongSort::Track) {
        SongSort::Title
    } else if in_drill && nav.song_sort == SongSort::Album {
        // Track is the default in a drill; Album makes no sense
        // there, so treat it as track.
        SongSort::Track
    } else {
        nav.song_sort
    };
    let mut idxs: Vec<usize> = (0..items.len()).collect();
    idxs.sort_by(|&a, &b| sort_cmp(effective_sort, &items[a], &items[b]));
    let mut rows = Vec::new();
    if let Some(dr) = &nav.drill {
        rows.push(ViewRow {
            kind: RowKind::Header,
            label: "◂ back".to_string(),
            detail: drill_detail(dr),
            item_idx: None,
            queue_idx: None,
            drill: None,
        });
    }

    if let Some(Drill::Artist(a)) = &nav.drill {
        // The artist view groups by album: the albums sorted chronologically
        // (dated albums oldest-first, undated last), tracks within each album
        // in the effective sort order. Collapsed albums render their header
        // only.
        let mut groups: Vec<(String, String, Option<i32>, Vec<usize>)> = Vec::new();
        let mut group_idx: HashMap<String, usize> = HashMap::new();
        for (i, it) in items.iter().enumerate() {
            if grouping.artist_key(it) != *a { continue; }
            let canon = grouping.album_key(it);
            let empty_album = canon.is_empty();
            let key = if empty_album { "(unknown album)".to_string() } else { canon };
            let display = if empty_album { "(unknown album)".to_string() } else { grouping.album_display(it) };
            let g_idx = match group_idx.get(&key) {
                Some(&j) => j,
                None => {
                    let j = groups.len();
                    groups.push((key.clone(), display, None, Vec::new()));
                    group_idx.insert(key, j);
                    j
                }
            };
            if let Some(y) = it.year {
                let year = &mut groups[g_idx].2;
                *year = Some(match *year { Some(best) => best.min(y), None => y });
            }
            groups[g_idx].3.push(i);
        }
        for (_, _, _, group_idxs) in &mut groups {
            group_idxs.sort_by(|&x, &y| sort_cmp(effective_sort, &items[x], &items[y]));
        }
        groups.sort_by(|a, b| a.2.unwrap_or(i32::MAX).cmp(&b.2.unwrap_or(i32::MAX))
            .then(a.1.to_lowercase().cmp(&b.1.to_lowercase())));
        for (_, display, year, group_idxs) in &groups {
            let label = album_label(display, *year);
            let collapsed = nav.collapsed_albums.contains(&label);
            rows.push(ViewRow {
                kind: RowKind::Header,
                label: label.clone(),
                detail: String::new(),
                item_idx: None,
                queue_idx: None,
                drill: None,
            });
            if collapsed { continue; }
            for &i in group_idxs {
                let it = &items[i];
                rows.push(ViewRow {
                    kind: RowKind::Song,
                    label: it.title.clone(),
                    detail: format!("{} · {}", artist_display(it), album_display_raw(it)),
                    item_idx: Some(i),
                    queue_idx: None,
                    drill: None,
                });
            }
        }
        return rows;
    }

    if let Some(Drill::Album(al)) = &nav.drill {
        idxs.retain(|&i| grouping.album_key(&items[i]) == *al);
    }

    for &i in &idxs {
        let it = &items[i];
        rows.push(ViewRow {
            kind: RowKind::Song,
            label: it.title.clone(),
            detail: format!("{} · {}", artist_display(it), album_display_raw(it)),
            item_idx: Some(i),
            queue_idx: None,
            drill: None,
        });
    }
    rows
}

fn playlist_source_label(source_type: &str) -> String {
    match source_type {
        "apple_music" => "apple".to_string(),
        "youtube_music" => "youtube music".to_string(),
        "local" => "local".to_string(),
        // Unknown sources fail open (shown), so show the real name rather
        // than a misleading local label.
        other => other.to_string(),
    }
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
                    detail: format!("{} · {}", artist_display(it), album_display_raw(it)),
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
            file_path: None, art_path: None, music_id: None, catalog_id: None, disc_no: None, track_no: None, album_artist: None,
        yt_video_id: None,
        thumbnail_url: None,
        ytm_playback_url: None,
        link_id: None,
        year: None,
        group_sources: Vec::new(),
        }
    }

    fn numbered(title: &str, album: &str, disc: u32, track: u32) -> MediaItem {
        let mut it = item(title, "artist", album, 60);
        it.disc_no = Some(disc);
        it.track_no = Some(track);
        it
    }

    fn artists_rows(nav: &Nav, items: &[MediaItem]) -> Vec<(String, usize)> {
        let rows = view(items, nav, None, &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        rows.into_iter().filter(|r| r.kind == RowKind::Artist)
            .map(|r| {
                // row detail comes from row_detail: "N track[s] \u{00b7}"
                let count: usize = r.detail.split_whitespace().next().unwrap_or("0").parse().unwrap_or(0);
                (r.label, count)
            })
            .collect()
    }

    #[test]
    fn artists_collapse_to_modal_track_artist_within_one_album() {
        // A single album whose tracks carry near-identical artist strings
        // ("2 Chainz" vs "2 Chainz & Lil Wayne" vs …) collapses to ONE
        // artist row, using the album's modal artist.
        let items = vec![
            item("a", "2 Chainz & Lil Wayne", "Welcome 2 Collegrove", 10),
            item("b", "2 Chainz & Lil Wayne", "Welcome 2 Collegrove", 10),
            item("c", "2 Chainz, Lil Wayne & 21 Savage", "Welcome 2 Collegrove", 10),
        ];
        let nav = Nav { section: Section::Artists, ..Nav::default() };
        let rows = artists_rows(&nav, &items);
        assert_eq!(rows, vec![("2 Chainz & Lil Wayne".to_string(), 3)]);
    }

    #[test]
    fn artists_keep_distinct_artists_with_no_lineage_within_one_album() {
        // Two unrelated artists in one album name are NOT collapsed —
        // the modal may only stand in for one lineage.
        let items = vec![
            item("a", "Ada Artist", "Live", 10),
            item("b", "Bo Band", "Live", 10),
        ];
        let nav = Nav { section: Section::Artists, ..Nav::default() };
        let rows = artists_rows(&nav, &items);
        assert_eq!(rows.len(), 2, "expected two artist rows, got {rows:?}");
    }

    #[test]
    fn artists_collapse_all_tracks_in_an_album() {
        // The modal artist wins for the whole album, not just the modal
        // volume of the tracks.
        let items = vec![
            item("a", "PARTYNEXTDOOR & Drake", "$ome $exy $ongs 4 U", 10),
            item("b", "PARTYNEXTDOOR & Drake", "$ome $exy $ongs 4 U", 10),
            item("c", "PARTYNEXTDOOR & Drake", "$ome $exy $ongs 4 U", 10),
            item("d", "Drake", "$ome $exy $ongs 4 U", 10),
            item("e", "PARTYNEXTDOOR, Drake & Chino Pacas", "$ome $exy $ongs 4 U", 10),
            item("f", "PARTYNEXTDOOR, Drake & Yebba", "$ome $exy $ongs 4 U", 10),
            item("g", "Pimmie, PARTYNEXTDOOR & Drake", "$ome $exy $ongs 4 U", 10),
        ];
        let nav = Nav { section: Section::Artists, ..Nav::default() };
        let rows = artists_rows(&nav, &items);
        assert_eq!(rows, vec![("PARTYNEXTDOOR & Drake".to_string(), 7)]);
    }

    #[test]
    fn albums_collapse_discs_and_various_artists_markers_kept_separate() {
        // (Disc N) variants of the same album collapse into one row.
        let items = vec![
            item("a", "Buck-Tick", "-Devil and Freud- Climax Together 2004 (Disc 1)", 10),
            item("b", "Buck-Tick", "-Devil and Freud- Climax Together 2004 (Disc 2)", 10),
        ];
        let nav = Nav { section: Section::Albums, ..Nav::default() };
        let rows = view(&items, &nav, None, &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        let albums: Vec<&str> = rows.iter().filter(|r| r.kind == RowKind::Album).map(|r| r.label.as_str()).collect();
        assert_eq!(albums, vec!["-Devil and Freud- Climax Together 2004"]);
    }

    #[test]
    fn albums_collapse_across_track_artist_variations() {
        // One real album whose track artists differ collapses to one
        // album row (the album artist wins for the whole album).
        let items = vec![
            item("a", "Drake", "$ome $exy $ongs 4 U", 10),
            item("b", "PARTYNEXTDOOR & Drake", "$ome $exy $ongs 4 U", 10),
            item("c", "PARTYNEXTDOOR, Drake & Chino Pacas", "$ome $exy $ongs 4 U", 10),
        ];
        let nav = Nav { section: Section::Albums, ..Nav::default() };
        let rows = view(&items, &nav, None, &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        let albums: Vec<&str> = rows.iter().filter(|r| r.kind == RowKind::Album).map(|r| r.label.as_str()).collect();
        assert_eq!(albums, vec!["$ome $exy $ongs 4 U"]);
    }

    #[test]
    fn artists_with_various_artists_tag_keep_track_artist_identity() {
        let mut a = item("a", "Artist A", "Various", 10);
        a.album_artist = Some("Various Artists".into());
        let mut b = item("b", "Artist B", "Various", 10);
        b.album_artist = Some("Various Artists".into());
        let nav = Nav { section: Section::Artists, ..Nav::default() };
        let rows = artists_rows(&nav, &[a, b]);
        assert_eq!(rows.len(), 2, "expected two distinct artists, got {rows:?}");
    }

    #[test]
    fn album_drill_sorts_by_disc_then_track_number() {
        let items = vec![
            numbered("z third", "al", 1, 3),
            numbered("a first", "al", 1, 1),
            numbered("b second", "al", 1, 2),
            numbered("b disc 2", "al", 2, 1),
        ];
        let nav = Nav {
            section: Section::Albums,
            drill: Some(Drill::Album("al\u{1f}artist".to_string())),
            song_sort: SongSort::Track,
            ..Nav::default()
        };
        let rows = view(&items, &nav, None, &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        let labels: Vec<&str> = rows.iter().filter(|r| r.kind == RowKind::Song).map(|r| r.label.as_str()).collect();
        assert_eq!(labels, vec!["a first", "b second", "z third", "b disc 2"]);
    }

    #[test]
    fn album_drill_sorts_unnumbered_after_numbered_by_title() {
        let mut unnum_a = item("bravo unnumbered", "artist", "al", 60);
        unnum_a.track_no = None;
        let mut unnum_b = item("alpha unnumbered", "artist", "al", 60);
        unnum_b.disc_no = None;
        let items = vec![
            numbered("numbered third", "al", 1, 3),
            unnum_a,
            unnum_b,
            numbered("numbered first", "al", 1, 1),
        ];
        let nav = Nav {
            section: Section::Albums,
            drill: Some(Drill::Album("al\u{1f}artist".to_string())),
            song_sort: SongSort::Track,
            ..Nav::default()
        };
        let rows = view(&items, &nav, None, &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        let labels: Vec<&str> = rows.iter().filter(|r| r.kind == RowKind::Song).map(|r| r.label.as_str()).collect();
        assert_eq!(labels, vec!["numbered first", "numbered third", "alpha unnumbered", "bravo unnumbered"]);
    }

    #[test]
    fn track_order_is_not_offered_outside_album_drills() {
        let items = vec![
            numbered("bravo", "al", 1, 2),
            numbered("alpha", "al", 1, 5),
        ];
        // Outside a drill, song_sort=Track falls back to title order.
        let nav = Nav {
            section: Section::Songs,
            song_sort: SongSort::Track,
            ..Nav::default()
        };
        let rows = view(&items, &nav, None, &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        let labels: Vec<&str> = rows.iter().filter(|r| r.kind == RowKind::Song).map(|r| r.label.as_str()).collect();
        assert_eq!(labels, vec!["alpha", "bravo"]);
    }

    #[test]
    fn song_sort_cycle_is_track_title_artist_duration_inside_album_drill() {
        let mut s = SongSort::Track;
        let mut seq = vec![s];
        for _ in 0..4 { s = s.next_in_drill(); seq.push(s); }
        assert_eq!(seq, vec![SongSort::Track, SongSort::Title, SongSort::Artist, SongSort::Duration, SongSort::Track]);
    }

    #[test]
    fn song_sort_cycle_stays_title_artist_album_duration_outside_album_drill() {
        let mut s = SongSort::Title;
        let mut seq = vec![s];
        for _ in 0..4 { s = s.next(); seq.push(s); }
        assert_eq!(seq, vec![SongSort::Title, SongSort::Artist, SongSort::Album, SongSort::Duration, SongSort::Title]);
    }

    #[test]
    fn artists_grouped_by_album_artist_with_track_artist_fallback() {
        let mut a = item("a", "Chris Martin", "A", 10);
        a.album_artist = Some("Queen".into());
        let mut b = item("b", "Freddie Mercury", "B", 20);
        b.album_artist = Some("Queen".into());
        let c = item("c", "Other", "C", 30);
        let nav = Nav { section: Section::Artists, ..Nav::default() };
        let rows = view(&[a, b, c], &nav, None, &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, vec!["Other", "Queen"]);
    }

    #[test]
    fn artists_fall_back_to_track_artist_for_various_artists_markers() {
        let mut a = item("a", "Artist One", "A", 10);
        a.album_artist = Some("Various Artists".into());
        let mut b = item("b", "Artist Two", "B", 20);
        b.album_artist = Some("va".into());
        let nav = Nav { section: Section::Artists, ..Nav::default() };
        let rows = view(&[a, b], &nav, None, &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, vec!["Artist One", "Artist Two"]);
    }

    #[test]
    fn albums_collapse_disc_suffix_with_fullwidth_digits() {
        let items = vec![
            item("a", "buck-tick", "-Devil and Freud- Climax Together 2004 (Disc １)", 10),
            item("b", "buck-tick", "-Devil and Freud- Climax Together 2004 (Disc ２)", 10),
        ];
        let nav = Nav { section: Section::Albums, ..Nav::default() };
        let rows = view(&items, &nav, None, &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        let albums: Vec<&str> = rows.iter().filter(|r| r.kind == RowKind::Album).map(|r| r.label.as_str()).collect();
        assert_eq!(albums, vec!["-Devil and Freud- Climax Together 2004"]);
    }

    #[test]
    fn artist_fold_keeps_non_ascii_scripts_distinct() {
        // Two CJK-titled artists with the same latin-folded key used to
        // collapse into one row; they must stay distinct.
        let items = vec![
            item("a", "アルカディア", "A", 10),
            item("b", "ウスノー", "B", 20),
        ];
        let nav = Nav { section: Section::Artists, ..Nav::default() };
        let rows = view(&items, &nav, None, &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels.len(), 2);
        assert!(labels.contains(&"アルカディア"));
        assert!(labels.contains(&"ウスノー"));
    }

    #[test]
    fn artists_collapse_non_ascii_album_artist_lineage() {
        let mut a = item("a", "Artist One", "A", 10);
        a.album_artist = Some("アルカディア".into());
        let mut b = item("b", "Artist Two", "B", 20);
        b.album_artist = Some("アルカディア".into());
        let nav = Nav { section: Section::Artists, ..Nav::default() };
        let rows = view(&[a, b], &nav, None, &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, vec!["アルカディア"], "expected one CJK album artist, got {labels:?}");
    }

    #[test]
    fn album_artist_grouping_is_casefolded() {
        let mut a = item("a", "Artist A", "A", 10);
        a.album_artist = Some("Queen".into());
        let mut b = item("b", "Artist B", "B", 20);
        b.album_artist = Some("queen".into());
        let nav = Nav { section: Section::Artists, ..Nav::default() };
        let rows = view(&[a, b], &nav, None, &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, vec!["Queen"]);
    }

    #[test]
    fn groups_artists_with_counts() {
        let items = vec![
            item("a", "Artist One", "A", 10),
            item("b", "Artist One", "B", 20),
            item("c", "Artist Two", "C", 30),
        ];
        let nav = Nav::default();
        let rows = view(&items, &nav, None, &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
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
        let rows = view(&items, &nav, None, &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, vec!["Alpha", "Zeta"]);

        let drill_nav = Nav { section: Section::Songs, drill: Some(Drill::Artist("alpha".to_string())), ..Nav::default() };
        let drilled = view(&items, &drill_nav, None, &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        assert_eq!(drilled[0].kind, RowKind::Header, "back header first");
        assert_eq!(drilled[0].label, "◂ back");
        let songs: Vec<&str> = drilled.iter().filter(|r| r.kind == RowKind::Song).map(|r| r.label.as_str()).collect();
        assert_eq!(songs, vec!["b", "c"]);
        // Album headers group the songs: one album per header between back and the songs.
        assert!(drilled.iter().any(|r| r.kind == RowKind::Header && r.label == "B"));
        assert!(drilled.iter().any(|r| r.kind == RowKind::Header && r.label == "C"));
    }

    #[test]
    fn artist_album_section_drill_shows_songs() {
        let items = vec![
            item("a", "Zeta", "A", 10),
            item("b", "Alpha", "B", 20),
            item("c", "Alpha", "C", 30),
        ];
        let nav = Nav { section: Section::Artists, drill: Some(Drill::Artist("alpha".into())), ..Nav::default() };
        let rows = view(&items, &nav, None, &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        assert_eq!(rows[0].kind, RowKind::Header);
        assert_eq!(rows[0].label, "◂ back");
        let songs: Vec<&str> = rows.iter().filter(|r| r.kind == RowKind::Song).map(|r| r.label.as_str()).collect();
        assert_eq!(songs, vec!["b", "c"]);

        let nav = Nav { section: Section::Albums, drill: Some(Drill::Album("b\u{1f}alpha".into())), ..Nav::default() };
        let rows = view(&items, &nav, None, &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        assert_eq!(rows[0].kind, RowKind::Header);
        assert_eq!(rows[1].label, "b");
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn same_named_albums_under_different_artists_stay_separate() {
        let items = vec![
            item("t1", "Ada Artist", "Live", 60),
            item("t2", "Bo Band", "Live", 60),
            item("t3", "Ada Artist", "Live", 60),
        ];
        let rows = view(&items, &Nav { section: Section::Albums, ..Nav::default() }, None, &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        let albums: Vec<&ViewRow> = rows.iter().filter(|r| r.kind == RowKind::Album).collect();
        assert_eq!(albums.len(), 2, "two artists, one album name -> two album rows");
        let mut keys: Vec<String> = albums.iter().filter_map(|r| r.drill.as_ref().and_then(|d| match d { Drill::Album(k) => Some(k.clone()), _ => None })).collect();
        keys.sort();
        assert_eq!(keys, vec!["live\u{1f}ada artist".to_string(), "live\u{1f}bo band".to_string()]);
        // Drilled views pick the right tracks: Ada's Live has two, Bo's one.
        let nav = Nav { section: Section::Albums, drill: Some(Drill::Album("live\u{1f}bo band".to_string())), ..Nav::default() };
        let drilled = view(&items, &nav, None, &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        let labels: Vec<&str> = drilled.iter().filter(|r| r.kind == RowKind::Song).map(|r| r.label.as_str()).collect();
        assert_eq!(labels, vec!["t2"]);
    }

    #[test]
    fn search_in_a_group_section_lists_every_kind() {
        let items = vec![
            item("Hello World", "Some Artist", "Album X", 1),
            item("Other", "Hello Artist", "Y", 1),
            item("Third", "Z", "Hello Album", 1),
        ];
        let hm = std::collections::HashMap::new();
        for section in [Section::Albums, Section::Artists] {
            let nav = Nav { section, search: "hello".to_string(), ..Nav::default() };
            let rows = view(&items, &nav, None, &[], &hm, &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
            let song = rows.iter().filter(|r| r.kind == RowKind::Song).count();
            let artist = rows.iter().filter(|r| r.kind == RowKind::Artist).count();
            let album = rows.iter().filter(|r| r.kind == RowKind::Album).count();
            assert_eq!(song, 3, "songs from every section: {rows:?}");
            assert_eq!(artist, 1, "artists: {rows:?}");
            assert_eq!(album, 1, "albums: {rows:?}");
            let labels: Vec<&str> = rows.iter().filter(|r| r.kind != RowKind::Header).map(|r| r.label.as_str()).collect();
            let artist_pos = labels.iter().position(|l| *l == "Hello Artist").unwrap();
            let album_pos = labels.iter().position(|l| *l == "Hello Album").unwrap();
            let song_pos = labels.iter().position(|l| *l == "Hello World").unwrap();
            assert!(artist_pos < song_pos && album_pos < song_pos, "artist/album ranked above songs: {labels:?}");
        }
    }

    #[test]
    fn search_divides_by_kind() {
        let items = vec![
            item("Hello World", "Some Artist", "Album X", 1),
            item("Other", "Hello Artist", "Y", 1),
            item("Third", "Z", "Hello Album", 1),
        ];
        let nav = Nav { search: "hello".to_string(), ..Nav::default() };
        let rows = view(&items, &nav, None, &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        let headers: Vec<&str> = rows.iter().filter(|r| r.kind == RowKind::Header).map(|r| r.label.as_str()).collect();
        // Top matches (Hello Artist, Hello Album, Hello World) then the
        // remaining songs; the sections emptied by the top block are omitted.
        assert_eq!(headers, vec!["top matches", "songs (2)"]);
        let top_pos = rows.iter().position(|r| r.kind == RowKind::Header && r.label == "top matches").unwrap();
        let top_end = rows.iter().enumerate().skip(top_pos + 1)
            .find(|(_, r)| r.kind == RowKind::Header).map(|(i, _)| i).unwrap_or(rows.len());
        let top_labels: Vec<&str> = rows[top_pos + 1..top_end].iter().map(|r| r.label.as_str()).collect();
        assert_eq!(top_labels, vec!["Hello Artist", "Hello Album", "Hello World"]);
        let songs_header_pos = rows.iter().position(|r| r.kind == RowKind::Header && r.label.starts_with("songs")).unwrap();
        let song_labels: Vec<&str> = rows[songs_header_pos + 1..].iter().filter(|r| r.kind == RowKind::Song).map(|r| r.label.as_str()).collect();
        assert_eq!(song_labels, vec!["Other", "Third"]);
    }

    #[test]
    fn top_matches_ignores_case_suffix_and_article() {
        let items = vec![
            item("The Dreaming", "Kate Bush", "The Dreaming", 1),
            item("Other Track", "Kate Bush", "The Dreaming", 1),
            item("The Dreaming (2018 Remaster)", "Kate Bush", "The Dreaming (2018 Remaster)", 1),
            item("The Dreaming - Live (2018)", "Kate Bush", "The Dreaming - Live (2018)", 1),
        ];
        let nav = Nav { search: "the dreaming".to_string(), ..Nav::default() };
        let rows = view(&items, &nav, None, &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        assert!(rows.iter().any(|r| r.kind == RowKind::Header && r.label == "top matches"));
        // exact-ish matches (normalized): The Dreaming song AND Kate Bush
        // artist AND The Dreaming album, in artist/album/song order.
        let top_pos = rows.iter().position(|r| r.kind == RowKind::Header && r.label == "top matches").unwrap();
        let top_end = rows.iter().enumerate().skip(top_pos + 1)
            .find(|(_, r)| r.kind == RowKind::Header).map(|(i, _)| i).unwrap_or(rows.len());
        let top_labels: Vec<&str> = rows[top_pos + 1..top_end].iter().map(|r| r.label.as_str()).collect();
        assert!(top_labels.contains(&"The Dreaming"));
        assert!(!top_labels.contains(&"Kate Bush"));
    }

    #[test]
    fn playlists_are_searchable() {
        let items = vec![item("Hello World", "Some Artist", "Album X", 1)];
        let playlists: Vec<crate::db::PlaylistSummary> = vec![
            crate::db::PlaylistSummary { id: "pl1".to_string(), name: "Hello Playlist".to_string(), source_type: "local".to_string(), count: 3 },
            crate::db::PlaylistSummary { id: "pl2".to_string(), name: "Other Playlist".to_string(), source_type: "local".to_string(), count: 1 },
        ];
        let nav = Nav { search: "hello".to_string(), ..Nav::default() };
        let rows = view(&items, &nav, None, &playlists, &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        // Hello Playlist tops the block, and the remaining playlist does not repeat.
        let playlist_labels: Vec<&str> = rows.iter().filter(|r| r.kind == RowKind::Playlist).map(|r| r.label.as_str()).collect();
        assert_eq!(playlist_labels, vec!["Hello Playlist"]);
    }

    #[test]
    fn playlist_rows_label_the_real_source() {
        let playlists: Vec<crate::db::PlaylistSummary> = vec![
            crate::db::PlaylistSummary { id: "pl-apple".to_string(), name: "Apple Playlist".to_string(), source_type: "apple_music".to_string(), count: 2 },
            crate::db::PlaylistSummary { id: "pl-ytm".to_string(), name: "YTM Playlist".to_string(), source_type: "youtube_music".to_string(), count: 1 },
            crate::db::PlaylistSummary { id: "pl-local".to_string(), name: "Local Playlist".to_string(), source_type: "local".to_string(), count: 1 },
        ];
        let nav = Nav { section: Section::Playlists, ..Nav::default() };
        let rows = view(&[], &nav, None, &playlists, &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        let details: Vec<&str> = rows.iter().filter(|r| r.kind == RowKind::Playlist).map(|r| r.detail.as_str()).collect();
        assert!(details.iter().any(|d| d.contains("apple") && !d.contains("youtube")), "apple row: {details:?}");
        assert!(details.iter().any(|d| d.contains("youtube music")), "ytm row: {details:?}");
        assert!(details.iter().any(|d| d.contains("local") && !d.contains("apple") && !d.contains("youtube")), "local row: {details:?}");
    }

    #[test]
    fn top_matches_cap_and_order() {
        let items: Vec<MediaItem> = (0..12).map(|i| item(&format!("Hello {i:02}"), "Artist A", "Album A", 1)).collect();
        let nav = Nav { search: "hello".to_string(), ..Nav::default() };
        let rows = view(&items, &nav, None, &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        let top_pos = rows.iter().position(|r| r.kind == RowKind::Header && r.label == "top matches").unwrap();
        let top_end = rows.iter().enumerate().skip(top_pos + 1)
            .find(|(_, r)| r.kind == RowKind::Header).map(|(i, _)| i).unwrap_or(rows.len());
        let top_len = top_end - top_pos - 1;
        assert!(top_len <= 8, "top block capped at 8, got {top_len}");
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
            file_path: None, art_path: None, music_id: None, catalog_id: None, disc_no: None, track_no: None, album_artist: None,
        yt_video_id: None,
        thumbnail_url: None,
        ytm_playback_url: None,
        link_id: None,
        year: None,
        group_sources: Vec::new(),
        }
    }

    #[test]
    fn artist_drill_albums_dated_chronologically_with_year_in_label() {
        let mut items = vec![
            item("late-song", "alpha", "Late Album", 10),
            item("early-song", "alpha", "Early Album", 10),
            item("undated-song", "alpha", "Undated Album", 10),
        ];
        items[0].year = Some(2020);
        items[1].year = Some(1984);
        let nav = Nav { section: Section::Songs, drill: Some(Drill::Artist("alpha".to_string())), ..Nav::default() };
        let rows = view(&items, &nav, None, &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        let headers: Vec<&str> = rows.iter()
            .filter(|r| r.kind == RowKind::Header && !r.label.starts_with("◂"))
            .map(|r| r.label.as_str())
            .collect();
        assert_eq!(headers, vec!["Early Album (1984)", "Late Album (2020)", "Undated Album"]);
        let songs: Vec<&str> = rows.iter().filter(|r| r.kind == RowKind::Song).map(|r| r.label.as_str()).collect();
        assert_eq!(songs, vec!["early-song", "late-song", "undated-song"]);
    }

    #[test]
    fn artist_drill_collapsed_album_hides_its_songs() {
        let mut items = vec![
            item("early-song", "alpha", "Early Album", 10),
            item("late-song", "alpha", "Late Album", 10),
        ];
        items[0].year = Some(1984);
        items[1].year = Some(2020);
        let nav = Nav {
            section: Section::Songs,
            drill: Some(Drill::Artist("alpha".to_string())),
            collapsed_albums: std::collections::HashSet::from(["Early Album (1984)".to_string()]),
            ..Nav::default()
        };
        let rows = view(&items, &nav, None, &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        let songs: Vec<&str> = rows.iter().filter(|r| r.kind == RowKind::Song).map(|r| r.label.as_str()).collect();
        assert_eq!(songs, vec!["late-song"], "collapsed album's songs are hidden");
        assert!(rows.iter().any(|r| r.kind == RowKind::Header && r.label == "Early Album (1984)"), "collapsed header still shown");
    }

    #[test]
    fn albums_section_default_sort_is_chronological_with_year_label() {
        let mut items = vec![
            item("late-song", "alpha", "Late Album", 10),
            item("early-song", "alpha", "Early Album", 10),
            item("undated-song", "beta", "Undated Album", 10),
        ];
        items[0].year = Some(2020);
        items[1].year = Some(1984);
        items[2].year = None;
        let nav = Nav { section: Section::Albums, ..Nav::default() };
        let rows = view(&items, &nav, None, &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        let labels: Vec<&str> = rows.iter().filter(|r| r.kind == RowKind::Album).map(|r| r.label.as_str()).collect();
        assert_eq!(labels, vec!["Early Album (1984)", "Late Album (2020)", "Undated Album"]);
    }

    #[test]
    fn empty_queue_shows_header() {
        let items = vec![item("a", "x", "y", 1)];
        let nav = Nav { section: Section::Queue, ..Nav::default() };
        let rows = view(&items, &nav, None, &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].kind, RowKind::Header);
        assert!(rows[0].label.contains("queue is empty"));
    }

    #[test]
    fn queue_search_filters_by_needle_keeps_queue_idx() {
        let items = vec![
            item("alpha", "world", "x", 1),
            item("alpha", "Ada", "y", 2),
            item("other", "Ada", "x", 3),
        ];
        let queue = crate::queue::Queue::new(items.clone(), 0);
        let nav = Nav { section: Section::Queue, search: "ada".to_string(), ..Nav::default() };
        let rows = view(&items, &nav, Some(&queue), &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].queue_idx, Some(1));
        assert_eq!(rows[1].queue_idx, Some(2));
        assert_eq!(rows[0].label, "alpha");
        assert_eq!(rows[1].label, "other");
    }

    #[test]
    fn queue_search_matches_title_artist_and_album() {
        let items = vec![
            item("alpha", "world", "x", 1),
            item("beta", "ada", "y", 2),
            item("gamma", "world", "y", 3),
        ];
        let queue = crate::queue::Queue::new(items.clone(), 0);
        let nav = Nav { section: Section::Queue, search: "beta".to_string(), ..Nav::default() };
        let rows = view(&items, &nav, Some(&queue), &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].queue_idx, Some(1));

        let nav = Nav { section: Section::Queue, search: "world".to_string(), ..Nav::default() };
        let rows = view(&items, &nav, Some(&queue), &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].queue_idx, Some(0));
        assert_eq!(rows[1].queue_idx, Some(2));

        let nav = Nav { section: Section::Queue, search: "y".to_string(), ..Nav::default() };
        let rows = view(&items, &nav, Some(&queue), &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].queue_idx, Some(1));
        assert_eq!(rows[1].queue_idx, Some(2));
    }

    #[test]
    fn queue_search_without_match_shows_header() {
        let items = vec![item("alpha", "world", "x", 1)];
        let queue = crate::queue::Queue::new(items.clone(), 0);
        let nav = Nav { section: Section::Queue, search: "zzz".to_string(), ..Nav::default() };
        let rows = view(&items, &nav, Some(&queue), &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].kind, RowKind::Header);
        assert!(rows[0].label.contains("no queued tracks match"));
    }

    #[test]
    fn queue_lists_items_in_order_with_queue_idx() {
        let items = vec![item("a", "x", "y", 1), item("b", "x", "y", 2)];
        let queue = crate::queue::Queue::new(items.clone(), 1);
        let nav = Nav { section: Section::Queue, ..Nav::default() };
        let rows = view(&items, &nav, Some(&queue), &[], &std::collections::HashMap::new(), &crate::source_set::SourceSet::ALL, &std::collections::HashSet::new());
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].queue_idx, Some(0));
        assert_eq!(rows[1].queue_idx, Some(1));
        assert_eq!(rows[0].label, "a");
        assert_eq!(rows[1].label, "b");
    }
}
