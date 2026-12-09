//! Art loading + rendering (ratatui-image handles the actual drawing).

use anyhow::{Context, Result};
use crate::catalog::CatalogTransport;
use image::DynamicImage;

/// Spawn a background load; the receiver yields the decoded image.
pub fn spawn_load(
    path: std::path::PathBuf,
    key: String,
) -> std::sync::mpsc::Receiver<(String, Result<DynamicImage>)> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let result = (|| -> Result<DynamicImage> {
            let img = image::ImageReader::open(&path)
                .with_context(|| format!("opening {}", path.display()))?
                .with_guessed_format()
                .with_context(|| format!("guessing format of {}", path.display()))?
                .decode()
                .with_context(|| format!("decoding {}", path.display()))?;
            Ok(img)
        })();
        let _ = tx.send((key, result));
    });
    rx
}

/// AppleScript: fetch the artwork for a Music.app track by persistent ID
/// and write it to a file. Only runs when Music.app is running.
const APPLE_ART: &str = r#"on run argv
    set pid to item 1 of argv
    set outPath to item 2 of argv
    tell application "Music"
        set t to first track of library playlist 1 whose persistent ID is pid
        if (count of artworks of t) is 0 then error "no artwork"
        set d to raw data of artwork 1 of t
    end tell
    set f to open for access POSIX file outPath with write permission
    set eof f to 0
    write d to f
    close access f
  end run"#;

/// Cache key for a whole album's artwork: fnv over lowercased artist|album.
/// Kept for `apple-album-<key>.img` in the cache dir.
pub fn album_art_key(artist: &str, album: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    let mut mix = |b: u8| { h = (h ^ b as u64).wrapping_mul(0x100000001b3); };
    for b in artist.to_lowercase().bytes() { mix(b); }
    mix(b'|');
    for b in album.to_lowercase().bytes() { mix(b); }
    format!("{:016x}", h)
}

/// Process-wide lock serializing one-shot osascript calls against the
/// persistent-JXA mirror edit — both talk to Music.app via Apple Events
/// and must never overlap. The persistent driver takes the same lock around
/// its mirror-edit commands (queue_sync / load_in_queue).
pub static JXA_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn music_is_running_unlocked() -> bool {
    std::process::Command::new("pgrep")
        .arg("-x")
        .arg("Music")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Is Music.app actually running? Used to avoid spawning osascript when it
/// is not (the osascript call would fail and produce no file).
pub fn music_is_running() -> bool {
    let _guard = JXA_LOCK.lock().unwrap();
    music_is_running_unlocked()
}

/// Non-blocking variant for the draw path: `None` when a JXA mirror edit
/// holds the lock (the draw must not block on a slow edit), `Some(bool)`
/// otherwise. A poisoned lock is recovered, not fatal.
pub fn try_music_is_running() -> Option<bool> {
    match JXA_LOCK.try_lock() {
        Ok(_guard) => Some(music_is_running_unlocked()),
        Err(std::sync::TryLockError::WouldBlock) => None,
        Err(std::sync::TryLockError::Poisoned(p)) => {
            let _guard = p.into_inner();
            Some(music_is_running_unlocked())
        }
    }
}

/// One-shot fetch of the current Music.app track's persistent ID, or
/// None when Music.app is absent or the call fails. Serialized against
/// the persistent-JXA mirror edit.
pub fn apple_current_track_pid() -> Option<String> {
    let _guard = JXA_LOCK.lock().unwrap();
    if !music_is_running_unlocked() { return None; }
    let out = std::process::Command::new("osascript")
        .arg("-l")
        .arg("JavaScript")
        .arg("-e")
        .arg("Application('Music').currentTrack.persistentID()")
        .output()
        .ok()?;
    if !out.status.success() { return None; }
    let pid = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if pid.is_empty() { None } else { Some(pid) }
}

/// One-shot fetch of the name of the playlist Music.app is currently
/// playing on, or None when Music.app is absent or the call fails.
/// Serialized against the persistent-JXA mirror edit.
pub fn apple_current_playlist() -> Option<String> {
    let _guard = JXA_LOCK.lock().unwrap();
    if !music_is_running_unlocked() { return None; }
    let out = std::process::Command::new("osascript")
        .arg("-l")
        .arg("JavaScript")
        .arg("-e")
        .arg("Application('Music').currentPlaylist().name()")
        .output()
        .ok()?;
    if !out.status.success() { return None; }
    let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if name.is_empty() { None } else { Some(name) }
}

/// Spawn a background thread that fetches Apple Music artwork for `pid`
/// into `cache_file`, then loads the decoded image on return.
pub fn spawn_apple_art(
    cache_file: std::path::PathBuf,
    pid: String,
    key: String,
) -> std::sync::mpsc::Receiver<(String, Result<DynamicImage>)> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let result = fetch_apple_art(&cache_file, &pid);
        let _ = tx.send((key, result));
    });
    rx
}

pub fn fetch_apple_art(cache_file: &std::path::Path, pid: &str) -> Result<DynamicImage> {
    if let Some(parent) = cache_file.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    let tmp = cache_file.with_extension("tmp");
    let out_str = tmp.to_string_lossy().into_owned();
    {
        let _guard = JXA_LOCK.lock().unwrap();
        let mut child = std::process::Command::new("osascript")
            .arg("-")
            .arg(pid)
            .arg(&out_str)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()?;
        {
            use std::io::Write;
            let mut stdin = child.stdin.take().expect("stdin piped");
            stdin.write_all(APPLE_ART.as_bytes())
                .with_context(|| "writing AppleScript to osascript stdin")?;
        }
        let status = child.wait()?;
        if !status.success() {
            anyhow::bail!("osascript exited with {status}");
        }
    }
    std::fs::rename(&tmp, cache_file)?;
    let img = image::ImageReader::open(cache_file)
        .with_context(|| format!("opening {}", cache_file.display()))?
        .with_guessed_format()
        .with_context(|| format!("guessing format of {}", cache_file.display()))?
        .decode()
        .with_context(|| format!("decoding {}", cache_file.display()))?;
    Ok(img)
}

/// Spawn a background download + decode of a YouTube Music thumbnail.
/// The receiver yields the decoded image; the download is cached under
/// `cache_file` so a later visit doesn't re-fetch.
pub fn spawn_ytm_art(
    cache_file: std::path::PathBuf,
    url: String,
    key: String,
) -> std::sync::mpsc::Receiver<(String, Result<DynamicImage>)> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let result = (|| -> Result<DynamicImage> {
            if let Some(parent) = cache_file.parent() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("creating {}", parent.display()))?;
            }
            let bytes = download_image_bytes(&url)?;
            if bytes.is_empty() {
                anyhow::bail!("empty download for {}", url);
            }
            std::fs::write(&cache_file, &bytes)
                .with_context(|| format!("writing {}", cache_file.display()))?;
            let img = image::ImageReader::open(&cache_file)
                .with_context(|| format!("opening {}", cache_file.display()))?
                .with_guessed_format()
                .with_context(|| format!("guessing format of {}", cache_file.display()))?
                .decode()
                .with_context(|| format!("decoding {}", cache_file.display()))?;
            Ok(img)
        })();
        let _ = tx.send((key, result));
    });
    rx
}

/// Plain curl download of one image URL (no auth headers).
fn download_image_bytes(url: &str) -> Result<Vec<u8>> {
    let out = std::process::Command::new("curl")
        .args(["-sS", "-f", "-L", url])
        .output()
        .context("running curl for artwork")?;
    if !out.status.success() {
        anyhow::bail!(
            "curl failed (exit {:?}): {}",
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    Ok(out.stdout)
}

/// The JSON transport passed to `fetch_song_artwork`: `get` receives the
/// url and (constant, empty) headers and returns the response, or `None`
/// when the request could not complete.
type SongArtGet<'a> = &'a dyn Fn(&str, &[(&str, &str)]) -> Result<Option<crate::catalog::HttpResult>>;
/// Image byte transport: downloads one image url, returns raw bytes.
type ImageDownload<'a> = &'a dyn Fn(&str) -> Result<Vec<u8>>;

/// Fetch the Apple Music song artwork for `catalog_id` and write it to
/// `cache_file`. `get` performs the JSON request (headers supplied by the
/// caller); `download` fetches the raw image bytes. The caller passes the
/// real transports in production and fakes in tests.
pub fn fetch_song_artwork(
    cache_file: &std::path::Path,
    catalog_id: &str,
    locale: &str,
    width: u32,
    height: u32,
    get: SongArtGet,
    download: ImageDownload,
) -> Result<DynamicImage> {
    let catalog_id = catalog_id.trim();
    if catalog_id.is_empty() {
        anyhow::bail!("song artwork: no catalog id");
    }
    let url = crate::catalog::song_artwork_url(catalog_id, locale);
    let result = get(&url, &[])?
        .ok_or_else(|| anyhow::anyhow!("song artwork: request failed"))?;
    if result.status != 200 {
        anyhow::bail!("song artwork: status {}", result.status);
    }
    let Some(img_url) = crate::catalog::parse_song_artwork_url(&result.body) else {
        anyhow::bail!("song artwork: no image url in response");
    };
    let img_url = img_url
        .replace("{w}", &width.to_string())
        .replace("{h}", &height.to_string())
        .replace("{f}", "jpg");
    let bytes = download(&img_url)?;
    if bytes.is_empty() {
        anyhow::bail!("song artwork: empty image bytes");
    }
    if let Some(parent) = cache_file.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    std::fs::write(cache_file, &bytes)?;
    let img = image::ImageReader::open(cache_file)
        .with_context(|| format!("opening {}", cache_file.display()))?
        .with_guessed_format()
        .with_context(|| format!("guessing format of {}", cache_file.display()))?
        .decode()
        .with_context(|| format!("decoding {}", cache_file.display()));
    match img {
        Ok(img) => Ok(img),
        Err(e) => {
            std::fs::remove_file(cache_file).ok();
            Err(e)
        }
    }
}

/// Spawn a background fetch of Apple Music artwork for the song with
/// `catalog_id`, writing to `cache_file` then decoding the image.
///
/// `token` is the Apple web-player JWT used for the JSON request; a missing
/// or empty token means no `Authorization` header is sent.
pub fn spawn_song_art(
    cache_file: std::path::PathBuf,
    catalog_id: String,
    token: Option<String>,
    key: String,
) -> std::sync::mpsc::Receiver<(String, Result<DynamicImage>)> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let token = token.filter(|t| !t.trim().is_empty());
        let auth = token.as_ref().map(|t| format!("Bearer {t}"));
        let get = |url: &str, _headers: &[(&str, &str)]| -> Result<Option<crate::catalog::HttpResult>> {
            let mut headers: Vec<(&str, &str)> = vec![
                ("Origin", "https://music.apple.com"),
                ("User-Agent", "Apple Music/19.0 (iPhone11,2; U; CPU iPhone OS 17_0 like Mac OS X)"),
            ];
            if let Some(a) = auth.as_deref() {
                headers.push(("Authorization", a));
            }
            Ok(Some(crate::catalog::CurlCatalogTransport.get_json(url, &headers)?))
        };
        let download = |url: &str| download_image_bytes(url);
        let result = fetch_song_artwork(
            &cache_file, &catalog_id, "en-US", 600, 600, &get, &download,
        );
        let _ = tx.send((key, result));
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::GenericImageView;

    /// A tiny 3x2 PNG generated in-memory (no binary fixtures).
    fn png_bytes() -> Vec<u8> {
        let mut img = image::RgbaImage::from_pixel(3, 2, image::Rgba([200, 40, 40, 255]));
        img.put_pixel(1, 0, image::Rgba([40, 40, 200, 255]));
        let mut cur = std::io::Cursor::new(Vec::new());
        img.write_to(&mut cur, image::ImageFormat::Png).unwrap();
        cur.into_inner()
    }

    /// Sidecar-unique unique temp dir.
    fn temp_dir() -> std::path::PathBuf {
        std::env::temp_dir().join(format!("aurora-songart-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()))
    }

    const RECORDED: &str = r#"{"data":[{"id":"12345","type":"songs","attributes":{"artwork":{"url":"https://img.example/{w}x{h}bb.{f}","width":1200,"height":1200}}}]}"#;

    #[test]
    fn song_artwork_url_builds_documented_url() {
        assert_eq!(
            crate::catalog::song_artwork_url("12345", "en-US"),
            "https://amp-api.music.apple.com/v1/catalog/us/songs/12345?l=en-US"
        );
    }

    #[test]
    fn parse_song_artwork_url_reads_recorded_response() {
        assert_eq!(
            crate::catalog::parse_song_artwork_url(RECORDED),
            Some("https://img.example/{w}x{h}bb.{f}".to_string())
        );
    }

    #[test]
    fn parse_song_artwork_url_reads_object_shape() {
        let body = r#"{"data":{"id":"12345","type":"songs","attributes":{"artwork":{"url":"https://img.example/obj.png"}}}}"#;
        assert_eq!(
            crate::catalog::parse_song_artwork_url(body),
            Some("https://img.example/obj.png".to_string())
        );
    }

    #[test]
    fn parse_song_artwork_url_none_on_garbage() {
        assert_eq!(crate::catalog::parse_song_artwork_url("not json"), None);
        assert_eq!(crate::catalog::parse_song_artwork_url("{}"), None);
    }

    #[test]
    fn fetch_song_artwork_writes_cache_and_decodes() {
        let dir = temp_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let cache = dir.join("song-12345.img");
        let seen = std::cell::RefCell::new(Vec::new());
        let get = |url: &str, _headers: &[(&str, &str)]| -> anyhow::Result<Option<crate::catalog::HttpResult>> {
            seen.borrow_mut().push(url.to_string());
            Ok(Some(crate::catalog::HttpResult { status: 200, body: RECORDED.to_string() }))
        };
        let seen_dl = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let dl_bytes = png_bytes();
        let seen_dl2 = seen_dl.clone();
        let download = move |url: &str| -> anyhow::Result<Vec<u8>> {
            seen_dl2.borrow_mut().push(url.to_string());
            Ok(dl_bytes.clone())
        };
        let img = fetch_song_artwork(
            &cache, "12345", "en-US", 600, 600, &get, &download,
        ).unwrap();
        assert_eq!(seen.borrow()[0], crate::catalog::song_artwork_url("12345", "en-US"));
        assert_eq!(seen_dl.borrow()[0], "https://img.example/600x600bb.jpg");
        assert!(cache.exists(), "cache file must be written");
        assert_eq!(img.dimensions(), (3, 2));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn fetch_song_artwork_empty_id_errors() {
        let dir = temp_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let cache = dir.join("song-.img");
        let get = |_url: &str, _headers: &[(&str, &str)]| -> anyhow::Result<Option<crate::catalog::HttpResult>> {
            Ok(Some(crate::catalog::HttpResult { status: 200, body: RECORDED.to_string() }))
        };
        let download = |_url: &str| -> anyhow::Result<Vec<u8>> { Ok(png_bytes()) };
        let r = fetch_song_artwork(&cache, "", "en-US", 600, 600, &get, &download);
        assert!(r.is_err(), "empty catalog id must fail");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn fetch_song_artwork_errors_on_unusable_result() {
        let dir = temp_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let cache = dir.join("song-no-url.img");
        let get = |_url: &str, _headers: &[(&str, &str)]| -> anyhow::Result<Option<crate::catalog::HttpResult>> {
            Ok(Some(crate::catalog::HttpResult { status: 200, body: r#"{"data":[]}"#.to_string() }))
        };
        let download = |_url: &str| -> anyhow::Result<Vec<u8>> { Ok(png_bytes()) };
        let r = fetch_song_artwork(&cache, "12345", "en-US", 600, 600, &get, &download);
        assert!(r.is_err(), "no artwork url must fail");
        assert!(!cache.exists(), "cache must not be written on a miss");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn fetch_song_artwork_removes_cache_on_decode_failure() {
        let dir = temp_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let cache = dir.join("song-bad.img");
        let get = |_url: &str, _headers: &[(&str, &str)]| -> anyhow::Result<Option<crate::catalog::HttpResult>> {
            Ok(Some(crate::catalog::HttpResult { status: 200, body: RECORDED.to_string() }))
        };
        let download = |_url: &str| -> anyhow::Result<Vec<u8>> { Ok(b"<html>not an image</html>".to_vec()) };
        let r = fetch_song_artwork(&cache, "12345", "en-US", 600, 600, &get, &download);
        assert!(r.is_err(), "undecodable bytes must fail");
        assert!(!cache.exists(), "cache file must be removed on decode failure");
        std::fs::remove_dir_all(&dir).ok();
    }
}
