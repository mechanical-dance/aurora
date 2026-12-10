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

use crate::catalog::{self, AppleSearchHit, CatalogTransport, SharedCatalogTransport};
use crate::models::SourceType;
use crate::ytm::client::YtmClient;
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
    /// Album identifier, when resolvable (YouTube `browseId`, Apple catalog id).
    pub album_id: Option<String>,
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
/// The top N hits per source are interleaved (Apple first) so both
/// sources' top hits show at the top of the list; the rest follow in
/// native Apple-first order. YouTube Music returns a lot of unrelated
/// junk, so its deeper hits get lower priority — but the top ones are
/// not pushed off the screen behind every Apple hit.
const TOP_PER_SOURCE: usize = 6;

/// Dedup by (source, kind, id, title) - the same song can appear in two
/// shelves - then order hits: the top hits of each source interleaved
/// (Apple first), then the remaining hits in native Apple-first order.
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
    let mut apple: Vec<CatalogHit> = Vec::new();
    let mut rest: Vec<CatalogHit> = Vec::new();
    for h in out {
        match h.source {
            SourceType::AppleMusic | SourceType::Local => apple.push(h),
            _ => rest.push(h),
        }
    }
    let top = apple.len().min(TOP_PER_SOURCE).max(rest.len().min(TOP_PER_SOURCE));
    let mut ranked: Vec<CatalogHit> = Vec::new();
    for i in 0..top {
        if i < apple.len() && i < TOP_PER_SOURCE { ranked.push(apple[i].clone()); }
        if i < rest.len() && i < TOP_PER_SOURCE { ranked.push(rest[i].clone()); }
    }
    ranked.extend(apple.into_iter().skip(TOP_PER_SOURCE));
    ranked.extend(rest.into_iter().skip(TOP_PER_SOURCE));
    ranked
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
        .filter(|&y| (1900..=2100).contains(&y));
    let album_id = item
        .get("album")
        .and_then(|a| a.get("id"))
        .and_then(|i| i.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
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
                album_id,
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
                album_id: None,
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
                album_id: None,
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
        year: h.year,
        album_id: None,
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
    ytm_client: YtmClient,
    transport: SharedCatalogTransport,
    apple_token: Option<String>,
    tx: Sender<CatalogSearchMsg>,
) {
    let mut notes: Vec<String> = Vec::new();
    let mut hits: Vec<CatalogHit> = Vec::new();

    // 1. YouTube Music (public, no auth needed).
    match ytm::endpoints::search(&ytm_client, &query, None, None, false) {
        Ok(resp) => {
            hits.extend(hits_from_ytm_response(&resp));
        }
        Err(e) => notes.push(format!("YouTube Music search failed: {e}")),
    }

    // 2. Apple Music (bearer token required; best-effort if missing).
    let mut token = apple_token;
    if token.as_deref().map(|t| t.is_empty()).unwrap_or(true) {
        match catalog::fetch_amp_token(transport.as_ref()) {
            Ok(t) => token = Some(t),
            Err(e) => {
                notes.push(format!("Apple Music search skipped: {e}"));
                token = None;
            }
        }
    }
    if let Some(token) = token {
        match catalog::search_catalog(transport.as_ref(), &query, APPLE_TYPES, APPLE_LIMIT, &token) {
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
    ytm_client: YtmClient,
    transport: SharedCatalogTransport,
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
        run(seq, query_trim, ytm_client, transport, apple_token, worker_tx);
    });
    rx
}

// ---- album adds (background thread) ----

/// Messages sent from the background album-add fetch.
pub enum CatalogAddMsg {
    /// The album's tracks were fetched and normalized. `items` is the full
    /// candidate list — the caller dedups against the library and upserts.
    /// `album_id`/`album_source` are the resolved album's identity (Apple
    /// catalog id, or a YouTube `browseId`) — needed by the app to write
    /// the album into the external library as well. `None` when the album
    /// could not be identified.
    Items {
        label: String,
        items: Vec<crate::models::MediaItem>,
        notes: Vec<String>,
        album_id: Option<String>,
        album_source: Option<SourceType>,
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
        .filter(|&y| (1900..=2100).contains(&y));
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
        year: hit.year.filter(|&y| (1900..=2100).contains(&y)),
        link_id: None,
        group_sources: Vec::new(),
    }
}

/// Build an Apple Music MediaItem for one track (hit artist/album used for
/// the album fields; the track gets the catalog id it was found with and
/// the Music.app persistent id when it was resolved against the library).
pub fn apple_song_item(
    hit: &CatalogHit,
    track_id: &str,
    track_name: &str,
    duration_secs: Option<i64>,
    music_id: Option<String>,
) -> crate::models::MediaItem {
    let artist = hit.artist.clone().unwrap_or_default();
    // Album hits carry no separate album name — the title is the album.
    let album = hit
        .album
        .clone()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| if hit.kind == HitKind::Album { Some(hit.title.clone()) } else { None })
        .unwrap_or_default();
    let duration = duration_secs
        .filter(|&d| d > 0)
        .unwrap_or(hit.duration_secs)
        .max(0);
    let mut item = crate::models::MediaItem::new(
        track_name.to_string(),
        artist,
        album,
        duration,
        crate::models::SourceType::AppleMusic,
        None,
    );
    item.year = hit.year;
    item.catalog_id = Some(track_id.to_string());
    item.music_id = music_id;
    item
}

/// Fetch the tracks of one album and normalize them into MediaItems.
/// `hit` carries the album's identity (source/id/title/artist) used for the
/// synthesized per-track items. Never fails hard — errors land in `notes`.
pub fn fetch_album_items(
    hit: &CatalogHit,
    ytm_client: &YtmClient,
    transport: &dyn CatalogTransport,
    apple_token: Option<&str>,
) -> (Vec<crate::models::MediaItem>, Vec<String>) {
    let mut notes: Vec<String> = Vec::new();
    let mut items: Vec<crate::models::MediaItem> = Vec::new();
    match hit.source {
        crate::models::SourceType::YouTubeMusic => {
            match ytm::endpoints::get_album(ytm_client, &hit.id) {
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
            let mut token = apple_token.map(|t| t.to_string());
            if token.as_deref().map(|t| t.is_empty()).unwrap_or(true) {
                match catalog::fetch_amp_token(transport) {
                    Ok(t) => token = Some(t),
                    Err(e) => notes.push(format!("Apple Music album fetch skipped: {e}")),
                }
            }
            if let Some(token) = token {
                match catalog::fetch_album_tracks(transport, &hit.id, &token) {
                    Ok(tracks) => {
                        if tracks.is_empty() {
                            notes.push("album returned 0 tracks".to_string());
                        }
                        for track in tracks {
                            items.push(apple_song_item(hit, &track.id, &track.name, Some(track.duration_secs), None));
                        }
                    }
                    Err(e) => notes.push(format!("Apple Music album fetch failed: {e}")),
                }
            }
        }
        _ => notes.push("album adds are only supported for Apple Music and YouTube Music".to_string()),
    }
    (items, notes)
}

/// Resolve a song hit (or a synthetic "album from this song" hit) into an
/// album hit the fetch worker can serve. Returns `None` when the album
/// cannot be identified (no album name, or no usable album id).
pub fn resolve_album_hit(
    hit: &CatalogHit,
    ytm_client: &YtmClient,
    transport: &dyn CatalogTransport,
    apple_token: Option<&str>,
    notes: &mut Vec<String>,
) -> Option<CatalogHit> {
    // Album hits pass through unchanged.
    if hit.kind == HitKind::Album {
        return Some(hit.clone());
    }
    let album_name = hit.album.as_deref().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())?;
    match hit.source {
        SourceType::YouTubeMusic => {
            if let Some(id) = hit.album_id.clone().filter(|s| !s.is_empty()) {
                return Some(CatalogHit {
                    source: hit.source.clone(),
                    kind: HitKind::Album,
                    id,
                    title: album_name,
                    artist: hit.artist.clone(),
                    album: None,
                    album_id: None,
                    duration_secs: 0,
                    artwork_url: hit.artwork_url.clone(),
                    track_count: None,
                    year: hit.year,
                    in_library: false,
                });
            }
            // Album id unknown — search the catalog for the album by name.
            match ytm::endpoints::search(ytm_client, &album_name, None, None, false) {
                Ok(resp) => hits_from_ytm_response(&resp)
                    .into_iter()
                    .find(|h| h.kind == HitKind::Album)
                    .map(|mut a| {
                        a.artist = Some(hit.artist.clone().unwrap_or_default());
                        a
                    }),
                Err(e) => {
                    notes.push(format!("YouTube Music album search failed: {e}"));
                    None
                }
            }
        }
        SourceType::AppleMusic => {
            // Apple songs carry no album id: search for the album by name.
            let mut token = apple_token.map(|t| t.to_string());
            if token.as_deref().map(|t| t.is_empty()).unwrap_or(true) {
                match catalog::fetch_amp_token(transport) {
                    Ok(t) => token = Some(t),
                    Err(e) => {
                        notes.push(format!("Apple Music search skipped: {e}"));
                        token = None;
                    }
                }
            }
            let token = token?;
            let artist_key = normalized_artist_key(hit.artist.as_deref().unwrap_or(""));
            match catalog::search_catalog(transport, &album_name, "albums", 5, &token) {
                Ok(hits) => {
                    let albums: Vec<CatalogHit> = hits
                        .iter()
                        .filter_map(hit_from_apple_hit)
                        .filter(|h| h.kind == HitKind::Album)
                        .collect();
                    // Prefer the artist match; otherwise keep catalog order.
                    albums
                        .iter()
                        .find(|h| {
                            h.artist.as_deref().map(|a| normalized_artist_key(a) == artist_key && !artist_key.is_empty()).unwrap_or(false)
                        })
                        .or_else(|| albums.first())
                        .cloned()
                        .map(|mut a| {
                            a.artist = Some(hit.artist.clone().unwrap_or_default());
                            a
                        })
                }
                Err(e) => {
                    notes.push(format!("Apple Music album search failed: {e}"));
                    None
                }
            }
        }
        _ => None,
    }
}

/// Spawn a background album-add fetch. `hit` may be an album hit (adds
/// that album) or a song/album-from-song hit (adds the song's album —
/// resolved through `resolve_album_hit` first). Errors are reported
/// inside the message (never panics).
pub fn spawn_album_add(
    hit: CatalogHit,
    ytm_client: YtmClient,
    transport: SharedCatalogTransport,
    apple_token: Option<String>,
) -> std::sync::mpsc::Receiver<CatalogAddMsg> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut notes: Vec<String> = Vec::new();
        let album = resolve_album_hit(&hit, &ytm_client, transport.as_ref(), apple_token.as_deref(), &mut notes);
        let album_id = album.as_ref().map(|a| a.id.clone());
        let album_source = album.as_ref().map(|a| a.source.clone());
        let (label, items, fetch_notes) = match album {
            // The label is the resolved album's name, not the raw hit's.
            Some(album) => {
                let label = album.title.clone();
                let (items, fetch_notes) = fetch_album_items(&album, &ytm_client, transport.as_ref(), apple_token.as_deref());
                (label, items, fetch_notes)
            }
            None => (hit.album.clone().unwrap_or(hit.title.clone()), Vec::new(), vec!["could not identify the album for this hit".to_string()]),
        };
        notes.extend(fetch_notes);
        let _ = tx.send(CatalogAddMsg::Items { label, items, notes, album_id, album_source });
    });
    rx
}


// ---- artist explore (background thread) ----

/// Messages sent from the background artist-explore pass.
pub enum ArtistExploreMsg {
    /// The artist's tracks were fetched and normalized (possibly empty).
    Ready { items: Vec<crate::models::MediaItem>, notes: Vec<String> },
}

/// Normalize an artist string for matching: trim + lowercase. Used to
/// keep catalog hits tied to the requested artist (a plain-trim compare
/// against the artist name returned by search is enough for the top-hit
/// pass; the library view groups with the richer Grouping normalization).
pub fn normalized_artist_key(s: &str) -> String {
    s.trim().to_lowercase()
}

/// True when the hit's artist matches the requested artist. Hits without
/// a known artist never match (we cannot prove the artist).
fn hit_artist_matches(hit: &CatalogHit, artist_key: &str) -> bool {
    hit.artist.as_deref().map(|a| normalized_artist_key(a) == artist_key).unwrap_or(false)
}

/// Flat "window" helper for the search overlay + catalog view: given the
/// number of visible rows and the cursor, return the (start, end) slice
/// of the list that fits, scrolling so the cursor stays visible.
/// `start > 0` when the list overflows and the cursor is past the end.
pub fn search_window(total: usize, selected: usize, max_visible: usize) -> (usize, usize) {
    if total == 0 || max_visible == 0 { return (0, 0); }
    let vis = total.min(max_visible);
    let start = if selected >= vis { selected + 1 - vis } else { 0 };
    let end = (start + vis).min(total);
    (start, end)
}

/// Spawn a background artist-explore pass: search both catalogs for the
/// artist, filter hits to that artist, fetch the top albums (capped), then
/// add top song hits not covered by the albums. One request per catalog,
/// 0.6s between album fetches. Never panics — failures land in `notes`.
pub fn spawn_artist_explore(
    artist: String,
    ytm_client: YtmClient,
    transport: SharedCatalogTransport,
    apple_token: Option<String>,
    max_albums: usize,
) -> Receiver<ArtistExploreMsg> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let artist_trim = artist.trim().to_string();
        if artist_trim.is_empty() {
            let _ = tx.send(ArtistExploreMsg::Ready { items: Vec::new(), notes: vec!["no artist name".to_string()] });
            return;
        }
        let artist_key = normalized_artist_key(&artist_trim);
        let mut notes: Vec<String> = Vec::new();
        let mut items: Vec<crate::models::MediaItem> = Vec::new();
        let mut album_hits: Vec<CatalogHit> = Vec::new();
        let mut song_hits: Vec<CatalogHit> = Vec::new();

        // 1. YouTube Music (public).
        match ytm::endpoints::search(&ytm_client, &artist_trim, None, None, false) {
            Ok(resp) => {
                for h in hits_from_ytm_response(&resp) {
                    match h.kind {
                        HitKind::Album => { if hit_artist_matches(&h, &artist_key) { album_hits.push(h) } }
                        HitKind::Song if hit_artist_matches(&h, &artist_key) => { song_hits.push(h) }
                        _ => {}
                    }
                }
            }
            Err(e) => notes.push(format!("YouTube Music search failed: {e}")),
        }

        // 2. Apple Music (bearer token required).
        let mut token = apple_token.clone();
        if token.as_deref().map(|t| t.is_empty()).unwrap_or(true) {
            match catalog::fetch_amp_token(transport.as_ref()) {
                Ok(t) => token = Some(t),
                Err(e) => notes.push(format!("Apple Music search skipped: {e}")),
            }
        }
        if let Some(token) = token {
            match catalog::search_catalog(transport.as_ref(), &artist_trim, "albums,songs,artists", 12, &token) {
                Ok(apple_hits) => {
                    for h in &apple_hits {
                        if let Some(hit) = hit_from_apple_hit(h) {
                            match hit.kind {
                                HitKind::Album => { if hit_artist_matches(&hit, &artist_key) { album_hits.push(hit) } }
                                HitKind::Song if hit_artist_matches(&hit, &artist_key) => { song_hits.push(hit) }
                                _ => {}
                            }
                        }
                    }
                }
                Err(e) => notes.push(format!("Apple Music search failed: {e}")),
            }
        }

        // 3. Fetch albums (cap total, Apple first for relevance).
        let mut seen_albums = std::collections::HashSet::new();
        let album_cap = max_albums.min(6);
        let mut fetched_albums = 0usize;
        let mut last_fetch = std::time::Instant::now();
        for hit in album_hits.into_iter().take(album_cap) {
            let key = format!("{:?}:{}", hit.source, hit.id);
            if !seen_albums.insert(key) { continue; }
            if fetched_albums > 0 && last_fetch.elapsed() < std::time::Duration::from_millis(600) {
                std::thread::sleep(std::time::Duration::from_millis(600) - last_fetch.elapsed());
            }
            last_fetch = std::time::Instant::now();
            let (mut album_items, mut album_notes) = fetch_album_items(&hit, &ytm_client, transport.as_ref(), apple_token.as_deref());
            notes.append(&mut album_notes);
            fetched_albums += 1;
            items.append(&mut album_items);
        }

        // 4. Add top song hits not already covered (dedup by album+title).
        let mut covered: std::collections::HashSet<String> = std::collections::HashSet::new();
        for item in &items {
            covered.insert(format!("{}:{}", item.album.trim().to_lowercase(), item.title.trim().to_lowercase()));
        }
        for hit in song_hits {
            let key = format!("{}:{}", hit.album.as_deref().unwrap_or("").trim().to_lowercase(), hit.title.trim().to_lowercase());
            if covered.contains(&key) { continue; }
            if let Some(item) = song_hit_to_item(&hit) {
                covered.insert(key);
                items.push(item);
            }
        }

        // Dedup by item id - mirrors apply_added_items.
        let mut deduped: Vec<crate::models::MediaItem> = Vec::new();
        let mut seen_ids = std::collections::HashSet::new();
        for item in items {
            if seen_ids.insert(item.id.clone()) {
                deduped.push(item);
            }
        }

        if deduped.is_empty() {
            if notes.is_empty() {
                notes.push("no tracks found for this artist in the catalogs".to_string());
            }
        } else {
            let distinct_albums = deduped.iter().map(|i| i.album.trim().to_lowercase()).collect::<std::collections::HashSet<_>>().len();
            notes.push(format!("{} track(s) · {} album(s)", deduped.len(), distinct_albums));
        }

        let _ = tx.send(ArtistExploreMsg::Ready { items: deduped, notes });
    });
    rx
}

/// Build a MediaItem from one song hit (the raw hit itself, no album
/// fetch). Used for song hits not already covered by an album fetch.
fn song_hit_to_item(hit: &CatalogHit) -> Option<crate::models::MediaItem> {
    match hit.source {
        crate::models::SourceType::YouTubeMusic => Some(ytm_song_hit_item(hit)),
        crate::models::SourceType::AppleMusic => Some(apple_song_item(hit, &hit.id, &hit.title, None, None)),
        _ => None,
    }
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
            year: Some(1992),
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
            year: None,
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
        let item = apple_song_item(&hit, "cat-9", "Track B", None, None);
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
            album_id: None,
            in_library: false,
        }
    }

    #[test]
    fn dedup_and_rank_interleaves_top_hits_per_source() {
        let hits = vec![
            hit(SourceType::YouTubeMusic, "yt-1", "Yt top"),
            hit(SourceType::YouTubeMusic, "yt-2", "Yt second"),
            hit(SourceType::AppleMusic, "ap-1", "Apple top"),
            hit(SourceType::YouTubeMusic, "yt-3", "Yt third"),
            hit(SourceType::AppleMusic, "ap-2", "Apple second"),
        ];
        let ranked = dedup_and_rank(hits);
        let ids: Vec<&str> = ranked.iter().map(|h| h.id.as_str()).collect();
        // Both sources' top hits show at the top (Apple first); the rest
        // follow in native order.
        assert_eq!(ids, vec!["ap-1", "yt-1", "ap-2", "yt-2", "yt-3"]);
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
        let item = apple_song_item(&hit, "cat-9", "Track B", None, None);
        assert_eq!(item.artist, "Artist A");
        assert_eq!(item.album, "Album B");
    }

    // ---- fake transports for spawn/resolve/fetch signal flow ----

    struct FakeCatalogTransport {
        responses: Vec<(String, u16, String)>, // (url-substring, status, body)
    }

    impl crate::catalog::CatalogTransport for FakeCatalogTransport {
        fn get_json(&self, url: &str, _headers: &[(&str, &str)]) -> anyhow::Result<crate::catalog::HttpResult> {
            for (needle, status, body) in &self.responses {
                if url.contains(needle.as_str()) {
                    return Ok(crate::catalog::HttpResult { status: *status, body: body.clone() });
                }
            }
            anyhow::bail!("no fake response for url: {}", url)
        }
        fn post(&self, url: &str, _headers: &[(&str, &str)]) -> anyhow::Result<crate::catalog::HttpResult> {
            self.get_json(url, _headers)
        }
    }

    struct FakeYtmTransport {
        search: serde_json::Value,
        browse: serde_json::Value,
    }

    impl crate::ytm::client::Transport for FakeYtmTransport {
        fn post(
            &self,
            endpoint: &str,
            _body: &serde_json::Value,
            _params: Option<&str>,
        ) -> Result<serde_json::Value, crate::ytm::YtmError> {
            match endpoint {
                "search" => Ok(self.search.clone()),
                "browse" => Ok(self.browse.clone()),
                _ => Err(crate::ytm::YtmError::Transport(format!("unexpected endpoint: {endpoint}"))),
            }
        }
    }

    fn fake_ytm_client(search: serde_json::Value, browse: serde_json::Value) -> YtmClient {
        YtmClient::with_transport(Box::new(FakeYtmTransport { search, browse }))
    }

    fn apple_search_body() -> serde_json::Value {
        serde_json::json!({
            "results": {
                "songs": {"data": [
                    {"id": "song-1", "attributes": {"name": "Song One", "artistName": "Artist One", "albumName": "Album A", "durationInMillis": 180000}}
                ]},
                "albums": {"data": [
                    {"id": "album-1", "attributes": {"name": "Album A", "artistName": "Other Artist", "trackCount": 2}},
                    {"id": "album-2", "attributes": {"name": "Album A", "artistName": "Artist One", "trackCount": 2}}
                ]},
                "artists": {"data": [
                    {"id": "artist-1", "attributes": {"name": "Artist One"}}
                ]}
            }
        })
    }

    fn apple_album_tracks_body() -> serde_json::Value {
        serde_json::json!({
            "data": [{
                "attributes": {"name": "Album A"},
                "relationships": {"tracks": {"data": [
                    {"id": "song-1", "attributes": {"name": "One", "durationInMillis": 201000}},
                    {"id": "song-2", "attributes": {"name": "Two", "durationInMillis": 98700}}
                ]}}
            }]
        })
    }

    fn apple_transport() -> FakeCatalogTransport {
        FakeCatalogTransport {
            responses: vec![
                ("/v1/catalog/us/search".to_string(), 200, apple_search_body().to_string()),
                ("albums/album-1?".to_string(), 200, apple_album_tracks_body().to_string()),
                ("albums/album-2?".to_string(), 200, apple_album_tracks_body().to_string()),
            ],
        }
    }

    fn apple_transport_no_songs() -> FakeCatalogTransport {
        let mut body = apple_search_body();
        body["results"]["songs"]["data"] = serde_json::json!([]);
        FakeCatalogTransport {
            responses: vec![
                ("/v1/catalog/us/search".to_string(), 200, body.to_string()),
                ("albums/album-1?".to_string(), 200, apple_album_tracks_body().to_string()),
                ("albums/album-2?".to_string(), 200, apple_album_tracks_body().to_string()),
            ],
        }
    }

    fn empty_ytm() -> serde_json::Value {
        serde_json::json!({"contents": []})
    }

    fn apple_hit(kind: HitKind, id: &str, title: &str, artist: &str) -> CatalogHit {
        CatalogHit {
            source: SourceType::AppleMusic,
            kind,
            id: id.to_string(),
            title: title.to_string(),
            artist: Some(artist.to_string()),
            album: Some("Album A".to_string()),
            album_id: None,
            duration_secs: 180,
            artwork_url: None,
            track_count: None,
            year: None,
            in_library: false,
        }
    }

    fn recv_with_timeout(rx: &std::sync::mpsc::Receiver<CatalogSearchMsg>) -> CatalogSearchMsg {
        rx.recv_timeout(std::time::Duration::from_secs(10)).expect("search message must arrive")
    }

    #[test]
    fn spawn_search_sends_apple_hits_with_fake_transports() {
        let client = fake_ytm_client(empty_ytm(), empty_ytm());
        let transport = std::sync::Arc::new(apple_transport());
        let rx = spawn_search(7, "needle".to_string(), client, transport, Some("tok".to_string()));
        let msg = recv_with_timeout(&rx);
        let CatalogSearchMsg::Hits { seq, hits, notes } = msg;
        assert_eq!(seq, 7);
        // YouTube Music returns empty shelves -> 0 hits; Apple returns 1 song + 2 albums + 1 artist.
        assert!(hits.iter().any(|h| h.kind == HitKind::Song && h.id == "song-1"));
        assert!(hits.iter().any(|h| h.kind == HitKind::Album && h.id == "album-1"));
        assert!(hits.iter().any(|h| h.kind == HitKind::Artist && h.id == "artist-1"));
        assert!(notes.is_empty());
    }

    #[test]
    fn spawn_search_short_query_aborts_with_note() {
        let client = fake_ytm_client(empty_ytm(), empty_ytm());
        let transport = std::sync::Arc::new(apple_transport());
        let rx = spawn_search(1, "x".to_string(), client, transport, Some("tok".to_string()));
        let msg = recv_with_timeout(&rx);
        let CatalogSearchMsg::Hits { hits, notes, .. } = msg;
        assert!(hits.is_empty());
        assert!(notes.iter().any(|n| n.contains("at least 2 characters")));
    }

    #[test]
    fn resolve_album_hit_passes_album_hits_through() {
        let mut notes = Vec::new();
        let album = apple_hit(HitKind::Album, "album-2", "Album A", "Artist One");
        let client = fake_ytm_client(empty_ytm(), empty_ytm());
        let transport = apple_transport();
        let resolved = resolve_album_hit(&album, &client, &transport, Some("tok"), &mut notes);
        assert_eq!(resolved.unwrap().id, "album-2");
        assert!(notes.is_empty());
    }

    #[test]
    fn resolve_album_hit_apple_song_resolves_artist_match() {
        let mut notes = Vec::new();
        let song = apple_hit(HitKind::Song, "song-1", "Song One", "Artist One");
        let client = fake_ytm_client(empty_ytm(), empty_ytm());
        let transport = apple_transport();
        let resolved = resolve_album_hit(&song, &client, &transport, Some("tok"), &mut notes);
        // album-1 (Other Artist) must not win over album-2 (Artist One).
        assert_eq!(resolved.unwrap().id, "album-2");
        assert!(notes.is_empty());
    }

    #[test]
    fn resolve_album_hit_ytm_song_uses_album_id() {
        let mut notes = Vec::new();
        let mut hit = CatalogHit {
            source: SourceType::YouTubeMusic,
            kind: HitKind::Song,
            id: "vid-1".to_string(),
            title: "Song".to_string(),
            artist: Some("Artist One".to_string()),
            album: Some("Album A".to_string()),
            album_id: Some("MPRE-9".to_string()),
            duration_secs: 180,
            artwork_url: None,
            track_count: None,
            year: Some(2020),
            in_library: false,
        };
        let client = fake_ytm_client(empty_ytm(), empty_ytm());
        let transport = apple_transport();
        let resolved = resolve_album_hit(&hit, &client, &transport, None, &mut notes);
        let resolved = resolved.unwrap();
        assert_eq!(resolved.kind, HitKind::Album);
        assert_eq!(resolved.id, "MPRE-9");
        assert_eq!(resolved.title, "Album A");
        assert_eq!(resolved.artist.as_deref(), Some("Artist One"));
        hit.artist = None; // no further use
    }

    #[test]
    fn fetch_album_items_apple_fetches_tracks_and_synthesizes() {
        let album = apple_hit(HitKind::Album, "album-2", "Album A", "Artist One");
        let client = fake_ytm_client(empty_ytm(), empty_ytm());
        let transport = apple_transport();
        let (items, notes) = fetch_album_items(&album, &client, &transport, Some("tok"));
        assert!(notes.is_empty());
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].title, "One");
        assert_eq!(items[0].catalog_id.as_deref(), Some("song-1"));
        assert_eq!(items[0].duration_secs, 201);
        assert_eq!(items[1].title, "Two");
        assert_eq!(items[1].duration_secs, 98);
        assert_eq!(items[1].source_type, SourceType::AppleMusic);
    }

    #[test]
    fn fetch_album_items_apple_inherits_album_year() {
        let mut album = apple_hit(HitKind::Album, "album-2", "Album A", "Artist One");
        album.year = Some(1991);
        let client = fake_ytm_client(empty_ytm(), empty_ytm());
        let transport = apple_transport();
        let (items, _) = fetch_album_items(&album, &client, &transport, Some("tok"));
        assert!(items.iter().all(|i| i.year == Some(1991)));
    }

    #[test]
    fn spawn_album_add_end_to_end_apple_song() {
        let song = apple_hit(HitKind::Song, "song-1", "Song One", "Artist One");
        let client = fake_ytm_client(empty_ytm(), empty_ytm());
        let transport = std::sync::Arc::new(apple_transport());
        let rx = spawn_album_add(song, client, transport, Some("tok".to_string()));
        let msg = rx.recv_timeout(std::time::Duration::from_secs(10)).expect("album add message must arrive");
        let CatalogAddMsg::Items { label, items, notes, .. } = msg;
        assert_eq!(label, "Album A");
        assert_eq!(items.len(), 2);
        assert!(notes.is_empty());
    }

    #[test]
    fn spawn_artist_explore_end_to_end_apple() {
        let client = fake_ytm_client(empty_ytm(), empty_ytm());
        let transport = std::sync::Arc::new(apple_transport_no_songs());
        let rx = spawn_artist_explore("Artist One".to_string(), client, transport, Some("tok".to_string()), 1);
        let msg = rx.recv_timeout(std::time::Duration::from_secs(10)).expect("artist explore message must arrive");
        let ArtistExploreMsg::Ready { items, notes } = msg;
        assert!(notes.iter().any(|n| n.contains("track(s)")));
        assert_eq!(items.len(), 2, "the album's tracks are the items");
        assert_eq!(items[0].title, "One");
        assert_eq!(items[0].album, "Album A");
    }
}
