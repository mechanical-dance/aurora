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

/// Where the resolved YTM auth spec was loaded from — drives where the
/// rotated jar is persisted back on a rotation.
#[derive(Debug, Clone)]
pub enum AuthSource {
    /// Keychain entry — the fresh spec is written back to the same entry.
    Keychain { account: String },
    /// A JSON file — the fresh spec overwrites that file.
    File(std::path::PathBuf),
    /// Inline JSON in the config — no safe write-back target.
    Inline,
    /// Unknown/missing — no write-back.
    None,
}

impl AuthSource {
    pub fn from_spec(raw: Option<&str>) -> AuthSource {
        let Some(raw) = raw.map(|s| s.trim()).filter(|s| !s.is_empty()) else { return AuthSource::None };
        if let Some(rest) = raw.strip_prefix("keychain") {
            if rest.is_empty() || rest.starts_with(':') {
                let account = rest.strip_prefix(':').unwrap_or("ytm-auth").to_string();
                return AuthSource::Keychain { account };
            }
            return AuthSource::None;
        }
        if raw.starts_with('{') { return AuthSource::Inline }
        let path = std::path::PathBuf::from(raw);
        if path.is_file() { AuthSource::File(path) } else { AuthSource::None }
    }
}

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
    /// Where the fresh jar is persisted on rotation (from the config).
    source: AuthSource,
    /// The resolved auth spec at startup (JSON object string or the
    /// auth file path) — used to merge the fresh jar into the original
    /// headers rather than rewriting a new minimal spec.
    original_spec: Option<String>,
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
        Self::with_auth_and_source(auth, AuthSource::None)
    }

    pub fn with_auth_and_source(auth: Option<String>, source: AuthSource) -> YtmDriver {
        let (cookies_path, last_written) = Self::write_cookies(auth.as_deref());
        let mut mpv = MpvDriver::with_socket_path(
            std::env::temp_dir().join(format!("aurora-{}-ytm.sock", std::process::id())),
        );
        if let Some(ref path) = cookies_path {
            mpv = mpv.with_ytdl_raw_options(&format!("cookies={}", path.display()));
        }
        YtmDriver { mpv, cookies_path, last_written, rotated_note: None, source, original_spec: auth }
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
    /// diff we persist the fresh jar to the spec store (keychain/file),
    /// leaving the temp jar untouched.
    fn adopt_rotated_jar(&mut self) {
        let Some(ref path) = self.cookies_path else { return };
        let Ok(disk) = std::fs::read(path) else { return };
        if Some(disk.clone()) == self.last_written { return }
        self.last_written = Some(disk.clone());
        let note = self.persist_fresh_jar(&disk);
        self.rotated_note = Some(note);
    }

    /// Persist the fresh jar back to the spec store: parse the original
    /// spec, replace its `cookie` header with the raw fresh jar, and
    /// write the JSON back to the same place the spec came from (keeping
    /// any other headers like origin/user-agent). Errors are non-fatal —
    /// the jar is still refreshed in memory for this run.
    fn persist_fresh_jar(&mut self, disk: &[u8]) -> String {
        let raw = Self::raw_cookie_string(disk);
        if raw.is_empty() {
            return "YTM session cookies rotated — jar refreshed in memory (no usable cookies)".to_string();
        }
        let text = match &self.source {
            AuthSource::File(_) => self.original_spec.as_deref()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .unwrap_or_default(),
            _ => self.original_spec.clone().unwrap_or_default(),
        };
        let mut obj = serde_json::from_str::<serde_json::Value>(&text).ok()
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        obj.insert("cookie".to_string(), serde_json::Value::String(raw));
        let spec_text = serde_json::Value::Object(obj).to_string();
        match &self.source {
            AuthSource::Keychain { account } => {
                match crate::auth_cmd::keychain_write(account, &spec_text) {
                    Ok(()) => "YTM session cookies rotated — fresh jar saved to keychain".to_string(),
                    Err(e) => format!("YTM session cookies rotated — jar refreshed in memory, keychain write failed: {e}"),
                }
            }
            AuthSource::File(path) => {
                match std::fs::write(path, &spec_text) {
                    Ok(()) => "YTM session cookies rotated — fresh jar saved to config file".to_string(),
                    Err(e) => format!("YTM session cookies rotated — jar refreshed in memory, file write failed: {e}"),
                }
            }
            AuthSource::Inline => "YTM session cookies rotated — jar refreshed in memory (inline spec not persisted)".to_string(),
            AuthSource::None => "YTM session cookies rotated — jar refreshed in memory (no source to persist to)".to_string(),
        }
    }

    /// A raw `name=value; name=value` cookie string from a Netscape jar.
    fn raw_cookie_string(disk: &[u8]) -> String {
        let text = String::from_utf8_lossy(disk);
        let mut pairs = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') { continue }
            let cols: Vec<&str> = line.split('\t').collect();
            if cols.len() < 7 { continue }
            let name = cols[5].trim();
            let value = cols[6].trim_end();
            if !name.is_empty() && !value.is_empty() {
                pairs.push(format!("{name}={value}"));
            }
        }
        pairs.join("; ")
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
        // Simulate yt-dlp rewriting the jar with fresh Netscape cookies.
        let jar = "# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\t0\t__Secure-3PAPISID\txyz123\n";
        std::fs::write(&dir, jar).unwrap();
        ytm.adopt_rotated_jar();
        assert_eq!(ytm.take_note().as_deref(), Some("YTM session cookies rotated — jar refreshed in memory (no source to persist to)"));
        // Adopt must not overwrite the fresh jar.
        assert_eq!(std::fs::read_to_string(&dir).unwrap(), jar);
        // Second adoption: no change, no note (one-shot).
        ytm.adopt_rotated_jar();
        assert_eq!(ytm.take_note(), None);
        let _ = std::fs::remove_file(&dir);
    }

    #[test]
    fn rotated_jar_persists_to_config_file() {
        let dir = std::env::temp_dir().join(format!("aurora-test-persist-{}-spec.json", std::process::id()));
        let cookies = std::env::temp_dir().join(format!("aurora-test-persist-{}-cookies.txt", std::process::id()));
        std::fs::write(&dir, r#"{"cookie":"stale=stale"}"#).unwrap();
        std::fs::write(&cookies, "stale").unwrap();
        let mut ytm = YtmDriver::with_auth_and_source(
            Some(std::fs::read_to_string(&dir).unwrap()),
            AuthSource::File(dir.clone()),
        );
        ytm.cookies_path = Some(cookies.clone());
        ytm.last_written = Some(b"stale".to_vec());
        let jar = "# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\t0\t__Secure-3PAPISID\tfresh=fresh\n";
        std::fs::write(&cookies, jar).unwrap();
        ytm.adopt_rotated_jar();
        assert_eq!(ytm.take_note().as_deref(), Some("YTM session cookies rotated — fresh jar saved to config file"));
        let spec: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&dir).unwrap()).unwrap();
        let raw = spec.get("cookie").unwrap().as_str().unwrap().to_string();
        assert!(raw.contains("__Secure-3PAPISID=fresh=fresh"), "spec must carry the fresh jar: {spec}");
        // The stored spec stays parseable and reloadable as cookies.
        let path2 = std::env::temp_dir().join(format!("aurora-test-persist-{}-cookies2.txt", std::process::id()));
        let n = crate::ytm::auth::write_cookies_file(&std::fs::read_to_string(&dir).unwrap(), &path2).unwrap();
        assert!(n >= 1);
        let _ = std::fs::remove_file(&dir);
        let _ = std::fs::remove_file(&cookies);
        let _ = std::fs::remove_file(&path2);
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
