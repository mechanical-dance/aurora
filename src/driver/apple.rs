use anyhow::{Context, Result};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

use super::Driver;

/// One-shot osascript invocations (instrumentation; not used by the
/// persistent JXA process).
pub static APPLE_OSASCRIPT_CALLS: AtomicUsize = AtomicUsize::new(0);
static JXA_SEQ: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn apple_osascript_call_count() -> usize {
    APPLE_OSASCRIPT_CALLS.load(Ordering::Relaxed)
}

/// Apple Music driver: one persistent JXA process (stdin/stdout),
/// with one-shot osascript fallback for the bench.
pub struct AppleDriver {
    last_path: Option<PathBuf>,
    persistent: Option<PersistentJxa>,
}

const CMD_TIMEOUT: Duration = Duration::from_secs(3);

/// Reply timeout per command: load_in_queue and queue_sync mirror the
/// window (up to 50 duplicates) inside one command, which can exceed
/// CMD_TIMEOUT on a first sync or a mostly different window. Light
/// commands keep the short timeout.
fn timeout_for(cmd: &str) -> Duration {
    if cmd == "load_in_queue" || cmd == "queue_sync" {
        Duration::from_secs(20)
    } else {
        CMD_TIMEOUT
    }
}

/// The persistent JXA script: reads one JSON command per line on stdin,
/// writes one JSON reply per line on stdout. Commands:
///   {"id":N,"cmd":"pause"} / "play" / "stop" / "next" / "previous"
///   {"id":N,"cmd":"seek","secs":42}
///   {"id":N,"cmd":"load","pid":"<hex id>"}
///   {"id":N,"cmd":"find_tracks","tracks":[{"name":"...","artist":"..."}, ...]}
///   {"id":N,"cmd":"pos"} / "duration" / "state"
const JXA_SCRIPT: &str = r#"
ObjC.import('Foundation');
const Music = Application('Music');
// Mute is volume-based: never touch Music.mute (it doesn't reliably restore
// sound) — mute sets soundVolume=0, unmute restores the saved volume.
let auroraMuted = false;
let auroraSavedVol = 100;
const inp = $.NSFileHandle.fileHandleWithStandardInput;
const out = $.NSFileHandle.fileHandleWithStandardOutput;

function reply(id, obj) {
  const line = JSON.stringify(Object.assign({ id: id, ok: true }, obj));
  out.writeData($(line + '\n').dataUsingEncoding($.NSUTF8StringEncoding));
}
function replyErr(id, err) {
  const line = JSON.stringify({ id: id, ok: false, err: String(err) });
  out.writeData($(line + '\n').dataUsingEncoding($.NSUTF8StringEncoding));
}
// Tag every JXA step with a label so the error names the failing call.
function step(label, fn) {
  try { return fn(); } catch (e) { throw new Error(label + ': ' + e.message); }
}
// Transient ObjC errors (e.g. "Message not understood" from Music.app
// while it is busy) are retried a few times before the step gives up.
function stepRetry(label, fn, attempts) {
  let lastErr = null;
  for (let i = 0; i < (attempts || 3); i++) {
    try { return fn(); } catch (e) { lastErr = e; $.NSThread.sleepForTimeInterval(0.15); }
  }
  throw new Error(label + ': ' + (lastErr ? lastErr.message : 'unknown'));
}

function findTrack(pid) {
  // Library-playlist track query: 16ms with 19,969 tracks vs ~166s for the
  // manual linear scan.
  const list = Music.libraryPlaylists[0].tracks.whose({ persistentID: String(pid) })();
  return list.length ? list[0] : null;
}

// Full rebuild: delete everything, then duplicate the window in order.
function fullRebuild(playlist, pids) {
  while (playlist.tracks.length > 0) stepRetry('mirror:delete', () => Music.delete(playlist.tracks[0]));
  for (const pid of pids) {
    const t = step('mirror:findtrack', () => findTrack(String(pid)));
    if (t !== null) stepRetry('mirror:duplicate', () => Music.duplicate(t, { to: playlist }));
  }
}

// Mirror the window into the aurora queue playlist. Diff first: only delete
// tracks not in the window and duplicate only tracks missing from it. The
// incremental path is only valid when the kept tracks are exactly the
// window's leading prefix, in order — otherwise fall back to a full rebuild.
// The full rebuild is also reserved for the first sync / a playlist that
// shares nothing with the window.
function mirrorWindow(pids) {
  let playlist = step('mirror:lookup', () => Music.playlists.whose({ name: 'aurora queue' })()[0]);
  if (!playlist) {
    playlist = step('mirror:make', () => Music.make({ new: 'userPlaylist', withProperties: { name: 'aurora queue' } }));
  }
  const have = {};
  for (let i = 0; i < playlist.tracks.length; i++) {
    have[String(step('mirror:read', () => playlist.tracks[i].persistentID()))] = true;
  }
  const shares = pids.some(pid => have[String(pid)]);
  let incremental = false;
  if (shares) {
    const toDelete = [];
    for (let i = 0; i < playlist.tracks.length; i++) {
      const t = playlist.tracks[i];
      const tp = String(step('mirror:read', () => t.persistentID()));
      if (pids.indexOf(tp) < 0) toDelete.push(t);
    }
    for (const t of toDelete) stepRetry('mirror:delete', () => Music.delete(t));
    const keep = [];
    for (let i = 0; i < playlist.tracks.length; i++) {
      keep.push(String(step('mirror:read', () => playlist.tracks[i].persistentID())));
    }
    incremental = keep.length <= pids.length &&
      keep.every((p, i) => p === String(pids[i]));
    if (incremental) {
      // Append the missing tail, occurrence by occurrence, so the playlist
      // becomes a strict leading prefix of pids. The current track stays
      // untouched — no restart.
      for (let i = keep.length; i < pids.length; i++) {
        const p = String(pids[i]);
        const t = step('mirror:findtrack', () => findTrack(p));
        if (t !== null) stepRetry('mirror:duplicate', () => Music.duplicate(t, { to: playlist }));
      }
    }
  }
  if (!incremental) {
    fullRebuild(playlist, pids);
  }
  try { Music.shuffleEnabled = false; } catch (e) {}
  // Read the playlist back so the caller can verify instead of trusting a
  // send: the reply carries what the playlist actually contains.
  const actual = [];
  for (let i = 0; i < playlist.tracks.length; i++) {
    actual.push(String(step('mirror:readback', () => playlist.tracks[i].persistentID())));
  }
  const missing = pids.filter(pid => actual.indexOf(String(pid)) < 0).map(String);
  return { actual: actual, missing: missing };
}

let buf = '';
while (true) {
  const d = inp.availableData;
  if (d.length === 0) break;
  buf += $.NSString.alloc.initWithDataEncoding(d, $.NSUTF8StringEncoding).js;
  let i;
  while ((i = buf.indexOf('\n')) >= 0) {
    const line = buf.slice(0, i);
    buf = buf.slice(i + 1);
    if (line.length === 0) continue;
    let cmd = null;
    try { cmd = JSON.parse(line); } catch (e) { replyErr(-1, 'bad json: ' + e.message); continue; }
    try {
      switch (cmd.cmd) {
        case 'pause':
          Music.pause();
          reply(cmd.id, {});
          break;
        case 'play':
          Music.play();
          reply(cmd.id, {});
          break;
        case 'stop':
          Music.stop();
          reply(cmd.id, {});
          break;
        case 'next':
          Music.nextTrack();
          reply(cmd.id, {});
          break;
        case 'previous':
          Music.previousTrack();
          reply(cmd.id, {});
          break;
        case 'seek':
          Music.playerPosition = Number(cmd.secs);
          reply(cmd.id, { pos: Music.playerPosition() });
          break;
        case 'load': {
          const t = step('load:findtrack', () => findTrack(String(cmd.pid)));
          if (t === null) throw new Error('load:findtrack: no track with persistent id ' + cmd.pid);
          step('load:play', () => Music.play(t));
          reply(cmd.id, { name: t.name() });
          break;
        }
        case 'pos':
          reply(cmd.id, { pos: Music.playerPosition() });
          break;
        case 'duration': {
          let dur = 0;
          try { dur = Music.currentTrack().duration(); } catch (e) {}
          reply(cmd.id, { duration: dur });
          break;
        }
        case 'volume': {
          const v = Number(cmd.v);
          if (auroraMuted) {
            // While muted, only the saved value moves — never the sound.
            auroraSavedVol = v;
          } else {
            Music.soundVolume = v;
            auroraSavedVol = v;
          }
          reply(cmd.id, {});
          break;
        }
        case 'mute':
          auroraMuted = Boolean(cmd.m);
          if (auroraMuted) {
            Music.soundVolume = 0;
          } else {
            Music.soundVolume = auroraSavedVol;
          }
          reply(cmd.id, {});
          break;
        case 'state': {
          let state = 'unknown';
          try { state = Music.playerState(); } catch (e) {}
          reply(cmd.id, { state: state });
          break;
        }
        case 'queue_sync': {
          const pids = Array.isArray(cmd.pids) ? cmd.pids.map(String) : [];
          const r = step('mirror:window', () => mirrorWindow(pids));
          reply(cmd.id, { count: pids.length, actual: r.actual, missing: r.missing });
          break;
        }
        case 'load_in_queue': {
          // Mirror the window (from the target track forward) into the
          // playlist BEFORE playing it, then play the whole playlist —
          // Music.app starts from its first track, which is the target.
          const pids = Array.isArray(cmd.pids) ? cmd.pids.map(String) : [];
          const pid = String(cmd.pid);
          const r = mirrorWindow(pids);
          const playlist = step('load:lookup', () => Music.playlists.whose({ name: 'aurora queue' })()[0]);
          if (!playlist) throw new Error('load:lookup: aurora queue not found');
          const t = step('load:findtrack', () => playlist.tracks.whose({ persistentID: String(pid) })()[0]);
          if (!t) throw new Error('load:findtrack: no track with persistent id ' + pid + ' in aurora queue');
          step('load:play', () => Music.play(playlist));
          // The play is async — verify Music.app actually switched to the
          // target track before reporting success, or the reply lies and the
          // app keeps spinning on a stale track.
          $.NSThread.sleepForTimeInterval(1.5);
          let currentPid = '';
          try { currentPid = String(Music.currentTrack().persistentID()); } catch (e) {}
          if (currentPid !== '' && currentPid !== String(pid)) {
            throw new Error('load:verify: Music.app is playing ' + currentPid + ' instead of ' + String(pid));
          }
          reply(cmd.id, { name: t.name(), actual: r.actual, missing: r.missing });
          break;
        }
        case 'find_tracks': {
          // Resolve tracks against Music.app's library by (name, artist).
          // whose({ name }) is exact-matched; the artist filter is done
          // here (normalized) because whose({ name, artist }) is rejected
          // by JXA. Returns per-track persistent ids (null = not found).
          const jobs = Array.isArray(cmd.tracks) ? cmd.tracks : [];
          const ids = [];
          for (const job of jobs) {
            const wantName = String((job && job.name) || '').trim();
            const wantArtist = String((job && job.artist) || '').trim().toLowerCase();
            let found = null;
            if (wantName) {
              const matches = Music.libraryPlaylists[0].tracks.whose({ name: wantName })();
              for (const m of matches) {
                if (!wantArtist || String(m.artist()).trim().toLowerCase() === wantArtist) {
                  found = String(m.persistentID());
                  break;
                }
              }
            }
            ids.push(found);
          }
          reply(cmd.id, { ids: ids });
          break;
        }
        default:
          throw new Error('unknown cmd: ' + cmd.cmd);
      }
    } catch (e) {
      replyErr(cmd.id, e.message || String(e));
    }
  }
}
"#;

/// One persistent JXA process: one line per command, replies as they
/// arrive. Kill + wait + fresh on timeout/dead (retry once, same pattern
/// as the mpv driver).
struct PersistentJxa {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    reply_rx: Receiver<String>,
    reader_handle: Option<JoinHandle<()>>,
    next_id: u64,
    script_path: PathBuf,
    timeout_override: Option<Duration>,
}

fn read_replies(stdout: ChildStdout, tx: Sender<String>) {
    let reader = BufReader::new(stdout);
    for line in reader.lines() {
        match line {
            Ok(l) => {
                if tx.send(l).is_err() {
                    return;
                }
            }
            Err(_) => return,
        }
    }
}

impl PersistentJxa {
    fn spawn() -> Result<Self> {
        let script_path = std::env::temp_dir().join(format!("aurora-jxa-{}-{}.js", std::process::id(), JXA_SEQ.fetch_add(1, Ordering::Relaxed)));
        std::fs::write(&script_path, JXA_SCRIPT).context("writing persistent JXA script")?;
        let mut helper = Self::spawn_with("osascript", &["-l".to_string(), "JavaScript".to_string(), script_path.to_string_lossy().to_string()])?;
        helper.script_path = script_path;
        Ok(helper)
    }

    fn spawn_with(program: &str, args: &[String]) -> Result<Self> {
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("spawn persistent JXA")?;
        let stdin = child.stdin.take().context("persistent JXA stdin")?;
        let stdout = child.stdout.take().context("persistent JXA stdout")?;
        let (tx, rx) = channel();
        let reader = std::thread::spawn(move || read_replies(stdout, tx));
        Ok(PersistentJxa {
            child: Some(child),
            stdin: Some(stdin),
            reply_rx: rx,
            reader_handle: Some(reader),
            next_id: 0,
            script_path: PathBuf::new(),
            timeout_override: None,
        })
    }

    fn send(&mut self, cmd: &str, extra: Option<serde_json::Value>) -> Result<serde_json::Value> {
        self.next_id += 1;
        let id = self.next_id;
        let mut obj = serde_json::json!({"id": id, "cmd": cmd});
        if let Some(v) = extra {
            if let (Some(obj_map), Some(extra_map)) = (obj.as_object_mut(), v.as_object()) {
                for (k, val) in extra_map {
                    obj_map.insert(k.clone(), val.clone());
                }
            }
        }
        let line = serde_json::to_string(&obj)? + "\n";
        let stdin = self.stdin.as_mut().context("persistent JXA stdin gone")?;
        stdin.write_all(line.as_bytes())?;
        stdin.flush()?;
        // reply within the command's timeout
        let timeout = self.timeout_override.unwrap_or_else(|| timeout_for(cmd));
        loop {
            let line = match self.reply_rx.recv_timeout(timeout) {
                Ok(l) => l,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    anyhow::bail!("persistent JXA did not answer in {}s", timeout.as_secs())
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    anyhow::bail!("persistent JXA process died")
                }
            };
            let v: serde_json::Value = serde_json::from_str(line.trim()).context("parsing JXA reply")?;
            if v.get("id").and_then(|x| x.as_u64()) != Some(id) {
                continue;
            }
            if v.get("ok").and_then(|x| x.as_bool()) == Some(true) {
                return Ok(v);
            }
            let err = v.get("err").and_then(|x| x.as_str()).unwrap_or("unknown error").to_string();
            anyhow::bail!("persistent JXA: {}", err);
        }
    }

    fn kill_and_wait(&mut self) {
        if let Some(s) = self.stdin.take() {
            drop(s);
        }
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        if let Some(h) = self.reader_handle.take() {
            let _ = h.join();
        }
        let _ = std::fs::remove_file(&self.script_path);
    }
}

impl Drop for PersistentJxa {
    fn drop(&mut self) {
        self.kill_and_wait();
    }
}

pub(crate) fn osascript(script: &str) -> Result<String> {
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
    pub fn new() -> AppleDriver {
        AppleDriver { last_path: None, persistent: None }
    }

    fn spawn_helper(&mut self) -> Result<()> {
        self.persistent = Some(PersistentJxa::spawn()?);
        Ok(())
    }

    fn call(&mut self, cmd: &str, extra: Option<serde_json::Value>) -> Result<serde_json::Value> {
        let t0 = std::time::Instant::now();
        if self.persistent.is_none() {
            self.spawn_helper()?;
        }
        let res = { let p = self.persistent.as_mut().unwrap(); p.send(cmd, extra.clone()) };
        crate::metrics::histogram_observe("aurora_request_seconds", &[("source", "apple_music")], t0.elapsed().as_secs_f64(), &[0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 5.0]);
        match res {
            Ok(v) => Ok(v),
            Err(e) => {
                // Retry only on timeout or dead process. ok:false replies are
                // configuration errors — retrying would turn them into a slow
                // hang. next/previous are never retried (two different tracks
                // must not be loaded by a retried call).
                let msg = format!("{}", e);
                let ok_false = msg.starts_with("persistent JXA: ");
                // queue_sync is best-effort: a timeout must never kill or
                // respawn the JXA process (that was the skip-storm root
                // cause) and must never be retried — the queue is cosmetic.
                if ok_false || cmd == "next" || cmd == "previous" || cmd == "queue_sync" || cmd == "load_in_queue" {
                    return Err(e);
                }
                if let Some(mut p) = self.persistent.take() {
                    p.kill_and_wait();
                }
                self.persistent = Some(PersistentJxa::spawn()?);
                let p = self.persistent.as_mut().unwrap();
                p.send(cmd, extra)
            }
        }
    }
}

/// Parse a `find_tracks` reply: one persistent id per requested track
/// (`None` = not in the library).
fn parse_find_tracks_reply(v: &serde_json::Value) -> Vec<Option<String>> {
    let ids = v.get("ids").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    ids.into_iter()
        .map(|x| x.as_str().filter(|s| !s.is_empty()).map(String::from))
        .collect()
}

impl Driver for AppleDriver {
    fn name(&self) -> &'static str { "apple_music (persistent JXA)" }

    /// Resolve tracks against Music.app's library by (name, artist);
    /// the whole batch goes through a single JXA call.
    fn find_tracks(&mut self, tracks: &[(String, String)]) -> Result<Vec<Option<String>>> {
        let payload: Vec<serde_json::Value> = tracks
            .iter()
            .map(|(name, artist)| serde_json::json!({"name": name, "artist": artist}))
            .collect();
        let v = self.call("find_tracks", Some(serde_json::json!({"tracks": payload})))?;
        Ok(parse_find_tracks_reply(&v))
    }

    /// Kill and respawn the persistent JXA helper. Best effort: if the
    /// fresh spawn fails, the helper stays dead and the next call respawns
    /// it (call() respawns on timeout/dead process).
    fn respawn(&mut self) {
        if let Some(mut p) = self.persistent.take() {
            p.kill_and_wait();
        }
        if let Err(e) = self.spawn_helper() {
            eprintln!("aurora: JXA helper respawn failed: {}", e);
        }
    }

    fn load_and_play(&mut self, item: &crate::models::MediaItem) -> Result<()> {
        let id = item.music_id.as_deref().unwrap_or("").trim().to_string();
        if id.is_empty() {
            anyhow::bail!("no Music.app ID for {} — re-index with I", item.title);
        }
        self.call("load", Some(serde_json::json!({"pid": id})))?;
        self.last_path = item.file_path.clone();
        Ok(())
    }

    fn queue_sync(&mut self, pids: &[String]) -> Result<super::QueueSyncReport> {
        let report = self.call("queue_sync", Some(serde_json::json!({"pids": pids})))?;
        Ok(super::QueueSyncReport::from_json(&report))
    }

    fn load_in_queue(&mut self, item: &crate::models::MediaItem, window: &[String]) -> Result<Option<super::QueueSyncReport>> {
        let id = item.music_id.as_deref().unwrap_or("").trim().to_string();
        if id.is_empty() {
            anyhow::bail!("no Music.app ID for {} — re-index with I", item.title);
        }
        let v = self.call("load_in_queue", Some(serde_json::json!({"pid": id, "pids": window})))?;
        self.last_path = item.file_path.clone();
        Ok(Some(super::QueueSyncReport::from_json(&v)))
    }

    fn pause(&mut self) -> Result<()> {
        self.call("pause", None)?;
        Ok(())
    }

    fn resume(&mut self) -> Result<()> {
        self.call("play", None)?;
        Ok(())
    }

    fn stop(&mut self) -> Result<()> {
        self.call("stop", None)?;
        Ok(())
    }

    fn next(&mut self) -> Result<()> {
        self.call("next", None)?;
        Ok(())
    }

    fn previous(&mut self) -> Result<()> {
        self.call("previous", None)?;
        Ok(())
    }

    fn seek(&mut self, secs: f64) -> Result<()> {
        self.call("seek", Some(serde_json::json!({"secs": secs})))?;
        Ok(())
    }

    fn duration(&mut self) -> Result<f64> {
        let v = self.call("duration", None)?;
        let d = v
            .get("duration")
            .and_then(|x| x.as_f64())
            .unwrap_or(0.0);
        Ok(d)
    }

    fn position(&mut self) -> Result<f64> {
        let v = self.call("pos", None)?;
        let p = v.get("pos").and_then(|x| x.as_f64()).unwrap_or(0.0);
        Ok(p)
    }

    fn is_paused(&mut self) -> Result<bool> {
        let s = self.player_state()?;
        Ok(s != "playing")
    }

    fn player_state(&mut self) -> Result<String> {
        let v = self.call("state", None)?;
        let state = v
            .get("state")
            .and_then(|x| x.as_str())
            .unwrap_or("unknown")
            .to_string();
        Ok(state)
    }

    fn current_path(&self) -> Option<&std::path::PathBuf> {
        self.last_path.as_ref()
    }

    fn set_volume(&mut self, v: u8) -> Result<()> {
        self.call("volume", Some(serde_json::json!({"v": v})))?;
        Ok(())
    }

    fn set_mute(&mut self, m: bool) -> Result<()> {
        self.call("mute", Some(serde_json::json!({"m": m})))?;
        Ok(())
    }
}

#[cfg(test)]
mod timeout_tests {
    use super::timeout_for;
    use super::Driver;
    use std::time::Duration;

    #[test]
    fn mirror_commands_get_a_long_timeout() {
        assert_eq!(timeout_for("queue_sync"), Duration::from_secs(20));
        assert_eq!(timeout_for("load_in_queue"), Duration::from_secs(20));
    }

    #[test]
    fn light_commands_keep_a_short_timeout() {
        for cmd in ["load", "next", "previous", "pause", "resume", "stop", "respawn", "shuffle", "oneshot"] {
            assert_eq!(timeout_for(cmd), Duration::from_secs(3), "cmd: {cmd}");
        }
    }

    #[test]
    fn slow_sync_under_long_timeout_succeeds_and_keeps_the_helper() {
        use super::{AppleDriver, PersistentJxa};
        let mut driver = AppleDriver::new();
        driver.persistent = Some(PersistentJxa::spawn_with("sh", &[
            "-c".to_string(),
            r#"read l; sleep 4; echo '{"id":1,"ok":true}'"#.to_string(),
        ]).unwrap());
        let pid_before = driver.persistent.as_ref().unwrap().child.as_ref().unwrap().id();
        let report = driver.queue_sync(&["PID_A".to_string()]).unwrap();
        let pid_after = driver.persistent.as_mut().unwrap().child.as_ref().unwrap().id();
        assert_eq!(pid_before, pid_after, "a sync under the long timeout must not respawn");
        assert_eq!(report.missing, Vec::<String>::new());
    }

    #[test]
    fn dead_helper_errors_and_keeps_the_child_alive() {
        use super::{AppleDriver, PersistentJxa};
        let mut driver = AppleDriver::new();
        driver.persistent = Some(PersistentJxa::spawn_with("sh", &[
            "-c".to_string(),
            "cat >/dev/null".to_string(),
        ]).unwrap());
        let pid = driver.persistent.as_ref().unwrap().child.as_ref().unwrap().id();
        driver.persistent.as_mut().unwrap().timeout_override = Some(Duration::from_millis(500));
        let err = driver.queue_sync(&["PID_A".to_string()]).unwrap_err();
        assert!(err.to_string().contains("did not answer"), "err: {err}");
        let helper = driver.persistent.as_mut().unwrap();
        let child = helper.child.as_mut().unwrap();
        assert_eq!(child.id(), pid, "the dead-helper error must not respawn");
        assert!(child.try_wait().unwrap().is_none(), "queue_sync must not kill the helper");
    }
}

#[cfg(test)]
mod find_tracks_parse_tests {
    use super::parse_find_tracks_reply;

    #[test]
    fn parses_valid_ids_and_nulls() {
        let v = serde_json::json!({"id": 7, "ids": ["PID-A", null, "PID-C", ""]});
        assert_eq!(
            parse_find_tracks_reply(&v),
            vec![Some("PID-A".to_string()), None, Some("PID-C".to_string()), None]
        );
    }

    #[test]
    fn missing_ids_key_yields_empty() {
        assert_eq!(parse_find_tracks_reply(&serde_json::json!({})), Vec::<Option<String>>::new());
    }

    #[test]
    fn ids_not_an_array_yields_empty() {
        let v = serde_json::json!({"ids": "PID-A"});
        assert_eq!(parse_find_tracks_reply(&v), Vec::<Option<String>>::new());
    }
}
