//! YouTube Music driver: wraps the MpvDriver exactly like the local
//! driver, but plays a URL (the item's video id) instead of a file path.
//! Load/play/seek/pause/resume/stop all go through the same mpv IPC
//! mechanism — the only difference is what gets loaded.
//!
//! The video id is resolved from `MediaItem.yt_video_id`; an item without
//! one cannot be loaded (it has no URL to play).

use anyhow::{Context, Result};

use super::local::MpvDriver;
use super::Driver;
use crate::models::MediaItem;

/// YouTube Music driver backed by the shared mpv instance.
pub struct YtmDriver {
    mpv: MpvDriver,
    /// Temp cookies.txt written from the auth spec — kept alive so the
    /// path stays valid for mpv's yt-dlp calls and removed on drop.
    cookies_path: Option<std::path::PathBuf>,
    /// Contents of the cookies file as aurora last wrote it — compared at
    /// each load to detect when yt-dlp rewrote it with a rotated jar.
    last_written: Option<Vec<u8>>,
    rotated_note: Option<String>,
}

impl YtmDriver {
    pub fn new() -> YtmDriver {
        Self::with_auth(None)
    }

    /// Driver with YouTube-Music session auth — the same spec the wire
    /// client uses (JSON object string or header-file path). The session
    /// cookies are written to a temp Netscape cookies.txt and passed to
    /// mpv's yt-dlp via --ytdl-raw-options, so private/age-restricted
    /// tracks can play. Auth that yields no usable cookie (e.g. a
    /// bearer token) leaves the driver unauthenticated, same as before.
    pub fn with_auth(auth: Option<String>) -> YtmDriver {
        let (cookies_path, last_written) = Self::write_cookies(auth.as_deref());
        let mut mpv = MpvDriver::with_socket_path(
            std::env::temp_dir().join(format!("aurora-{}-ytm.sock", std::process::id())),
        );
        if let Some(ref path) = cookies_path {
            mpv = mpv.with_ytdl_raw_options(&format!("cookies={}", path.display()));
        }
        YtmDriver { mpv, cookies_path, last_written, rotated_note: None }
    }

    /// Re-write the cookies file from the auth spec. Returns the path
    /// if a valid file was written, plus its contents (for rotation
    /// detection).
    fn write_cookies(spec: Option<&str>) -> (Option<std::path::PathBuf>, Option<Vec<u8>>) {
        let Some(spec) = spec else { return (None, None) };
        let path = std::env::temp_dir().join(format!("aurora-{}-ytm-cookies.txt", std::process::id()));
        match crate::ytm::auth::write_cookies_file(spec, &path) {
            Ok(0) => { let _ = std::fs::remove_file(&path); (None, None) }
            Ok(n) => { let content = std::fs::read(&path).ok(); (Some(path), content.filter(|_| n > 0)) }
            Err(e) => {
                eprintln!("ytm driver: cookies not written ({e}) — yt-dlp will be unauthenticated");
                let _ = std::fs::remove_file(&path);
                (None, None)
            }
        }
    }

    /// Adopt a rotated jar: yt-dlp rewrites the cookies file after each
    /// load with the fresh session it obtained. Overwriting it with the
    /// stale stored spec on every load would undo that capture — so on a
    /// diff we leave the jar alone and just remember its bytes.
    fn adopt_rotated_jar(&mut self) {
        let Some(ref path) = self.cookies_path else { return };
        let Ok(disk) = std::fs::read(path) else { return };
        if Some(disk.clone()) != self.last_written {
            self.last_written = Some(disk);
            self.rotated_note = Some(
                "YTM session cookies rotated — jar refreshed automatically".to_string(),
            );
        }
    }

    /// The playable URL for a YouTube Music item.
    pub fn url_for(item: &MediaItem) -> Result<String> {
        let id = item.yt_video_id.as_ref()
            .context("youtube music item has no video id")?;
        Ok(format!("https://www.youtube.com/watch?v={}", id))
    }
}

impl Default for YtmDriver {
    fn default() -> Self { Self::new() }
}

impl Drop for YtmDriver {
    fn drop(&mut self) {
        if let Some(ref path) = self.cookies_path {
            let _ = std::fs::remove_file(path);
        }
    }
}

impl Driver for YtmDriver {
    fn name(&self) -> &'static str { "youtube music (mpv)" }

    fn load_and_play(&mut self, item: &MediaItem) -> Result<()> {
        // Adopt a rotated jar (see adopt_rotated_jar) without touching the
        // file — yt-dlp re-reads it fresh on every load. An auth re-capture
        // while the app runs is also picked up here on the next launch, not
        // the stored spec.
        self.adopt_rotated_jar();
        let url = Self::url_for(item)?;
        self.mpv.loadfile_url(&url)?;
        Ok(())
    }

    fn pause(&mut self) -> Result<()> { self.mpv.pause() }

    fn resume(&mut self) -> Result<()> { self.mpv.resume() }

    fn stop(&mut self) -> Result<()> {
        self.mpv.stop()?;
        Ok(())
    }

    fn next(&mut self) -> Result<()> { self.mpv.next() }

    fn previous(&mut self) -> Result<()> { self.mpv.previous() }

    fn seek(&mut self, secs: f64) -> Result<()> { self.mpv.seek(secs) }

    fn duration(&mut self) -> Result<f64> { self.mpv.duration() }

    fn position(&mut self) -> Result<f64> { self.mpv.position() }

    fn is_paused(&mut self) -> Result<bool> { self.mpv.is_paused() }

    fn current_path(&self) -> Option<&std::path::PathBuf> { None }

    fn socket_path(&self) -> Option<std::path::PathBuf> { Some(self.mpv.socket_path()) }

    fn generation(&self) -> u64 { self.mpv.generation() }

    fn set_volume(&mut self, v: u8) -> Result<()> { self.mpv.set_volume(v) }

    fn set_mute(&mut self, m: bool) -> Result<()> { self.mpv.set_mute(m) }

    fn take_note(&mut self) -> Option<String> { self.rotated_note.take() }

    fn respawn(&mut self) {
        // No persistent helper — mpv respawns on the next command instead.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ytm_driver_uses_its_own_socket_path() {
        let ytm = YtmDriver::new();
        let local = super::super::local::MpvDriver::new();
        let ytm_sock = ytm.socket_path().unwrap();
        let local_sock = local.socket_path();
        assert_ne!(ytm_sock, local_sock, "ytm must not share the local mpv socket");
        assert!(ytm_sock.to_string_lossy().ends_with("-ytm.sock"));
    }

    #[test]
    fn rotated_jar_sets_note_and_is_not_overwritten() {
        let mut ytm = YtmDriver::new();
        let dir = std::env::temp_dir().join(format!("aurora-test-{}-cookies.txt", std::process::id()));
        std::fs::write(&dir, "stale").unwrap();
        ytm.cookies_path = Some(dir.clone());
        ytm.last_written = Some(b"stale".to_vec());
        // Simulate yt-dlp rewriting the jar with fresh cookies.
        std::fs::write(&dir, "fresh rotated jar").unwrap();
        ytm.adopt_rotated_jar();
        assert_eq!(ytm.take_note().as_deref(), Some("YTM session cookies rotated — jar refreshed automatically"));
        // Adopt must not overwrite the fresh jar.
        assert_eq!(std::fs::read_to_string(&dir).unwrap(), "fresh rotated jar");
        // Second adoption: no change, no note (one-shot).
        ytm.adopt_rotated_jar();
        assert_eq!(ytm.take_note(), None);
        let _ = std::fs::remove_file(&dir);
    }

    #[test]
    fn ytm_url_for_uses_the_video_id() {
        let mut item = MediaItem::new("T".into(), "A".into(), "AL".into(), 60,
            crate::models::SourceType::YouTubeMusic, None);
        item.yt_video_id = Some("abc123".into());
        let url = YtmDriver::url_for(&item).unwrap();
        assert!(url.ends_with("v=abc123"), "url must carry the video id: {url}");
    }

    #[test]
    fn ytm_url_for_requires_a_video_id() {
        let item = MediaItem::new("T".into(), "A".into(), "AL".into(), 60,
            crate::models::SourceType::YouTubeMusic, None);
        assert!(YtmDriver::url_for(&item).is_err());
    }
}
