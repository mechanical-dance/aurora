//! Unified upstream catalog search: Apple Music (amp-api) + YouTube Music
//! (ytmusicapi-style endpoints). The overlay drives this module; results
//! are returned so the app can show them and add them to the library.
//!
//! Both catalogs are queried in one background thread (one request per
//! catalog, no rate-limit etiquette beyond what the existing catalog pass
//! does). Parsing reuses the ported parsers: `ytm::parse::search::parse_search_results`
//! for YouTube Music and `catalog::search_catalog` for Apple.

use serde_json::Value;
use std::sync::mpsc::{channel, Receiver, Sender};

use crate::catalog::{self, AppleSearchHit};
use crate::models::SourceType;
use crate::ytm::{self, nav};

/// What kind of hit to show/add.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HitKind {
    Song,
    Album,
    Artist,
}

impl HitKind {
    /// Short lowercase label, e.g. "song".
    pub fn label(&self) -> &'static str {
        match self {
            HitKind::Song => "song",
            HitKind::Album => "album",
            HitKind::Artist => "artist",
        }
    }
}

/// One normalized search hit. `id` is the identifier needed to add the
/// hit: a YouTube `videoId` (song) or `browseId` (album/artist), or an
/// Apple catalog id (song/album/artist).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CatalogHit {
    /// Which upstream catalog this hit came from.
    pub source: SourceType,
    pub kind: HitKind,
    pub id: String,
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub duration_secs: i64,
    pub artwork_url: Option<String>,
    /// Track count (Apple album hits only; unknown from YouTube Music search).
    pub track_count: Option<u32>,
    /// Album year (4-digit) parsed from the song's run list (YouTube Music
    /// only; Apple search hits don't carry one in this parse).
    pub year: Option<i32>,
    /// Marks "this is already in the library" - set by the app before
    /// rendering/adding, not by the search.
    pub in_library: bool,
}

/// Messages sent from the background catalog search to the app thread.
pub enum CatalogSearchMsg {
    /// A completed search pass (never sent on an empty/aborted query -
    /// the app handles the empty case itself).
    Hits {
        seq: u64,
        hits: Vec<CatalogHit>,
        notes: Vec<String>,
    },
}

/// Source priority for the merged hit list: first-party catalogs rank
/// above YouTube Music (which tends to return a lot of non-music junk).
fn source_priority(source: &SourceType) -> u8 {
    match source {
        SourceType::AppleMusic | SourceType::Local => 0,
        SourceType::YouTubeMusic => 1,
    }
}

/// Dedup by (source, kind, id, title) - the same song can appear in two
/// shelves - and apply the source ranking (stable within each source:
/// top hits keep their native order).
fn dedup_and_rank(hits: Vec<CatalogHit>) -> Vec<CatalogHit> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for hit in hits {
        let key = (
            hit.source.clone(),
            hit.kind,
            hit.id.clone(),
            hit.title.clone(),
        );
        if seen.insert(key) {
            out.push(hit);
        }
    }
    out.sort_by_key(|h| source_priority(&h.source));
    out
}

/// Short display tag for the row's source column.
pub fn source_tag(source: &SourceType) -> &'static str {
    match source {
        SourceType::AppleMusic => "[apple]",
        SourceType::YouTubeMusic => "[ytm]",
        SourceType::Local => "[local]",
    }
}

/// Normalize one parsed YouTube Music search result into a hit.
pub fn hit_from_ytm_item(item: &serde_json::Map<String, Value>) -> Option<CatalogHit> {
    let result_type = item.get("resultType").and_then(|v| v.as_str()).unwrap_or("");
    let title = item
        .get("title")
        .and_then(|t| t.as_str())
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())?;
    let artists = item.get("artists").and_then(|a| a.as_array());
    let artist = artists
        .and_then(|a| a.first())
        .and_then(|a| a.get("name"))
        .and_then(|n| n.as_str())
        .map(|s| s.to_string())
        .or_else(|| {
            item.get("artist")
                .and_then(|a| a.as_str())
                .map(|s| s.to_string())
        });
    let album = item
        .get("album")
        .and_then(|a| a.get("name"))
        .and_then(|n| n.as_str())
        .map(|s| s.to_string());
    let duration_secs = item
        .get("duration_seconds")
        .and_then(|d| d.as_i64())
        .unwrap_or(0)
        .max(0);
    let thumbs = item.get("thumbnails").and_then(|t| t.as_array());
    let artwork_url = thumbs.and_then(|ts| {
        ts.iter()
            .filter_map(|u| u.get("url").and_then(|s| s.as_str()))
            .rfind(|s| !s.is_empty())
            .map(String::from)
    });
    let year = item
        .get("year")
        .and_then(|y| y.as_str())
        .and_then(|y| y.trim().parse::<i32>().ok())
        .filter(|&y| y >= 1900 && y <= 2100);
    match result_type {
        "song" | "video" => {
            let video_id = item.get("videoId").and_then(|v| v.as_str())?.to_string();
            Some(CatalogHit {
                source: SourceType::YouTubeMusic,
                kind: HitKind::Song,
                id: video_id,
                title,
                artist,
                album,
                duration_secs,
                artwork_url,
                track_count: None,
                year,
                in_library: false,
            })
        }
        "album" => {
            let browse_id = item.get("browseId").and_then(|v| v.as_str())?.to_string();
            Some(CatalogHit {
                source: SourceType::YouTubeMusic,
                kind: HitKind::Album,
                id: browse_id,
                title,
                artist,
                album: None,
                duration_secs: 0,
                artwork_url,
                track_count: None,
                year,
                in_library: false,
            })
        }
        "artist" => {
            let browse_id = item.get("browseId").and_then(|v| v.as_str())?.to_string();
            Some(CatalogHit {
                source: SourceType::YouTubeMusic,
                kind: HitKind::Artist,
                id: browse_id,
                title,
                artist: None,
                album: None,
                duration_secs: 0,
                artwork_url,
                track_count: None,
                year: None,
                in_library: false,
            })
        }
        _ => None,
    }
}

/// Normalize one parsed Apple catalog hit into a unified hit.
pub fn hit_from_apple_hit(h: &AppleSearchHit) -> Option<CatalogHit> {
    let title = h.title.trim().to_string();
    if title.is_empty() {
        return None;
    }
    let kind = match h.kind {
        catalog::AppleSearchKind::Song => HitKind::Song,
        catalog::AppleSearchKind::Album => HitKind::Album,
        catalog::AppleSearchKind::Artist => HitKind::Artist,
    };
    Some(CatalogHit {
        source: SourceType::AppleMusic,
        kind,
        id: h.id.clone(),
        title,
        artist: h.artist_name.clone(),
        album: h.album_name.clone(),
        duration_secs: h.duration_secs,
        artwork_url: h.artwork_url.clone(),
        track_count: h.track_count,
        year: None,
        in_library: false,
    })
}

/// Walk the search response shelves and return the `contents` arrays of
/// every `musicShelfRenderer` (skipping shelves this app doesn't know).
fn shelf_contents(response: &Value) -> Vec<Value> {
    // Mirror src/main.rs::search_response_shelves: unwrap the tabbed shape
    // (first tab's content), then walk sectionListRenderer.contents.
    let contents = nav::nav(response, &[nav::P::K("contents")], true)
        .cloned()
        .unwrap_or(Value::Null);
    let results_holder = match contents.get("tabbedSearchResultsRenderer") {
        Some(t) => t
            .get("tabs")
            .and_then(|tabs| tabs.as_array())
            .and_then(|tabs| tabs.first())
            .and_then(|tab| tab.get("tabRenderer"))
            .and_then(|r| r.get("content"))
            .cloned()
            .unwrap_or(Value::Null),
        None => contents,
    };
    let shelves = nav::nav(&results_holder, &nav::SECTION_LIST, true)
        .cloned()
        .unwrap_or(Value::Null);
    let mut out = Vec::new();
    for shelf in shelves.as_array().cloned().unwrap_or_default() {
        if let Some(music_shelf) = shelf.get("musicShelfRenderer") {
            if let Some(contents) = music_shelf.get("contents") {
                out.push(contents.clone());
            }
        }
    }
    out
}

/// Parse a YouTube Music search response into unified hits.
/// Skips anything that isn't a song/album/artist result.
pub fn hits_from_ytm_response(response: &Value) -> Vec<CatalogHit> {
    let mut hits = Vec::new();
    for contents in shelf_contents(response) {
        let parsed = ytm::parse::search::parse_search_results(contents.as_array().map(|a| a.as_slice()).unwrap_or(&[]), None, None);
        for item in &parsed {
            if let Some(hit) = hit_from_ytm_item(item) {
                if hit.title.is_empty() {
                    continue;
                }
                hits.push(hit);
            }
        }
    }
    hits
}

const APPLE_TYPES: &str = "songs,albums,artists";
const APPLE_LIMIT: usize = 30;

fn run(
    seq: u64,
    query: String,
    ytm_auth: Option<String>,
    apple_token: Option<String>,
    tx: Sender<CatalogSearchMsg>,
) {
    let mut notes: Vec<String> = Vec::new();
    let mut hits: Vec<CatalogHit> = Vec::new();

    // 1. YouTube Music (public, no auth needed).
    let ytm_client = ytm::client::YtmClient::client_for_auth(ytm_auth.as_deref());
    match ytm::endpoints::search(&ytm_client, &query, None, None, false) {
        Ok(resp) => {
            hits.extend(hits_from_ytm_response(&resp));
        }
        Err(e) => notes.push(format!("YouTube Music search failed: {e}")),
    }

    // 2. Apple Music (bearer token required; best-effort if missing).
    let mut token = apple_token;
    if token.as_deref().map(|t| t.is_empty()).unwrap_or(true) {
        match catalog::fetch_amp_token() {
            Ok(t) => token = Some(t),
            Err(e) => {
                notes.push(format!("Apple Music search skipped: {e}"));
                token = None;
            }
        }
    }
    if let Some(token) = token {
        match catalog::search_catalog(&query, APPLE_TYPES, APPLE_LIMIT, &token) {
            Ok(apple_hits) => {
                for h in &apple_hits {
                    if let Some(hit) = hit_from_apple_hit(h) {
                        hits.push(hit);
                    }
                }
            }
            Err(e) => notes.push(format!("Apple Music search failed: {e}")),
        }
    }

    // Dedup by (source, kind, id, title), then order: Apple Music first
    // (first-party), YouTube Music after it. Top hits keep their native
    // (shelf) order within a source.
    let deduped = dedup_and_rank(hits);

    let _ = tx.send(CatalogSearchMsg::Hits {
        seq,
        hits: deduped,
        notes,
    });
}

/// Spawn a background catalog search. `seq` is echoed back so the caller
/// can drop stale results. Not guaranteed to send anything (only sends if
/// the query is non-empty; an empty query sends one empty Hits with a
/// note so the UI can show it).
pub fn spawn_search(
    seq: u64,
    query: String,
    ytm_auth: Option<String>,
    apple_token: Option<String>,
) -> Receiver<CatalogSearchMsg> {
    let (tx, rx) = channel();
    let query_trim = query.trim().to_string();
    let worker_tx = tx.clone();
    std::thread::spawn(move || {
        if query_trim.len() < 2 {
            let _ = worker_tx.send(CatalogSearchMsg::Hits {
                seq,
                hits: Vec::new(),
                notes: vec!["type at least 2 characters".to_string()],
            });
            return;
        }
        run(seq, query_trim, ytm_auth, apple_token, worker_tx);
    });
    rx
}

// ---- album adds (background thread) ----

/// Messages sent from the background album-add fetch.
pub enum CatalogAddMsg {
    /// The album's tracks were fetched and normalized. `items` is the full
    /// candidate list — the caller dedups against the library and upserts.
    Items {
        label: String,
        items: Vec<crate::models::MediaItem>,
        notes: Vec<String>,
    },
}

/// Normalize one parsed YouTube Music song map into a MediaItem (same shape
/// the indexer uses). Handles both `album` shapes (object from song runs,
/// plain string from album responses).
pub fn ytm_song_item(song: &Value) -> Option<crate::models::MediaItem> {
    let video_id = song.get("videoId").and_then(|v| v.as_str())?.to_string();
    let title = song.get("title").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let artist = song
        .get("artists")
        .and_then(|a| a.as_array())
        .and_then(|a| a.first())
        .and_then(|a| a.get("name"))
        .and_then(|n| n.as_str())
        .unwrap_or("")
        .to_string();
    let album = song
        .get("album")
        .and_then(|a| match a {
            Value::String(s) => Some(s.clone()),
            other => other.get("name").and_then(|n| n.as_str()).map(String::from),
        })
        .unwrap_or_default();
    let duration_secs = song
        .get("duration_seconds")
        .and_then(|d| d.as_i64())
        .unwrap_or(0)
        .max(0);
    let thumbnail_url = song
        .get("thumbnails")
        .and_then(|t| t.as_array())
        .and_then(|t| {
            t.iter()
                .filter_map(|u| u.get("url").and_then(|s| s.as_str()))
                .rfind(|s| !s.is_empty())
                .map(String::from)
        });
    let year = song
        .get("year")
        .and_then(|y| y.as_str())
        .and_then(|y| y.trim().parse::<i32>().ok())
        .filter(|&y| y >= 1900 && y <= 2100);
    // Same key chain as the indexer: playbackTracking.videostatsPlaybackUrl.baseUrl.
    let ytm_playback_url = crate::ytm::nav::nav(
        song,
        &[
            crate::ytm::nav::P::K("playbackTracking"),
            crate::ytm::nav::P::K("videostatsPlaybackUrl"),
            crate::ytm::nav::P::K("baseUrl"),
        ],
        true,
    )
    .and_then(|u| u.as_str())
    .map(|s| s.to_string());
    Some(crate::models::MediaItem {
        id: format!("yt:{}", video_id),
        title,
        artist,
        album,
        duration_secs,
        source_type: crate::models::SourceType::YouTubeMusic,
        file_path: None,
        art_path: None,
        music_id: None,
        catalog_id: None,
        disc_no: None,
        track_no: None,
        album_artist: None,
        yt_video_id: Some(video_id),
        thumbnail_url,
        ytm_playback_url,
        year,
        link_id: None,
        group_sources: Vec::new(),
    })
}

/// Build a YouTube Music MediaItem from a search-hit song.
pub fn ytm_song_hit_item(hit: &CatalogHit) -> crate::models::MediaItem {
    let title = hit.title.clone();
    let artist = hit.artist.clone().unwrap_or_default();
    let album = hit.album.clone().unwrap_or_default();
    let video_id = hit.id.clone();
    crate::models::MediaItem {
        id: format!("yt:{}", video_id),
        title,
        artist,
        album,
        duration_secs: hit.duration_secs.max(0),
        source_type: crate::models::SourceType::YouTubeMusic,
        file_path: None,
        art_path: None,
        music_id: None,
        catalog_id: None,
        disc_no: None,
        track_no: None,
        album_artist: None,
        yt_video_id: Some(video_id),
        thumbnail_url: hit.artwork_url.clone(),
        ytm_playback_url: None,
        year: hit.year.filter(|&y| y >= 1900 && y <= 2100),
        link_id: None,
        group_sources: Vec::new(),
    }
}

/// Build an Apple Music MediaItem for one track (hit artist/album used for
/// the album fields; the track gets only the catalog id it was found with).
pub fn apple_song_item(hit: &CatalogHit, track_id: &str, track_name: &str) -> crate::models::MediaItem {
    let artist = hit.artist.clone().unwrap_or_default();
    let album = hit.album.clone().unwrap_or_default();
    let mut item = crate::models::MediaItem::new(
        track_name.to_string(),
        artist,
        album,
        hit.duration_secs.max(0),
        crate::models::SourceType::AppleMusic,
        None,
    );
    item.year = hit.year;
    item.catalog_id = Some(track_id.to_string());
    item
}

/// Spawn a background album-add fetch. `hit` must be a song-like Album hit.
/// Errors are reported inside the message (never panics).
pub fn spawn_album_add(
    hit: CatalogHit,
    ytm_auth: Option<String>,
    apple_token: Option<String>,
) -> std::sync::mpsc::Receiver<CatalogAddMsg> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let label = hit.title.clone();
        let mut notes: Vec<String> = Vec::new();
        let mut items: Vec<crate::models::MediaItem> = Vec::new();
        let src = hit.source.clone();
        match src {
            crate::models::SourceType::YouTubeMusic => {
                let client = ytm::client::YtmClient::client_for_auth(ytm_auth.as_deref());
                match ytm::endpoints::get_album(&client, &hit.id) {
                    Ok(resp) => {
                        let tracks = ytm::parse::album::parse_album_tracks(&resp);
                        for song in &tracks {
                            if let Some(item) = ytm_song_item(song) {
                                items.push(item);
                            }
                        }
                        if items.is_empty() {
                            notes.push("album returned 0 playable songs".to_string());
                        }
                    }
                    Err(e) => notes.push(format!("YouTube Music album fetch failed: {e}")),
                }
            }
            crate::models::SourceType::AppleMusic => {
                let mut token = apple_token;
                if token.as_deref().map(|t| t.is_empty()).unwrap_or(true) {
                    match catalog::fetch_amp_token() {
                        Ok(t) => token = Some(t),
                        Err(e) => notes.push(format!("Apple Music album fetch skipped: {e}")),
                    }
                }
                if let Some(token) = token {
                    match catalog::fetch_album_tracks(&hit.id, &token) {
                        Ok(tracks) => {
                            if tracks.is_empty() {
                                notes.push("album returned 0 tracks".to_string());
                            }
                            for (track_id, track_name) in tracks {
                                items.push(apple_song_item(&hit, &track_id, &track_name));
                            }
                        }
                        Err(e) => notes.push(format!("Apple Music album fetch failed: {e}")),
                    }
                }
            }
            _ => notes.push("album adds are only supported for Apple Music and YouTube Music".to_string()),
        }
        let _ = tx.send(CatalogAddMsg::Items { label, items, notes });
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{AppleSearchHit, AppleSearchKind};

    fn song_item_map() -> serde_json::Map<String, Value> {
        let mut it = serde_json::Map::new();
        it.insert("resultType".to_string(), "song".into());
        it.insert("videoId".to_string(), "vid-1".into());
        it.insert("title".to_string(), "Song Title".into());
        it.insert("artists".to_string(), serde_json::json!([{"name": "Artist A"}]));
        it.insert("album".to_string(), serde_json::json!({"name": "Album X"}));
        it.insert("duration_seconds".to_string(), 180.into());
        it.insert(
            "thumbnails".to_string(),
            serde_json::json!([{"url": "https://img/small.jpg"}, {"url": "https://img/big.jpg"}]),
        );
        it
    }

    fn album_item_map() -> serde_json::Map<String, Value> {
        let mut it = serde_json::Map::new();
        it.insert("resultType".to_string(), "album".into());
        it.insert("browseId".to_string(), "MPRE-123".into());
        it.insert("title".to_string(), "Album Name".into());
        it.insert("artists".to_string(), serde_json::json!([{"name": "Artist A"}]));
        it
    }

    #[test]
    fn song_hit_normalizes_parsed_item() {
        let hit = hit_from_ytm_item(&song_item_map()).unwrap();
        assert_eq!(hit.source, SourceType::YouTubeMusic);
        assert_eq!(hit.kind, HitKind::Song);
        assert_eq!(hit.id, "vid-1");
        assert_eq!(hit.title, "Song Title");
        assert_eq!(hit.artist.as_deref(), Some("Artist A"));
        assert_eq!(hit.album.as_deref(), Some("Album X"));
        assert_eq!(hit.duration_secs, 180);
        // Last thumbnail wins (best quality).
        assert_eq!(hit.artwork_url.as_deref(), Some("https://img/big.jpg"));
        assert!(!hit.in_library);
    }

    #[test]
    fn album_and_artist_hits_use_browse_id_and_no_duration() {
        let hit = hit_from_ytm_item(&album_item_map()).unwrap();
        assert_eq!(hit.kind, HitKind::Album);
        assert_eq!(hit.id, "MPRE-123");
        assert_eq!(hit.duration_secs, 0);
        assert!(hit.album.is_none());

        let mut it = album_item_map();
        it.insert("resultType".to_string(), "artist".into());
        it.insert("browseId".to_string(), "UC-456".into());
        let hit = hit_from_ytm_item(&it).unwrap();
        assert_eq!(hit.kind, HitKind::Artist);
        assert_eq!(hit.id, "UC-456");
        assert_eq!(hit.artist, None);
    }

    #[test]
    fn rejects_empty_title_and_unknown_result_type() {
        let mut it = song_item_map();
        it.insert("title".to_string(), "  ".into());
        assert!(hit_from_ytm_item(&it).is_none());

        let mut it = song_item_map();
        it.insert("resultType".to_string(), "playlist".into());
        assert!(hit_from_ytm_item(&it).is_none());
    }

    #[test]
    fn apple_hit_normalizes_and_rejects_empty_title() {
        let hit = AppleSearchHit {
            kind: AppleSearchKind::Song,
            id: "cat-1".into(),
            title: "Song Title".into(),
            artist_name: Some("Artist A".into()),
            album_name: Some("Album X".into()),
            artwork_url: Some("https://img/big.jpg".into()),
            duration_secs: 210,
            track_count: None,
        };
        let hit = hit_from_apple_hit(&hit).unwrap();
        assert_eq!(hit.kind, HitKind::Song);
        assert_eq!(hit.id, "cat-1");
        assert_eq!(hit.artist.as_deref(), Some("Artist A"));
        assert_eq!(hit.duration_secs, 210);

        let empty = AppleSearchHit { title: "  ".into(), ..hit_song_fixture() };
        assert!(hit_from_apple_hit(&empty).is_none());
    }

    fn hit_song_fixture() -> AppleSearchHit {
        AppleSearchHit {
            kind: AppleSearchKind::Song,
            id: "cat-2".into(),
            title: "T".into(),
            artist_name: None,
            album_name: None,
            artwork_url: None,
            duration_secs: 0,
            track_count: None,
        }
    }

    #[test]
    fn shelf_contents_walks_music_shelves_only() {
        let response = serde_json::json!({
            "contents": {
                "sectionListRenderer": {
                    "contents": [
                        { "musicShelfRenderer": { "contents": [ {"a": 1} ] } },
                        { "someOtherRenderer": {} },
                        { "musicShelfRenderer": { "contents": [ {"b": 2} ] } },
                    ]
                }
            }
        });
        let shelves = shelf_contents(&response);
        assert_eq!(shelves.len(), 2);
        assert_eq!(shelves[0][0], serde_json::json!({"a": 1}));
        assert_eq!(shelves[1][0], serde_json::json!({"b": 2}));
    }

    #[test]
    fn ytm_song_item_builds_media_item_matching_indexer_shape() {
        let item = ytm_song_item(&song_item_map().into()).unwrap();
        assert_eq!(item.id, "yt:vid-1");
        assert_eq!(item.yt_video_id.as_deref(), Some("vid-1"));
        assert_eq!(item.title, "Song Title");
        assert_eq!(item.artist, "Artist A");
        assert_eq!(item.album, "Album X");
        assert_eq!(item.duration_secs, 180);
        assert_eq!(item.source_type, SourceType::YouTubeMusic);
        assert_eq!(item.thumbnail_url.as_deref(), Some("https://img/big.jpg"));
    }

    #[test]
    fn ytm_song_item_handles_album_as_plain_string() {
        let mut m = song_item_map();
        m.insert("album".to_string(), "Plain Album".into());
        let item = ytm_song_item(&m.into()).unwrap();
        assert_eq!(item.album, "Plain Album");
    }

    #[test]
    fn ytm_song_item_requires_video_id() {
        let mut m = song_item_map();
        m.remove("videoId");
        assert!(ytm_song_item(&m.into()).is_none());
    }

    #[test]
    fn ytm_song_hit_item_uses_hit_fields() {
        let hit = hit_from_ytm_item(&song_item_map()).unwrap();
        let item = ytm_song_hit_item(&hit);
        assert_eq!(item.id, "yt:vid-1");
        assert_eq!(item.yt_video_id.as_deref(), Some("vid-1"));
        assert_eq!(item.duration_secs, 180);
        assert_eq!(item.thumbnail_url.as_deref(), Some("https://img/big.jpg"));
    }

    #[test]
    fn apple_song_item_sets_catalog_id_and_track_name() {
        let hit = hit_from_apple_hit(&hit_song_fixture()).unwrap();
        let item = apple_song_item(&hit, "cat-9", "Track B");
        assert_eq!(item.id, "apple:Track B|");
        assert_eq!(item.catalog_id.as_deref(), Some("cat-9"));
        assert_eq!(item.title, "Track B");
        assert_eq!(item.source_type, SourceType::AppleMusic);
    }

    fn hit(source: SourceType, id: &str, title: &str) -> CatalogHit {
        CatalogHit {
            source,
            kind: HitKind::Song,
            id: id.into(),
            title: title.into(),
            artist: None,
            album: None,
            duration_secs: 0,
            artwork_url: None,
            track_count: None,
            year: None,
            in_library: false,
        }
    }

    #[test]
    fn dedup_and_rank_puts_apple_first_then_ytm_keeping_native_order() {
        let hits = vec![
            hit(SourceType::YouTubeMusic, "yt-1", "Yt top"),
            hit(SourceType::YouTubeMusic, "yt-2", "Yt second"),
            hit(SourceType::AppleMusic, "ap-1", "Apple top"),
            hit(SourceType::YouTubeMusic, "yt-3", "Yt third"),
            hit(SourceType::AppleMusic, "ap-2", "Apple second"),
        ];
        let ranked = dedup_and_rank(hits);
        let ids: Vec<&str> = ranked.iter().map(|h| h.id.as_str()).collect();
        assert_eq!(ids, vec!["ap-1", "ap-2", "yt-1", "yt-2", "yt-3"]);
    }

    #[test]
    fn dedup_and_rank_dedupes_same_source_kind_id_and_title() {
        let hits = vec![
            hit(SourceType::YouTubeMusic, "yt-1", "A"),
            hit(SourceType::YouTubeMusic, "yt-1", "A"),
            hit(SourceType::YouTubeMusic, "yt-1", "B"),
            hit(SourceType::AppleMusic, "yt-1", "A"),
        ];
        let ranked = dedup_and_rank(hits);
        // Apple hits stay separate from YouTube Music hits even at the same id.
        assert_eq!(ranked.len(), 3);
        assert!(ranked.iter().filter(|h| h.source == SourceType::YouTubeMusic).count() == 2);
    }

    #[test]
    fn source_tag_labels_each_source() {
        assert_eq!(source_tag(&SourceType::AppleMusic), "[apple]");
        assert_eq!(source_tag(&SourceType::YouTubeMusic), "[ytm]");
        assert_eq!(source_tag(&SourceType::Local), "[local]");
    }

    #[test]
    fn apple_song_item_prefers_hit_artist_and_album_fields() {
        let hit = hit_from_apple_hit(&AppleSearchHit {
            artist_name: Some("Artist A".into()),
            album_name: Some("Album B".into()),
            ..hit_song_fixture()
        }).unwrap();
        let item = apple_song_item(&hit, "cat-9", "Track B");
        assert_eq!(item.artist, "Artist A");
        assert_eq!(item.album, "Album B");
    }
}
