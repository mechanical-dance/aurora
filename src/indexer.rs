use anyhow::{Context, Result};
use rayon::prelude::*;
use lofty::prelude::*;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::models::{MediaItem, SourceType};
use serde_json::Value;

const AUDIO_EXTS: &[&str] = &["mp3", "m4a", "flac", "ogg", "wav", "opus", "aac", "wma", "aiff", "aif"];

/// Syscall-free exclude filter: canonicalizes each exclude dir once at
/// construction, then tests paths lexically against both the raw and the
/// canonical forms (paths stored in the DB come from walking the configured
/// dirs without resolving symlinks, so raw must stay).
pub struct Excludes {
    raw: Vec<PathBuf>,
    canon: Vec<PathBuf>,
}

impl Excludes {
    pub fn new(dirs: &[PathBuf]) -> Self {
        let raw = dirs.to_vec();
        let canon = dirs.iter().map(|d| std::fs::canonicalize(d).unwrap_or_else(|_| d.clone())).collect();
        Excludes { raw, canon }
    }

    fn contains(&self, path: &Path) -> bool {
        self.raw.iter().any(|e| path.starts_with(e))
            || self.canon.iter().any(|e| path.starts_with(e))
    }
}

/// True if `path` is excluded by the given `Excludes` (it's under one of
/// them — in either raw or canonical form) or if any of its path segments is
/// exactly `Samples`. Syscall-free: lexical prefix tests only.
pub fn is_excluded_path(path: &Path, excludes: &Excludes) -> bool {
    if path.components().any(|c| c.as_os_str() == "Samples") {
        return true;
    }
    excludes.contains(path)
}

/// Walk a directory tree for audio files (non-recursive-symlink safe).
/// Skips any dir under an excluded path and any path with a `Samples` segment.
pub fn find_local_files(dirs: &[PathBuf], exclude_dirs: &[PathBuf]) -> Vec<PathBuf> {
    let excludes = Excludes::new(exclude_dirs);
    let mut out = Vec::new();
    let mut stack: Vec<PathBuf> = dirs.to_vec();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    while let Some(dir) = stack.pop() {
        if !dir.exists() { continue; }
        let canonical = std::fs::canonicalize(&dir).unwrap_or(dir.clone());
        if is_excluded_path(&dir, &excludes) || is_excluded_path(&canonical, &excludes) { continue; }
        if !seen.insert(canonical) { continue; }
        let read = match std::fs::read_dir(&dir) {
            Ok(r) => r,
            Err(_) => continue,
        };
        for ent in read.flatten() {
            let p = ent.path();
            let ft = match ent.file_type() { Ok(t) => t, Err(_) => continue };
            if ft.is_symlink() { continue; }
            if ft.is_dir() {
                // File entries are covered by their parent dir; dirs must be
                // checked explicitly against both raw and canonical forms.
                if is_excluded_path(&p, &excludes) { continue; }
                stack.push(p);
            } else if ft.is_file() {
                if let Some(ext) = p.extension().map(|e| e.to_string_lossy().to_lowercase()) {
                    if AUDIO_EXTS.contains(&ext.as_str()) {
                        out.push(p);
                    }
                }
            }
        }
    }
    out.sort();
    out
}

/// Metadata extracted from a local file: (title, artist, album, duration_secs, track_no, disc_no).
type LocalMeta = (String, String, String, i64, Option<u32>, Option<u32>, Option<String>, Option<i32>);

/// Extract metadata with lofty (in-process, no subprocess).
fn probe_file(path: &Path) -> Result<LocalMeta> {
    let tagged = lofty::read_from_path(path).context("lofty read failed")?;
    let props = tagged.properties();
    let tag = tagged.primary_tag().or_else(|| tagged.first_tag());
    let (title, artist, album) = match tag {
        Some(t) => (
            t.title().map(|s| s.to_string()).unwrap_or_default(),
            t.artist().map(|s| s.to_string()).unwrap_or_default(),
            t.album().map(|s| s.to_string()).unwrap_or_default(),
        ),
        None => (String::new(), String::new(), String::new()),
    };
    let (track_no, disc_no) = match tag {
        Some(t) => (t.track().filter(|&n| n > 0), t.disk().filter(|&n| n > 0)),
        None => (None, None),
    };
    let album_artist = tag
        .and_then(|t| t.get_string(&lofty::prelude::ItemKey::AlbumArtist).map(|s| s.to_string()))
        .filter(|s| !s.trim().is_empty());
    let year = tag.and_then(|t| t.year()).map(|y| y as i32).filter(|&y| (1900..=2100).contains(&y));
    let dur = props.duration().as_secs() as i64;
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    Ok((
        if title.is_empty() { stem } else { title },
        if artist.is_empty() { "Unknown artist".to_string() } else { artist },
        if album.is_empty() { "Unknown album".to_string() } else { album },
        dur,
        track_no,
        disc_no,
        album_artist,
        year,
    ))
}

/// Extract artwork for `path`: the embedded picture first (copied into the
/// cache dir), then a sidecar — `cover.jpg`, then `folder.jpg` beside the
/// audio file. The sidecar path is returned as-is (the file is read-only,
/// never copied or modified). Unreadable or unusable sidecars are skipped;
/// if neither works the file is simply art-less (None).
fn extract_art(path: &Path, cache_dir: &Path) -> Option<PathBuf> {
    embedded_art(path, cache_dir).or_else(|| sidecar_image(path))
}

/// The cache key is derived from (path, mtime, size) so two files that
/// happen to share a filename (e.g. every "01 Intro.mp3" in a collection)
/// never collide, and a changed file gets a fresh cache entry.
fn embedded_art(path: &Path, cache_dir: &Path) -> Option<PathBuf> {
    let meta = std::fs::metadata(path).ok()?;
    let key = art_cache_key(path, &meta);
    let out_dir = cache_dir.to_path_buf();
    let _ = std::fs::create_dir_all(&out_dir);
    let out = out_dir.join(format!("{}.img", key));
    let tagged = lofty::read_from_path(path).ok()?;
    let tag = tagged.primary_tag().or_else(|| tagged.first_tag())?;
    let pic = tag.pictures().first()?;
    if std::fs::write(&out, pic.data()).is_ok() && out.exists() {
        Some(out)
    } else {
        None
    }
}

/// First usable image sidecar beside the audio file: `cover.jpg`, then
/// `folder.jpg`. Returns the sidecar's path or None.
fn sidecar_image(path: &Path) -> Option<PathBuf> {
    let dir = path.parent()?;
    for name in ["cover.jpg", "folder.jpg"] {
        let sidecar = dir.join(name);
        let Ok(meta) = std::fs::metadata(&sidecar) else { continue };
        if !meta.is_file() { continue; }
        let usable = image::ImageReader::open(&sidecar)
            .and_then(|r| r.with_guessed_format())
            .map(|r| r.decode())
            .map(|res| res.is_ok())
            .unwrap_or(false);
        if usable {
            return Some(sidecar);
        }
    }
    None
}

/// FNV-1a over (path, modified-time nanos, size) — deterministic, no deps.
fn art_cache_key(path: &Path, meta: &std::fs::Metadata) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    let mut mix = |b: u8| { h = (h ^ b as u64).wrapping_mul(0x100000001b3); };
    for b in path.to_string_lossy().as_bytes() { mix(*b); }
    let mtime = meta.modified().ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    for b in mtime.to_le_bytes() { mix(b); }
    for b in meta.len().to_le_bytes() { mix(b); }
    format!("{:016x}", h)
}

/// Build a MediaItem for a local file (metadata + art).
pub fn index_local_file(path: &Path, cache_dir: &Path) -> Result<MediaItem> {
    let (title, artist, album, dur, track_no, disc_no, album_artist, year) = probe_file(path)?;
    let mut item = MediaItem::new(
        title, artist, album, dur,
        SourceType::Local,
        Some(path.to_path_buf()),
    );
    item.track_no = track_no;
    item.disc_no = disc_no;
    item.album_artist = album_artist;
    item.year = year;
    if let Some(art) = extract_art(path, cache_dir) {
        item.art_path = Some(art);
    }
    Ok(item)
}

/// Build a MediaItem for an Apple Music track (metadata only; art not
/// available via AppleScript reliably).
pub fn index_apple_music_item(title: &str, artist: &str, album: &str, dur: i64) -> MediaItem {
    MediaItem::new(
        title.to_string(), artist.to_string(), album.to_string(), dur,
        SourceType::AppleMusic, None,
    )
}

/// Build a MediaItem for an Apple Music track (metadata only; art not
/// available via AppleScript reliably).
pub fn index_apple_music_item_with_id(title: &str, artist: &str, album: &str, dur: i64, music_id: Option<String>) -> MediaItem {
    let mut it = index_apple_music_item(title, artist, album, dur);
    // Prefer the persistent Music.app id as the stable identity; the
    // title|artist fallback only applies when the track has no id.
    if let Some(mid) = &music_id {
        if !mid.trim().is_empty() {
            it.id = format!("apple:{}", mid.trim());
        }
    }
    it.music_id = music_id;
    it
}

/// Index all Apple Music tracks with a single JXA call. A one-shot
/// `repeat` over the whole library in one AppleScript is far too slow
/// (~19k tracks; minutes and never returns), but JXA JSON.stringify is
/// fast (~0.4s for 20k tracks) — one call, then we slice the result.
pub fn apple_bulk() -> Result<Vec<MediaItem>> {
    let script = r#"const Music = Application('Music');
const T = Music.libraryPlaylists[0].tracks;
JSON.stringify({ name: T.name(), artist: T.artist(), album: T.album(),
  duration: T.duration(), pid: T.persistentID(), track: T.trackNumber(),
  disc: T.discNumber(), albumArtist: T.albumArtist(), releaseDate: T.releaseDate() });"#;
    let out = std::process::Command::new("osascript")
        .args(["-l", "JavaScript", "-e", script])
        .output()?;
    if !out.status.success() {
        anyhow::bail!("apple music bulk failed: {}", String::from_utf8_lossy(&out.stderr));
    }
    parse_apple_bulk_output(&out.stdout)
}

/// Parse the JSON output of the bulk JXA call. `name`/`artist`/`album`/
/// `duration`/`pid` come back as parallel arrays of equal length.
fn parse_apple_bulk_output(stdout: &[u8]) -> Result<Vec<MediaItem>> {
    #[derive(serde::Deserialize)]
    struct Raw {
        name: Vec<Option<String>>,
        artist: Vec<Option<String>>,
        album: Vec<Option<String>>,
        duration: Vec<Option<f64>>,
        pid: Vec<Option<String>>,
        track: Option<Vec<Option<f64>>>,
        disc: Option<Vec<Option<f64>>>,
        #[serde(rename = "albumArtist")]
        album_artist: Option<Vec<Option<String>>>,
        #[serde(rename = "releaseDate")]
        release_date: Option<Vec<Option<String>>>,
    }
    let raw: Raw = serde_json::from_slice(stdout)
        .map_err(|e| anyhow::anyhow!("apple bulk failed to parse: {}", e))?;
    let n = raw.name.len().min(raw.artist.len()).min(raw.album.len())
        .min(raw.duration.len()).min(raw.pid.len());
    let mut items = Vec::new();
    for i in 0..n {
        let name = raw.name[i].clone().unwrap_or_default();
        let artist = raw.artist[i].clone().unwrap_or_default();
        let album = raw.album[i].clone().unwrap_or_default();
        let dur = raw.duration[i].unwrap_or(0.0) as i64;
        let pid = raw.pid[i].clone().unwrap_or_default();
        let music_id = if !pid.trim().is_empty() {
            Some(pid.trim().to_string())
        } else {
            None
        };
        let mut item = index_apple_music_item_with_id(
            &name, &artist, &album, dur, music_id,
        );
        let pick = |v: &Option<Vec<Option<f64>>>, i: usize| v.as_ref().and_then(|vv| vv.get(i)).copied().flatten().map(|f| f as u32).filter(|&n| n > 0);
        let pick_text = |v: &Option<Vec<Option<String>>>, i: usize| {
            v.as_ref().and_then(|vv| vv.get(i))
                .and_then(|o| o.as_ref())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        };
        item.track_no = pick(&raw.track, i);
        item.disc_no = pick(&raw.disc, i);
        item.album_artist = pick_text(&raw.album_artist, i);
        item.year = raw.release_date.as_ref()
            .and_then(|v| v.get(i))
            .and_then(|o| o.as_ref())
            .and_then(|s| crate::models::year_from_release_date_str(s));
        items.push(item);
    }
    Ok(items)
}

/// Enumerate user playlists (skip special/smart ones) with persistent IDs.
/// One JXA call; tracks are matched to media_items by music_id later.
pub fn fetch_apple_playlists() -> Result<Vec<crate::db::ApplePlaylistImport>> {
    let script = r#"const Music = Application('Music'); const out = [];
for (const p of Music.userPlaylists()) {
  if (p.specialKind() !== 'none') continue;
  out.push({ pid: p.persistentID(), name: p.name(),
             tracks: p.tracks.persistentID() });
}
JSON.stringify(out);"#;
    let out = std::process::Command::new("osascript")
        .args(["-l", "JavaScript", "-e", script])
        .output()?;
    if !out.status.success() {
        anyhow::bail!("apple playlists failed: {}", String::from_utf8_lossy(&out.stderr));
    }
    #[derive(serde::Deserialize)]
    struct RawPlaylist {
        pid: String,
        name: String,
        tracks: Vec<String>,
    }
    let raw: Vec<RawPlaylist> = serde_json::from_slice(&out.stdout)
        .with_context(|| "parsing apple playlist JSON")?;
    Ok(raw
        .into_iter()
        .filter(|r| !r.name.is_empty() && !r.pid.is_empty())
        .map(|r| crate::db::ApplePlaylistImport {
            pid: r.pid,
            name: r.name,
            track_pids: r.tracks,
        })
        .collect())
}

/// Index all apple music tracks, sending a Batch per chunk so the app sees
/// progress. Returns the number of items indexed and the set of persistent
/// IDs seen (Some only on a complete, successful scan — used to remove
/// stale Apple rows).
pub fn index_apple_music(
    events: Option<std::sync::mpsc::Sender<IndexEvent>>,
) -> Result<(usize, std::collections::HashSet<String>)> {
    let items = apple_bulk().context("apple music scan")?;
    if items.is_empty() {
        anyhow::bail!("apple music scan returned 0 tracks");
    }
    let total = items.len();
    let mut ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    for item in &items {
        if let Some(mid) = &item.music_id {
            let mid = mid.trim();
            if !mid.is_empty() { ids.insert(mid.to_string()); }
        }
    }
    let mut indexed = 0usize;
    for chunk in items.chunks(100) {
        if let Some(tx) = &events {
            let _ = tx.send(IndexEvent::Batch {
                source: IndexSource::Apple,
                items: chunk.to_vec(),
            });
            let _ = tx.send(IndexEvent::Progress {
                source: IndexSource::Apple,
                done: indexed + chunk.len(),
                total,
            });
        }
        indexed += chunk.len();
    }
    Ok((indexed, ids))
}

/// Which source produced an index event or job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexSource {
    Local,
    Apple,
    YouTubeMusic,
}

impl IndexSource {
    /// Short label for this source (headless paths print it with status
    /// lines; the app uses `source_set::SourceId::label` instead).
    pub fn label(&self) -> &'static str {
        match self {
            IndexSource::Local => "local",
            IndexSource::Apple => "apple music",
            IndexSource::YouTubeMusic => "yt music",
        }
    }
}

/// Indexer events streamed to the app so the list fills up progressively
/// and the progress bar reflects reality.
#[derive(Debug, Clone)]
pub enum IndexEvent {
    /// A chunk of newly indexed items (apply immediately).
    Batch { source: IndexSource, items: Vec<MediaItem> },
    /// Structured progress: `done` indexed so far, out of `total` items
    /// being indexed this run (`total` is 0 until the source knows it).
    /// The app renders this; headless paths ignore it.
    Progress { source: IndexSource, done: usize, total: usize },
    /// Human-readable informational line (headless paths print it; the app
    /// ignores it).
    Status { source: IndexSource, line: String },
    /// Index finished for this source; carries the full live local-path set
    /// (for stale removal) / Apple persistent-id set / YouTube Music video-id
    /// set, if applicable.
    // Job-level failures are surfaced as IndexMsg::Failed by the caller.
    Done { source: IndexSource, live_paths: HashSet<PathBuf>, apple_ok: bool, apple_ids: Option<std::collections::HashSet<String>>, ytm_ids: Option<std::collections::HashSet<String>> },
    /// Per-song artist credits from the YouTube Music library (A2): one
    /// entry per indexed song, carrying the position-ordered
    /// (channel id, name) pairs. Sent before the Done event so the app
    /// can queue the writer-thread write while the UI keeps flowing.
    YtmCredits { credits: Vec<(String, Vec<(String, String)>)> },
}

const BATCH_SIZE: usize = 100;

/// Local-files job: walk, parse, emit batches. Returns the live path set.
pub fn run_local_job(
    dirs: Vec<PathBuf>,
    exclude_dirs: Vec<PathBuf>,
    cache_dir: PathBuf,
    skip_existing: Option<std::collections::HashMap<PathBuf, (i64, i64)>>,
    events: Option<std::sync::mpsc::Sender<IndexEvent>>,
) -> std::result::Result<std::collections::HashSet<PathBuf>, anyhow::Error> {
    let events = events.unwrap_or_else(|| {
        let (tx, _rx) = std::sync::mpsc::channel();
        tx
    });
    let mut live: HashSet<PathBuf> = HashSet::new();
    let files = find_local_files(&dirs, &exclude_dirs);
    let mut batch: Vec<MediaItem> = Vec::new();
    let files: Vec<PathBuf> = files.into_iter().filter(|f| {
        let canon = std::fs::canonicalize(f).unwrap_or(f.clone());
        live.insert(canon.clone());
        match &skip_existing {
            Some(existing) => match existing.get(&canon) {
                Some((mtime, size)) => {
                    let ok = std::fs::metadata(&canon).map(|m| {
                        let mt = m.modified().ok()
                            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                            .map(|d| d.as_nanos() as i64)
                            .unwrap_or(0);
                        mt == *mtime && m.len() as i64 == *size
                    }).unwrap_or(false);
                    !ok
                }
                None => true,
            }
            None => true,
        }
    }).collect();
    let total = files.len();
    let _ = events.send(IndexEvent::Progress {
        source: IndexSource::Local,
        done: 0,
        total,
    });
    let scanned: Vec<(PathBuf, anyhow::Result<MediaItem>)> = files
        .par_iter()
        .map(|f| (f.clone(), index_local_file(f, &cache_dir)))
        .collect();
    for (i, (f, res)) in scanned.into_iter().enumerate() {
        match res {
            Ok(item) => batch.push(item),
            Err(e) => {
                let _ = events.send(IndexEvent::Status {
                    source: IndexSource::Local,
                    line: format!(
                        "skip {}: {}",
                        f.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
                        e
                    ),
                });
            }
        }
        if (i + 1) % BATCH_SIZE == 0 {
            if !batch.is_empty() {
                let _ = events.send(IndexEvent::Batch { source: IndexSource::Local, items: std::mem::take(&mut batch) });
            }
            let _ = events.send(IndexEvent::Progress {
                source: IndexSource::Local,
                done: i + 1,
                total,
            });
        }
    }
    if !batch.is_empty() {
        let _ = events.send(IndexEvent::Batch { source: IndexSource::Local, items: batch });
    }
    Ok(live)
}

/// Apple Music job: scan Music.app. Returns the persistent-id set on success.
pub fn run_apple_job(
    events: Option<std::sync::mpsc::Sender<IndexEvent>>,
) -> std::result::Result<Option<HashSet<String>>, anyhow::Error> {
    let events = events.unwrap_or_else(|| {
        let (tx, _rx) = std::sync::mpsc::channel();
        tx
    });
    let _ = events.send(IndexEvent::Status {
        source: IndexSource::Apple,
        line: "scanning Apple Music…".to_string(),
    });
    let _ = events.send(IndexEvent::Progress {
        source: IndexSource::Apple,
        done: 0,
        total: 0,
    });
    match index_apple_music(Some(events.clone())) {
        Ok((_, ids)) => Ok(Some(ids)),
        Err(e) => Err(e),
    }
}

/// Structural summary of the response the job can't parse, for the
/// `index-failed` telemetry line. No item data, no auth headers, no keys.
fn library_response_shape(response: &Value) -> String {
    let mut top_keys: Vec<String> = response
        .as_object()
        .map(|o| o.keys().cloned().collect())
        .unwrap_or_default();
    top_keys.sort();
    let top = top_keys.join(",");
    let tabs: Vec<Value> = response
        .pointer("/contents/singleColumnBrowseResultsRenderer/tabs")
        .and_then(|t| t.as_array())
        .cloned()
        .unwrap_or_default();
    let mut tab_descs: Vec<String> = Vec::new();
    for (i, tab) in tabs.iter().enumerate() {
        let counts = tab
            .pointer("/tabRenderer/content/sectionListRenderer/contents")
            .map(|c| {
                if c.is_array() { c.as_array().map(|a| a.len()).unwrap_or(0) } else { 0 }
            })
            .unwrap_or(0);
        let renderers = tab
            .pointer("/tabRenderer/content/sectionListRenderer/contents")
            .and_then(|c| c.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|it| it.as_object().and_then(|o| o.keys().next().cloned()))
                    .collect::<Vec<_>>()
                    .join(",")
            })
            .unwrap_or_default();
        tab_descs.push(format!("tab{i}:sections={counts}:{renderers}"));
    }
    format!("shape: top=[{}] tabs={}", top, tab_descs.join(" "))
}

/// How a library list pages its browse response.
#[derive(Clone, Copy)]
enum ListKind {
    /// Library > Songs / Uploaded tracks: musicShelfRenderer first page,
    /// then the legacy continuation chain (ctoken params, continuationContents).
    LibraryShelf,
    /// Liked Songs playlist: musicPlaylistShelfRenderer, then the 2025
    /// protocol ({"continuation": token} body, continuationItems response).
    PlaylistShelf,
}

/// One library list: (browseId, label, kind).
const YT_LIBRARY_LISTS: [(&str, &str, ListKind); 3] = [
    ("Library songs", "FEmusic_liked_videos", ListKind::LibraryShelf),
    ("Uploaded tracks", "FEmusic_library_privately_owned_tracks", ListKind::LibraryShelf),
    // playlist LM via the site's VL+ID browse convention
    ("Liked Songs playlist", "VLLM", ListKind::PlaylistShelf),
];

/// Fetch one YTM library list through the injected client — one POST
/// (first page) plus the continuation chain. Errors abort loudly: the
/// job must never emit a partial library — RemoveStaleYouTubeMusic must
/// never run on a partial id set.
fn fetch_ytm_list(
    client: &crate::ytm::client::YtmClient,
    browse_id: &str,
    label: &str,
    kind: ListKind,
) -> std::result::Result<Vec<Value>, anyhow::Error> {
    let body = serde_json::json!({ "browseId": browse_id });
    let response = client
        .post("browse", &body, None)
        .context(format!("ytm {label} request failed"))?;

    if let ListKind::LibraryShelf = kind {
        let parsed = crate::ytm::parse::library::parse_library_songs(&response);
        let mut songs = parsed
            .get("parsed")
            .and_then(|p| p.as_array())
            .cloned()
            .unwrap_or_default();
        if songs.is_empty() {
            anyhow::bail!("ytm {label} returned 0 songs ({})", library_response_shape(&response));
        }

        // Follow the continuation pages (first-page token is in
        // results["continuations"]).
        let results = parsed.get("results").cloned().unwrap_or(Value::Null);
        let failure = std::sync::Arc::new(std::sync::Mutex::new(None::<String>));
        let failure_clone = failure.clone();
        let request_func = |params: &str| -> std::result::Result<Value, crate::ytm::YtmError> {
            match client.post("browse", &body, Some(params)) {
                Ok(resp) => Ok(resp),
                Err(e) => {
                    *failure_clone.lock().unwrap() = Some(e.to_string());
                    Err(e)
                }
            }
        };
        // get_continuations unwraps the live musicShelfContinuation object into
        // the bare contents array before calling this.
        let parse_func = |contents: &Value| -> Vec<Value> {
            let arr = contents.as_array().cloned().unwrap_or_default();
            crate::ytm::parse::playlist::parse_playlist_items(&arr, false, false)
        };
        let rest = crate::ytm::continuation::get_continuations(
            &results,
            "musicShelfContinuation",
            None,
            &request_func,
            &parse_func,
        );
        if let Some(err) = failure.lock().unwrap().take() {
            anyhow::bail!("ytm {label} pagination failed: {}", err);
        }
        songs.extend(rest);
        Ok(songs)
    } else {
        // Playlist shelf (Liked Songs playlist LM): items sit in
        // contents.twoColumnBrowseResultsRenderer.secondaryContents.
        // sectionListRenderer.contents[0].musicPlaylistShelfRenderer.contents.
        let shelf_contents = response
            .pointer(
                "/contents/twoColumnBrowseResultsRenderer/secondaryContents/sectionListRenderer/contents/0/musicPlaylistShelfRenderer/contents",
            )
            .and_then(|c| c.as_array())
            .cloned()
            .unwrap_or_default();
        if shelf_contents.is_empty() {
            anyhow::bail!("ytm {label} returned 0 songs ({})", library_response_shape(&response));
        }
        let mut songs = crate::ytm::parse::playlist::parse_playlist_items(
            &shelf_contents,
            false,
            false,
        );
        // Follow the 2025 continuation chain. The shelf renderer carries
        // the continuation token on its last item; each continuation page
        // returns continuationItems (the last being a continuation item).
        let shelf_renderer = response
            .pointer(
                "/contents/twoColumnBrowseResultsRenderer/secondaryContents/sectionListRenderer/contents/0/musicPlaylistShelfRenderer",
            )
            .cloned()
            .unwrap_or(Value::Null);
        let failure = std::sync::Arc::new(std::sync::Mutex::new(None::<String>));
        let failure_clone = failure.clone();
        let request_func = |body: &Value| -> std::result::Result<Value, crate::ytm::YtmError> {
            match client.post("browse", body, None) {
                Ok(resp) => Ok(resp),
                Err(e) => {
                    *failure_clone.lock().unwrap() = Some(e.to_string());
                    Err(e)
                }
            }
        };
        let parse_func = |contents: &Value| -> Vec<Value> {
            let arr = contents.as_array().cloned().unwrap_or_default();
            crate::ytm::parse::playlist::parse_playlist_items(&arr, false, false)
        };
        let rest = crate::ytm::continuation::get_continuations_2025(
            &shelf_renderer,
            None,
            &request_func,
            &parse_func,
        );
        if let Some(err) = failure.lock().unwrap().take() {
            anyhow::bail!("ytm {label} pagination failed: {}", err);
        }
        songs.extend(rest);
        Ok(songs)
    }
}

/// One page of the Liked Playlists grid has a continuation token in its
/// last `continuations` item (legacy `nextContinuationData` shape). The
/// continuation response is `continuationContents` holding a grid object
/// (`gridContinuation`) with the next page's `items` and a trailing
/// continuation token of the same shape.
fn fetch_grid_continuation(
    client: &crate::ytm::client::YtmClient,
    body: &serde_json::Value,
    token: &str,
) -> std::result::Result<(Vec<Value>, Option<String>), anyhow::Error> {
    let params = format!("&ctoken={token}&continuation={token}");
    let resp = client.post("browse", body, Some(&params))
        .map_err(|e| anyhow::anyhow!("ytm grid continuation failed: {e}"))?;
    let Some(cont) = resp.get("continuationContents").and_then(|c| c.as_object()) else {
        return Ok((Vec::new(), None));
    };
    // Continuation grid is held under whatever key the API uses (probe: "gridContinuation").
    for (_k, grid) in cont {
        let Some(items_arr) = grid.get("items").and_then(|i| i.as_array()) else { continue };
        let next = grid
            .get("continuations")
            .and_then(|c| c.as_array())
            .and_then(|c| c.last())
            .and_then(|last| {
                last.get("nextContinuationData")
                    .and_then(|n| n.get("continuation"))
                    .and_then(|t| t.as_str())
                    .map(|s| s.to_string())
                    .or_else(|| last.get("continuationCommand")
                        .and_then(|c| c.get("token"))
                        .and_then(|t| t.as_str())
                        .map(|s| s.to_string()))
            });
        return Ok((items_arr.clone(), next));
    }
    Ok((Vec::new(), None))
}

/// Fetch the user's YouTube Music playlists: one first page from
/// `FEmusic_liked_playlists` (a grid of musicTwoRowItemRenderer cards),
/// then the grid continuation chain, then the track list for each playlist
/// (same shelf shape as the Liked Songs playlist). Returns one
/// `YtmPlaylistImport` per playlist; the whole import fails loudly if the
/// grid or any per-playlist fetch fails — partial playlists would not be
/// honest and must not be persisted.
pub fn fetch_ytm_playlists(
    client: &crate::ytm::client::YtmClient,
) -> std::result::Result<Vec<crate::db::YtmPlaylistImport>, anyhow::Error> {
    let body = serde_json::json!({ "browseId": "FEmusic_liked_playlists" });
    let response = client
        .post("browse", &body, None)
        .context("ytm liked playlists request failed")?;

    // Find the tab containing the grid (the page may render other content).
    let mut grid = None;
    if let Some(tabs) = response.pointer("/contents/singleColumnBrowseResultsRenderer/tabs").and_then(|c| c.as_array()) {
        for tab in tabs {
            if let Some(g) = tab.pointer("/tabRenderer/content/sectionListRenderer/contents/0/gridRenderer") {
                if !g.is_null() {
                    grid = Some(g.clone());
                    break;
                }
            }
        }
    }
    let grid = grid.ok_or_else(|| anyhow::anyhow!("ytm liked playlists: no gridRenderer in page ({})", library_response_shape(&response)))
        .map_err(|e| anyhow::anyhow!("{e}"))?;

    let mut items = grid.get("items").and_then(|i| i.as_array()).cloned().unwrap_or_default();
    if items.is_empty() {
        anyhow::bail!("ytm liked playlists returned 0 items");
    }

    // Follow the grid continuation chain (bounded; a stuck loop must not hang).
    let mut token = grid
        .get("continuations")
        .and_then(|c| c.as_array())
        .and_then(|c| c.last())
        .and_then(|last| {
            last.get("nextContinuationData")
                .and_then(|n| n.get("continuation"))
                .and_then(|t| t.as_str())
                .map(|s| s.to_string())
                .or_else(|| last.get("continuationCommand")
                    .and_then(|c| c.get("token"))
                    .and_then(|t| t.as_str())
                    .map(|s| s.to_string()))
        });
    for _ in 0..50 {
        let Some(tok) = token.take() else { break };
        let (page, next) = fetch_grid_continuation(client, &body, &tok)?;
        if page.is_empty() {
            break;
        }
        items.extend(page);
        token = next;
    }

    let rows = crate::ytm::parse::library::parse_playlist_grid(&items);
    if rows.is_empty() {
        anyhow::bail!("ytm liked playlists: grid had entries but none parsed");
    }

    let mut out = Vec::new();
    for row in &rows {
        let browse_id = row["playlist_id"].as_str().unwrap_or("").to_string();
        if browse_id.is_empty() {
            continue;
        }
        let name = row["name"].as_str().unwrap_or("").to_string();
        // Reuse the shared per-playlist track fetch (same shelf shape and
        // 2025-continuation chain as the Liked Songs playlist list).
        let track_rows = fetch_ytm_list(client, &browse_id, &name, ListKind::PlaylistShelf)?;
        let mut track_video_ids = Vec::new();
        for tr in &track_rows {
            if let Some(vid) = tr.get("videoId").and_then(|v| v.as_str()) {
                track_video_ids.push(vid.to_string());
            }
        }
        out.push(crate::db::YtmPlaylistImport {
            browse_id,
            name,
            track_video_ids,
        });
    }
    Ok(out)
}

/// YouTube Music job: fetch the three library lists — Library > Songs
/// (`FEmusic_liked_videos`), Uploaded tracks
/// (`FEmusic_library_privately_owned_tracks`), and the Liked Songs playlist
/// (`VLLM` — playlist `LM` via the site's VL+ID browse convention) — through
/// the injected client, map each row to a MediaItem (deduplicating by video
/// id — a song can appear in more than one list), and emit batches.
/// Returns the set of video ids seen (for stale removal).
pub fn run_ytm_job(
    client: &crate::ytm::client::YtmClient,
    events: Option<std::sync::mpsc::Sender<IndexEvent>>,
) -> std::result::Result<std::collections::HashSet<String>, anyhow::Error> {
    let events = events.unwrap_or_else(|| {
        let (tx, _rx) = std::sync::mpsc::channel();
        tx
    });
    let _ = events.send(IndexEvent::Status {
        source: IndexSource::YouTubeMusic,
        line: "loading YouTube Music library…".to_string(),
    });
    let _ = events.send(IndexEvent::Progress {
        source: IndexSource::YouTubeMusic,
        done: 0,
        total: 0,
    });

    let mut songs: Vec<Value> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for (label, browse_id, kind) in YT_LIBRARY_LISTS {
        // fetch_ytm_list already bails with a labelled, loud message
        // (including the shape hint on a 0-song page) — let it propagate.
        let list = fetch_ytm_list(client, browse_id, label, kind)?;
        let _ = events.send(IndexEvent::Status {
            source: IndexSource::YouTubeMusic,
            line: format!("yt music: {label}: {} songs", list.len()),
        });
        for song in list {
            let Some(video_id) = song.get("videoId").and_then(|v| v.as_str()) else {
                continue;
            };
            if !seen.insert(video_id.to_string()) {
                continue;
            }
            songs.push(song);
        }
    }

    let mut items: Vec<MediaItem> = Vec::new();
    let mut ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut credits: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for song in &songs {
        let Some(video_id) = song.get("videoId").and_then(|v| v.as_str()).map(|s| s.to_string()) else {
            continue;
        };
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
            .and_then(|a| a.get("name"))
            .and_then(|n| n.as_str())
            .unwrap_or("")
            .to_string();
        let duration_secs = song
            .get("duration_seconds")
            .and_then(|d| d.as_i64())
            .unwrap_or(0);
        let thumbnail_url = song
            .get("thumbnails")
            .and_then(|t| t.as_array())
            .and_then(|t| {
                t.iter()
                    .filter_map(|u| u.get("url").and_then(|s| s.as_str())).rfind(|s| !s.is_empty())
                    .map(|s| s.to_string())
            });
        // The parsed song carries playbackTracking.videostatsPlaybackUrl.baseUrl
        // (see parse_playlist_item); fall back to the expected key chain.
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
        let year = song
            .get("year")
            .and_then(|y| y.as_str())
            .and_then(|y| y.trim().parse::<i32>().ok())
            .filter(|&y| (1900..=2100).contains(&y));

        ids.insert(video_id.clone());
        let track_credits = crate::ytm::parse::library::track_artist_credits(song);
        if !track_credits.is_empty() {
            credits.push((video_id.clone(), track_credits));
        }
        items.push(MediaItem {
            id: format!("yt:{}", video_id),
            title,
            artist,
            album,
            duration_secs,
            source_type: SourceType::YouTubeMusic,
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
        });
    }

    if items.is_empty() {
        anyhow::bail!("ytm library returned 0 playable songs");
    }

    let total = items.len();
    let mut indexed = 0usize;
    for chunk in items.chunks(BATCH_SIZE) {
        if events.send(IndexEvent::Batch { source: IndexSource::YouTubeMusic, items: chunk.to_vec() }).is_err() {
            break;
        }
        indexed += chunk.len();
        let _ = events.send(IndexEvent::Progress {
            source: IndexSource::YouTubeMusic,
            done: indexed,
            total,
        });
    }
    if !credits.is_empty() {
        let _ = events.send(IndexEvent::YtmCredits { credits });
    }
    Ok(ids)
}

/// Background indexer: local + optional apple music, one combined channel.
/// Used by the headless path (main.rs). The app spawns per-source jobs instead.
pub fn run_index(
    dirs: Vec<PathBuf>,
    apple: bool,
    cache_dir: PathBuf,
    exclude_dirs: Vec<PathBuf>,
    events: Option<std::sync::mpsc::Sender<IndexEvent>>,
) -> Result<()> {
    run_index_incremental(dirs, apple, cache_dir, exclude_dirs, None, events)
}

/// Incremental: skip local files already in the cache (`skip_existing`
/// holds the canonical paths known to the cache). Apple re-scan is
/// controlled by the caller (it decides by freshness).
pub fn run_index_incremental(
    dirs: Vec<PathBuf>,
    apple: bool,
    cache_dir: PathBuf,
    exclude_dirs: Vec<PathBuf>,
    skip_existing: Option<std::collections::HashMap<PathBuf, (i64, i64)>>,
    events: Option<std::sync::mpsc::Sender<IndexEvent>>,
) -> Result<()> {
    let events = events.unwrap_or_else(|| {
        let (tx, _rx) = std::sync::mpsc::channel();
        tx
    });
    let mut live: HashSet<PathBuf> = HashSet::new();
    let local = run_local_job(
        dirs.clone(),
        exclude_dirs.clone(),
        cache_dir.clone(),
        skip_existing.clone(),
        Some(events.clone()),
    )?;
    live.extend(local);
    let (apple_ok, apple_ids) = if apple {
        match run_apple_job(Some(events.clone())) {
            Ok(ids) => (true, ids),
            Err(e) => {
                let _ = events.send(IndexEvent::Status {
                    source: IndexSource::Apple,
                    line: format!("apple music skipped: {}", e),
                });
                (false, None)
            }
        }
    } else {
        (false, None)
    };
    let _ = events.send(IndexEvent::Done {
        source: IndexSource::Local,
        live_paths: live,
        apple_ok,
        apple_ids,
        ytm_ids: None,
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_index_streams_batches_and_completes() {
        let dir = std::env::temp_dir().join(format!("aurora-idx-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fixture = dir.join("beep.mp3");
        let status = std::process::Command::new("ffmpeg")
            .args(["-f", "lavfi", "-i", "sine=frequency=440:duration=0.2", "-y", fixture.to_str().unwrap()])
            .status();
        let fixture_ok = match status {
            Ok(s) => s.success(),
            Err(_) => false,
        };
        if !fixture_ok {
            eprintln!("ffmpeg unavailable; skipping run_index integration test");
            std::fs::remove_dir_all(&dir).ok();
            return;
        }

        let (tx, rx) = std::sync::mpsc::channel();
        run_index(vec![dir.clone()], false, dir.clone(), Vec::new(), Some(tx)).unwrap();

        let mut batches = 0usize;
        let mut items = 0usize;
        let mut done = false;
        let mut statuses = 0usize;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                IndexEvent::Batch { items: v, .. } => { batches += 1; items += v.len(); }
                IndexEvent::Progress { .. } => statuses += 1,
                IndexEvent::Done { .. } => done = true,
                IndexEvent::Status { .. } => {}
                IndexEvent::YtmCredits { .. } => {}
            }
        }
        assert!(done, "indexer must emit Done");
        assert!(batches >= 1, "indexer must emit at least one Batch");
        assert!(items >= 1, "indexer must emit at least one item");
        assert!(statuses >= 1, "indexer must emit progress lines");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn find_local_files_skips_excluded_dirs_and_samples() {
        let root = std::env::temp_dir().join(format!("aurora-exclude-{}", std::process::id()));
        let keep = root.join("keep");
        let drop_sub = root.join("drop");
        let drop_samples = root.join("keep").join("Samples");
        std::fs::create_dir_all(&keep).unwrap();
        std::fs::create_dir_all(&drop_sub).unwrap();
        std::fs::create_dir_all(&drop_samples).unwrap();
        let audio = root.join("keep").join("a.mp3");
        let audio_drop = root.join("drop").join("b.mp3");
        let audio_samples = root.join("keep").join("Samples").join("c.mp3");
        std::fs::write(&audio, b"x").unwrap();
        std::fs::write(&audio_drop, b"x").unwrap();
        std::fs::write(&audio_samples, b"x").unwrap();

        let found = find_local_files(
            std::slice::from_ref(&root),
            std::slice::from_ref(&drop_sub),
        );
        assert!(found.contains(&audio), "kept file missing: {:?}", found);
        assert!(!found.contains(&audio_drop), "excluded dir file found: {:?}", found);
        assert!(!found.contains(&audio_samples), "Samples file found: {:?}", found);

        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn find_local_files_excludes_dir_via_symlink_entry() {
        // A symlink under /tmp pointing at the exclude dir, used as the
        // exclude entry itself, must still exclude via the canonical form.
        let root = std::env::temp_dir().join(format!("aurora-exclude-link-{}", std::process::id()));
        let keep = root.join("keep");
        let drop_sub = root.join("drop");
        std::fs::create_dir_all(&keep).unwrap();
        std::fs::create_dir_all(&drop_sub).unwrap();
        let audio = keep.join("a.mp3");
        let audio_drop = drop_sub.join("b.mp3");
        std::fs::write(&audio, b"x").unwrap();
        std::fs::write(&audio_drop, b"x").unwrap();
        let link_dir = root.join("link");
        std::os::unix::fs::symlink(&drop_sub, &link_dir).unwrap();

        let found = find_local_files(
            std::slice::from_ref(&root),
            std::slice::from_ref(&link_dir),
        );
        assert!(found.contains(&audio), "kept file missing: {:?}", found);
        assert!(!found.contains(&audio_drop), "excluded dir file found: {:?}", found);

        std::fs::remove_dir_all(&root).ok();
    }

}

#[cfg(test)]
mod apple_bulk_tests {
    use super::*;

    type Credits = Vec<(String, Vec<(String, String)>)>;

    #[test]
    fn parse_apple_bulk_output_populates_album_artist() {
        let stdout = br#"{"name":["Track"],"artist":["Artist"],"album":["Album"],"duration":[1.5],"pid":["abc123"],"albumArtist":["Various Artists"]}"#;
        let items = parse_apple_bulk_output(stdout).unwrap();
        assert_eq!(items[0].album_artist.as_deref(), Some("Various Artists"));
    }

    #[test]
    fn parse_apple_bulk_output_empty_album_artist_is_none() {
        let stdout = br#"{"name":["Track","Track2"],"artist":["Artist","Artist"],"album":["Album","Album"],"duration":[1.5,1.5],"pid":["abc123","def456"],"albumArtist":["","Pink Floyd"]}"#;
        let items = parse_apple_bulk_output(stdout).unwrap();
        assert_eq!(items[0].album_artist, None);
        assert_eq!(items[1].album_artist.as_deref(), Some("Pink Floyd"));
    }

    #[test]
    fn parse_apple_bulk_output_tolerates_missing_album_artist_array() {
        let stdout = br#"{"name":["Track"],"artist":["Artist"],"album":["Album"],"duration":[1.5],"pid":["abc123"]}"#;
        let items = parse_apple_bulk_output(stdout).unwrap();
        assert_eq!(items[0].album_artist, None);
    }

    #[test]
    fn parse_apple_bulk_output_null_duration_is_zero() {
        let stdout = br#"{"name":["Track","Stub"],"artist":["Artist",""],"album":["Album",""],"duration":[1.5,null],"pid":["abc123","def456"]}"#;
        let items = parse_apple_bulk_output(stdout).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].duration_secs, 1);
        assert_eq!(items[1].duration_secs, 0);
    }

    #[test]
    fn parse_apple_bulk_output_null_name_is_kept() {
        let stdout = br#"{"name":[null,"Track"],"artist":["Artist","Artist"],"album":["Album","Album"],"duration":[1.5,2.5],"pid":[null,"abc123"]}"#;
        let items = parse_apple_bulk_output(stdout).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].title, "");
        assert_eq!(items[0].music_id, None);
        assert_eq!(items[1].title, "Track");
        assert_eq!(items[1].music_id.as_deref(), Some("abc123"));
    }

    #[test]
    fn parse_apple_bulk_output_reads_track_and_disc_numbers() {
        let stdout = br#"{"name":["Track"],"artist":["Artist"],"album":["Album"],"duration":[1.5],"pid":["abc123"],"track":[7.0],"disc":[2.0]}"#;
        let items = parse_apple_bulk_output(stdout).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].track_no, Some(7));
        assert_eq!(items[0].disc_no, Some(2));
    }

    #[test]
    fn parse_apple_bulk_output_reads_release_year() {
        let stdout = br#"{"name":["Track","NoDate"],"artist":["Artist","Artist"],"album":["Album","Album"],"duration":[1.5,1.5],"pid":["abc123","def456"],"releaseDate":["Wed Sep 23 1992 08:00:00 GMT-0400",null]}"#;
        let items = parse_apple_bulk_output(stdout).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].year, Some(1992));
        assert_eq!(items[1].year, None);
    }

    #[test]
    fn parse_apple_bulk_output_tolerates_missing_release_date_array() {
        let stdout = br#"{"name":["Track"],"artist":["Artist"],"album":["Album"],"duration":[1.5],"pid":["abc123"]}"#;
        let items = parse_apple_bulk_output(stdout).unwrap();
        assert_eq!(items[0].year, None);
    }

    #[test]
    fn parse_apple_bulk_output_treats_zero_track_as_unset() {
        let stdout = br#"{"name":["Track"],"artist":["Artist"],"album":["Album"],"duration":[1.5],"pid":["abc123"],"track":[0.0],"disc":[0.0]}"#;
        let items = parse_apple_bulk_output(stdout).unwrap();
        assert_eq!(items[0].track_no, None);
        assert_eq!(items[0].disc_no, None);
    }

    #[test]
    fn parse_apple_bulk_output_tolerates_missing_track_and_disc_arrays() {
        let stdout = br#"{"name":["Track"],"artist":["Artist"],"album":["Album"],"duration":[1.5],"pid":["abc123"]}"#;
        let items = parse_apple_bulk_output(stdout).unwrap();
        assert_eq!(items[0].track_no, None);
        assert_eq!(items[0].disc_no, None);
    }

    #[test]
    fn parse_apple_bulk_output_garbage_is_err() {
        let err = parse_apple_bulk_output(b"not json at all");
        assert!(err.is_err());
    }

    /// Disabled by default: needs Music.app running. Set APPLE_TESTS=1.
    #[test]
    fn apple_bulk_parses_real_library() {
        if std::env::var("APPLE_TESTS").is_err() {
            eprintln!("APPLE_TESTS unset; skipping");
            return;
        }
        let items = apple_bulk().expect("bulk failed");
        assert!(!items.is_empty(), "expected at least one track");
        assert!(items.iter().all(|i| !i.title.is_empty()));
    }

    // ---- run_ytm_job pagination ----

    use crate::ytm::client::{Transport, YtmClient};

    fn ytm_song_item(video_id: &str, title: &str, artist: &str) -> Value {
        serde_json::json!({
            "musicResponsiveListItemRenderer": {
                "overlay": {
                    "musicItemThumbnailOverlayRenderer": {
                        "content": {
                            "musicPlayButtonRenderer": {
                                "playNavigationEndpoint": {"watchEndpoint": {"videoId": video_id}}
                            }
                        }
                    }
                },
                "flexColumns": [
                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [
                        {"text": title, "navigationEndpoint": {"watchEndpoint": {"videoId": video_id}}}
                    ]}}},
                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [
                        {"text": artist, "navigationEndpoint": {"browseEndpoint": {
                            "browseId": "UCartist1",
                            "browseEndpointContextSupportedConfigs": {"browseEndpointContextMusicConfig": {"pageType": "MUSIC_PAGE_TYPE_ARTIST"}}
                        }}}
                    ]}}}
                ],
                "thumbnail": {"musicThumbnailRenderer": {"thumbnail": {"thumbnails": [
                    {"url": "https://img/1", "width": 60, "height": 60}
                ]}}}
            }
        })
    }

    fn ytm_library_page(contents: Vec<Value>, continuation_token: Option<&str>) -> Value {
        let mut shelf = serde_json::json!({"contents": contents});
        if let Some(tok) = continuation_token {
            shelf["continuations"] = serde_json::json!([{"nextContinuationData": {"continuation": tok}}]);
        }
        serde_json::json!({
            "contents": {
                "singleColumnBrowseResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "contents": [
                                        {"itemSectionRenderer": {"contents": [
                                            {"musicShelfRenderer": shelf}
                                        ]}}
                                    ]
                                }
                            }
                        }
                    }]
                }
            }
        })
    }

    /// Playlist-shelf-shaped fixture for the Liked Songs playlist list:
    /// contents.twoColumnBrowseResultsRenderer.secondaryContents.
    /// sectionListRenderer.contents[0].musicPlaylistShelfRenderer.contents.
    /// The last item is a continuation item when a token is given.
    fn ytm_playlist_page(contents: Vec<Value>, continuation_token: Option<&str>) -> Value {
        let mut shelf_contents = contents;
        if let Some(tok) = continuation_token {
            shelf_contents.push(serde_json::json!({
                "continuationItemRenderer": {
                    "continuationEndpoint": {
                        "continuationCommand": {"token": tok}
                    }
                }
            }));
        }
        serde_json::json!({
            "contents": {
                "twoColumnBrowseResultsRenderer": {
                    "secondaryContents": {
                        "sectionListRenderer": {
                            "contents": [
                                {"musicPlaylistShelfRenderer": {"contents": shelf_contents}}
                            ]
                        }
                    }
                }
            }
        })
    }

    /// 2025-continuation continuation page: continuationItems ending with a
    /// continuation item carrying the next token (or no token at all).
    fn ytm_playlist_continuation(contents: Vec<Value>) -> Value {
        serde_json::json!({
            "onResponseReceivedActions": [{
                "appendContinuationItemsAction": {"continuationItems": contents}
            }]
        })
    }

    struct TwoPageTransport {
        page1: Value,
        page2: Value,
        playlist_page1: Value,
        playlist_page2: Value,
        fail_page2: bool,
        calls: std::sync::Mutex<Vec<Option<String>>>,
    }

    impl Transport for TwoPageTransport {
        fn post(&self, _endpoint: &str, body: &Value, params: Option<&str>) -> std::result::Result<Value, crate::ytm::YtmError> {
            self.calls.lock().unwrap().push(params.map(|s| s.to_string()));
            // 2025-protocol continuation for the Liked Songs playlist
            if let Some(_tok) = body.get("continuation").and_then(|v| v.as_str()) {
                if self.fail_page2 {
                    return Err(crate::ytm::YtmError::Transport("boom".to_string()));
                }
                return Ok(self.playlist_page2.clone());
            }
            if params.is_some() {
                // Legacy continuation chain (FEmusic_* lists)
                if self.fail_page2 {
                    return Err(crate::ytm::YtmError::Transport("boom".to_string()));
                }
                return Ok(self.page2.clone());
            }
            // First page — dispatch on the browseId
            let browse_id = body.get("browseId").and_then(|v| v.as_str()).unwrap_or("");
            if browse_id == "VLLM" {
                return Ok(self.playlist_page1.clone());
            }
            Ok(self.page1.clone())
        }
    }

    #[test]
    fn run_ytm_job_follows_continuations() {
        // First page: random-mix item + two songs (the random mix is popped),
        // continuation token TOK2 -> second page with one song, no more tokens.
        let page1 = ytm_library_page(
            vec![
                serde_json::json!({"musicResponsiveListItemRenderer": {"title": {"runs": [{"text": "Shuffle"}]}}}),
                ytm_song_item("V1", "Title 1", "Artist 1"),
                ytm_song_item("V2", "Title 2", "Artist 2"),
            ],
            Some("TOK2"),
        );
        let page2 = serde_json::json!({
            "continuationContents": {
                "musicShelfContinuation": [ytm_song_item("V3", "Title 3", "Artist 3")]
            }
        });
        let transport = TwoPageTransport {
            page1,
            page2,
            playlist_page1: ytm_playlist_page(
                vec![ytm_song_item("V1", "Title 1", "Artist 1")],
                None,
            ),
            playlist_page2: ytm_playlist_continuation(vec![]),
            fail_page2: false,
            calls: std::sync::Mutex::new(Vec::new()),
        };
        let client = YtmClient::with_transport(Box::new(transport));
        let ids = run_ytm_job(&client, None).unwrap();
        assert!(ids.contains("V1"), "V1 missing from {:?}", ids);
        assert!(ids.contains("V2"), "V2 missing from {:?}", ids);
        assert!(ids.contains("V3"), "V3 missing from {:?}", ids);
        assert_eq!(ids.len(), 3);
    }

    #[test]
    fn run_ytm_job_emits_ytm_credits_per_song() {
        // Two songs plus the leading random-mix placeholder (as the real
        // library page carries), no continuation token. The first song
        // carries a single artist, the second a single artist — the emitted
        // YtmCredits event must carry both songs with their position-ordered
        // (id, name) pairs.
        let page1 = ytm_library_page(
            vec![
                serde_json::json!({"musicResponsiveListItemRenderer": {"title": {"runs": [{"text": "Shuffle"}]}}}),
                ytm_song_item("V1", "Title 1", "Artist 1"),
                ytm_song_item("V2", "Title 2", "Artist 2"),
            ],
            None,
        );
        let transport = TwoPageTransport {
            page1,
            page2: serde_json::json!({}),
            playlist_page1: ytm_playlist_page(
                vec![ytm_song_item("V1", "Title 1", "Artist 1")],
                None,
            ),
            playlist_page2: ytm_playlist_continuation(vec![]),
            fail_page2: false,
            calls: std::sync::Mutex::new(Vec::new()),
        };
        let client = YtmClient::with_transport(Box::new(transport));
        let (tx, rx) = std::sync::mpsc::channel::<IndexEvent>();
        let ids = run_ytm_job(&client, Some(tx)).unwrap();
        assert!(ids.contains("V1") && ids.contains("V2"));
        let mut got: Option<Credits> = None;
        while let Ok(ev) = rx.recv() {
            if let IndexEvent::YtmCredits { credits } = ev {
                got = Some(credits);
                break;
            }
        }
        let credits = got.expect("ytm job must emit YtmCredits");
        assert_eq!(credits.len(), 2, "one credit entry per indexed song: {:?}", credits);
        assert_eq!(
            credits.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(),
            vec!["V1", "V2"]
        );
        // Both songs carry a single artist from the fixture ("UCartist1").
        assert_eq!(credits[0].1, vec![("UCartist1".to_string(), "Artist 1".to_string())]);
        assert_eq!(credits[1].1, vec![("UCartist1".to_string(), "Artist 2".to_string())]);
    }

    #[test]
    fn run_ytm_job_errors_when_a_page_fails() {
        let page1 = ytm_library_page(
            vec![
                serde_json::json!({"musicResponsiveListItemRenderer": {"title": {"runs": [{"text": "Shuffle"}]}}}),
                ytm_song_item("V1", "Title 1", "Artist 1"),
            ],
            Some("TOK2"),
        );
        let page2 = serde_json::json!({
            "continuationContents": {
                "musicShelfContinuation": [ytm_song_item("V2", "Title 2", "Artist 2")]
            }
        });
        let transport = TwoPageTransport {
            page1,
            page2,
            playlist_page1: ytm_playlist_page(
                vec![ytm_song_item("V1", "Title 1", "Artist 1")],
                None,
            ),
            playlist_page2: ytm_playlist_continuation(vec![]),
            fail_page2: true,
            calls: std::sync::Mutex::new(Vec::new()),
        };
        let client = YtmClient::with_transport(Box::new(transport));
        let err = run_ytm_job(&client, None);
        assert!(err.is_err(), "page two failing must abort the job");
        let msg = err.unwrap_err().to_string();
        assert!(msg.contains("pagination"), "expected pagination error, got: {msg}");
    }
}

#[cfg(test)]
mod sidecar_tests {
    use super::*;

    /// Tiny valid PNG generated in-memory.
    fn png_bytes() -> Vec<u8> {
        let mut img = image::RgbaImage::from_pixel(2, 2, image::Rgba([10, 20, 30, 255]));
        img.put_pixel(1, 1, image::Rgba([200, 200, 200, 255]));
        let mut cur = std::io::Cursor::new(Vec::new());
        img.write_to(&mut cur, image::ImageFormat::Png).unwrap();
        cur.into_inner()
    }

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "aurora-sidecar-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A "tagless audio file": a fake path that cannot be read by lofty.
    fn fake_audio(dir: &Path) -> std::path::PathBuf {
        let audio = dir.join("track.mp3");
        std::fs::write(&audio, b"not a real audio file").unwrap();
        audio
    }

    #[test]
    fn sidecar_falls_back_to_cover_then_folder() {
        let dir = temp_dir("order");
        let audio = fake_audio(&dir);
        let _cache = dir.join("cache");
        std::fs::write(dir.join("folder.jpg"), png_bytes()).unwrap();
        assert_eq!(sidecar_image(&audio).as_deref(), Some(dir.join("folder.jpg").as_path()),
            "folder.jpg must be used when cover.jpg is missing");
        std::fs::write(dir.join("cover.jpg"), png_bytes()).unwrap();
        assert_eq!(sidecar_image(&audio).as_deref(), Some(dir.join("cover.jpg").as_path()),
            "cover.jpg must win over folder.jpg");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn sidecar_skips_unreadable_images() {
        let dir = temp_dir("unreadable");
        let audio = fake_audio(&dir);
        let _cache = dir.join("cache");
        std::fs::write(dir.join("cover.jpg"), b"not an image").unwrap();
        std::fs::write(dir.join("folder.jpg"), png_bytes()).unwrap();
        assert_eq!(sidecar_image(&audio).as_deref(), Some(dir.join("folder.jpg").as_path()),
            "unreadable cover.jpg must be skipped for folder.jpg");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn sidecar_image_distinct_from_embedded() {
        // The sidecar path is returned as-is, never copied to the cache.
        let dir = temp_dir("copy");
        let audio = fake_audio(&dir);
        std::fs::write(dir.join("cover.jpg"), png_bytes()).unwrap();
        let cache = dir.join("cache");
        let got = extract_art(&audio, &cache).unwrap();
        assert_eq!(got, dir.join("cover.jpg"));
        assert!(!cache.join("cover.jpg").exists(), "sidecar must not be copied");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn no_sidecar_leaves_art_absent() {
        let dir = temp_dir("none");
        let audio = fake_audio(&dir);
        let cache = dir.join("cache");
        assert!(extract_art(&audio, &cache).is_none(), "no sidecar must leave the file art-less");
        std::fs::remove_dir_all(&dir).ok();
    }
}

#[cfg(test)]
mod embedded_tests {
    use super::*;

    fn png_bytes() -> Vec<u8> {
        let mut img = image::RgbaImage::from_pixel(3, 3, image::Rgba([0, 0, 0, 255]));
        img.put_pixel(1, 1, image::Rgba([80, 80, 80, 255]));
        let mut cur = std::io::Cursor::new(Vec::new());
        img.write_to(&mut cur, image::ImageFormat::Png).unwrap();
        cur.into_inner()
    }

    #[test]
    fn embedded_art_wins_over_sidecars() {
        let dir = std::env::temp_dir().join(format!(
            "aurora-embed-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(&dir).unwrap();
        let cover_png = dir.join("cover.png");
        std::fs::write(&cover_png, png_bytes()).unwrap();
        let audio = dir.join("embedded.mp3");
        let status = std::process::Command::new("ffmpeg")
            .args([
                "-hide_banner", "-loglevel", "error", "-y",
                "-f", "lavfi", "-i", "sine=frequency=440:duration=0.1",
                "-i", cover_png.to_str().unwrap(),
                "-c:a", "libmp3lame", "-c:v", "mjpeg", "-disposition:v", "attached_pic",
                "-map", "0:a", "-map", "1:v",
                audio.to_str().unwrap(),
            ])
            .status();
        let ffmpeg_ok = matches!(status, Ok(s) if s.success());
        if !ffmpeg_ok {
            eprintln!("ffmpeg unavailable or failed; skipping embedded-art test");
            std::fs::remove_dir_all(&dir).ok();
            return;
        }
        let cache = dir.join("cache");
        std::fs::write(dir.join("cover.jpg"), png_bytes()).unwrap();
        std::fs::write(dir.join("folder.jpg"), png_bytes()).unwrap();
        let got = extract_art(&audio, &cache);
        assert!(got.is_some(), "audio carrying embedded art must produce art");
        let got = got.unwrap();
        assert!(
            got.starts_with(&cache),
            "embedded art must be copied to the cache dir: {got:?}"
        );
        assert!(got.exists(), "cache file must exist: {got:?}");
        std::fs::remove_dir_all(&dir).ok();
    }
}
