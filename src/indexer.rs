use anyhow::{Context, Result};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::models::{MediaItem, SourceType};

const AUDIO_EXTS: &[&str] = &["mp3", "m4a", "flac", "ogg", "wav", "opus", "aac", "wma", "aiff", "aif"];

/// Walk a directory tree for audio files (non-recursive-symlink safe).
pub fn find_local_files(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack: Vec<PathBuf> = dirs.to_vec();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    while let Some(dir) = stack.pop() {
        if !dir.exists() { continue; }
        let canonical = std::fs::canonicalize(&dir).unwrap_or(dir.clone());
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

/// Extract metadata with ffprobe.
fn probe_file(path: &Path) -> Result<(String, String, String, i64)> {
    let out = std::process::Command::new("ffprobe")
        .args([
            "-v", "error", "-show_format", "-show_streams",
            "-of", "json",
            &path.to_string_lossy(),
        ])
        .output()?;
    if !out.status.success() {
        anyhow::bail!("ffprobe failed");
    }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    let fmt = v.get("format").cloned().unwrap_or(serde_json::Value::Null);
    let tags = fmt.get("tags").cloned().unwrap_or(serde_json::Value::Null);
    let get = |k: &str| tags.get(k).map(|s| s.as_str().unwrap_or("").to_string()).unwrap_or_default();
    let title = get("title");
    let artist = get("artist");
    let album = get("album");
    let dur = fmt.get("duration").and_then(|d| d.as_str())
        .and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0) as i64;
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    Ok((
        if title.is_empty() { stem } else { title },
        if artist.is_empty() { "Unknown artist".to_string() } else { artist },
        if album.is_empty() { "Unknown album".to_string() } else { album },
        dur,
    ))
}

/// Extract embedded artwork to the cache dir. Returns art path or None.
///
/// The cache key is derived from (path, mtime, size) so two files that happen
/// to share a filename (e.g. every "01 Intro.mp3" in a collection) never
/// collide, and a changed file gets a fresh cache entry.
fn extract_art(path: &Path, cache_dir: &Path) -> Option<PathBuf> {
    let meta = std::fs::metadata(path).ok()?;
    let key = art_cache_key(path, &meta);
    let out_dir = cache_dir.to_path_buf();
    let _ = std::fs::create_dir_all(&out_dir);
    let out = out_dir.join(format!("{}.jpg", key));
    let status = std::process::Command::new("ffmpeg")
        .args(["-y", "-i", &path.to_string_lossy(), "-an",
               "-vcodec", "copy", "-f", "image2",
               &out.to_string_lossy()])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    match status {
        Ok(s) if s.success() && out.exists() => Some(out),
        _ => None,
    }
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
    let (title, artist, album, dur) = probe_file(path)?;
    let mut item = MediaItem::new(
        title, artist, album, dur,
        SourceType::Local,
        Some(path.to_path_buf()),
    );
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

/// Apple Music library size via a single cheap query.
pub fn apple_track_count() -> Result<i64> {
    let out = std::process::Command::new("osascript")
        .args(["-e", "tell application \"Music\" to count of tracks"])
        .output()?;
    if !out.status.success() {
        anyhow::bail!("apple music count failed: {}", String::from_utf8_lossy(&out.stderr));
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    s.parse::<i64>().with_context(|| format!("parsing track count {:?}", s))
}

/// Index a single chunk of Apple Music tracks (1-indexed [start, end]).
/// Chunks exist because a single `repeat` over the whole library in one
/// AppleScript is far too slow (~19k tracks; takes minutes) and never
/// returns, making the indexer look hung.
fn apple_chunk(start: i64, end: i64) -> Result<Vec<MediaItem>> {
    // Wrap each track in try/on-error: some library entries (e.g. "URL
    // tracks" / internet streams) don't expose a usable name/id and must be
    // skipped rather than abort the whole chunk.
    let script = format!(
        "tell application \"Music\"\n  set out to \"\"\n  repeat with i from {} to {}\n    set t to item i of tracks\n    try\n      set n to name of t\n      set a to artist of t\n      set al to album of t\n      set d to duration of t\n      set idStr to persistent ID of t as text\n      set out to out & n & \"|||\" & a & \"|||\" & al & \"|||\" & d & \"|||\" & idStr & linefeed\n    on error\n      -- skip unsupported tracks\n    end try\n  end repeat\n  return out\nend tell",
        start, end
    );
    let out = std::process::Command::new("osascript")
        .args(["-e", &script])
        .output()?;
    if !out.status.success() {
        anyhow::bail!("apple music chunk {start}-{end} failed: {}", String::from_utf8_lossy(&out.stderr));
    }
    Ok(parse_apple_output(&out.stdout))
}

/// Enumerate user playlists (skip special/smart ones) with persistent IDs.
/// One AppleScript call; tracks are matched to media_items by music_id later.
pub fn fetch_apple_playlists() -> Result<Vec<crate::db::ApplePlaylistImport>> {
    let script = "tell application \"Music\"\n  set out to \"\"\n  repeat with p in playlists\n    try\n      set sk to special kind of p\n      if sk is not \"none\" then\n        next\n      end if\n      set pid to persistent id of p\n      set pname to name of p\n      set trackids to \"\"\n      repeat with t in tracks of p\n        try\n          set tid to persistent id of t\n          if tid is not missing value then\n            if trackids is \"\" then\n              set trackids to tid\n            else\n              set trackids to trackids & \",\" & tid\n            end if\n          end if\n        end try\n      end repeat\n      set out to out & pname & \"|||\" & (pid as text) & \"|||\" & trackids & linefeed\n    on error\n      -- skip unsupported playlist\n    end try\n  end repeat\n  return out\nend tell";
    let out = std::process::Command::new("osascript")
        .args(["-e", script])
        .output()?;
    if !out.status.success() {
        anyhow::bail!("apple playlists failed: {}", String::from_utf8_lossy(&out.stderr));
    }
    let mut result = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let parts: Vec<&str> = line.splitn(3, "|||").collect();
        if parts.len() < 3 { continue; }
        let name = parts[0].trim().to_string();
        let pid = parts[1].trim().to_string();
        let track_pids: Vec<String> = parts[2]
            .trim()
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if name.is_empty() || pid.is_empty() { continue; }
        result.push(crate::db::ApplePlaylistImport { pid, name, track_pids });
    }
    Ok(result)
}

/// Parse osascript output of the chunk script. Duration is a float string;
/// truncating to an int is fine for display.
fn parse_apple_output(stdout: &[u8]) -> Vec<MediaItem> {
    let mut items = Vec::new();
    for line in String::from_utf8_lossy(stdout).lines() {
        let parts: Vec<&str> = line.splitn(5, "|||").collect();
        if parts.len() < 4 { continue; }
        let dur: i64 = parts[3].trim().parse::<f64>().unwrap_or(0.0) as i64;
        let music_id = if parts.len() >= 5 && !parts[4].trim().is_empty() {
            Some(parts[4].trim().to_string())
        } else {
            None
        };
        items.push(index_apple_music_item_with_id(
            parts[0],
            parts[1],
            parts[2],
            dur,
            music_id,
        ));
    }
    items
}

/// Index all apple music tracks, sending a Batch per chunk so the app sees
/// progress. Returns the number of items indexed and the set of persistent
/// IDs seen (Some only on a complete, successful scan — used to remove
/// stale Apple rows).
pub fn index_apple_music(
    events: Option<std::sync::mpsc::Sender<IndexEvent>>,
) -> Result<(usize, std::collections::HashSet<String>)> {
    let total = apple_track_count()?;
    const CHUNK: i64 = 200;
    let mut indexed = 0usize;
    let mut start = 1i64;
    let mut ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    while start <= total {
        let end = (start + CHUNK - 1).min(total);
        let chunk = apple_chunk(start, end).context("apple music chunk")?;
        for item in &chunk {
            if let Some(mid) = &item.music_id {
                let mid = mid.trim();
                if !mid.is_empty() { ids.insert(mid.to_string()); }
            }
        }
        if let Some(tx) = &events {
            let _ = tx.send(IndexEvent::Batch(chunk.clone()));
            let _ = tx.send(IndexEvent::Status(format!(
                "apple music: {}/{} tracks",
                indexed + chunk.len(),
                total
            )));
        }
        indexed += chunk.len();
        start = end + 1;
    }
    Ok((indexed, ids))
}

/// Indexer events streamed to the app so the list fills up progressively
/// and the progress bar reflects reality.
#[derive(Debug, Clone)]
pub enum IndexEvent {
    /// A chunk of newly indexed items (apply immediately).
    Batch(Vec<MediaItem>),
    /// Human-readable progress line.
    Status(String),
    /// Index finished; carries the full live local-path set (for stale removal).
    /// apple_ok is true only if the Apple scan completed; apple_ids is the
    /// set of persistent IDs seen — Some only on a complete successful scan.
    Done { live_paths: HashSet<PathBuf>, apple_ok: bool, apple_ids: Option<std::collections::HashSet<String>> },
}

const BATCH_SIZE: usize = 100;

/// Background indexer: local files + optional apple music.
/// Sends events progressively; returns nothing.
pub fn run_index(
    dirs: Vec<PathBuf>,
    apple: bool,
    cache_dir: PathBuf,
    events: Option<std::sync::mpsc::Sender<IndexEvent>>,
) -> Result<()> {
    run_index_incremental(dirs, apple, cache_dir, None, events)
}

/// Incremental: skip local files already in the cache (`skip_existing`
/// holds the canonical paths known to the cache). Apple re-scan is
/// controlled by the caller (it decides by freshness).
pub fn run_index_incremental(
    dirs: Vec<PathBuf>,
    apple: bool,
    cache_dir: PathBuf,
    skip_existing: Option<std::collections::HashSet<PathBuf>>,
    events: Option<std::sync::mpsc::Sender<IndexEvent>>,
) -> Result<()> {
    let events = events.unwrap_or_else(|| {
        let (tx, _rx) = std::sync::mpsc::channel();
        tx
    });
    let mut live: HashSet<PathBuf> = HashSet::new();
    let files = find_local_files(&dirs);
    let mut batch: Vec<MediaItem> = Vec::new();
    let mut skipped = 0usize;
    let mut already = 0usize;
    let files: Vec<PathBuf> = files.into_iter().filter(|f| {
        let canon = std::fs::canonicalize(f).unwrap_or(f.clone());
        live.insert(canon.clone());
        match &skip_existing {
            Some(existing) if existing.contains(&canon) => { already += 1; false }
            _ => true,
        }
    }).collect();
    let skipped_files = files.len();
    let total = skipped_files;
    for (i, f) in files.into_iter().enumerate() {
        match index_local_file(&f, &cache_dir) {
            Ok(item) => batch.push(item),
            Err(e) => {
                skipped += 1;
                let _ = events.send(IndexEvent::Status(format!(
                    "skip {}: {}",
                    f.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
                    e
                )));
            }
        }
        if (i + 1) % BATCH_SIZE == 0 {
            if !batch.is_empty() {
                let _ = events.send(IndexEvent::Batch(std::mem::take(&mut batch)));
            }
            let _ = events.send(IndexEvent::Status(format!(
                "indexing: {}/{} files ({} skipped)", i + 1, total, skipped
            )));
        }
    }
    if !batch.is_empty() {
        let _ = events.send(IndexEvent::Batch(batch));
    }
    let _ = events.send(IndexEvent::Status(format!(
        "indexing finished ({} files — {} skipped{})",
        skipped_files, skipped,
        if already > 0 { format!(", {} already cached", already) } else { String::new() },
    )));
    let (apple_ok, apple_ids) = if apple {
        let _ = events.send(IndexEvent::Status("scanning Apple Music…".to_string()));
        match index_apple_music(Some(events.clone())) {
            Ok((_, ids)) => (true, Some(ids)),
            Err(e) => {
                let _ = events.send(IndexEvent::Status(format!("apple music skipped: {}", e)));
                (false, None)
            }
        }
    } else {
        (false, None)
    };
    let _ = events.send(IndexEvent::Done { live_paths: live, apple_ok, apple_ids });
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
        run_index(vec![dir.clone()], false, dir.clone(), Some(tx)).unwrap();

        let mut batches = 0usize;
        let mut items = 0usize;
        let mut done = false;
        let mut statuses = 0usize;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                IndexEvent::Batch(v) => { batches += 1; items += v.len(); }
                IndexEvent::Status(_) => statuses += 1,
                IndexEvent::Done { .. } => done = true,
            }
        }
        assert!(done, "indexer must emit Done");
        assert!(batches >= 1, "indexer must emit at least one Batch");
        assert!(items >= 1, "indexer must emit at least one item");
        assert!(statuses >= 1, "indexer must emit status lines");

        std::fs::remove_dir_all(&dir).ok();
    }
}

#[cfg(test)]
mod apple_chunk_tests {
    use super::*;

    /// Disabled by default: needs Music.app running. Set APPLE_TESTS=1.
    #[test]
    fn apple_chunk_parses_real_library_head() {
        if std::env::var("APPLE_TESTS").is_err() {
            eprintln!("APPLE_TESTS unset; skipping");
            return;
        }
        let items = apple_chunk(1, 3).expect("chunk failed");
        assert!(!items.is_empty(), "expected at least one track");
        assert!(items.iter().all(|i| !i.title.is_empty()));
    }
}
