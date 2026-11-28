//! Player-core thread: owns both drivers, executes commands, emits events.
//! The UI never talks to a driver directly — it sends commands here and
//! drains events in the UI loop. This is step P1.1 of Phase 1
//! (docs/PHASE1.md).

use std::sync::mpsc::{channel, Receiver, Sender};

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

    while let Ok(cmd) = rx.recv() {
        match cmd {
            Command::Shutdown => break,
            Command::LoadAndPlay(item) => {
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
