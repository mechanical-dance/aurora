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
    /// The auth spec (JSON string or header-file path) — kept so the
    /// cookies file can be refreshed before every load (yt-dlp reads the
    /// file fresh per load, so a re-auth is picked up without a restart).
    auth: Option<String>,
    /// Temp cookies.txt written from the auth spec — kept alive so the
    /// path stays valid for mpv's yt-dlp calls and removed on drop.
    cookies_path: Option<std::path::PathBuf>,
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
        let cookies_path = Self::write_cookies(auth.as_deref());
        let mut mpv = MpvDriver::with_socket_path(
            std::env::temp_dir().join(format!("aurora-{}-ytm.sock", std::process::id())),
        );
        if let Some(ref path) = cookies_path {
            mpv = mpv.with_ytdl_raw_options(&format!("cookies={}", path.display()));
        }
        YtmDriver { mpv, auth, cookies_path }
    }

    /// Re-write the cookies file from the auth spec. yt-dlp reads the file
    /// fresh on each load, so a re-auth is picked up without a restart.
    /// Returns the cookies path if a valid file was written.
    fn write_cookies(spec: Option<&str>) -> Option<std::path::PathBuf> {
        let spec = spec?;
        let path = std::env::temp_dir().join(format!("aurora-{}-ytm-cookies.txt", std::process::id()));
        match crate::ytm::auth::write_cookies_file(spec, &path) {
            Ok(0) => { let _ = std::fs::remove_file(&path); None }
            Ok(_) => Some(path),
            Err(e) => {
                eprintln!("ytm driver: cookies not written ({e}) — yt-dlp will be unauthenticated");
                let _ = std::fs::remove_file(&path);
                None
            }
        }
    }

    /// Refresh the cookies file (cheap) so updated credentials are used
    /// on the next load, without requiring an app restart.
    fn refresh_cookies(&mut self) {
        if let Some(ref path) = self.cookies_path.take() {
            let _ = std::fs::remove_file(path);
        }
        self.cookies_path = Self::write_cookies(self.auth.as_deref());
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
        // Re-write the cookies file so a re-auth (keychain or file) lands
        // on the next load without a restart.
        self.refresh_cookies();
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
