//! Loss-of-control detection and the recovery ladder (FIXES-CTRL-1 C3).
//!
//! Loss conditions (any, holding ~5 s while Aurora has a queue and the last
//! intent was playing an Apple track):
//!   * the mirror is failed or unverified (`mirror_sync_key` is None),
//!   * Music.app is playing a track outside the verified mirror,
//!   * Music.app's current playlist is not `aurora queue` (one-shot JXA probe at episode start),
//!   * 2+ consecutive JXA timeouts.
//!
//! On verified loss the ladder fires, each rung guarded by a backoff so it
//! never jumps levels:
//!   rung 1 — re-mirror and load the cursor track
//!   rung 2 — controlled playback: plain single-track loads, advance on the
//!            watcher's stopped tick, no native advance
//!   rung 3 — background Music.app restart (guards + rate limits)
//!
//! Manual mode (`[apple] reclaim = "manual"`) only reports the loss in the
//! status line and offers the `apple-restart` palette command — never rungs.
//! `apple-restart` itself always runs on demand (no rate limit).
//!
//! Each transition is recorded once via telemetry.

use super::*;

/// Timing knobs for a rung-3 restart. Defaults are 5 s / 3 s / 20 s; tests
/// shrink them so they never wait real seconds.
#[derive(Debug, Clone, Copy)]
pub struct RestartTiming {
    pub quit_wait: std::time::Duration,
    pub term_wait: std::time::Duration,
    pub kill_wait: std::time::Duration,
    pub launch_wait: std::time::Duration,
}

impl Default for RestartTiming {
    fn default() -> Self {
        RestartTiming {
            quit_wait: std::time::Duration::from_secs(5),
            term_wait: std::time::Duration::from_secs(3),
            kill_wait: std::time::Duration::from_secs(2),
            launch_wait: std::time::Duration::from_secs(20),
        }
    }
}

/// Tracked loss-of-control episode.
#[derive(Debug, Clone)]
pub struct LossState {
    /// When the current condition started holding.
    pub since: std::time::Instant,
    /// Primary condition reason ("mirror failed", "mirror unverified", …).
    pub primary_reason: Option<&'static str>,
    /// `aurora queue` playlist mismatch detected at episode start. Sticky for
    /// the episode, except it is cleared when the cached probe reports
    /// `aurora queue` — a fresh comparison would cost a one-shot JXA call per tick.
    pub playlist_mismatch: bool,
    /// Highest rung fired so far (0 = none).
    pub last_rung: u8,
    /// When the last rung fired (backoff base).
    pub last_rung_at: Option<std::time::Instant>,
}

impl LossState {
    /// Sticky reason for the episode — used for rungs and telemetry. Playlist
    /// mismatch wins over the primary condition (it is sticky for the whole
    /// episode by design).
    fn reason(&self) -> &'static str {
        if self.playlist_mismatch {
            "playlist is not aurora queue"
        } else {
            self.primary_reason.unwrap_or("mirror unverified")
        }
    }
}

/// Pre-restart snapshot for the post-restart restore.
#[derive(Debug, Clone)]
pub struct PreRestartState {
    pub item: MediaItem,
    pub pos: usize,
    pub position: f64,
    pub was_paused: bool,
    pub volume: u8,
    pub muted: bool,
    pub shuffle: bool,
    pub repeat: crate::queue::RepeatMode,
}

/// Outcome of a background restart, sent by the spawned thread.
#[derive(Debug, Clone)]
pub struct RestartOutcome {
    pub ok: bool,
}

/// How long a loss condition must hold before the ladder does anything.
const HOLD: std::time::Duration = std::time::Duration::from_secs(5);
/// Backoff after rung 1 fires before rung 2 is allowed.
const RUNG2_BACKOFF: std::time::Duration = std::time::Duration::from_secs(10);
/// Backoff after rung 2 fires before rung 3 is allowed.
const RUNG3_BACKOFF: std::time::Duration = std::time::Duration::from_secs(20);
/// Rate limits for rung 3 (background restart).
const RESTART_MIN_INTERVAL: std::time::Duration = std::time::Duration::from_secs(600);
const RESTART_HOURLY_CAP: usize = 3;

/// One background restart sequence. quit → wait ≤ 5 s → SIGTERM → wait
/// ≤ 3 s → SIGKILL → hidden relaunch → wait for the JXA helper to answer
/// (≤ 20 s). Never blocks the UI (called from a spawned thread).
fn background_restart(
    process: std::sync::Arc<dyn crate::music_process::MusicProcess + Send + Sync>,
    timing: RestartTiming,
) -> bool {
    let _ = process.quit();
    if !wait_until(|| !process.running(), timing.quit_wait) {
        let _ = process.terminate();
        if !wait_until(|| !process.running(), timing.term_wait) {
            let _ = process.kill();
            let _ = wait_until(|| !process.running(), timing.kill_wait);
        }
    }
    if process.launch_hidden().is_err() { return false; }
    wait_until(|| process.responsive(), timing.launch_wait)
}

fn wait_until(mut f: impl FnMut() -> bool, timeout: std::time::Duration) -> bool {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        if f() { return true; }
        let now = std::time::Instant::now();
        if now >= deadline { return false; }
        let remaining = deadline - now;
        std::thread::sleep(std::time::Duration::from_millis(25).min(remaining));
    }
}

impl App {
    /// Is the last intent playing an Apple track — and not paused?
    pub(super) fn apple_intent_playing(&self) -> bool {
        if let Some(c) = self.current.as_ref() {
            if c.paused { return false; }
            return matches!(c.item.source_type, SourceType::AppleMusic);
        }
        if let Some(item) = self.pending_load.as_ref() {
            return matches!(item.source_type, SourceType::AppleMusic);
        }
        false
    }

    /// Does a queue exist with at least one item?
    pub(super) fn has_queue(&self) -> bool {
        self.queue.as_ref().map(|q| !q.items.is_empty()).unwrap_or(false)
    }

    /// The current loss condition, if any. `None` = policy is healthy.
    /// An unverified mirror is only a loss while something is intended to
    /// be playing; an explicit queue edit (sync in flight) is not one.
    pub(super) fn loss_reason(&self) -> Option<&'static str> {
        if !self.has_queue() || !self.apple_intent_playing() { return None; }
        if self.consecutive_timeouts >= 2 { return Some("2+ JXA timeouts"); }
        if self.mirror_failure.is_some() { return Some("mirror failed"); }
        if self.mirror_sync_key.is_none() { return Some("mirror unverified"); }
        // Music.app playing a track outside the verified mirror.
        let verified = self.mirror_sync_key.clone().unwrap_or_default();
        if let Some(c) = self.current.as_ref() {
            if let Some(pid) = c.item.music_id.as_deref() {
                let pid = pid.trim();
                if !pid.is_empty() && !verified.contains(&pid.to_string()) {
                    return Some("track outside verified mirror");
                }
            }
        }
        None
    }

    /// Cached probe result: spawns one probe thread at most every 5 s and
    /// returns the last completed result. A probe in flight or a `None`
    /// result (Music absent or failed) never clears anything.
    fn cached_playlist(&mut self) -> Option<String> {
        if let Some(rx) = self.playlist_rx.as_ref() {
            match rx.try_recv() {
                Ok(name) => { self.playlist_name = name; self.playlist_rx = None; }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => { self.playlist_rx = None; }
            }
        }
        let stale = self.playlist_checked_at
            .map(|t| t.elapsed() >= std::time::Duration::from_secs(5))
            .unwrap_or(true);
        if self.playlist_rx.is_none() && stale {
            let probe = self.playlist_probe.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || { let _ = tx.send(probe()); });
            self.playlist_rx = Some(rx);
            self.playlist_checked_at = Some(std::time::Instant::now());
        }
        self.playlist_name.clone()
    }

    /// Episode start: evaluate the playlist mismatch once (a one-shot JXA
    /// call, never per tick). True only when Music.app is not on the `aurora
    /// queue` playlist.
    fn playlist_mismatch(&mut self) -> bool {
        if !self.has_queue() || !self.apple_intent_playing() { return false; }
        self.cached_playlist().map(|n| n != "aurora queue").unwrap_or(false)
    }

    /// Called every tick (from poll_messages). Logs the start/end of an
    /// episode, fires rungs when the condition holds long enough.
    pub(super) fn maybe_check_loss(&mut self) {
        if self.quit || self.locked || self.restart_in_flight { return; }
        if self.pending_load.is_some() { return; } // never mid-load
        if self.loss.is_some() && !self.apple_intent_playing() { self.end_loss_episode(); return; }
        let primary_reason = self.loss_reason();
        if self.loss.as_ref().map(|l| l.playlist_mismatch).unwrap_or(false)
            && matches!(self.cached_playlist().as_deref(), Some("aurora queue"))
        {
            if let Some(l) = self.loss.as_mut() { l.playlist_mismatch = false; }
            if primary_reason.is_none() { self.end_loss_episode(); return; }
        }
        let episode_same = self.loss.as_ref()
            .map(|l| l.primary_reason == primary_reason)
            .unwrap_or(false);
        if episode_same {
            let reason = self.loss.as_ref().unwrap().reason();
            let held = self.loss.as_ref().map(|l| l.since.elapsed()).unwrap_or_default();
            if held < HOLD { return; }
            let (last_rung, last_rung_at) = {
                let l = self.loss.as_ref().unwrap();
                (l.last_rung, l.last_rung_at)
            };
            let backoff_ok = match last_rung {
                0 => true,
                1 => last_rung_at.map(|t| t.elapsed() >= RUNG2_BACKOFF).unwrap_or(false),
                2 => last_rung_at.map(|t| t.elapsed() >= RUNG3_BACKOFF).unwrap_or(false),
                _ => false,
            };
            if !backoff_ok { return; }
            if !self.reclaim_auto {
                // Manual mode: no automatic rungs — show the loss and
                // offer the palette command only.
                if last_rung == 0 {
                    self.record("loss-rung", &format!("manual mode: loss ({}) — palette apple-restart to restart", reason));
                    if let Some(l) = self.loss.as_mut() { l.last_rung = 1; }
                }
                self.status = format!("control lost ({}) — palette apple-restart to restart Music.app", reason);
                return;
            }
            match last_rung {
                0 => self.rung1_remirror(reason),
                1 => self.rung2_controlled_playback(reason),
                2 => self.rung3_restart(reason),
                _ => {}
            }
            return;
        }
        // Episode absent or its primary condition changed — fresh probe.
        let playlist_mismatch = self.playlist_mismatch();
        if primary_reason.is_none() && !playlist_mismatch {
            self.end_loss_episode();
            return;
        }
        let reason = if playlist_mismatch {
            "playlist is not aurora queue"
        } else {
            primary_reason.unwrap_or("mirror unverified")
        };
        self.exit_loss_episode("condition changed");
        self.loss = Some(LossState {
            since: std::time::Instant::now(),
            primary_reason,
            playlist_mismatch,
            last_rung: 0,
            last_rung_at: None,
        });
        self.record("loss-start", reason);
    }

    /// Loss condition cleared (or changed): close the episode.
    pub(super) fn end_loss_episode(&mut self) {
        self.exit_loss_episode("resolved");
        if self.controlled_mode && self.mirror_sync_key.is_some() {
            self.controlled_mode = false;
            self.record("loss-controlled-end", "mirror verified");
        }
    }

    fn exit_loss_episode(&mut self, how: &str) {
        if let Some(l) = self.loss.take() {
            if l.last_rung > 0 {
                self.record("loss-end", &format!("{} after rung {} ({})", how, l.last_rung, l.reason()));
            }
        }
    }

    /// The cursor Apple item + its position, if the queue holds one.
    pub(super) fn cursor_apple_item(&self) -> Option<(MediaItem, usize)> {
        let q = self.queue.as_ref()?;
        let item = q.items.get(q.pos)?.clone();
        if matches!(item.source_type, SourceType::AppleMusic) {
            Some((item, q.pos))
        } else {
            None
        }
    }

    /// Rung 1 — re-mirror and load the cursor track (+ seek back when the
    /// same track is already playing).
    fn rung1_remirror(&mut self, reason: &'static str) {
        self.note_rung(1);
        self.record("loss-rung", &format!("rung 1 ({}): re-mirror + load cursor", reason));
        let Some((item, pos)) = self.cursor_apple_item() else {
            self.record("loss-rung", "rung 1: no Apple cursor — skipped");
            return;
        };
        // Respawn the JXA helper when the helper timed out — a stuck
        // helper must not hold the re-mirror hostage.
        if reason == "2+ JXA timeouts" || reason == "mirror failed" {
            let _ = self.players.tx.send(crate::player::Command::Respawn);
            self.record("loss-rung", &format!("rung 1: respawned JXA helper ({})", reason));
        }
        self.status = "re-mirroring queue…".to_string();
        let same_track = self.current.as_ref()
            .map(|c| c.item.id == item.id)
            .unwrap_or(false);
        if same_track && self.pending_seek.is_none() {
            let position = self.clock.estimated_position();
            if position > 1.0 {
                self.pending_seek = Some(position);
            }
        }
        self.play_item(&item, Some(pos));
    }

    /// Rung 2 — controlled playback (plain single-track loads).
    fn rung2_controlled_playback(&mut self, reason: &'static str) {
        self.note_rung(2);
        self.record("loss-rung", &format!("rung 2 ({}): controlled playback", reason));
        self.status = "controlled playback — mirror unavailable".to_string();
        self.controlled_mode = true;
        // If nothing is playing yet, load the cursor in controlled mode.
        if self.current.is_none() {
            if let Some((item, pos)) = self.cursor_apple_item() {
                self.play_item(&item, Some(pos));
            }
        }
    }

    /// Rung 3 — background restart via the MusicProcess seam.
    fn rung3_restart(&mut self, reason: &'static str) {
        if self.cursor_apple_item().is_none() {
            if let Some(l) = self.loss.as_mut() { l.last_rung_at = Some(std::time::Instant::now()); }
            self.record("loss-rung", "rung 3: no Apple cursor — skipped");
            return;
        }
        self.note_rung(3);
        self.record("loss-rung", &format!("rung 3 ({}): restart Music.app", reason));
        self.run_restart(reason, false);
    }

    /// Stamp the rung on the episode for backoff + rate accounting.
    fn note_rung(&mut self, rung: u8) {
        if let Some(l) = self.loss.as_mut() {
            l.last_rung = rung;
            l.last_rung_at = Some(std::time::Instant::now());
        }
    }

    /// Run a rung-3 restart. `on_demand` (palette command) skips the rate
    /// limits and runs in manual mode too — it is the manual-mode affordance.
    /// The ladder path (on_demand=false) enforces the rate limits and is
    /// blocked entirely in manual mode.
    pub(super) fn run_restart(&mut self, reason: &str, on_demand: bool) {
        if self.restart_in_flight {
            self.status = "restart already in flight".to_string();
            return;
        }
        if !on_demand {
            let now = std::time::Instant::now();
            self.rung3_history.retain(|t| now.duration_since(*t) < std::time::Duration::from_secs(3600));
            if let Some(last) = self.rung3_last {
                if now.duration_since(last) < RESTART_MIN_INTERVAL {
                    self.record("apple-restart", &format!("skipped ({}): rate-limited", reason));
                    self.status = "restart rate-limited — palette apple-restart available".to_string();
                    return;
                }
            }
            if self.rung3_history.len() >= RESTART_HOURLY_CAP {
                self.record("apple-restart", &format!("skipped ({}): hourly cap", reason));
                self.status = "restart capped (3/hour) — palette apple-restart available".to_string();
                return;
            }
            if !self.reclaim_auto {
                self.record("apple-restart", &format!("manual mode: {} — not restarting", reason));
                self.status = format!("control lost ({}) — palette apple-restart to restart Music.app", reason);
                return;
            }
        }
        let pre = self.capture_pre_restart();
        let process = self.music_process.clone();
        let (tx, rx) = std::sync::mpsc::channel::<RestartOutcome>();
        self.restart_rx = Some(rx);
        self.restart_in_flight = true;
        self.restart_reason = Some(reason.to_string());
        self.restart_pre = pre;
        self.record("apple-restart", &format!("starting ({})", reason));
        self.status = "restarting Music.app…".to_string();
        let timing = self.restart_timing;
        std::thread::spawn(move || {
            let ok = background_restart(process, timing);
            let _ = tx.send(RestartOutcome { ok });
        });
    }

    /// Snapshot the state to restore after a successful restart.
    fn capture_pre_restart(&self) -> Option<PreRestartState> {
        let (item, pos) = self.cursor_apple_item()?;
        let q = self.queue.as_ref()?;
        let was_paused = self.current.as_ref().map(|c| c.paused).unwrap_or(true);
        Some(PreRestartState {
            item,
            pos,
            position: self.clock.estimated_position(),
            was_paused,
            volume: self.volume,
            muted: self.muted,
            shuffle: q.shuffle,
            repeat: q.repeat,
        })
    }

    /// Apply the restart outcome (sent by the spawned thread).
    pub(super) fn apply_restart_outcome(&mut self, ok: bool) {
        self.restart_in_flight = false;
        self.restart_rx = None;
        let pre = self.restart_pre.take();
        let reason = self.restart_reason.take().unwrap_or_else(|| "unknown".to_string());
        if ok {
            self.record("apple-restart", &format!("done ({})", reason));
            self.status = "restarted Music.app to regain control".to_string();
            self.end_loss_episode();
            self.controlled_mode = false;
            self.rung3_last = Some(std::time::Instant::now());
            self.rung3_history.push(std::time::Instant::now());
            if let Some(pre) = pre {
                self.restore_after_restart(pre);
            }
        } else {
            self.record("apple-restart", &format!("failed ({})", reason));
            self.status = "Music.app restart failed".to_string();
        }
    }

    /// Restore after a successful restart: shuffle off (original order),
    /// repeat, volume/mute, pause, then a reload at the cursor and a seek.
    fn restore_after_restart(&mut self, pre: PreRestartState) {
        self.record("apple-restart", &format!("restoring ({}) pos {} → cursor", pre.item.title, pre.pos));
        let Some((item, pos)) = self.queue.as_mut().and_then(|q| {
            if pre.shuffle && q.shuffle { q.toggle_shuffle(); }
            q.repeat = pre.repeat;
            let item = q.items.get(q.pos).cloned()?;
            Some((item, q.pos))
        }) else { return; };

        // Belief from the dead Music.app session is gone — the confirm path
        // re-derives it from the live watcher.
        self.pending_load = None;
        self.pending_load_seq = None;
        self.current_load_seq = None;
        self.pending_seek = if pre.position > 1.0 { Some(pre.position) } else { None };
        let _ = self.players.tx.send(crate::player::Command::SetVolume(pre.volume));
        let _ = self.players.tx.send(crate::player::Command::SetMute(pre.muted));
        self.play_item(&item, Some(pos));
        // The reload cleared belief/pause intent; re-apply the restored
        // pause state after the dispatch so it is not lost.
        self.pause_intent = if pre.was_paused {
            Some(PauseIntent {
                paused: true,
                since: std::time::Instant::now(),
                resent: 0,
                last_resend_at: None,
            })
        } else {
            None
        };
        self.status = "restarted Music.app to regain control".to_string();
    }
}
