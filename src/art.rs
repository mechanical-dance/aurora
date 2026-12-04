//! Art loading + rendering (ratatui-image handles the actual drawing).

use anyhow::{Context, Result};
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
