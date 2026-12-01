use anyhow::Result;

pub mod apple;
pub mod local;

/// Abstraction over the two playback backends.
/// The orchestrator talks only to this trait.
#[allow(dead_code)]
pub trait Driver {
    fn name(&self) -> &'static str;
    fn load_and_play(&mut self, item: &crate::models::MediaItem) -> Result<()>;
    fn pause(&mut self) -> Result<()>;
    fn resume(&mut self) -> Result<()>;
    fn stop(&mut self) -> Result<()>;
    fn next(&mut self) -> Result<()>;
    fn previous(&mut self) -> Result<()>;
    fn seek(&mut self, secs: f64) -> Result<()>;
    fn duration(&mut self) -> Result<f64>;
    fn position(&mut self) -> Result<f64>;
    fn is_paused(&mut self) -> Result<bool>;
    /// Full player state string ("playing" / "paused" / "stopped").
    fn player_state(&mut self) -> Result<String> {
        Ok(if self.is_paused()? { "paused".to_string() } else { "playing".to_string() })
    }
    fn current_path(&self) -> Option<&std::path::PathBuf>;
    /// Set the output volume (0–100).
    fn set_volume(&mut self, _v: u8) -> Result<()>;
    /// Mute/unmute output.
    fn set_mute(&mut self, _m: bool) -> Result<()>;
    /// Mirror a queue window into Music.app's `aurora queue` playlist.
    fn queue_sync(&mut self, _pids: &[String]) -> Result<()> {
        Ok(())
    }
    /// Start an item from Music.app's `aurora queue` playlist.
    /// `window` is the Apple window from the item to the end of the queue
    /// (forward, max 50) — the playlist is synced to that window before the
    /// playlist is played.
    fn load_in_queue(&mut self, item: &crate::models::MediaItem, _window: &[String]) -> Result<()> {
        self.load_and_play(item)
    }
}
