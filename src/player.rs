//! Player-core thread: owns both drivers, executes commands, emits events.
//! The UI never talks to a driver directly — it sends commands here and
//! drains events in the UI loop. This is step P1.1 of Phase 1
//! (docs/PHASE1.md).

use std::io::BufRead;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;

use crate::driver::{apple::AppleDriver, local::MpvDriver, Driver};
use crate::models::{MediaItem, SourceType};

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub enum Command {
    LoadAndPlay(MediaItem),
    Stop,
    Pause,
    Resume,
    Seek(f64),
    /// Ask for the current position/duration/state.
    Snapshot,
    Shutdown,
}

#[derive(Clone, Debug)]
pub enum Event {
    /// Emitted after a successful LoadAndPlay.
    Loaded { item: MediaItem, position: f64, duration: f64 },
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
    TrackEnd { reason: String },
}

pub struct PlayerHandle {
    pub tx: Sender<Command>,
    pub rx: Receiver<Event>,
}

/// Spawn the player thread. The handle is cheap to clone by reference;
/// `send` is the only operation the UI performs (plus `try_recv`).
pub fn spawn() -> PlayerHandle {
    let (cmd_tx, cmd_rx) = channel::<Command>();
    let (evt_tx, evt_rx) = channel::<Event>();
    std::thread::Builder::new()
        .name("aurora-player".to_string())
        .spawn(move || run_player(cmd_rx, evt_tx))
        .expect("spawn player thread");
    PlayerHandle { tx: cmd_tx, rx: evt_rx }
}

/// Spawn a reader thread for a local track's mpv IPC stream on a SECOND
/// Unix-socket connection. The main command stream stays on its own
/// connection; this reader classifies raw event lines into Event variants.
/// Returns the stop flag (set it to end the reader) and its handle.
fn spawn_reader(sock_path: PathBuf, tx: Sender<Event>) -> (Arc<AtomicBool>, JoinHandle<()>) {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let handle = std::thread::spawn(move || {
        let Ok(stream) = std::os::unix::net::UnixStream::connect(&sock_path) else { return };
        let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(250)));
        let mut reader = std::io::BufReader::new(stream);
        let mut line = String::new();
        loop {
            if flag.load(Ordering::Acquire) { return; }
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) => return,
                Ok(_) => {
                    let Ok(v) = serde_json::from_str::<serde_json::Value>(line.trim()) else { continue };
                    let Some(ev) = v.get("event").and_then(|e| e.as_str()) else { continue };
                    match ev {
                        "time-pos" => {
                            if let Some(p) = v.get("data").and_then(|d| d.as_f64()) {
                                let _ = tx.send(Event::TimePos { position: p });
                            }
                        }
                        "pause" => {
                            if let Some(p) = v.get("data").and_then(|d| d.as_bool()) {
                                let _ = tx.send(Event::PauseChanged { paused: p });
                            }
                        }
                        "end-file" => {
                            let reason = v.get("reason").and_then(|r| r.as_str()).unwrap_or("").to_string();
                            let _ = tx.send(Event::TrackEnd { reason });
                        }
                        _ => {}
                    }
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => continue,
                Err(_) => return,
            }
        }
    });
    (stop, handle)
}

fn stop_source(
    source: &SourceType,
    mpv: &mut MpvDriver,
    apple: &mut AppleDriver,
) -> anyhow::Result<()> {
    match source {
        SourceType::Local => mpv.stop(),
        SourceType::AppleMusic => apple.stop(),
    }
}

fn query_state(
    source: &SourceType,
    mpv: &mut MpvDriver,
    apple: &mut AppleDriver,
) -> (f64, f64, bool, String) {
    match source {
        SourceType::Local => {
            let p = mpv.position().unwrap_or(0.0);
            let d = mpv.duration().unwrap_or(0.0);
            let paused = mpv.is_paused().unwrap_or(false);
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

fn run_player(rx: Receiver<Command>, tx: Sender<Event>) {
    let mut mpv = MpvDriver::new();
    let mut apple = AppleDriver::new();
    let mut current_source: Option<SourceType> = None;
    let mut reader_stop: Option<Arc<AtomicBool>> = None;
    let mut reader_handle: Option<JoinHandle<()>> = None;

    // Kill any previous event reader (detached; the flag ends the loop
    // within ≤250ms).
    macro_rules! kill_reader {
        () => {
            if let Some(f) = reader_stop.take() { f.store(true, Ordering::Release); }
            let _ = reader_handle.take();
        };
    }

    while let Ok(cmd) = rx.recv() {
        match cmd {
            Command::Shutdown => {
                kill_reader!();
                break;
            }
            Command::LoadAndPlay(item) => {
                kill_reader!();
                if let Some(s) = current_source.clone() {
                    if let Err(e) = stop_source(&s, &mut mpv, &mut apple) {
                        let _ = tx.send(Event::Error { message: e.to_string(), context: "stop previous" });
                    }
                }
                current_source = Some(item.source_type.clone());
                let result = match item.source_type {
                    SourceType::Local => mpv.load_and_play(&item),
                    SourceType::AppleMusic => apple.load_and_play(&item),
                };
                match result {
                    Ok(()) => {
                        if item.source_type == SourceType::Local {
                            let (stop, handle) = spawn_reader(mpv.socket_path(), tx.clone());
                            reader_stop = Some(stop);
                            reader_handle = Some(handle);
                        }
                        let (position, duration) = match item.source_type {
                            SourceType::Local => {
                                let p = mpv.position().unwrap_or(0.0);
                                let d = mpv.duration().unwrap_or(0.0);
                                (p, d)
                            }
                            // Deferred confirmation is the UI's job — do not
                            // trust the immediate state (see play_item).
                            SourceType::AppleMusic => (0.0, item.duration_secs as f64),
                        };
                        let _ = tx.send(Event::Loaded { item, position, duration });
                    }
                    Err(e) => {
                        let _ = tx.send(Event::Error { message: e.to_string(), context: "load_and_play" });
                    }
                }
            }
            Command::Stop => {
                kill_reader!();
                if let Some(s) = current_source.clone() {
                    if let Err(e) = stop_source(&s, &mut mpv, &mut apple) {
                        let _ = tx.send(Event::Error { message: e.to_string(), context: "stop" });
                    }
                }
                current_source = None;
                let _ = tx.send(Event::Snapshot { position: 0.0, duration: 0.0, paused: true, state: "stopped".to_string() });
            }
            Command::Pause => {
                if let Some(s) = current_source.clone() {
                    let r = match s { SourceType::Local => mpv.pause(), SourceType::AppleMusic => apple.pause() };
                    report_and_snapshot(r, &s, &mut mpv, &mut apple, &tx);
                }
            }
            Command::Resume => {
                if let Some(s) = current_source.clone() {
                    let r = match s { SourceType::Local => mpv.resume(), SourceType::AppleMusic => apple.resume() };
                    report_and_snapshot(r, &s, &mut mpv, &mut apple, &tx);
                }
            }
            Command::Seek(secs) => {
                if let Some(s) = current_source.clone() {
                    let r = match s { SourceType::Local => mpv.seek(secs), SourceType::AppleMusic => apple.seek(secs) };
                    report_and_snapshot(r, &s, &mut mpv, &mut apple, &tx);
                }
            }
            Command::Snapshot => {
                if let Some(s) = current_source.clone() {
                    let (p, d, paused, state) = query_state(&s, &mut mpv, &mut apple);
                    let _ = tx.send(Event::Snapshot { position: p, duration: d, paused, state });
                }
            }
        }
    }
}

fn report_and_snapshot(
    r: anyhow::Result<()>,
    source: &SourceType,
    mpv: &mut MpvDriver,
    apple: &mut AppleDriver,
    tx: &Sender<Event>,
) {
    match r {
        Ok(()) => {
            let (p, d, paused, state) = query_state(source, mpv, apple);
            let _ = tx.send(Event::Snapshot { position: p, duration: d, paused, state });
        }
        Err(e) => {
            let _ = tx.send(Event::Error { message: e.to_string(), context: "command" });
        }
    }
}
