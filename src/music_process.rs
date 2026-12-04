//! Background Music.app process control — rung 3 of the control ladder.
//!
//! Everything that talks to the Music.app process (not its JXA helper) goes
//! through this trait so tests never launch or quit the real Music.app.
//! Live calls are one-shot `pgrep`/`kill`/`osascript`/`open`; the trait is
//! the seam. Methods take `&self` so the App can hold one shared instance
//! (`Arc<dyn MusicProcess + Send + Sync>`) and pass a clone to the restart
//! thread.

use std::io;

/// Background process control for Music.app.
pub trait MusicProcess: Send + Sync {
    /// Is Music.app running at all?
    fn running(&self) -> bool;
    /// Can Music.app answer queries right now?
    ///
    /// Implemented as a one-shot AppleScript query (`Music` exists and is
    /// answering) so the rung-3 wait can poll without touching the driver's
    /// JXA helper.
    fn responsive(&self) -> bool;
    /// Ask Music.app to quit gracefully. Does not wait — callers wait on
    /// `running()` afterwards.
    fn quit(&self) -> io::Result<()>;
    /// Send SIGTERM to the Music.app process.
    fn terminate(&self) -> io::Result<()>;
    /// Send SIGKILL to the Music.app process.
    fn kill(&self) -> io::Result<()>;
    /// Launch Music.app hidden and without taking focus
    /// (`open -g -j -a Music`). Does not wait for launch.
    fn launch_hidden(&self) -> io::Result<()>;
}

#[derive(Debug, Default)]
pub struct LiveMusicProcess;

fn music_pid() -> Option<u32> {
    let out = std::process::Command::new("pgrep")
        .arg("-x")
        .arg("Music")
        .output()
        .ok()?;
    if !out.status.success() { return None; }
    let pid: u32 = String::from_utf8_lossy(&out.stdout).trim().lines().next()?.trim().parse().ok()?;
    Some(pid)
}

impl MusicProcess for LiveMusicProcess {
    fn running(&self) -> bool {
        music_pid().is_some()
    }

    fn responsive(&self) -> bool {
        // One-shot query: if Music answers, it's responsive. Uses the same
        // one-shot path as apple_current_track_pid (no JXA helper involved).
        let out = std::process::Command::new("osascript")
            .arg("-l")
            .arg("JavaScript")
            .arg("-e")
            .arg("Application('Music').name()")
            .output();
        match out {
            Ok(o) => o.status.success() && !String::from_utf8_lossy(&o.stdout).trim().is_empty(),
            Err(_) => false,
        }
    }

    fn quit(&self) -> io::Result<()> {
        let status = std::process::Command::new("osascript")
            .arg("-e")
            .arg("tell application \"Music\" to quit")
            .status()?;
        if status.success() { Ok(()) } else {
            Err(io::Error::other("osascript quit failed"))
        }
    }

    fn terminate(&self) -> io::Result<()> {
        let pid = music_pid()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Music.app not running"))?;
        let status = std::process::Command::new("kill")
            .arg("-TERM")
            .arg(pid.to_string())
            .status()?;
        if status.success() { Ok(()) } else {
            Err(io::Error::other("kill -TERM failed"))
        }
    }

    fn kill(&self) -> io::Result<()> {
        let pid = music_pid()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Music.app not running"))?;
        let status = std::process::Command::new("kill")
            .arg("-KILL")
            .arg(pid.to_string())
            .status()?;
        if status.success() { Ok(()) } else {
            Err(io::Error::other("kill -KILL failed"))
        }
    }

    fn launch_hidden(&self) -> io::Result<()> {
        let status = std::process::Command::new("open")
            .args(["-g", "-j", "-a", "Music"])
            .status()?;
        if status.success() { Ok(()) } else {
            Err(io::Error::other("open -g -j -a Music failed"))
        }
    }
}
