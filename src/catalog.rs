//! Catalog ids: one album by one, at most one request per 0.6s, 429-backoff,
//! and an album-tracks match to fill `media_items.catalog_id`
//! (NULL = not tried, "" = no match, otherwise the catalog id).

use anyhow::{Context, Result};
use std::collections::HashMap;
use std::process::Command;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A transport that performs one GET of `url` with explicit headers and
/// returns the body + status. Production uses curl; tests inject a fake
/// so the network-bound paths (token fetch, search, album tracks) are
/// exercised for real signal flow without touching the wire.
pub trait CatalogTransport: Send + Sync {
    fn get_json(&self, url: &str, headers: &[(&str, &str)]) -> Result<HttpResult>;
    /// POST to `url` with no body (the library-add routes take their payload
    /// in the query string). Same shape as `get_json`.
    fn post(&self, url: &str, headers: &[(&str, &str)]) -> Result<HttpResult>;
}

/// Shared, cheaply-cloneable transport handle for the background workers
/// (they move a client into a thread, so a `&dyn` is not enough).
pub type SharedCatalogTransport = Arc<dyn CatalogTransport>;

/// Production transport: shells out to curl (see `curl_request`).
pub struct CurlCatalogTransport;

impl CatalogTransport for CurlCatalogTransport {
    fn get_json(&self, url: &str, headers: &[(&str, &str)]) -> Result<HttpResult> {
        curl_request(url, headers, "GET")
    }
    fn post(&self, url: &str, headers: &[(&str, &str)]) -> Result<HttpResult> {
        curl_request(url, headers, "POST")
    }
}

/// One untried Apple track to match: (item_id, title, artist, album).
pub type CatalogItem = (String, String, String, String);

/// One album: (artist, album, per-track (item_id, title)).
type AlbumGroup = (String, String, Vec<(String, String)>);

/// Messages sent from the background catalog pass to the app thread.
pub enum CatalogMsg {
    /// Progress/debug status line.
    Status(String),
    /// A freshly fetched bearer token — the main thread caches it in meta.
    Token(String),
    /// Finished one album: (catalog_id, per-track assignments).
    AlbumDone {
        catalog_id: String,
        assignments: Vec<(String, String)>,
    },
}

pub(crate) fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.' || b == b'~' {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

/// FNV-1a over lowercased artist | album — same shape as the album art key.
fn album_key(artist: &str, album: &str) -> String {
    let key = format!(
        "{}|{}",
        artist.trim().to_lowercase(),
        album.trim().to_lowercase()
    );
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in key.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{:016x}", hash)
}

/// Alphanumerics only, lowercased — the comparison form for track titles.
fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase()
}

/// URL of Apple's documented song-artwork endpoint.
/// https://developer.apple.com/documentation/applemusicapi/songs/attributes-data.dictionary
pub fn song_artwork_url(catalog_id: &str, locale: &str) -> String {
    format!(
        "https://amp-api.music.apple.com/v1/catalog/us/songs/{catalog_id}?l={locale}"
    )
}

/// Parses a song-artwork response and returns the image URL (first data hit).
/// Tolerates both the array-of-hits and the single-object `data` shape.
pub fn parse_song_artwork_url(body: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let data = v.get("data")?;
    let entry = if let Some(arr) = data.as_array() { arr.first()? } else { data };
    entry
        .get("attributes")
        .and_then(|a| a.get("artwork"))
        .and_then(|a| a.get("url"))
        .and_then(|u| u.as_str())
        .map(String::from)
}

/// Fetch a web-player bearer token from music.apple.com (docs/PHASE6.md M3).
pub fn fetch_amp_token(transport: &dyn CatalogTransport) -> Result<String> {
    let page = transport.get_json(
        "https://music.apple.com/us/browse",
        &[("User-Agent", "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36")],
    )
    .context("fetching music.apple.com")?;
    if page.status != 200 {
        anyhow::bail!("music.apple.com returned HTTP {}", page.status);
    }
    let marker = "/assets/index~";
    let after = page
        .body
        .find(marker)
        .map(|i| &page.body[i + marker.len()..])
        .context("no index bundle in music.apple.com page")?;
    let asset_end = after
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' || c == '%' || c == '~'))
        .unwrap_or(after.len());
    let asset = &after[..asset_end];
    let bundle_url = format!("https://music.apple.com/assets/index~{}", asset);
    let bundle = transport.get_json(
        &bundle_url,
        &[("User-Agent", "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36")],
    )
    .context("fetching music.apple.com bundle")?;
    if bundle.status != 200 {
        anyhow::bail!("index bundle returned HTTP {}", bundle.status);
    }
    extract_jwt(&bundle.body)
}

fn extract_jwt(body: &str) -> Result<String> {
    let start = body.find("eyJ").context("no JWT in bundle")?;
    let rest = &body[start..];
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.'))
        .unwrap_or(rest.len());
    let jwt = &rest[..end];
    let parts: Vec<&str> = jwt.split('.').collect();
    if parts.len() != 3 || jwt.len() < 100 {
        anyhow::bail!("malformed JWT in bundle ({} parts, {} chars)", parts.len(), jwt.len());
    }
    Ok(jwt.to_string())
}

pub struct HttpResult {
    pub status: u16,
    pub body: String,
}

/// GETs or POSTs `url` with curl, returning the status code and body. The
/// status code is parsed from the trailing `%{http_code}` marker so body
/// content is preserved verbatim.
pub(crate) fn curl_request(url: &str, headers: &[(&str, &str)], method: &str) -> Result<HttpResult> {
    let mut args = vec!["-sS".to_string(), "-L".to_string()];
    if method == "POST" {
        args.push("-X".to_string());
        args.push("POST".to_string());
    }
    for (k, v) in headers {
        args.push("-H".to_string());
        args.push(format!("{}: {}", k, v));
    }
    args.push("-w".to_string());
    args.push("\n%{http_code}".to_string());
    args.push(url.to_string());
    let out = Command::new("curl")
        .args(&args)
        .output()
        .context("running curl")?;
    if !out.status.success() {
        anyhow::bail!(
            "curl failed (exit {:?}): {}",
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let (body, status_str) = match stdout.rsplit_once('\n') {
        Some((b, s)) => (b.to_string(), s.trim().to_string()),
        None => (stdout.to_string(), String::new()),
    };
    let status = status_str.parse::<u16>().unwrap_or(0);
    Ok(HttpResult { status, body })
}

/// One HTTP request with retry/backoff. `auth` owns the bearer token: it is
/// replaced with a fresh one on a 401/403 (and reported via `tx`).
/// Returns `Ok(Some(result))` on 200, `Ok(None)` when the request could not
/// complete (token unavailable after refetch, rate limiting capped).
fn request_with_backoff(
    transport: &dyn CatalogTransport,
    url: &str,
    headers: &[(&str, &str)],
    auth: &mut Option<String>,
    tx: &Sender<CatalogMsg>,
) -> Result<Option<HttpResult>> {
    let mut attempt: u32 = 0;
    let mut token_refetched = false;
    loop {
        let Some(token) = auth.clone() else {
            return Ok(None);
        };
        let auth_header = format!("Bearer {}", token);
        let mut owned: Vec<(&str, String)> = Vec::new();
        owned.push(("Authorization", auth_header));
        for (k, v) in headers {
            owned.push((k, (*v).to_string()));
        }
        let hdr_refs: Vec<(&str, &str)> = owned.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let r = match transport.get_json(url, &hdr_refs) {
            Ok(r) => r,
            Err(e) => {
                let _ = tx.send(CatalogMsg::Status(format!("catalog ids: request failed: {e:#}")));
                return Ok(None);
            }
        };
        match r.status {
            200 => return Ok(Some(r)),
            401 | 403 => {
                if token_refetched {
                    return Ok(None);
                }
                token_refetched = true;
                match fetch_amp_token(transport) {
                    Ok(fresh) => {
                        let _ = tx.send(CatalogMsg::Token(fresh.clone()));
                        *auth = Some(fresh);
                        continue;
                    }
                    Err(e) => {
                        let _ = tx.send(CatalogMsg::Status(format!(
                            "catalog ids: token refetch failed: {e:#}"
                        )));
                        return Ok(None);
                    }
                }
            }
            429 => {
                let secs = (60u64 << attempt.min(4)).min(600);
                let _ = tx.send(CatalogMsg::Status(format!(
                    "catalog ids: rate limited, backing off {}s",
                    secs
                )));
                std::thread::sleep(Duration::from_secs(secs));
                attempt += 1;
                if attempt > 5 {
                    let _ = tx.send(CatalogMsg::Status(
                        "catalog ids: rate limited after 5 backoffs; giving up this album".to_string(),
                    ));
                    return Ok(None);
                }
                continue;
            }
            _ => {
                let _ = tx.send(CatalogMsg::Status(format!(
                    "catalog ids: HTTP {}; giving up this album",
                    r.status
                )));
                return Ok(None);
            }
        }
    }
}

/// Album hits of a search response: `results.albums.data` (catalog
/// search), or top-level `data` (older shape, kept for safety).
fn album_hits(v: &serde_json::Value) -> Option<&Vec<serde_json::Value>> {
    v.pointer("/results/albums/data")
        .or_else(|| v.get("data"))
        .and_then(|d| d.as_array())
}

/// Parses one albums-search response and returns the first hit whose
/// attributes match the album (case-insensitive, trimmed).
fn parse_first_album_hit(body: &str, artist: &str, album: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let items = album_hits(&v)?;
    let artist = artist.trim().to_lowercase();
    let album = album.trim().to_lowercase();
    for hit in items {
        let Some(attrs) = hit.get("attributes") else { continue };
        let name = attrs.get("name").and_then(|n| n.as_str()).unwrap_or("").trim().to_lowercase();
        let artist_name = attrs
            .get("artistName")
            .and_then(|n| n.as_str())
            .unwrap_or("")
            .trim()
            .to_lowercase();
        if name == album && artist_name == artist {
            return hit.get("id").and_then(|i| i.as_str()).map(String::from);
        }
    }
    None
}

/// One album track with its duration (seconds; 0 = unknown).
#[derive(Debug, Clone, PartialEq)]
pub struct AlbumTrack {
    pub id: String,
    pub name: String,
    pub duration_secs: i64,
}

/// Parses one albums/<id>?include=tracks response → [AlbumTrack].
fn parse_album_tracks(body: &str) -> Vec<AlbumTrack> {
    let v: serde_json::Value = match serde_json::from_str(body) {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };
    let Some(data) = v.get("data").and_then(|d| d.as_array()) else { return Vec::new() };
    let Some(album) = data.first() else { return Vec::new() };
    let Some(tracks) = album
        .get("relationships")
        .and_then(|r| r.get("tracks"))
        .and_then(|t| t.get("data"))
        .and_then(|d| d.as_array())
    else { return Vec::new() };
    tracks
        .iter()
        .filter_map(|t| {
            let id = t.get("id").and_then(|i| i.as_str())?;
            let name = t
                .get("attributes")
                .and_then(|a| a.get("name"))
                .and_then(|n| n.as_str())?;
            let duration_secs = t
                .get("attributes")
                .map(search_hit_duration_secs)
                .unwrap_or(0)
                .max(0);
            Some(AlbumTrack { id: id.to_string(), name: name.to_string(), duration_secs })
        })
        .collect()
}

/// --- Apple catalog search ---------------------------------------------------
/// One hit from the Apple catalog search, normalized for the search overlay.
#[derive(Debug, Clone, PartialEq)]
pub enum AppleSearchKind {
    Song,
    Album,
    Artist,
}

#[derive(Debug, Clone)]
pub struct AppleSearchHit {
    pub kind: AppleSearchKind,
    pub id: String,
    pub title: String,
    pub artist_name: Option<String>,
    pub album_name: Option<String>,
    pub artwork_url: Option<String>,
    pub duration_secs: i64,
    pub track_count: Option<u32>,
    pub year: Option<i32>,
}

/// The items array of one type in a catalog search response:
/// `results.<type>.data` (the search shape), or top-level `data` (older).
fn search_hit_items<'a>(v: &'a serde_json::Value, type_key: &str) -> Option<&'a Vec<serde_json::Value>> {
    v.pointer(&format!("/results/{type_key}/data"))
        .or_else(|| v.get("data"))
        .and_then(|d| d.as_array())
}

/// Extract the artwork URL from an attributes object (both `artwork.url`
/// and the artist-artwork nested shape).
fn search_hit_artwork_url(attrs: &serde_json::Value) -> Option<String> {
    attrs
        .get("artwork")?
        .get("url")
        .and_then(|u| u.as_str())
        .map(String::from)
}

fn search_hit_duration_secs(attrs: &serde_json::Value) -> i64 {
    for key in ["durationInMillis", "durationMillis"] {
        if let Some(ms) = attrs.get(key).and_then(|d| d.as_i64()) {
            return ms / 1000;
        }
    }
    0
}

fn search_hit_track_count(attrs: &serde_json::Value) -> Option<u32> {
    attrs
        .get("trackCount")
        .or_else(|| attrs.get("track_count"))
        .and_then(|t| t.as_u64())
        .map(|t| t as u32)
}

/// Parse a catalog search response (`types` comma-separated, e.g.
/// "songs,albums,artists") into normalized hits. Unknown or malformed types
/// are skipped; malformed hits are dropped.
pub fn parse_search_hits(body: &str, types: &str) -> Vec<AppleSearchHit> {
    let v: serde_json::Value = match serde_json::from_str(body) {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };
    let mut out = Vec::new();
    for t in types.split(',') {
        let type_key = t.trim().to_lowercase();
        let Some(items) = search_hit_items(&v, &type_key) else {
            continue;
        };
        let kind = match type_key.as_str() {
            "songs" => AppleSearchKind::Song,
            "albums" => AppleSearchKind::Album,
            "artists" => AppleSearchKind::Artist,
            _ => continue,
        };
        for hit in items {
            let Some(attrs) = hit.get("attributes") else { continue };
            let Some(id) = hit.get("id").and_then(|i| i.as_str()) else { continue };
            let title = attrs
                .get("name")
                .and_then(|n| n.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if title.is_empty() {
                continue;
            }
            let artist_name = attrs
                .get("artistName")
                .and_then(|n| n.as_str())
                .map(String::from);
            let album_name = attrs
                .get("albumName")
                .and_then(|n| n.as_str())
                .map(String::from);
            let year = attrs
                .get("releaseDate")
                .and_then(|v| v.as_str())
                .and_then(crate::models::year_from_release_date_str);
            out.push(AppleSearchHit {
                kind: kind.clone(),
                id: id.to_string(),
                title,
                artist_name,
                album_name,
                artwork_url: search_hit_artwork_url(attrs),
                duration_secs: search_hit_duration_secs(attrs),
                track_count: search_hit_track_count(attrs),
                year,
            });
        }
    }
    out
}

/// Search the Apple catalog for `term` across the given `types` (comma
/// separated: "songs", "albums", "artists"). One HTTP request, Authorization
/// bearer token required. Fails loudly on non-200.
pub fn search_catalog(
    transport: &dyn CatalogTransport,
    term: &str,
    types: &str,
    limit: usize,
    token: &str,
) -> Result<Vec<AppleSearchHit>> {
    let url = format!(
        "https://amp-api.music.apple.com/v1/catalog/us/search?types={}&limit={}&term={}",
        urlencode(types),
        limit,
        urlencode(term)
    );
    let owned_auth = format!("Bearer {}", token);
    let hdr_refs: Vec<(&str, &str)> = vec![
        ("Authorization", owned_auth.as_str()),
        ("Origin", "https://music.apple.com"),
        (
            "User-Agent",
            "Apple Music/19.0 (iPhone11,2; U; CPU iPhone OS 17_0 like Mac OS X)",
        ),
    ];
    let r = transport.get_json(&url, &hdr_refs)?;
    if r.status != 200 {
        anyhow::bail!("Apple catalog search returned HTTP {}", r.status);
    }
    Ok(parse_search_hits(&r.body, types))
}

/// Fetch one album's tracks (`albums/<id>?include=tracks`):
/// [AlbumTrack] in the album's track order. One HTTP
/// request, Authorization bearer token required. Fails loudly on non-200.
pub fn fetch_album_tracks(
    transport: &dyn CatalogTransport,
    album_id: &str,
    token: &str,
) -> Result<Vec<AlbumTrack>> {
    let url = format!(
        "https://amp-api.music.apple.com/v1/catalog/us/albums/{}?include=tracks",
        album_id
    );
    let owned_auth = format!("Bearer {}", token);
    let hdr_refs: Vec<(&str, &str)> = vec![
        ("Authorization", owned_auth.as_str()),
        ("Origin", "https://music.apple.com"),
        (
            "User-Agent",
            "Apple Music/19.0 (iPhone11,2; U; CPU iPhone OS 17_0 like Mac OS X)",
        ),
    ];
    let r = transport.get_json(&url, &hdr_refs)?;
    if r.status != 200 {
        anyhow::bail!("Apple album tracks returned HTTP {}", r.status);
    }
    Ok(parse_album_tracks(&r.body))
}

/// Spawn the background catalog pass. Returns the receiver of messages.
pub fn spawn_catalog_pass(
    items: Vec<CatalogItem>,
    token: Option<String>,
    transport: SharedCatalogTransport,
) -> Receiver<CatalogMsg> {
    let (tx, rx) = channel();
    std::thread::spawn(move || run(items, token, transport, tx));
    rx
}

fn run(items: Vec<CatalogItem>, mut token: Option<String>, transport: SharedCatalogTransport, tx: Sender<CatalogMsg>) {
    if items.is_empty() {
        return;
    }

    // Group by album key, first-seen order.
    let mut groups: HashMap<String, AlbumGroup> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for (item_id, title, artist, album) in &items {
        let key = album_key(artist, album);
        let entry = groups.entry(key.clone()).or_insert_with(|| {
            order.push(key.clone());
            (artist.clone(), album.clone(), Vec::new())
        });
        entry.2.push((item_id.clone(), title.clone()));
    }

    if token.is_none() {
        match fetch_amp_token(transport.as_ref()) {
            Ok(t) => {
                let _ = tx.send(CatalogMsg::Token(t.clone()));
                token = Some(t);
            }
            Err(e) => {
                let _ = tx.send(CatalogMsg::Status(format!("catalog ids: no token ({e:#})")));
                return;
            }
        }
    }

    let headers: [(&'static str, &'static str); 2] = [
        ("Origin", "https://music.apple.com"),
        (
            "User-Agent",
            "Apple Music/19.0 (iPhone11,2; U; CPU iPhone OS 17_0 like Mac OS X)",
        ),
    ];
    let total = order.len();
    let mut logged_first_shape = false;
    let mut last_request = Instant::now();

    for (i, key) in order.iter().enumerate() {
        let (artist, album, tracks) = groups[key].clone();
        let _ = tx.send(CatalogMsg::Status(format!(
            "catalog ids: albums {}/{}",
            i + 1,
            total
        )));

        // Search albums (one request at most per 0.6s).
        let search_url = format!(
            "https://amp-api.music.apple.com/v1/catalog/us/search?types=albums&limit=5&term={}",
            urlencode(&format!("{album} {artist}"))
        );
        let elapsed = last_request.elapsed();
        if elapsed < Duration::from_millis(600) {
            std::thread::sleep(Duration::from_millis(600) - elapsed);
        }
        last_request = Instant::now();
        let search_result = request_with_backoff(transport.as_ref(), &search_url, &headers, &mut token, &tx);

        if !logged_first_shape {
            logged_first_shape = true;
            if let Ok(Some(r)) = &search_result {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&r.body) {
                    let top_keys: Vec<&str> = v
                        .as_object()
                        .map(|m| m.keys().map(|s| s.as_str()).collect())
                        .unwrap_or_default();
                    let hit_count = album_hits(&v).map(|a| a.len()).unwrap_or(0);
                    let _ = tx.send(CatalogMsg::Status(format!(
                        "catalog ids: albums search response top-level keys: {}; {} hits",
                        top_keys.join(","),
                        hit_count
                    )));
                }
            }
        }

        let album_id = match search_result {
            Ok(Some(r)) => parse_first_album_hit(&r.body, &artist, &album).unwrap_or_default(),
            _ => continue, // failure: leave rows NULL, retry next pass
        };

        // Fetch the album's tracks (one request at most per 0.6s).
        let mut matched_tracks: Vec<AlbumTrack> = Vec::new();
        if !album_id.is_empty() {
            let elapsed = last_request.elapsed();
            if elapsed < Duration::from_millis(600) {
                std::thread::sleep(Duration::from_millis(600) - elapsed);
            }
            last_request = Instant::now();
            let tracks_url = format!(
                "https://amp-api.music.apple.com/v1/catalog/us/albums/{}?include=tracks",
                album_id
            );
            match request_with_backoff(transport.as_ref(), &tracks_url, &headers, &mut token, &tx) {
                Ok(Some(r)) => matched_tracks = parse_album_tracks(&r.body),
                _ => continue, // failure: leave rows NULL, retry next pass
            }
        }

        // Write assignments: matched tracks get the song id, the rest "".
        let assignments = tracks
            .iter()
            .map(|(item_id, title)| {
                let song_id = if album_id.is_empty() {
                    None
                } else {
                    matched_tracks
                        .iter()
                        .find(|t| norm(&t.name) == norm(title))
                        .map(|t| t.id.clone())
                };
                (item_id.clone(), song_id.unwrap_or_default())
            })
            .collect();
        let _ = tx.send(CatalogMsg::AlbumDone {
            catalog_id: album_id.clone(),
            assignments,
        });
    }
}

/// Store the media-user-token in the macOS Keychain (`aurora` service,
/// `media-user-token` account). Overwritten on save.
pub fn set_apple_token(token: &str) -> Result<()> {
    let out = Command::new("security")
        .arg("add-generic-password")
        .arg("-U")
        .arg("-s")
        .arg("aurora")
        .arg("-a")
        .arg("media-user-token")
        .arg("-w")
        .arg(token)
        .output()
        .context("running security add-generic-password")?;
    if !out.status.success() {
        anyhow::bail!(
            "security add-generic-password exited with {}: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
    }
    Ok(())
}

/// Read the stored media-user-token, if any. Never logs or returns it in
/// plaintext to callers that don't need it.
pub fn apple_token() -> Option<String> {
    let out = Command::new("security")
        .arg("find-generic-password")
        .arg("-s")
        .arg("aurora")
        .arg("-a")
        .arg("media-user-token")
        .arg("-w")
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() { None } else { Some(s) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn norm_strips_non_alphanumerics_and_case() {
        assert_eq!(norm("Bohemian Rhapsody! (Live)"), "bohemianrhapsodylive");
        assert_eq!(norm(""), "");
    }

    #[test]
    fn urlencode_escapes_spaces_and_specials() {
        assert_eq!(urlencode("a b&c"), "a%20b%26c");
        assert_eq!(urlencode("keep.~-_"), "keep.~-_");
    }

    #[test]
    fn album_key_matches_shape() {
        assert_eq!(album_key("Artist", "Album").len(), 16);
        assert_eq!(album_key("artist", "album"), album_key("ARTIST", "ALBUM"));
    }

    #[test]
    fn parse_album_tracks_reads_relationship() {
        let body = r#"{"data":[{"attributes":{"name":"T"},"relationships":{"tracks":{"data":[{"id":"song1","attributes":{"name":"One"}},{"id":"song2","attributes":{"name":"Two"}}]}}}]}"#;
        assert_eq!(
            parse_album_tracks(body),
            vec![
                AlbumTrack { id: "song1".to_string(), name: "One".to_string(), duration_secs: 0 },
                AlbumTrack { id: "song2".to_string(), name: "Two".to_string(), duration_secs: 0 },
            ]
        );
    }

    #[test]
    fn parse_album_tracks_reads_durations() {
        let body = r#"{"data":[{"attributes":{"name":"T"},"relationships":{"tracks":{"data":[{"id":"song1","attributes":{"name":"One","durationInMillis":123000}},{"id":"song2","attributes":{"name":"Two"}}]}}}]}"#;
        assert_eq!(
            parse_album_tracks(body),
            vec![
                AlbumTrack { id: "song1".to_string(), name: "One".to_string(), duration_secs: 123 },
                AlbumTrack { id: "song2".to_string(), name: "Two".to_string(), duration_secs: 0 },
            ]
        );
    }

    #[test]
    fn parse_first_album_hit_matches_case_insensitively() {
        let body = r#"{"data":[{"id":"1","attributes":{"name":"Other","artistName":"Someone"}},{"id":"2","attributes":{"name":"Album","artistName":"Artist"}}]}"#;
        assert_eq!(parse_first_album_hit(body, "artist", "album"), Some("2".to_string()));
    }

    #[test]
    fn parse_first_album_hit_reads_results_albums_data() {
        let body = r#"{"results":{"albums":{"data":[{"id":"7","attributes":{"name":"Album","artistName":"Artist"}}]}},"meta":{}}"#;
        assert_eq!(parse_first_album_hit(body, "artist", "album"), Some("7".to_string()));
    }

    #[test]
    fn parse_first_album_hit_empty_when_no_match() {
        let body = r#"{"data":[{"id":"1","attributes":{"name":"Other","artistName":"Someone"}}]}"#;
        assert_eq!(parse_first_album_hit(body, "artist", "album"), None);
    }

    #[test]
    fn parse_search_hits_reads_songs_albums_artists() {
        let body = r#"{
            "results": {
                "songs": {"data": [{"id": "song1", "attributes": {"name": "Song A", "artistName": "Artist One", "albumName": "Album A", "durationInMillis": 248788, "artwork": {"url": "https://img.example/song"}}}]},
                "albums": {"data": [{"id": "album1", "attributes": {"name": "Album A", "artistName": "Artist One", "trackCount": 12, "artwork": {"url": "https://img.example/album"}}}]},
                "artists": {"data": [{"id": "artist1", "attributes": {"name": "Artist One", "artwork": {"url": "https://img.example/artist"}}}]}
            }
        }"#;
        let hits = parse_search_hits(body, "songs,albums,artists");
        assert_eq!(hits.len(), 3);
        let song = hits.iter().find(|h| h.kind == AppleSearchKind::Song).unwrap();
        assert_eq!(song.id, "song1");
        assert_eq!(song.title, "Song A");
        assert_eq!(song.artist_name.as_deref(), Some("Artist One"));
        assert_eq!(song.album_name.as_deref(), Some("Album A"));
        assert_eq!(song.duration_secs, 248);
        assert_eq!(song.artwork_url.as_deref(), Some("https://img.example/song"));
        let album = hits.iter().find(|h| h.kind == AppleSearchKind::Album).unwrap();
        assert_eq!(album.id, "album1");
        assert_eq!(album.track_count, Some(12));
        let artist = hits.iter().find(|h| h.kind == AppleSearchKind::Artist).unwrap();
        assert_eq!(artist.title, "Artist One");
        assert_eq!(artist.duration_secs, 0);
    }

    #[test]
    fn parse_search_hits_reads_release_year_from_songs_and_albums() {
        let body = r#"{
            "results": {
                "songs": {"data": [{"id": "song1", "attributes": {"name": "Song A", "releaseDate": "2021-06-01"}}]},
                "albums": {"data": [{"id": "album1", "attributes": {"name": "Album A", "releaseDate": "1991-01-01"}}]}
            }
        }"#;
        let hits = parse_search_hits(body, "songs,albums");
        assert_eq!(hits.len(), 2);
        let song = hits.iter().find(|h| h.kind == AppleSearchKind::Song).unwrap();
        assert_eq!(song.year, Some(2021));
        let album = hits.iter().find(|h| h.kind == AppleSearchKind::Album).unwrap();
        assert_eq!(album.year, Some(1991));
    }

    #[test]
    fn parse_search_hits_skips_malformed_and_unknown_types() {
        let body = r#"{"results": {"songs": {"data": [{"id": "1", "attributes": {"name": ""}}, {"id": "2", "attributes": {"name": "Song"}}, {"attributes": {"name": "No ID"}}]}, "playlists": {"data": [{"id": "x", "attributes": {"name": "P"}}]}}}"#;
        // "songs" only — playlists is not a supported type, and malformed hits are dropped.
        let hits = parse_search_hits(body, "songs");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "2");
        assert_eq!(hits[0].kind, AppleSearchKind::Song);
        assert!(parse_search_hits("not json", "songs").is_empty());
        assert!(parse_search_hits("{}", "songs").is_empty());
    }

    #[test]
    fn parse_search_hits_reads_top_level_data_shape() {
        let body = r#"{"data": [{"id": "1", "attributes": {"name": "Song", "artistName": "A"}}]}"#;
        let hits = parse_search_hits(body, "songs");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "Song");
    }
    // ---- fake-transport tests (full HTTP signal flow) ----

    struct FakeTransport {
        responses: Vec<(String, u16, String)>,
    }

    impl CatalogTransport for FakeTransport {
        fn get_json(&self, url: &str, _headers: &[(&str, &str)]) -> Result<HttpResult> {
            for (needle, status, body) in &self.responses {
                if url.contains(needle.as_str()) {
                    return Ok(HttpResult { status: *status, body: body.clone() });
                }
            }
            anyhow::bail!("no fake response for url: {}", url)
        }
        fn post(&self, url: &str, _headers: &[(&str, &str)]) -> Result<HttpResult> {
            self.get_json(url, _headers)
        }
    }

    #[test]
    fn fetch_amp_token_extracts_jwt_from_bundle() {
        let jwt_header = "eyJ".to_string() + &"h".repeat(100);
        let jwt = format!("{}.{}.{}", jwt_header, "m".repeat(8), "s".repeat(4));
        let page = "<html><script src=\"/assets/index~abcdef-123\"></script></html>".to_string();
        let bundle = format!("...bundle...{}", jwt);
        let transport = FakeTransport {
            responses: vec![
                ("music.apple.com/us/browse".to_string(), 200, page),
                ("music.apple.com/assets/index~".to_string(), 200, bundle),
            ],
        };
        let token = fetch_amp_token(&transport).expect("token must parse");
        assert_eq!(token, jwt);
    }

    #[test]
    fn fetch_amp_token_fails_loudly_on_non_200_page() {
        let transport = FakeTransport {
            responses: vec![
                ("music.apple.com/us/browse".to_string(), 403, "forbidden".to_string()),
            ],
        };
        let err = fetch_amp_token(&transport).unwrap_err();
        assert!(err.to_string().contains("HTTP 403"), "error was: {err:#}");
    }

    #[test]
    fn search_catalog_hits_200_body() {
        let body = r#"{"results": {"songs": {"data": [{"id": "song1", "attributes": {"name": "Song A", "artistName": "Artist One", "albumName": "Album A", "durationInMillis": 248788, "artwork": {"url": "https://img.example/song"}}}]}}}"#.to_string();
        let transport = FakeTransport {
            responses: vec![("/v1/catalog/us/search".to_string(), 200, body)],
        };
        let hits = search_catalog(&transport, "needle", "songs", 10, "tok").expect("search must parse");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "song1");
        assert_eq!(hits[0].title, "Song A");
        assert_eq!(hits[0].duration_secs, 248);
    }

    #[test]
    fn search_catalog_bails_on_non_200() {
        let transport = FakeTransport {
            responses: vec![("/v1/catalog/us/search".to_string(), 500, "boom".to_string())],
        };
        let err = search_catalog(&transport, "needle", "songs", 10, "tok").unwrap_err();
        assert!(err.to_string().contains("HTTP 500"), "error was: {err:#}");
    }

    #[test]
    fn fetch_album_tracks_hits_200_body() {
        let body = r#"{"data":[{"attributes":{"name":"Album A"},"relationships":{"tracks":{"data":[{"id":"song1","attributes":{"name":"One"}},{"id":"song2","attributes":{"name":"Two"}}]}}}]}"#.to_string();
        let transport = FakeTransport {
            responses: vec![("albums/album-9?".to_string(), 200, body)],
        };
        let tracks = fetch_album_tracks(&transport, "album-9", "tok").expect("tracks must parse");
        assert_eq!(tracks, vec![
            AlbumTrack { id: "song1".to_string(), name: "One".to_string(), duration_secs: 0 },
            AlbumTrack { id: "song2".to_string(), name: "Two".to_string(), duration_secs: 0 },
        ]);
    }

    #[test]
    fn fetch_album_tracks_bails_on_non_200() {
        let transport = FakeTransport {
            responses: vec![("albums/album-9?".to_string(), 404, "nope".to_string())],
        };
        let err = fetch_album_tracks(&transport, "album-9", "tok").unwrap_err();
        assert!(err.to_string().contains("HTTP 404"), "error was: {err:#}");
    }}
