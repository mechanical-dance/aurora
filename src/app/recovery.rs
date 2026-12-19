//! Loss-of-control detection and the recovery ladder (FIXES-CTRL-1 C3).
//!
//! Loss conditions (any, holding ~10 s while Aurora has a queue and the last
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
    /// Persistent id of the cursor item — restore resolves the cursor by id
    /// and never trusts the captured index (a follow pass may have moved the
    /// queue cursor in between). Items without a persistent id fall back to
    /// the saved occurrence.
    pub cursor_music_id: Option<String>,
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
/// Hold before rung 1 is allowed. Exceeds the measured load latency
/// (5-9 s) so an in-flight load is never mistaken for a loss.
const HOLD: std::time::Duration = std::time::Duration::from_secs(10);
/// How long the watcher may go silent (no tick) before the loss ladder
/// engages with the "watcher silent" reason. Ticks arrive every ~1 s
/// while a track is intended to play, so this is unambiguous.
const WATCHER_SILENT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(6);
/// Backoff after rung 1 fires before rung 2 is allowed.
const RUNG2_BACKOFF: std::time::Duration = std::time::Duration::from_secs(20);
/// Backoff after rung 2 fires before rung 3 is allowed.
const RUNG3_BACKOFF: std::time::Duration = std::time::Duration::from_secs(30);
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

fn epoch_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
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

/// Is the saved occurrence still the item at `pos`? Used when a persistent id
/// cannot be resolved (e.g. ids are absent or duplicated).
fn saved_occurrence(
    q: &crate::queue::Queue,
    pos: usize,
    item: &MediaItem,
) -> Option<usize> {
    q.items.get(pos).filter(|it| it.id == item.id).map(|_| pos)
}

/// Load persisted rung-3 rate limits (epoch millis in the meta store) as
/// in-memory Instants, pruned to the last hour.
pub(crate) fn load_restart_rate_limit(
    db: &crate::db::Db,
) -> (Option<std::time::Instant>, Vec<std::time::Instant>) {
    let now_ms = epoch_millis();
    let max_age_ms: i64 = 3_600_000;
    let last = db.get_meta("restart_rate_last_ms").and_then(|v| v.parse::<i64>().ok()).map(|t| {
        let age = (now_ms - t).max(0) as u64;
        std::time::Instant::now() - std::time::Duration::from_millis(age)
    });
    let history = db.get_meta("restart_rate_history_ms")
        .and_then(|v| serde_json::from_str::<Vec<i64>>(&v).ok())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|t| {
            let age = now_ms - t;
            if age < 0 || age >= max_age_ms { return None; }
            Some(std::time::Instant::now() - std::time::Duration::from_millis(age as u64))
        })
        .collect::<Vec<_>>();
    (last, history)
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
        self.play_failed
    }

    /// Does a queue exist with at least one item?
    pub(super) fn has_queue(&self) -> bool {
        self.queue.as_ref().map(|q| !q.items.is_empty()).unwrap_or(false)
    }

    /// True when no watcher tick has arrived since the silent threshold.
    /// `None` last-tick (no tick yet for the pending load) falls back to
    /// the dispatch time of the load. Ticks arrive every ~1 s, so this is
    /// unambiguous.
    pub(super) fn watcher_silent(&self) -> bool {
        let since = self.last_watcher_tick_at
            .or(self.pending_since)
            .unwrap_or_else(std::time::Instant::now);
        since.elapsed() >= WATCHER_SILENT_TIMEOUT
    }

    /// The current loss condition, if any. `None` = policy is healthy.
    /// An unverified mirror is only a loss while something is intended to
    /// be playing; an explicit queue edit (sync in flight) is not one.
    pub(super) fn loss_reason(&self) -> Option<&'static str> {
        if !self.has_queue() || !self.apple_intent_playing() { return None; }
        // An explicit queue edit (sync in flight) is not a loss.
        if self.queue_sync_in_flight { return None; }
        if self.consecutive_timeouts >= 2 { return Some("2+ JXA timeouts"); }
        if self.mirror_failure.is_some() { return Some("mirror failed"); }
        if self.watcher_silent() { return Some("watcher silent"); }
        if self.play_failed { return Some("play failed"); }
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
        // Never mid-load — EXCEPT when the watcher is silent: a load that
        // never confirms would otherwise stick forever; the ladder re-
        // dispatches the play for the cursor track.
        if self.pending_load.is_some() && !self.watcher_silent() { return; }
        // Freeze the clock and say so immediately when the watcher is silent:
        // the belief is untethered from reality. The ladder below engages
        // per its normal rules.
        if self.watcher_silent() && self.apple_intent_playing() {
            self.clock.set_running(false);
            crate::metrics::counter_inc("aurora_clock_freeze_total", &[], 1.0);
            self.status = "watcher silent — re-requesting play…".to_string();
        }
        if self.loss.is_some() && !self.apple_intent_playing() { self.end_loss_episode(); return; }
        let primary_reason = self.loss_reason();
        // Fresh episode: no in-flight loss to keep. Probe the playlist once
        // (one-shot JXA call, never per tick).
        if self.loss.is_none() {
            let playlist_mismatch = self.playlist_mismatch();
            let lost = primary_reason.is_some() || playlist_mismatch;
            if !lost {
                self.end_loss_episode();
                return;
            }
            let reason = if playlist_mismatch {
                "playlist is not aurora queue"
            } else {
                primary_reason.unwrap_or("mirror unverified")
            };
            self.loss = Some(LossState {
                since: std::time::Instant::now(),
                primary_reason,
                playlist_mismatch,
                last_rung: 0,
                last_rung_at: None,
            });
            self.record("loss-start", reason);
            return;
        }
        // Keep the sticky playlist mismatch in sync with the cached probe
        // (the probe is never issued per tick). Only poll when the episode
        // holds a sticky mismatch — an episode without one has nothing to
        // re-check.
        if self.loss.as_ref().map(|l| l.playlist_mismatch).unwrap_or(false) {
            if let Some(name) = self.cached_playlist() {
                let mismatch = name != "aurora queue";
                if let Some(l) = self.loss.as_mut() { l.playlist_mismatch = mismatch; }
            }
        }
        let primary_reason_unchanged = self.loss.as_ref()
            .map(|l| l.primary_reason == primary_reason)
            .unwrap_or(false);
        let sticky_mismatch = self.loss.as_ref().map(|l| l.playlist_mismatch).unwrap_or(false);
        // Nothing holds → the episode is over.
        if primary_reason.is_none() && !sticky_mismatch {
            self.end_loss_episode();
            return;
        }
        if !primary_reason_unchanged {
            // A changed condition (e.g. "mirror unverified" -> "2+ JXA
            // timeouts") must NOT reset the HOLD/backoff clocks — the whole
            // loss must hold before the ladder acts. Update the episode's
            // reason but keep `since`, `last_rung`, `since_rung`.
            if let Some(l) = self.loss.as_mut() {
                l.primary_reason = primary_reason;
            }
            self.record("loss-change", &format!("condition changed: {}", self.loss.as_ref().unwrap().reason()));
        }
        let (last_rung, last_rung_at) = {
            let l = self.loss.as_ref().unwrap();
            (l.last_rung, l.last_rung_at)
        };
        let reason = self.loss.as_ref().unwrap().reason();
        let held = self.loss.as_ref().map(|l| l.since.elapsed()).unwrap_or_default();
        if held < HOLD { return; }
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
    }

    /// Loss condition cleared (or changed): close the episode.
    pub(super) fn end_loss_episode(&mut self) {
        self.exit_loss_episode("resolved");
        if self.controlled_mode && self.mirror_sync_key.is_some() {
            self.controlled_mode = false;
            self.record("loss-controlled-end", "mirror verified");
        }
        // Regaining control resumes the clock (the watcher tick does
        // `set_running(!paused)`), but the watcher-silent status set while
        // the episode was active stays stale. Clear it back to the playing
        // status once the clock is running again; other statuses (errors,
        // etc.) are left untouched.
        let was_frozen = !self.clock.is_running();
        if self.apple_intent_playing() && !self.clock.is_running() {
            self.clock.set_running(true);
            crate::metrics::counter_inc("aurora_clock_resume_total", &[], 1.0);
        }
        if was_frozen
            && self.apple_intent_playing()
            && self.status == "watcher silent — re-requesting play…"
        {
            if let Some(current) = self.current.as_ref() {
                self.status = format!("playing: {}", current.item.title);
            }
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
        // The cursor track is already playing and the watcher is live —
        // re-loading it would restart the song for no benefit.
        if same_track && self.pending_load.is_none() && !self.watcher_silent() && self.mirror_sync_key.is_some() {
            self.record("loss-rung", "rung 1: same track playing, watcher live — skipped reload");
            return;
        }
        // Position to restore: confirmed beat estimate, then the restored
        // resume point, then the clock.
        let position = self.confirmed_position
            .filter(|p| *p > 1.0)
            .or_else(|| self.current.as_ref().and_then(|c| c.resume_from).filter(|p| *p > 1.0))
            .or_else(|| { let p = self.clock.estimated_position(); (p > 1.0).then_some(p) });
        // Same track already playing and a position is known: re-mirror and
        // seek in place instead of reloading — a reload restarts the song
        // from 0 and only afterwards seeks back.
        if let Some(position) = position.filter(|_| same_track) {
            let start = self.queue.as_ref().map(|q| q.pos).unwrap_or(0);
            let pids = self.mirrored_window_from(start);
            let epoch = self.bump_mirror_epoch();
            self.queue_sync_in_flight = true;
            let _ = self.players.tx.send(crate::player::Command::QueueSync(pids, epoch));
            let _ = self.players.tx.send(crate::player::Command::Seek(position));
            self.clock.hard_sync(position, self.clock.duration());
            self.status = "re-mirroring queue…".to_string();
            self.record("loss-rung", &format!("rung 1: same track — re-mirror + seek to {:.1}s", position));
            return;
        }
        if same_track && self.pending_seek.is_none() {
            if let Some(p) = position { self.pending_seek = Some(p); }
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
        // Negative probe from rung 2: only restart when controlled playback
        // did not restore the mirror. A verified mirror means control was
        // regained — restarting Music.app would just make it worse.
        if self.mirror_sync_key.is_some() {
            if let Some(l) = self.loss.as_mut() { l.last_rung_at = Some(std::time::Instant::now()); }
            self.record("loss-rung", "rung 3: skipped — mirror verified (rung 2 effective)");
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
        let cursor_music_id = item.music_id.clone();
        let position = self.confirmed_position
            .filter(|p| *p > 1.0)
            .unwrap_or_else(|| self.clock.estimated_position());
        Some(PreRestartState {
            item,
            pos,
            cursor_music_id,
            position,
            was_paused,
            volume: self.volume,
            muted: self.muted,
            shuffle: q.shuffle,
            repeat: q.repeat,
        })
    }

    /// Persist the restart rate limit (last restart + last hour of
    /// restarts) so it survives a launch.
    fn persist_restart_rate_limit(&self) {
        let now = std::time::Instant::now();
        let now_ms = epoch_millis();
        let max_age_ms: i64 = 3_600_000;
        let mut history: Vec<i64> = Vec::new();
        for t in &self.rung3_history {
            let age_ms = now.duration_since(*t).as_millis() as i64;
            if age_ms < max_age_ms {
                history.push(now_ms - age_ms);
            }
        }
        let mut w = match crate::db::Db::open_migrated(&self.db_path) { Ok(d) => d, Err(_) => return };
        if let Some(last) = self.rung3_last {
            let age_ms = now.duration_since(last).as_millis() as i64;
            let _ = w.set_meta("restart_rate_last_ms", &(now_ms - age_ms).to_string());
        }
        if let Ok(json) = serde_json::to_string(&history) {
            let _ = w.set_meta("restart_rate_history_ms", &json);
        }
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
            self.persist_restart_rate_limit();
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
        let cursor_id = pre.cursor_music_id.as_deref();
        let Some((item, pos)) = self.queue.as_mut().and_then(|q| {
            if pre.shuffle && q.shuffle { q.toggle_shuffle(); }
            q.repeat = pre.repeat;
            // Resolve the cursor by persistent id, never by a drifted index.
            // Duplicate ids are never resolved by id alone; fall back to the
            // saved occurrence when the id is not unique.
            let resolved: Option<usize> = if let Some(id) = cursor_id {
                if !id.is_empty() {
                    let occurrences: Vec<usize> = q.items.iter().enumerate()
                        .filter(|(_, it)| it.music_id.as_deref()
                            .map(|m| m.eq_ignore_ascii_case(id))
                            .unwrap_or(false))
                        .map(|(i, _)| i)
                        .collect();
                    if occurrences.len() == 1 {
                        Some(occurrences[0])
                    } else {
                        let saved_ok = q.items.get(pre.pos)
                            .map(|it| it.id == pre.item.id)
                            .unwrap_or(false);
                        if saved_ok {
                            Some(pre.pos)
                        } else {
                            occurrences.first().copied()
                        }
                    }
                } else {
                    saved_occurrence(q, pre.pos, &pre.item)
                }
            } else {
                saved_occurrence(q, pre.pos, &pre.item)
            };
            let pos = resolved?;
            q.items.get(pos).cloned().map(|item| (item, pos))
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
