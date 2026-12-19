use anyhow::{Context, Result};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use super::Driver;

/// How long a command may go without an answer before it fails and mpv
/// is respawned.
const CMD_TIMEOUT: Duration = Duration::from_secs(2);

/// The full mpv argument list for a spawn. Pure so it is unit-testable.
pub fn argument_list(sock_path: &std::path::Path, ytdl_raw_options: Option<&str>) -> Vec<String> {
    let mut args = vec![
        "--no-video".to_string(),
        "--force-window=no".to_string(),
        "--idle=yes".to_string(),
        "--really-quiet".to_string(),
        "--no-terminal".to_string(),
        format!("--input-ipc-server={}", sock_path.display()),
    ];
    if let Some(raw) = ytdl_raw_options {
        args.push(format!("--ytdl-raw-options={}", raw));
    }
    args
}

/// Local driver: mpv headless via the IPC server (--input-ipc-server).
/// Commands are newline-delimited JSON lines.
pub struct MpvDriver {
    child: Option<Child>,
    sock_path: PathBuf,
    stream: Option<BufReader<UnixStream>>,
    current_path: Option<PathBuf>,
    /// Incremented on every spawn(); the UI reconnects its event reader
    /// when this changes.
    generation: u64,
    /// Extra yt-dlp raw options passed to mpv (e.g. `cookies=<file>`) —
    /// only used when the driver plays URLs (YouTube Music).
    ytdl_raw_options: Option<String>,
}

impl MpvDriver {
    pub fn new() -> MpvDriver {
        Self::with_socket_path(std::env::temp_dir().join(format!("aurora-{}.sock", std::process::id())))
    }

    /// A driver with a distinct IPC socket path — keeps the local and
    /// YouTube Music mpv instances from clobbering each other's socket.
    pub fn with_socket_path(sock_path: PathBuf) -> MpvDriver {
        MpvDriver {
            child: None,
            sock_path,
            stream: None,
            current_path: None,
            generation: 0,
            ytdl_raw_options: None,
        }
    }

    /// Builder: pass yt-dlp raw options to mpv at spawn time (e.g.
    /// `cookies=/tmp/aurora-cookies.txt`).
    pub fn with_ytdl_raw_options(mut self, raw: &str) -> MpvDriver {
        self.ytdl_raw_options = Some(raw.to_string());
        self
    }

    /// Unix-socket path of the mpv IPC server (used by the event reader).
    pub fn socket_path(&self) -> std::path::PathBuf { self.sock_path.clone() }

    /// mpv generation count — incremented on every spawn.
    pub fn generation(&self) -> u64 { self.generation }

    /// PID of the running mpv child, if any.
    pub fn pid(&self) -> Option<u32> { self.child.as_ref().map(|c| c.id()) }

    fn spawn(&mut self) -> Result<()> {
        if self.stream.is_some() { return Ok(()); }
        self.generation += 1;
        let _ = std::fs::remove_file(&self.sock_path);
        let args = argument_list(&self.sock_path, self.ytdl_raw_options.as_deref());
        let mut cmd = Command::new("mpv");
        cmd.args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // mpv shells out to yt-dlp, which invokes the system JS runtime
        // (deno/node). Agent-wrapper env hooks (PI_TOUCH_SOCK, BUN_OPTIONS,
        // NODE_OPTIONS, PYTHONPATH) break that child, so strip them before
        // spawning — otherwise every YouTube URL fails to load.
        for key in ["PI_TOUCH_SOCK", "PI_TOUCH_ID", "BUN_OPTIONS", "NODE_OPTIONS"] {
            cmd.env_remove(key);
        }
        let child = cmd.spawn()
            .context("spawning mpv")?;
        self.child = Some(child);

        // Wait for the socket to appear (max ~5s).
        let start = Instant::now();
        loop {
            if self.sock_path.exists() { break; }
            if start.elapsed() > Duration::from_secs(5) {
                self.reset();
                anyhow::bail!("mpv did not create its IPC socket in time");
            }
            std::thread::sleep(Duration::from_millis(50));
        }

        let stream = UnixStream::connect(&self.sock_path)
            .context("connecting to mpv IPC socket");
        let stream = match stream {
            Ok(s) => s,
            Err(e) => { self.reset(); return Err(e); }
        };
        stream.set_read_timeout(Some(CMD_TIMEOUT))
            .context("setting mpv IPC read timeout")?;
        self.stream = Some(BufReader::new(stream));
        // Bind NEXT/PREV hardware keys to client-message events our reader
        // (and thus aurora) sees on its own IPC connection. Failures here
        // are non-fatal — media keys just won't work.
        for (key, msg) in [("NEXT", "next"), ("PREV", "prev")] {
            let _ = self.cmd(serde_json::json!([
                "keybind", key, format!("script-message aurora {}", msg)
            ]));
        }
        Ok(())
    }

    /// Kill the child (if any) and drop the stream so the next command
    /// respawns a fresh mpv.
    fn reset(&mut self) {
        self.stream = None;
        self.current_path = None;
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = std::fs::remove_file(&self.sock_path);
    }

    /// Send a JSON command and read its response.
    /// mpv emits async event lines ({"event": ...}) between responses;
    /// they are skipped until the matching response (with request_id).
    fn cmd(&mut self, command: serde_json::Value) -> Result<serde_json::Value> {
        self.spawn()?;
        let line = serde_json::to_string(&serde_json::json!({"command": command}))?;
        let stream = self.stream.as_mut().unwrap();
        stream.get_mut().write_all(line.as_bytes())?;
        stream.get_mut().write_all(b"\n")?;
        stream.get_mut().flush()?;

        loop {
            let mut line_read = String::new();
            let n = match stream.read_line(&mut line_read) {
                Ok(n) => n,
                Err(e) => {
                    let kind = e.kind();
                    if kind == std::io::ErrorKind::TimedOut
                        || kind == std::io::ErrorKind::WouldBlock
                    {
                        anyhow::bail!("mpv did not answer in 2s");
                    }
                    return Err(e.into());
                }
            };
            if n == 0 {
                anyhow::bail!("mpv did not answer in 2s");
            }
            let trimmed = line_read.trim();
            if trimmed.is_empty() { continue; }
            let v: serde_json::Value = serde_json::from_str(trimmed)
                .with_context(|| format!("parsing mpv IPC line: {}", trimmed))?;
            // Skip event lines; keep until the command response.
            if v.get("request_id").is_some() {
                return Ok(v);
            }
        }
    }

    fn require_success(v: serde_json::Value) -> Result<serde_json::Value> {
        let error = v.get("error").and_then(|e| e.as_str()).unwrap_or("");
        if error == "success" {
            Ok(v.get("data").cloned().unwrap_or(serde_json::Value::Null))
        } else {
            anyhow::bail!("mpv error: {} ({})", error, v)
        }
    }

    /// Send a command. On any I/O error, timeout or EOF, drop the stream,
    /// kill and wait the child, then retry the command once (the retry's
    /// spawn starts a fresh mpv). If the retry also fails, the retry's error
    /// is returned.
    fn call(&mut self, args: Vec<serde_json::Value>) -> Result<serde_json::Value> {
        let command = serde_json::json!(args);
        let is_loadfile = args.first().and_then(|a| a.as_str()) == Some("loadfile");
        match self.cmd(command.clone()) {
            Ok(v) => Self::require_success(v),
            Err(_first_err) => {
                // First failure — reset, and retry only loadfile.
                self.reset();
                if !is_loadfile {
                    anyhow::bail!("mpv restarted");
                }
                let v = self.cmd(command)?;
                Self::require_success(v)
            }
        }
    }

    fn get_f64(&mut self, prop: &str) -> Result<f64> {
        let v = self.call(vec![
            serde_json::json!("get_property"),
            serde_json::json!(prop),
        ])?;
        if v.is_null() { return Ok(0.0); }
        if let Some(n) = v.as_f64() { return Ok(n); }
        if let Some(s) = v.as_str() {
            return s.parse::<f64>().with_context(|| format!("parsing mpv {} value: {:?}", prop, s));
        }
        Ok(0.0)
    }

    /// Load and play a URL instead of a file path (used for YouTube Music,
    /// where the item has a video id, not a file). mpv plays the URL directly.
    pub fn loadfile_url(&mut self, url: &str) -> Result<()> {
        self.call(vec![
            serde_json::json!("loadfile"),
            serde_json::json!(url),
        ])?;
        Ok(())
    }

    fn get_bool(&mut self, prop: &str) -> Result<bool> {
        let v = self.call(vec![
            serde_json::json!("get_property"),
            serde_json::json!(prop),
        ])?;
        Ok(v.as_bool().unwrap_or(false))
    }
}

impl Driver for MpvDriver {
    fn name(&self) -> &'static str { "local (mpv)" }

    fn load_and_play(&mut self, item: &crate::models::MediaItem) -> Result<()> {
        let path = item.file_path.clone()
            .context("local item has no file_path")?;
        if !path.exists() {
            anyhow::bail!("file missing: {}", path.display());
        }
        let p = path.to_string_lossy().into_owned();
        self.call(vec![
            serde_json::json!("loadfile"),
            serde_json::json!(p),
        ])?;
        self.current_path = Some(path);
        Ok(())
    }

    fn pause(&mut self) -> Result<()> {
        self.call(vec![
            serde_json::json!("set_property"),
            serde_json::json!("pause"),
            serde_json::json!(true),
        ])?;
        Ok(())
    }

    fn resume(&mut self) -> Result<()> {
        self.call(vec![
            serde_json::json!("set_property"),
            serde_json::json!("pause"),
            serde_json::json!(false),
        ])?;
        Ok(())
    }

    fn stop(&mut self) -> Result<()> {
        let _ = self.call(vec![serde_json::json!("stop")]);
        self.current_path = None;
        Ok(())
    }

    fn next(&mut self) -> Result<()> {
        let _ = self.call(vec![serde_json::json!("playlist-next")]);
        Ok(())
    }

    fn previous(&mut self) -> Result<()> {
        let _ = self.call(vec![serde_json::json!("playlist-prev")]);
        Ok(())
    }

    fn seek(&mut self, secs: f64) -> Result<()> {
        self.call(vec![
            serde_json::json!("seek"),
            serde_json::json!(secs),
            serde_json::json!("absolute"),
        ])?;
        Ok(())
    }

    fn duration(&mut self) -> Result<f64> { self.get_f64("duration") }

    fn position(&mut self) -> Result<f64> { self.get_f64("time-pos") }

    fn is_paused(&mut self) -> Result<bool> { self.get_bool("pause") }

    fn current_path(&self) -> Option<&std::path::PathBuf> { self.current_path.as_ref() }

    fn socket_path(&self) -> Option<std::path::PathBuf> { Some(self.sock_path.clone()) }

    fn generation(&self) -> u64 { self.generation }

    fn set_volume(&mut self, v: u8) -> Result<()> {
        self.call(vec![
            serde_json::json!("set_property"),
            serde_json::json!("volume"),
            serde_json::json!(v),
        ])?;
        Ok(())
    }

    fn set_mute(&mut self, m: bool) -> Result<()> {
        self.call(vec![
            serde_json::json!("set_property"),
            serde_json::json!("mute"),
            serde_json::json!(m),
        ])?;
        Ok(())
    }
}

impl Drop for MpvDriver {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        self.stream = None;
        let _ = std::fs::remove_file(&self.sock_path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argument_list_omits_raw_options_by_default() {
        let sock = std::path::PathBuf::from("/tmp/test.sock");
        let args = argument_list(&sock, None);
        assert!(args.contains(&"--no-video".to_string()));
        assert!(args.iter().any(|a| a.starts_with("--input-ipc-server=")));
        assert!(!args.iter().any(|a| a.starts_with("--ytdl-raw-options=")));
    }

    #[test]
    fn argument_list_appends_raw_options_when_set() {
        let sock = std::path::PathBuf::from("/tmp/test.sock");
        let args = argument_list(&sock, Some("cookies=/tmp/cookies.txt"));
        assert!(args.iter().any(|a| a == "--ytdl-raw-options=cookies=/tmp/cookies.txt"));
    }
}
