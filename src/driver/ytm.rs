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
}

impl YtmDriver {
    pub fn new() -> YtmDriver {
        YtmDriver {
            // Distinct socket: the local driver owns `aurora-<pid>.sock`,
            // so the two mpv instances never clobber each other.
            mpv: MpvDriver::with_socket_path(
                std::env::temp_dir().join(format!("aurora-{}-ytm.sock", std::process::id())),
            ),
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

impl Driver for YtmDriver {
    fn name(&self) -> &'static str { "youtube music (mpv)" }

    fn load_and_play(&mut self, item: &MediaItem) -> Result<()> {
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
