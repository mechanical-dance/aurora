//! Player-core thread: owns both drivers, executes commands, emits events.
//! The UI never talks to a driver directly — it sends commands here and
//! drains events in the UI loop. This is step P1.1 of Phase 1
//! (docs/PHASE1.md).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;

use anyhow::Context;
use crate::driver::{apple::AppleDriver, local::MpvDriver, ytm::YtmDriver, Driver};
use crate::models::{MediaItem, SourceType};

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub enum Command {
    /// Per-request sequence: the UI only accepts the Loaded event for
    /// the newest pending load.
    LoadAndPlay(MediaItem, u64),
    Stop,
    Pause,
    Resume,
    Seek(f64),
    /// Ask for the current position/duration/state.
    Snapshot,
    /// Stop mpv/Music without tearing the drivers down (no Stop call).
    Detach,
    /// Attach to a track already playing in Music.app — no commands sent,
    /// just start the watcher. For local items: no-op.
    Attach(MediaItem),
    /// Mirror a queue window into Music.app's `aurora queue` playlist.
    /// The second field is a monotonic epoch from the UI; the UI only
    /// accepts the reply when it matches the newest epoch it sent.
    QueueSync(Vec<String>, u64),
    /// Start an item from Music.app's `aurora queue` playlist. `pids` is the
    /// forward window from the item to the end of the queue.
    LoadInQueue(MediaItem, Vec<String>, u64),
    /// Kill and respawn the persistent JXA helper (rung 1 of the loss
    /// ladder — the helper may be stuck; the re-mirror must not wait on it).
    Respawn,
    /// Resolve tracks in Music.app's library; the reply comes back on the
    /// one-shot channel (Ok = one persistent id per requested track,
    /// None = not in the library; Err = lookup failure).
    FindTracks(Vec<(String, String)>, Sender<Result<Vec<Option<String>>, String>>),
    /// Set output volume (0–100).
    SetVolume(u8),
    /// Mute/unmute output.
    SetMute(bool),
    Shutdown,
}

/// Hardware/system next/previous/pause key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MediaKey {
    Next,
    Prev,
    TogglePause,
}

#[derive(Clone, Debug)]
#[allow(clippy::large_enum_variant)]
pub enum Event {
    /// One-shot driver note (e.g. "YTM cookies rotated — session refreshed").
    Warning { message: String },
    /// Emitted after a successful LoadAndPlay.
    /// `mirror` carries the LoadInQueue path's expected window plus the
    /// mirror report (None for plain loads and for local items).
    /// `seq` is the per-load sequence the UI tagged this load with; any
    /// event whose seq is stale (not the newest pending load) is discarded.
    Loaded { seq: u64, item: MediaItem, position: f64, duration: f64, mirror: Option<(Vec<String>, crate::driver::QueueSyncReport)> },
    /// Emitted after Pause/Resume/Seek/Snapshot/Stop.
    Snapshot { position: f64, duration: f64, paused: bool, state: String },
    /// Emitted on a command failure. `context` names the failing command.
    Error { message: String, context: &'static str },
    /// Local-path stream: mpv reported a time-pos change.
    TimePos { position: f64 },
    /// Local-path stream: mpv reported a pause/resume change.
    PauseChanged { paused: bool },
    /// Local-path stream: mpv finished a track. `reason` is "eof", "stop",
    /// "quit", or "error".
    TrackEnd { reason: String, seq: u64 },
    /// Local-path stream: mpv reported a duration change.
    Duration { secs: f64 },
    /// Apple-path watch tick: position/duration/state from the persistent
    /// long-lived osascript watcher process.
    AppleState { position: f64, duration: f64, state: String, paused: bool, persistent_id: String },
    /// Synthesized from mpv keybinds (NEXT/PREV).
    MediaKey(MediaKey),
    /// The mirror sync completed. `actual` is what the playlist contains
    /// afterwards and `missing` the requested pids it could not hold —
    /// use these to verify, never the intent. `epoch` is the UI-side
    /// supersession token: if it is not the latest the UI has seen, the
    /// event is stale and must be discarded.
    QueueSyncOk { epoch: u64, pids: Vec<String>, actual: Vec<String>, missing: Vec<String> },
    /// The mirror sync failed.
    QueueSyncFailed { epoch: u64, pids: Vec<String>, message: String },
}

pub struct PlayerHandle {
    pub tx: Sender<Command>,
    pub rx: Receiver<Event>,
    /// The OS thread running the player loop — kept so the main thread can
    /// poll `is_finished()` instead of sleeping a fixed interval.
    pub thread: Option<std::thread::JoinHandle<()>>,
}

/// Spawn the player thread. The handle is cheap to clone by reference;
/// `send` is the only operation the UI performs (plus `try_recv`).
pub fn spawn(ytm_auth: Option<String>, ytm_source: Option<crate::driver::ytm::AuthSource>) -> PlayerHandle {
    let (cmd_tx, cmd_rx) = channel::<Command>();
    let (evt_tx, evt_rx) = channel::<Event>();
    let handle = std::thread::Builder::new()
        .name("aurora-player".to_string())
        .spawn(move || run_player(cmd_rx, evt_tx, ytm_auth, ytm_source))
        .expect("spawn player thread");
    PlayerHandle { tx: cmd_tx, rx: evt_rx, thread: Some(handle) }
}

/// Spawn a reader thread for a local track's mpv IPC stream on a SECOND
/// Unix-socket connection. The main command stream stays on its own
/// connection; this reader classifies raw event lines into Event variants.
/// Returns the stop flag (set it to end the reader) and its handle.
pub(crate) fn spawn_reader(sock_path: PathBuf, tx: Sender<Event>, seq: u64) -> (Arc<AtomicBool>, JoinHandle<()>) {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let handle = std::thread::spawn(move || {
        let Ok(stream) = std::os::unix::net::UnixStream::connect(&sock_path) else {
        let _ = tx.send(Event::Error { message: "mpv exited".to_string(), context: "mpv reader" });
        return;
    };
        // Ask this connection for the properties it wants tracked. mpv sends
        // property-change events only to the connection that subscribed.
        if let Ok(mut writer) = stream.try_clone() {
            use std::io::Write;
            for cmd in [
                r#"{"command":["observe_property",1,"time-pos"]}"#,
                r#"{"command":["observe_property",2,"pause"]}"#,
                r#"{"command":["observe_property",3,"duration"]}"#,
            ] {
                let _ = writer.write_all(cmd.as_bytes());
                let _ = writer.write_all(b"\n");
                let _ = writer.flush();
            }
        }
        let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(250)));
        let mut buf = String::new();
        let mut tmp = [0u8; 4096];
        let mut stream = stream;
        loop {
            if flag.load(Ordering::Acquire) { return; }
            match std::io::Read::read(&mut stream, &mut tmp) {
                Ok(0) => {
                    if !flag.load(Ordering::Acquire) {
                        let _ = tx.send(Event::Error { message: "mpv exited".to_string(), context: "mpv reader" });
                    }
                    return;
                }
                Ok(n) => {
                    buf.push_str(&String::from_utf8_lossy(&tmp[..n]));
                    while let Some(pos) = buf.find('\n') {
                        let line: String = buf.drain(..pos + 1).collect();
                        handle_event(&tx, line.trim(), seq);
                    }
                }
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        || e.kind() == std::io::ErrorKind::TimedOut =>
                {
                    continue
                }
                Err(_) => {
                    if !flag.load(Ordering::Acquire) {
                        let _ = tx.send(Event::Error { message: "mpv exited".to_string(), context: "mpv reader" });
                    }
                    return;
                }
            }
        }
    });
    (stop, handle)
}

fn handle_event(tx: &Sender<Event>, line: &str, seq: u64) {
    if line.is_empty() { return; }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { return };
    // Reply lines to the observe_property commands carry no event field.
    let Some(ev) = v.get("event").and_then(|e| e.as_str()) else { return };
    match ev {
        "property-change" => {
            let Some(name) = v.get("name").and_then(|n| n.as_str()) else { return };
            match name {
                "time-pos" => {
                    // data is null between tracks — skip it
                    if let Some(p) = v.get("data").and_then(|d| d.as_f64()) {
                        let _ = tx.send(Event::TimePos { position: p });
                    }
                }
                "pause" => {
                    if let Some(p) = v.get("data").and_then(|d| d.as_bool()) {
                        let _ = tx.send(Event::PauseChanged { paused: p });
                    }
                }
                "duration" => {
                    if let Some(d) = v.get("data").and_then(|d| d.as_f64()) {
                        let _ = tx.send(Event::Duration { secs: d });
                    }
                }
                _ => {}
            }
        }
        "end-file" => {
            let reason = v.get("reason").and_then(|r| r.as_str()).unwrap_or("").to_string();
            let _ = tx.send(Event::TrackEnd { reason, seq });
        }
        "client-message" => {
            let args = v.get("args").and_then(|a| a.as_array());
            if let Some(args) = args {
                if args.len() == 2 && args[0].as_str() == Some("aurora") {
                    match args[1].as_str() {
                        Some("next") => { let _ = tx.send(Event::MediaKey(MediaKey::Next)); }
                        Some("prev") => { let _ = tx.send(Event::MediaKey(MediaKey::Prev)); }
                        _ => {}
                    }
                }
            }
        }
        _ => {}
    }
}

/// Spawn the persistent Apple watcher process: one `osascript -` process running
/// an infinite `repeat { delay 1 } log(pos|||dur|||state|||persistentID)`
/// AppleScript loop. One line per tick is emitted on stderr; the reader thread parses
/// it and sends `Event::AppleState`. Returns the child handle, the stop flag, and the
/// reader thread. Commands run through a separate persistent JXA process — see
/// `AppleDriver::spawn_persistent`.
pub(crate) fn spawn_apple_watcher(
    tx: Sender<Event>,
) -> anyhow::Result<(Arc<AtomicBool>, std::process::Child, JoinHandle<()>)> {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let script = r#"
repeat
  delay 1
  if application "Music" is running then
    tell application "Music"
      try
        set p to player position
        set d to duration of current track
        set s to player state
        set pid to persistent ID of current track
        log (p as text) & "|||" & (d as text) & "|||" & (s as text) & "|||" & (pid as text)
      on error
        log "0|||0|||unknown|||"
      end try
    end tell
  else
    log "0|||0|||notrunning|||"
  end if
end repeat
"#;
    let mut child = std::process::Command::new("osascript")
        .arg("-")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .context("spawn apple watcher")?;
    if let Some(mut stdin) = child.stdin.take() {
        use std::io::Write;
        let _ = stdin.write_all(script.as_bytes());
        let _ = stdin.flush();
        drop(stdin);
    }
    // NOTE: inside a `tell application` block, `log` emits to stderr (verified
    // 2026-11-27). Read stderr, not stdout.
    let stderr = child.stderr.take().context("watcher stderr")?;
    let handle = std::thread::spawn(move || {
        use std::io::{BufRead, BufReader};
        let mut reader = BufReader::new(stderr);
        let mut line = String::new();
        loop {
            if flag.load(Ordering::Acquire) { return; }
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) => {
                    // A clean exit means the watcher process is gone — surface
                    // it as an error, same as a read failure, so the UI clears
                    // its belief instead of ticking a dead track.
                    if !flag.load(Ordering::Acquire) {
                        let _ = tx.send(Event::Error { message: "apple watcher exited".to_string(), context: "apple watcher" });
                    }
                    return;
                }
                Ok(_) => {
                    if let Some((pos, dur, state, pid)) = parse_apple_tick(line.trim()) {
                        let paused = state == "paused" || state == "stopped" || state == "unknown";
                        let _ = tx.send(Event::AppleState { position: pos, duration: dur, state, paused, persistent_id: pid });
                    }
                }
                Err(_) => {
                    if !flag.load(Ordering::Acquire) {
                        let _ = tx.send(Event::Error { message: "apple watcher exited".to_string(), context: "apple watcher" });
                    }
                    return;
                }
            }
        }
    });
    Ok((stop, child, handle))
}

fn parse_apple_tick(line: &str) -> Option<(f64, f64, String, String)> {
    let parts: Vec<&str> = line.split("|||").collect();
    if parts.len() < 4 { return None; }
    if parts[0] == "missing value" { // defensive
        return None;
    }
    let pos: f64 = parts[0].trim().parse().unwrap_or(0.0);
    let dur: f64 = parts[1].trim().parse().unwrap_or(0.0);
    let state = parts[2].trim().to_string();
    let pid = parts[3].trim().to_string();
    Some((pos, dur, state, pid))
}

fn stop_source<A: Driver>(
    source: &SourceType,
    mpv: &mut MpvDriver,
    apple: &mut A,
    ytm: &mut dyn Driver,
) -> anyhow::Result<()> {
    match source {
        SourceType::Local => mpv.stop(),
        SourceType::AppleMusic => apple.stop(),
        SourceType::YouTubeMusic => ytm.stop(),
    }
}

fn query_state<A: Driver>(
    source: &SourceType,
    mpv: &mut MpvDriver,
    apple: &mut A,
    ytm: &mut dyn Driver,
) -> (f64, f64, bool, String) {
    match source {
        SourceType::Local => {
            let p = mpv.position().unwrap_or(0.0);
            let d = mpv.duration().unwrap_or(0.0);
            let paused = mpv.is_paused().unwrap_or(false);
            let state = if paused { "paused".to_string() } else { "playing".to_string() };
            (p, d, paused, state)
        }
        SourceType::YouTubeMusic => {
            let p = ytm.position().unwrap_or(0.0);
            let d = ytm.duration().unwrap_or(0.0);
            let paused = ytm.is_paused().unwrap_or(false);
            let state = if paused { "paused".to_string() } else { "playing".to_string() };
            (p, d, paused, state)
        }
        SourceType::AppleMusic => {
            let p = apple.position().unwrap_or(0.0);
            let d = apple.duration().unwrap_or(0.0);
            let paused = apple.is_paused().unwrap_or(false);
            let state = apple.player_state().unwrap_or_else(|_| if paused { "paused".into() } else { "playing".into() });
            (p, d, paused, state)
        }
    }
}

type SpawnWatcher = fn(Sender<Event>) -> anyhow::Result<(Arc<AtomicBool>, std::process::Child, JoinHandle<()>)>;

fn run_player(rx: Receiver<Command>, tx: Sender<Event>, ytm_auth: Option<String>, ytm_source: Option<crate::driver::ytm::AuthSource>) {
    run_player_with(rx, tx, MpvDriver::new(), AppleDriver::new(), Box::new(YtmDriver::with_auth_and_source(ytm_auth, ytm_source.unwrap_or(crate::driver::ytm::AuthSource::None))), spawn_apple_watcher)
}

struct PlayerCtx<'a, A: Driver> {
    mpv: MpvDriver,
    apple: A,
    ytm: Box<dyn Driver>,
    current_source: Option<SourceType>,
    reader_stop: Option<Arc<AtomicBool>>,
    reader_handle: Option<JoinHandle<()>>,
    watcher_stop: Option<Arc<AtomicBool>>,
    watcher_child: Option<std::process::Child>,
    watcher_handle: Option<JoinHandle<()>>,
    // mpv generation at the start of the loop; when it increases, the
    // driver respawned mpv and the event reader must reconnect. Same
    // pattern for the YouTube Music mpv instance.
    last_gen: u64,
    last_ytm_gen: u64,
    /// Seq of the load in flight (most recent LoadAndPlay/LoadInQueue).
    current_seq: u64,
    watcher_spawn: SpawnWatcher,
    tx: &'a Sender<Event>,
}

impl<'a, A: Driver> PlayerCtx<'a, A> {
    fn kill_reader(&mut self) {
        if let Some(f) = self.reader_stop.take() { f.store(true, Ordering::Release); }
        // Wait for the old reader to actually exit before the new load
        // starts — otherwise the old reader (still polling the shared
        // socket) forwards the new track's events tagged with the stale
        // seq, and an old event can be consumed on the new load's
        // critical path. Bounded: the reader exits in ~250ms.
        if let Some(h) = self.reader_handle.take() {
            let _ = h.join();
        }
    }

    fn kill_watcher(&mut self) {
        if let Some(f) = self.watcher_stop.take() { f.store(true, Ordering::Release); }
        if let Some(mut c) = self.watcher_child.take() { let _ = c.kill(); let _ = c.wait(); }
        let _ = self.watcher_handle.take();
    }

    fn respawn_reader_if_needed(&mut self, source: &SourceType) {
        let (sock, changed) = match source {
            SourceType::Local => (Some(self.mpv.socket_path()), self.last_gen != self.mpv.generation()),
            SourceType::YouTubeMusic => (self.ytm.socket_path(), self.last_ytm_gen != self.ytm.generation()),
            _ => return,
        };
        if !changed { return; }
        let Some(sock) = sock else { return };
        if *source == SourceType::Local { self.last_gen = self.mpv.generation(); }
        else { self.last_ytm_gen = self.ytm.generation(); }
        self.kill_reader();
        let (stop, handle) = spawn_reader(sock, self.tx.clone(), self.current_seq);
        self.reader_stop = Some(stop);
        self.reader_handle = Some(handle);
    }

    // Returns false on Shutdown (caller breaks the loop).
    fn execute(&mut self, cmd: Command) -> bool {
        match cmd {
            Command::Shutdown => {
                self.kill_reader();
                self.kill_watcher();
                return false;
            }
            Command::LoadAndPlay(item, seq) => {
                self.kill_reader();
                self.kill_watcher();
                if let Some(s) = self.current_source.clone() {
                    if let Err(e) = stop_source(&s, &mut self.mpv, &mut self.apple, self.ytm.as_mut()) {
                        let _ = self.tx.send(Event::Error { message: e.to_string(), context: "stop previous" });
                    }
                }
                self.current_source = Some(item.source_type.clone());
                let result = match item.source_type {
                    SourceType::Local => self.mpv.load_and_play(&item),
                    SourceType::AppleMusic => self.apple.load_and_play(&item),
                    SourceType::YouTubeMusic => self.ytm.load_and_play(&item),
                };
                match result {
                    Ok(()) => {
                        self.current_seq = seq;
                        if matches!(item.source_type, SourceType::Local | SourceType::YouTubeMusic) {
                            // Both mpv-backed sources flow the same time-pos /
                            // pause / duration / end-file events; the reader
                            // keeps the clock honest and lets the queue advance.
                            let sock = match item.source_type {
                                SourceType::Local => Some(self.mpv.socket_path()),
                                SourceType::YouTubeMusic => self.ytm.socket_path(),
                                _ => None,
                            };
                            if let Some(sock) = sock {
                                let (stop, handle) = spawn_reader(sock, self.tx.clone(), seq);
                                self.reader_stop = Some(stop);
                                self.reader_handle = Some(handle);
                                if item.source_type == SourceType::Local {
                                    self.last_gen = self.mpv.generation();
                                } else {
                                    self.last_ytm_gen = self.ytm.generation();
                                }
                            }
                        } else if item.source_type == SourceType::AppleMusic {
                            let (stop, child, handle) = match (self.watcher_spawn)(self.tx.clone()) {
                                Ok(out) => out,
                                Err(e) => {
                                    let _ = self.tx.send(Event::Error {
                                        message: format!("apple watcher: {}", e),
                                        context: "apple watcher",
                                    });
                                    return true;
                                }
                            };
                            self.watcher_stop = Some(stop);
                            self.watcher_child = Some(child);
                            self.watcher_handle = Some(handle);
                        }
                        let (position, duration) = match item.source_type {
                            SourceType::Local => {
                                let p = self.mpv.position().unwrap_or(0.0);
                                let d = self.mpv.duration().unwrap_or(0.0);
                                (p, d)
                            }
                            SourceType::YouTubeMusic => {
                                let p = self.ytm.position().unwrap_or(0.0);
                                let d = self.ytm.duration().unwrap_or(0.0);
                                (p, d)
                            }
                            // Deferred confirmation is the UI's job — do not
                            // trust the immediate state (see play_item).
                            SourceType::AppleMusic => (0.0, item.duration_secs as f64),
                        };
                        let note = match item.source_type {
                            SourceType::YouTubeMusic => self.ytm.take_note(),
                            _ => None,
                        };
                        if let Some(message) = note {
                            let _ = self.tx.send(Event::Warning { message });
                        }
                        let _ = self.tx.send(Event::Loaded { seq, item, position, duration, mirror: None });
                    }
                    Err(e) => {
                        let _ = self.tx.send(Event::Error { message: e.to_string(), context: "load_and_play" });
                    }
                }
            }
            Command::Stop => {
                self.kill_reader();
                self.kill_watcher();
                self.current_seq = 0;
                let was_local = self.current_source.as_ref() == Some(&SourceType::Local);
                if let Some(s) = self.current_source.clone() {
                    if let Err(e) = stop_source(&s, &mut self.mpv, &mut self.apple, self.ytm.as_mut()) {
                        let _ = self.tx.send(Event::Error { message: e.to_string(), context: "stop" });
                    }
                }
                self.current_source = None;
                let _ = self.tx.send(Event::Snapshot { position: 0.0, duration: 0.0, paused: true, state: "stopped".to_string() });
                if was_local { self.respawn_reader_if_needed(&SourceType::Local); }
            }
            Command::Pause => {
                if let Some(s) = self.current_source.clone() {
                    let r = match s { SourceType::Local => self.mpv.pause(), SourceType::AppleMusic => self.apple.pause(), SourceType::YouTubeMusic => self.ytm.pause() };
                    apple_pause_or_report(&s, r, &mut self.mpv, &mut self.apple, self.ytm.as_mut(), self.tx);
                    self.respawn_reader_if_needed(&s);
                }
            }
            Command::Resume => {
                if let Some(s) = self.current_source.clone() {
                    let r = match s { SourceType::Local => self.mpv.resume(), SourceType::AppleMusic => self.apple.resume(), SourceType::YouTubeMusic => self.ytm.resume() };
                    apple_pause_or_report(&s, r, &mut self.mpv, &mut self.apple, self.ytm.as_mut(), self.tx);
                    self.respawn_reader_if_needed(&s);
                }
            }
            Command::Seek(secs) => {
                if let Some(s) = self.current_source.clone() {
                    let r = match s { SourceType::Local => self.mpv.seek(secs), SourceType::AppleMusic => self.apple.seek(secs), SourceType::YouTubeMusic => self.ytm.seek(secs) };
                    apple_pause_or_report(&s, r, &mut self.mpv, &mut self.apple, self.ytm.as_mut(), self.tx);
                    self.respawn_reader_if_needed(&s);
                }
            }
            Command::Respawn => {
                self.apple.respawn();
            }
            Command::QueueSync(pids, epoch) => {
                let _jxa_guard = crate::art::JXA_LOCK.lock().unwrap();
                match self.apple.queue_sync(&pids) {
                    Ok(report) => {
                        let _ = self.tx.send(Event::QueueSyncOk { epoch, pids: pids.clone(), actual: report.actual, missing: report.missing });
                    }
                    Err(e) => {
                        let _ = self.tx.send(Event::QueueSyncFailed { epoch, pids: pids.clone(), message: e.to_string() });
                    }
                }
            }
            Command::LoadInQueue(item, pids, seq) => {
                self.kill_reader();
                self.kill_watcher();
                if let Some(s) = self.current_source.clone() {
                    if let Err(e) = stop_source(&s, &mut self.mpv, &mut self.apple, self.ytm.as_mut()) {
                        let _ = self.tx.send(Event::Error { message: e.to_string(), context: "stop previous" });
                    }
                }
                self.current_source = Some(item.source_type.clone());
                // LoadInQueue mirrors an Apple window before playing — it is
                // Apple-only. Other sources load directly (no mirror).
                let result = match item.source_type {
                    SourceType::Local | SourceType::YouTubeMusic => {
                        let r = if item.source_type == SourceType::Local { self.mpv.load_and_play(&item) } else { self.ytm.load_and_play(&item) };
                        r.map(|_| None)
                    }
                    SourceType::AppleMusic => {
                        let _jxa_guard = crate::art::JXA_LOCK.lock().unwrap();
                        self.apple.load_in_queue(&item, &pids)
                    }
                };
                match result {
                    Ok(report) => {
                        if item.source_type == SourceType::AppleMusic {
                            let (stop, child, handle) = match (self.watcher_spawn)(self.tx.clone()) {
                                Ok(out) => out,
                                Err(e) => {
                                    let _ = self.tx.send(Event::Error {
                                        message: format!("apple watcher: {}", e),
                                        context: "apple watcher",
                                    });
                                    return true;
                                }
                            };
                            self.watcher_stop = Some(stop);
                            self.watcher_child = Some(child);
                            self.watcher_handle = Some(handle);
                        }
                        // Deferred confirmation is the UI's job — do not
                        // trust the immediate state (see play_item).
                        let duration = item.duration_secs as f64;
                        self.current_seq = seq;
                        if item.source_type == SourceType::YouTubeMusic {
                            if let Some(message) = self.ytm.take_note() {
                                let _ = self.tx.send(Event::Warning { message });
                            }
                        }
                        let mirror = report.map(|r| (pids.clone(), r));
                        let _ = self.tx.send(Event::Loaded { seq, item, position: 0.0, duration, mirror });
                    }
                    Err(e) => {
                        let _ = self.tx.send(Event::Error { message: e.to_string(), context: "load_and_play" });
                    }
                }
            }
            Command::Attach(item) => {
                if item.source_type == SourceType::AppleMusic {
                    self.kill_reader();
                    self.kill_watcher();
                    self.current_source = Some(SourceType::AppleMusic);
                    let (stop, child, handle) = match (self.watcher_spawn)(self.tx.clone()) {
                        Ok(out) => out,
                        Err(e) => {
                            let _ = self.tx.send(Event::Error { message: format!("apple watcher: {}", e), context: "apple watcher" });
                            return true;
                        }
                    };
                    self.watcher_stop = Some(stop);
                    self.watcher_child = Some(child);
                    self.watcher_handle = Some(handle);
                }
                // Local Attach: no-op per spec.
            }
            Command::FindTracks(tracks, reply_tx) => {
                let result = self.apple.find_tracks(&tracks).map_err(|e| e.to_string());
                let _ = reply_tx.send(result);
            }
            Command::SetVolume(v) => {
                if let Some(s) = self.current_source.clone() {
                    let r = match s { SourceType::Local => self.mpv.set_volume(v), SourceType::AppleMusic => self.apple.set_volume(v), SourceType::YouTubeMusic => self.ytm.set_volume(v) };
                    if let Err(e) = r { let _ = self.tx.send(Event::Error { message: e.to_string(), context: "set_volume" }); }
                }
            }
            Command::SetMute(m) => {
                if let Some(s) = self.current_source.clone() {
                    let r = match s { SourceType::Local => self.mpv.set_mute(m), SourceType::AppleMusic => self.apple.set_mute(m), SourceType::YouTubeMusic => self.ytm.set_mute(m) };
                    if let Err(e) = r { let _ = self.tx.send(Event::Error { message: e.to_string(), context: "set_mute" }); }
                }
            }
            Command::Detach => {
                self.kill_reader();
                self.kill_watcher();
                self.current_source = None;
            }
            Command::Snapshot => {
                if let Some(s) = self.current_source.clone() {
                    if s == SourceType::Local || s == SourceType::YouTubeMusic {
                        let (p, d, paused, state) = query_state(&s, &mut self.mpv, &mut self.apple, self.ytm.as_mut());
                        let _ = self.tx.send(Event::Snapshot { position: p, duration: d, paused, state });
                    }
                    // Apple: the watcher reports state every second — no
                    // extra query needed.
                    self.respawn_reader_if_needed(&s);
                }
            }
        }
        true
    }
}

fn run_player_with<A: Driver>(rx: Receiver<Command>, tx: Sender<Event>, mpv: MpvDriver, apple: A, ytm: Box<dyn Driver>, watcher_spawn: SpawnWatcher) {
    let mut ctx = PlayerCtx {
        last_gen: mpv.generation(),
        last_ytm_gen: 0,
        mpv,
        apple,
        ytm,
        watcher_spawn,
        tx: &tx,
        current_source: None,
        current_seq: 0,
        reader_stop: None,
        reader_handle: None,
        watcher_stop: None,
        watcher_child: None,
        watcher_handle: None,
    };
    'outer: while let Ok(cmd) = rx.recv() {
        let mut to_run = vec![cmd];
        // Skip-chain guard: QueueSync and Seek are deferrable — keep only
        // the newest of each and run anything behind them (loads, pauses)
        // first.
        if matches!(to_run[0], Command::QueueSync(_, _) | Command::Seek(_)) {
            while let Ok(c) = rx.try_recv() { to_run.push(c); }
            let mut newest_sync: Option<(Vec<String>, u64)> = None;
            let mut newest_seek: Option<f64> = None;
            let mut others: Vec<Command> = Vec::new();
            let mut saw_load = false;
            for c in to_run.drain(..) {
                match c {
                    Command::QueueSync(pids, epoch) => newest_sync = Some((pids, epoch)),
                    Command::Seek(secs) => newest_seek = Some(secs),
                    Command::LoadAndPlay(..) | Command::LoadInQueue(..) => {
                        saw_load = true;
                        others.push(c);
                    }
                    other => others.push(other),
                }
            }
            if saw_load {
                // A load re-mirrors the current window itself and re-loads
                // the track. Pending syncs and seeks in the same batch are
                // stale — never let them overwrite the load.
                to_run = others;
            } else {
                if let Some((pids, epoch)) = newest_sync { others.push(Command::QueueSync(pids, epoch)); }
                if let Some(secs) = newest_seek { others.push(Command::Seek(secs)); }
                to_run = others;
            }
        }
        for cmd in to_run {
            if !ctx.execute(cmd) { break 'outer; }
        }
    }
    drop(ctx);
}

fn apple_pause_or_report<A: Driver>(
    source: &SourceType,
    r: anyhow::Result<()>,
    mpv: &mut MpvDriver,
    apple: &mut A,
    ytm: &mut dyn Driver,
    tx: &Sender<Event>,
) {
    match source {
        SourceType::AppleMusic => match r {
            Ok(()) => {}
            Err(e) => {
                let _ = tx.send(Event::Error { message: e.to_string(), context: "command" });
            }
        },
        SourceType::Local => report_and_snapshot(r, source, mpv, apple, ytm, tx),
        SourceType::YouTubeMusic => report_and_snapshot(r, source, mpv, apple, ytm, tx),
    }
}

fn report_and_snapshot<A: Driver>(
    r: anyhow::Result<()>,
    source: &SourceType,
    mpv: &mut MpvDriver,
    apple: &mut A,
    ytm: &mut dyn Driver,
    tx: &Sender<Event>,
) {
    match r {
        Ok(()) => {
            let (p, d, paused, state) = query_state(source, mpv, apple, ytm);
            let _ = tx.send(Event::Snapshot { position: p, duration: d, paused, state });
        }
        Err(e) => {
            let _ = tx.send(Event::Error { message: e.to_string(), context: "command" });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_apple_tick_valid() {
        let (pos, dur, state, pid) = parse_apple_tick("12.3|||180.5|||playing|||5818CD3F0E2640D4").unwrap();
        assert!((pos - 12.3).abs() < 0.1);
        assert!((dur - 180.5).abs() < 0.1);
        assert_eq!(state, "playing");
        assert_eq!(pid, "5818CD3F0E2640D4");
    }

    #[test]
    fn parse_apple_tick_fallback_is_unknown_paused() {
        let (pos, dur, state, pid) = parse_apple_tick("0|||0|||unknown|||").unwrap();
        assert_eq!(pos, 0.0);
        assert_eq!(dur, 0.0);
        assert_eq!(state, "unknown");
        assert_eq!(pid, "");
    }

    #[test]
    fn parse_apple_tick_missing_value_rejected() {
        assert!(parse_apple_tick("missing value|||0|||unknown|||").is_none());
    }

    #[test]
    fn parse_apple_tick_garbage_rejected() {
        assert!(parse_apple_tick("garbage").is_none());
        assert!(parse_apple_tick("").is_none());
        assert!(parse_apple_tick("0|||0").is_none());
        assert!(parse_apple_tick("1|||2|||playing").is_none());
    }

    #[test]
    fn event_apple_state_variant_exists() {
        let _ = Event::AppleState { position: 1.0, duration: 10.0, state: "playing".to_string(), paused: false, persistent_id: "5818CD3F0E2640D4".to_string() };
    }
}

#[cfg(test)]
mod watcher_smoke_tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    #[test]
    #[ignore = "launches Music.app; run with --ignored"]
    fn watcher_process_streams_lines() {
        // Spawn the real watcher process and require at least one parsed line
        // within a bound. osascript must be available on macOS; the fallback
        // branch emits "0|||0|||unknown|||" when Music.app has nothing loaded.
        let (tx, rx) = mpsc::channel();
        let (stop, mut child, _handle) = spawn_apple_watcher(tx).expect("spawn apple watcher");
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut got_line = false;
        while Instant::now() < deadline {
            match rx.recv_timeout(Duration::from_millis(250)) {
                Ok(Event::AppleState { state, position, .. }) => {
                    assert!(!state.is_empty());
                    assert!(position >= 0.0);
                    got_line = true;
                    break;
                }
                Ok(_) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        stop.store(true, Ordering::Release);
        let _ = child.kill();
        assert!(got_line, "watcher streamed no AppleState within 8s");
    }
}

#[cfg(test)]
mod apple_command_tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicUsize;
    use std::sync::mpsc;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    struct FakeAppleDriver {
        pauses: Arc<AtomicUsize>,
    }

    impl Driver for FakeAppleDriver {
        fn name(&self) -> &'static str { "fake-apple" }
        fn load_and_play(&mut self, _item: &MediaItem) -> anyhow::Result<()> { Ok(()) }
        fn pause(&mut self) -> anyhow::Result<()> { self.pauses.fetch_add(1, Ordering::Relaxed); Ok(()) }
        fn resume(&mut self) -> anyhow::Result<()> { Ok(()) }
        fn stop(&mut self) -> anyhow::Result<()> { Ok(()) }
        fn next(&mut self) -> anyhow::Result<()> { Ok(()) }
        fn previous(&mut self) -> anyhow::Result<()> { Ok(()) }
        fn seek(&mut self, _secs: f64) -> anyhow::Result<()> { Ok(()) }
        fn duration(&mut self) -> anyhow::Result<f64> { Ok(0.0) }
        fn position(&mut self) -> anyhow::Result<f64> { Ok(0.0) }
        fn is_paused(&mut self) -> anyhow::Result<bool> { Ok(true) }
        fn current_path(&self) -> Option<&std::path::PathBuf> { None }
        fn set_volume(&mut self, _v: u8) -> anyhow::Result<()> { Ok(()) }
        fn set_mute(&mut self, _m: bool) -> anyhow::Result<()> { Ok(()) }
    }

    fn stub_watcher(
        _tx: Sender<Event>,
    ) -> anyhow::Result<(Arc<AtomicBool>, std::process::Child, JoinHandle<()>)> {
        let child = std::process::Command::new("sleep").arg("30").spawn().context("spawn stub child")?;
        let handle = std::thread::spawn(|| {});
        Ok((Arc::new(AtomicBool::new(false)), child, handle))
    }

    struct FakeYtmDriver {
        loads: Arc<AtomicUsize>,
        sock: Option<std::path::PathBuf>,
    }

    impl Driver for FakeYtmDriver {
        fn name(&self) -> &'static str { "fake-ytm" }
        fn load_and_play(&mut self, _item: &MediaItem) -> anyhow::Result<()> {
            self.loads.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }
        fn pause(&mut self) -> anyhow::Result<()> { Ok(()) }
        fn resume(&mut self) -> anyhow::Result<()> { Ok(()) }
        fn stop(&mut self) -> anyhow::Result<()> { Ok(()) }
        fn next(&mut self) -> anyhow::Result<()> { Ok(()) }
        fn previous(&mut self) -> anyhow::Result<()> { Ok(()) }
        fn seek(&mut self, _secs: f64) -> anyhow::Result<()> { Ok(()) }
        fn duration(&mut self) -> anyhow::Result<f64> { Ok(0.0) }
        fn position(&mut self) -> anyhow::Result<f64> { Ok(0.0) }
        fn is_paused(&mut self) -> anyhow::Result<bool> { Ok(true) }
        fn current_path(&self) -> Option<&std::path::PathBuf> { None }
        fn socket_path(&self) -> Option<std::path::PathBuf> { self.sock.clone() }
        fn generation(&self) -> u64 { 7 }
        fn set_volume(&mut self, _v: u8) -> anyhow::Result<()> { Ok(()) }
        fn set_mute(&mut self, _m: bool) -> anyhow::Result<()> { Ok(()) }
    }

    struct GatedApple {
        calls: Arc<Mutex<Vec<String>>>,
        gate: Option<(std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>)>,
        n_loads: usize,
        sync_sleep: Duration,
    }

    impl Driver for GatedApple {
        fn name(&self) -> &'static str { "fake-apple-gated" }
        fn load_and_play(&mut self, _item: &MediaItem) -> anyhow::Result<()> {
            self.calls.lock().unwrap().push("load".to_string());
            if self.n_loads == 0 {
                self.n_loads += 1;
                let (started, release) = self.gate.take().expect("gate set at construction");
                let _ = started.send(());
                let _ = release.recv(); // block the player thread until the test releases
            }
            Ok(())
        }
        fn pause(&mut self) -> anyhow::Result<()> { Ok(()) }
        fn resume(&mut self) -> anyhow::Result<()> { Ok(()) }
        fn stop(&mut self) -> anyhow::Result<()> { Ok(()) }
        fn next(&mut self) -> anyhow::Result<()> { Ok(()) }
        fn previous(&mut self) -> anyhow::Result<()> { Ok(()) }
        fn seek(&mut self, _secs: f64) -> anyhow::Result<()> { Ok(()) }
        fn duration(&mut self) -> anyhow::Result<f64> { Ok(0.0) }
        fn position(&mut self) -> anyhow::Result<f64> { Ok(0.0) }
        fn is_paused(&mut self) -> anyhow::Result<bool> { Ok(true) }
        fn current_path(&self) -> Option<&std::path::PathBuf> { None }
        fn set_volume(&mut self, _v: u8) -> anyhow::Result<()> { Ok(()) }
        fn set_mute(&mut self, _m: bool) -> anyhow::Result<()> { Ok(()) }
        fn queue_sync(&mut self, pids: &[String]) -> anyhow::Result<crate::driver::QueueSyncReport> {
            self.calls.lock().unwrap().push(format!("sync:{:?}", pids));
            if self.sync_sleep > Duration::from_secs(0) { std::thread::sleep(self.sync_sleep); }
            Ok(crate::driver::QueueSyncReport { actual: pids.to_vec(), missing: Vec::new() })
        }
    }

    #[test]
    fn skip_chain_of_five_each_loads_land_after_the_previous_confirm() {
        let calls: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let fake = GatedApple {
            calls: calls.clone(),
            gate: None,
            n_loads: 2,
            sync_sleep: Duration::from_secs(2),
        };
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (evt_tx, evt_rx) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            run_player_with(cmd_rx, evt_tx, MpvDriver::new(), fake, Box::new(YtmDriver::new()), stub_watcher);
        });
        for i in 0..5 {
            let item = MediaItem::new(format!("T{i}"), "A".into(), "AL".into(), 60, SourceType::AppleMusic, None);
            let t0 = Instant::now();
            cmd_tx.send(Command::LoadAndPlay(item, 1)).unwrap();
            loop {
                match evt_rx.recv_timeout(Duration::from_secs(5)) {
                    Ok(Event::Loaded { .. }) => break,
                    Ok(_) => {}
                    Err(_) => panic!("skip {i}: no Loaded within 5 s"),
                }
            }
            assert!(t0.elapsed() < Duration::from_secs(1), "skip {i}: load took {:?}", t0.elapsed());
        }
        cmd_tx.send(Command::Shutdown).unwrap();
        let _ = handle.join();
    }

    #[test]
    fn queue_sync_never_overwrites_a_pending_load() {
        let calls: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let (started_tx, started_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let fake = GatedApple {
            calls: calls.clone(),
            gate: Some((started_tx, release_rx)),
            n_loads: 0,
            sync_sleep: Duration::from_secs(0),
        };
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (evt_tx, _evt_rx) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            run_player_with(cmd_rx, evt_tx, MpvDriver::new(), fake, Box::new(YtmDriver::new()), stub_watcher);
        });

        let item = MediaItem::new("T".into(), "A".into(), "AL".into(), 60, SourceType::AppleMusic, None);
        cmd_tx.send(Command::LoadAndPlay(item.clone(), 1)).unwrap();
        started_rx.recv_timeout(Duration::from_secs(3)).expect("first load started in driver");

        // Queue a sync chain behind the blocked first load.
        cmd_tx.send(Command::QueueSync(vec!["a".to_string()], 1)).unwrap();
        cmd_tx.send(Command::QueueSync(vec!["b".to_string()], 2)).unwrap();
        cmd_tx.send(Command::LoadAndPlay(item, 1)).unwrap();

        release_tx.send(()).unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let snapshot = calls.lock().unwrap().clone();
            let loads = snapshot.iter().filter(|c| c.as_str() == "load").count();
            if loads >= 2 { break; }
            if Instant::now() > deadline { panic!("timed out waiting for commands; got {:?}", snapshot); }
            std::thread::sleep(Duration::from_millis(50));
        }
        std::thread::sleep(Duration::from_millis(200));
        let final_calls = calls.lock().unwrap().clone();
        // The load re-mirrors the pending window itself: every sync in the
        // batch behind the load must be discarded, never run after it.
        let syncs: Vec<_> = final_calls.iter().filter(|c| c.starts_with("sync:")).collect();
        assert_eq!(syncs, Vec::<&String>::new(), "no stale sync may run after a load: {:?}", final_calls);
        let loads: Vec<_> = final_calls.iter().filter(|c| c.as_str() == "load").collect();
        assert_eq!(loads.len(), 2, "exactly two loads: {:?}", final_calls);

        cmd_tx.send(Command::Shutdown).unwrap();
        let _ = handle.join();
    }

    #[test]
    fn queue_sync_keeps_only_newest_when_loads_are_absent() {
        let calls: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let fake = GatedApple {
            calls: calls.clone(),
            gate: None,
            n_loads: 1,
            sync_sleep: Duration::from_secs(0),
        };
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (evt_tx, _evt_rx) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            run_player_with(cmd_rx, evt_tx, MpvDriver::new(), fake, Box::new(YtmDriver::new()), stub_watcher);
        });

        cmd_tx.send(Command::QueueSync(vec!["a".to_string()], 1)).unwrap();
        cmd_tx.send(Command::QueueSync(vec!["b".to_string()], 2)).unwrap();
        cmd_tx.send(Command::Pause).unwrap();

        // Generous deadline: under full-suite load a 3 s budget can expire
        // before the player thread wakes even though the sync is fine.
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let snapshot = calls.lock().unwrap().clone();
            if snapshot.iter().any(|c| c.starts_with("sync:")) { break; }
            if Instant::now() > deadline { panic!("timed out waiting for sync; got {:?}", snapshot); }
            std::thread::sleep(Duration::from_millis(50));
        }
        let final_calls = calls.lock().unwrap().clone();
        let syncs: Vec<_> = final_calls.iter().filter(|c| c.starts_with("sync:")).collect();
        assert_eq!(syncs, ["sync:[\"b\"]"], "only the newest QueueSync runs with no load ahead of it: {:?}", final_calls);

        cmd_tx.send(Command::Shutdown).unwrap();
        let _ = handle.join();
    }

    #[test]
    fn queue_sync_slow_sync_completes_and_reports() {
        // A sync slower than the old 3 s short timeout but under the long
        // timeout (20 s) must succeed — never abort mid-edit.
        let calls: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let fake = GatedApple {
            calls: calls.clone(),
            gate: None,
            n_loads: 1,
            sync_sleep: Duration::from_secs(4),
        };
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (evt_tx, evt_rx) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            run_player_with(cmd_rx, evt_tx, MpvDriver::new(), fake, Box::new(YtmDriver::new()), stub_watcher);
        });

        let pids = vec!["A".to_string(), "B".to_string()];
        cmd_tx.send(Command::QueueSync(pids.clone(), 1)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(12);
        loop {
            match evt_rx.recv_timeout(Duration::from_millis(500)) {
                Ok(Event::QueueSyncOk { epoch, pids: got, actual, missing })
                    if epoch == 1 && got == pids && actual == pids && missing.is_empty() =>
                { break; }
                Ok(_) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if Instant::now() > deadline { panic!("slow sync never reported"); }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => panic!("player thread died"),
            }
        }

        cmd_tx.send(Command::Shutdown).unwrap();
        let _ = handle.join();
    }

    #[test]
    fn apple_pause_calls_driver_exactly_once_and_sends_no_snapshot() {
        let pauses = Arc::new(AtomicUsize::new(0));
        let p = pauses.clone();
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (evt_tx, evt_rx) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            run_player_with(
                cmd_rx,
                evt_tx,
                MpvDriver::new(),
                FakeAppleDriver { pauses: p },
                Box::new(YtmDriver::new()),
                stub_watcher,
            );
        });

        let item = MediaItem::new("T".into(), "A".into(), "AL".into(), 60, SourceType::AppleMusic, None);
        cmd_tx.send(Command::LoadAndPlay(item, 1)).unwrap();

        let mut loaded = false;
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            match evt_rx.recv_timeout(Duration::from_millis(100)) {
                Ok(Event::Loaded { .. }) => { loaded = true; break; }
                Ok(_) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        assert!(loaded, "no Loaded event within 3s");

        cmd_tx.send(Command::Pause).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(pauses.load(Ordering::Relaxed), 1, "fake apple driver paused {} times", pauses.load(Ordering::Relaxed));

        let mut snapshots = 0;
        while let Ok(evt) = evt_rx.try_recv() {
            if matches!(evt, Event::Snapshot { .. }) { snapshots += 1; }
        }
        assert_eq!(snapshots, 0, "Apple Pause sent {} Snapshot event(s); expected none", snapshots);

        cmd_tx.send(Command::Shutdown).unwrap();
        let _ = handle.join();
        let _: Option<PathBuf> = None;
    }

    #[test]
    fn ytm_load_spawns_the_event_reader_for_the_ytm_socket() {
        let sock = std::env::temp_dir().join(format!("aurora-test-ytm-reader-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&sock);
        let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let fake = FakeYtmDriver { loads: Arc::new(AtomicUsize::new(0)), sock: Some(sock.clone()) };
        let apple = FakeAppleDriver { pauses: Arc::new(AtomicUsize::new(0)) };
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (evt_tx, evt_rx) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            run_player_with(cmd_rx, evt_tx, MpvDriver::new(), apple, Box::new(fake), stub_watcher)
        });

        let item = MediaItem::new("T".into(), "A".into(), "AL".into(), 60, SourceType::YouTubeMusic, None);
        cmd_tx.send(Command::LoadAndPlay(item, 1)).unwrap();

        let mut loaded = false;
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            match evt_rx.recv_timeout(Duration::from_millis(100)) {
                Ok(Event::Loaded { .. }) => { loaded = true; break; }
                Ok(_) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        assert!(loaded, "no Loaded event within 3s");
        // The reader must have connected to the reported socket.
        // Poll (the reader thread connects asynchronously).
        listener.set_nonblocking(true).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut accepted = false;
        while Instant::now() < deadline {
            match listener.accept() {
                Ok(_) => { accepted = true; break; }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(20)),
                Err(_) => break,
            }
        }
        assert!(accepted, "no reader connection within 2s");

        cmd_tx.send(Command::Shutdown).unwrap();
        let _ = handle.join();
        let _ = std::fs::remove_file(&sock);
    }

    #[test]
    fn you_tube_music_load_and_plays_through_ytm_driver() {
        let loads = Arc::new(AtomicUsize::new(0));
        let fake = FakeYtmDriver { loads: loads.clone(), sock: None };
        let apple = FakeAppleDriver { pauses: Arc::new(AtomicUsize::new(0)) };
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (evt_tx, evt_rx) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            run_player_with(cmd_rx, evt_tx, MpvDriver::new(), apple, Box::new(fake), stub_watcher);
        });

        let item = MediaItem::new("T".into(), "A".into(), "AL".into(), 60, SourceType::YouTubeMusic, None);
        cmd_tx.send(Command::LoadAndPlay(item, 1)).unwrap();

        let mut loaded = false;
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            match evt_rx.recv_timeout(Duration::from_millis(100)) {
                Ok(Event::Loaded { .. }) => { loaded = true; break; }
                Ok(_) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        assert!(loaded, "no Loaded event within 3s");
        assert_eq!(loads.load(Ordering::Relaxed), 1, "YTM driver loaded exactly once");

        cmd_tx.send(Command::Shutdown).unwrap();
        let _ = handle.join();
    }
}
