use anyhow::{Context, Result};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use super::Driver;

/// Local driver: mpv headless via the IPC server (--input-ipc-server).
/// Commands are newline-delimited JSON lines.
pub struct MpvDriver {
    child: Option<Child>,
    sock_path: PathBuf,
    stream: Option<UnixStream>,
    current_path: Option<PathBuf>,
}

impl MpvDriver {
    pub fn new() -> MpvDriver {
        MpvDriver {
            child: None,
            sock_path: std::env::temp_dir().join(format!("aurora-{}.sock", std::process::id())),
            stream: None,
            current_path: None,
        }
    }

    /// Unix-socket path of the mpv IPC server (used by the event reader).
    pub fn socket_path(&self) -> std::path::PathBuf { self.sock_path.clone() }

    fn spawn(&mut self) -> Result<()> {
        if self.stream.is_some() { return Ok(()); }
        let _ = std::fs::remove_file(&self.sock_path);
        let sock_flag = format!("--input-ipc-server={}", self.sock_path.display());
        let child = Command::new("mpv")
            .args([
                "--no-video",
                "--force-window=no",
                "--idle=yes",
                "--really-quiet",
                "--no-terminal",
                &sock_flag,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("spawning mpv")?;
        self.child = Some(child);

        // Wait for the socket to appear (max ~5s).
        let start = Instant::now();
        loop {
            if self.sock_path.exists() { break; }
            if start.elapsed() > Duration::from_secs(5) {
                anyhow::bail!("mpv did not create its IPC socket in time");
            }
            std::thread::sleep(Duration::from_millis(50));
        }

        let stream = UnixStream::connect(&self.sock_path)
            .context("connecting to mpv IPC socket")?;
        self.stream = Some(stream);
        Ok(())
    }

    /// Send a JSON command and read its response.
    /// mpv emits async event lines ({"event": ...}) between responses;
    /// they are skipped until the matching response (with request_id).
    fn cmd(&mut self, command: serde_json::Value) -> Result<serde_json::Value> {
        self.spawn()?;
        let line = serde_json::to_string(&serde_json::json!({"command": command}))?;
        let stream = self.stream.as_mut().unwrap();
        stream.write_all(line.as_bytes())?;
        stream.write_all(b"\n")?;
        stream.flush()?;

        let mut buf = String::new();
        let mut byte: [u8; 1] = [0];
        loop {
            let n = stream.read(&mut byte)?;
            if n == 0 {
                anyhow::bail!("mpv closed the IPC connection");
            }
            if byte[0] == b'\n' {
                if !buf.is_empty() {
                    let v: serde_json::Value = serde_json::from_str(&buf)
                        .with_context(|| format!("parsing mpv IPC line: {}", buf))?;
                    // Skip event lines; keep until the command response.
                    if v.get("request_id").is_some() {
                        return Ok(v);
                    }
                }
                buf.clear();
                continue;
            }
            buf.push(byte[0] as char);
        }
    }

    fn call(&mut self, args: Vec<serde_json::Value>) -> Result<serde_json::Value> {
        let v = self.cmd(serde_json::json!(args))?;
        let error = v.get("error").and_then(|e| e.as_str()).unwrap_or("");
        if error == "success" {
            Ok(v.get("data").cloned().unwrap_or(serde_json::Value::Null))
        } else {
            anyhow::bail!("mpv error: {} ({})", error, v);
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
        // Sometimes it returns a string like "71.5"
        Ok(0.0)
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
}

impl Drop for MpvDriver {
    fn drop(&mut self) {
        let _ = self.call(vec![serde_json::json!("quit")]);
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        let _ = std::fs::remove_file(&self.sock_path);
    }
}
