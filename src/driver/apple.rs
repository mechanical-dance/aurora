use anyhow::{Context, Result};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::Driver;

/// Number of osascript invocations (instrumentation for tests).
pub static APPLE_OSASCRIPT_CALLS: AtomicUsize = AtomicUsize::new(0);

#[cfg(test)]
pub(crate) fn apple_osascript_call_count() -> usize {
    APPLE_OSASCRIPT_CALLS.load(Ordering::Relaxed)
}

#[cfg(test)]
pub(crate) fn reset_apple_osascript_call_count() {
    APPLE_OSASCRIPT_CALLS.store(0, Ordering::Relaxed);
}

/// Apple Music driver: osascript → Music.app
pub struct AppleDriver {
    last_path: Option<std::path::PathBuf>,
}

fn osascript(script: &str) -> Result<String> {
    APPLE_OSASCRIPT_CALLS.fetch_add(1, Ordering::Relaxed);
    let out = Command::new("osascript")
        .args(["-e", script])
        .output()
        .context("running osascript")?;
    if !out.status.success() {
        anyhow::bail!("osascript failed: {}", String::from_utf8_lossy(&out.stderr));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
}

impl AppleDriver {
    pub fn new() -> AppleDriver { AppleDriver { last_path: None } }
}

impl Driver for AppleDriver {
    fn name(&self) -> &'static str { "apple_music (osascript)" }

    fn load_and_play(&mut self, item: &crate::models::MediaItem) -> Result<()> {
        let id = item.music_id.as_deref().unwrap_or("").trim().to_string();
        if id.is_empty() {
            anyhow::bail!("no Music.app ID for {} — re-index with I", item.title);
        }
        let escaped = id.replace('\\', "\\\\").replace('"', "\\\"");
        osascript(&format!(
            "tell application \"Music\" to play (first track of library playlist 1 whose persistent ID is \"{}\")",
            escaped
        ))?;
        self.last_path = item.file_path.clone();
        Ok(())
    }

    fn pause(&mut self) -> Result<()> {
        osascript("tell application \"Music\" to pause")?;
        Ok(())
    }

    fn resume(&mut self) -> Result<()> {
        osascript("tell application \"Music\" to play")?;
        Ok(())
    }

    fn stop(&mut self) -> Result<()> {
        osascript("tell application \"Music\" to stop")?;
        Ok(())
    }

    fn next(&mut self) -> Result<()> {
        osascript("tell application \"Music\" to next track")?;
        Ok(())
    }

    fn previous(&mut self) -> Result<()> {
        osascript("tell application \"Music\" to previous track")?;
        Ok(())
    }

    fn seek(&mut self, secs: f64) -> Result<()> {
        osascript(&format!("tell application \"Music\" to set player position to {}", secs))?;
        Ok(())
    }

    fn duration(&mut self) -> Result<f64> {
        let s = osascript("tell application \"Music\" to duration of current track")?;
        s.parse::<f64>().with_context(|| format!("parsing duration {:?}", s))
    }

    fn position(&mut self) -> Result<f64> {
        let s = osascript("tell application \"Music\" to player position")?;
        s.parse::<f64>().with_context(|| format!("parsing position {:?}", s))
    }

    fn is_paused(&mut self) -> Result<bool> {
        let s = osascript("tell application \"Music\" to player state")?;
        Ok(s != "playing")
    }

    fn player_state(&mut self) -> Result<String> {
        osascript("tell application \"Music\" to player state")
    }

    fn current_path(&self) -> Option<&std::path::PathBuf> { self.last_path.as_ref() }
}
