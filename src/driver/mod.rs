use anyhow::Result;

pub mod apple;
pub mod local;
pub mod ytm;

/// Report from a mirror sync — what the shared playlist contains after
/// the sync. Never trust an unverified report: an applied order is only
/// "applied" after the playlist actually contains the window.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct QueueSyncReport {
    /// Persistent IDs present in the playlist after the sync, in order.
    pub actual: Vec<String>,
    /// Requested PIDs that could not be mirrored.
    pub missing: Vec<String>,
}

impl QueueSyncReport {
    /// Parse a JSON reply from the driver's queue_sync command.
    pub fn from_json(v: &serde_json::Value) -> Self {
        let actual = v.get("actual").and_then(|x| x.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
            .unwrap_or_default();
        let missing = v.get("missing").and_then(|x| x.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
            .unwrap_or_default();
        QueueSyncReport { actual, missing }
    }
}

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
    /// Socket path the mpv driver listens on for IPC — spawns the event
    /// reader. None for non-mpv drivers.
    fn socket_path(&self) -> Option<std::path::PathBuf> { None }
    /// Bumped on every mpv spawn — used to detect the mpv driver's
    /// self-restart and respawn the event reader. 0 for non-mpv drivers.
    fn generation(&self) -> u64 { 0 }
    /// Set the output volume (0–100).
    fn set_volume(&mut self, _v: u8) -> Result<()>;
    /// Mute/unmute output.
    fn set_mute(&mut self, _m: bool) -> Result<()>;
    /// Kill and respawn the persistent JXA helper (Apple only; no-op elsewhere).
    fn respawn(&mut self) {}
    /// One-shot note the driver emits after a load (e.g. a rotated cookie
    /// jar). The player thread drains it once per load and forwards it
    /// to the UI as a Warning event.
    fn take_note(&mut self) -> Option<String> { None }
    /// Mirror a queue window into Music.app's `aurora queue` playlist.
    /// Returns what is actually in the playlist after the sync.
    fn queue_sync(&mut self, _pids: &[String]) -> Result<QueueSyncReport> {
        Ok(QueueSyncReport::default())
    }
    /// Resolve tracks in the backing service's library by (name, artist).
    /// Returns one persistent/catalog id per requested track (None = not in
    /// the library). Default: unsupported.
    fn find_tracks(&mut self, _tracks: &[(String, String)]) -> Result<Vec<Option<String>>> {
        anyhow::bail!("find_tracks not supported")
    }
    /// Start an item from Music.app's `aurora queue` playlist.
    /// `window` is the Apple window from the item to the end of the queue
    /// (forward, max 50) — the playlist is synced to that window before the
    /// playlist is played.
    /// Returns the mirror report on success when the backend reports one
    /// (Apple), so the caller can verify what the playlist actually
    /// contains — never trust a plain "ok".
    fn load_in_queue(&mut self, item: &crate::models::MediaItem, _window: &[String]) -> Result<Option<QueueSyncReport>> {
        self.load_and_play(item)?;
        Ok(None)
    }
}
