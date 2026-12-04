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
            mpv: MpvDriver::new(),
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

    fn set_volume(&mut self, v: u8) -> Result<()> { self.mpv.set_volume(v) }

    fn set_mute(&mut self, m: bool) -> Result<()> { self.mpv.set_mute(m) }

    fn respawn(&mut self) {
        // No persistent helper — mpv respawns on the next command instead.
    }
}
