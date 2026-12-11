# Architecture

Before committing: `scripts/check.sh` (build, clippy `-D warnings`, tests).
Regenerate snapshot goldens after an intended UI change:
`AURORA_BLESS=1 cargo test --release snap_`.

## Driver-based orchestrator

`src/driver/`. `Driver` is the single abstraction. `apple.rs` drives Music.app
via `osascript`; `local.rs` spawns mpv headless (`--idle=yes`) with
`--input-ipc-server` and speaks newline-delimited JSON IPC.

## Indexer

`src/indexer.rs` — background thread. Local files: walk dirs (symlink-safe),
extract metadata and embedded art in-process via `lofty` (no ffprobe/ffmpeg
subprocess). Apple Music: chunked `osascript` passes (200 tracks each,
per-track on-error for URL tracks).

Batches of ~100 items stream into the UI as they're indexed, so the list fills
up progressively; stale local files are removed once the index completes.
Artwork is saved to `~/.cache/aurora/art/` (or `art_cache_dir` in config).

## Player core

`src/player.rs` — a dedicated thread owns both drivers. The UI sends commands
(`LoadAndPlay`, `Pause`, `Resume`, `Seek`, `Shutdown`) over a channel and
receives events (`Loaded`, `Snapshot`, `TimePos`, `PauseChanged`, `Duration`,
`TrackEnd`, `AppleState`, `Error`). Local playback: a second mpv IPC connection
streams `time-pos`/`pause`/`duration` events and the `end-file` marker. Apple
Music: commands stay one-shot `osascript` (it cannot hold a script alive
waiting on stdin) while a persistent long-lived osascript watcher streams
position/duration/state every ~1s. The first Apple tick is the playback
confirmation; subsequent ticks are a hard sync every ~1s.

## Predictive clock

`src/orchestrator.rs` — renders `estimated_position()` from a system-clock
estimate; hard syncs are driven by player-core events (mpv events / Apple
watcher ticks) rather than a wall-clock interval.

## Crushed-pixel art renderer

`src/art.rs` — nearest-neighbor downsample + quantized palette (8 levels/channel)
+ full-block `█` cells (NOT a half-block renderer). Rendering happens on a
background thread; the last-good grid stays on screen until the new one lands.
The visualizer — animated aurora curtains + twinkling stars in the art pane —
is drawn directly with ratatui cells (no image pipeline) while audio plays;
`v` toggles to the artwork. See [lyrics & artwork](lyrics.md) for the three
visualizer styles (`highres` / `aurora` / `waves`) and their backends.

## Data layer

`src/db.rs` — SQLite (bundled, no external dependency) with the spec schema:
`media_items` / `playlists` / `playlist_items`.

`media_items` carries `disc_no` / `track_no` (1-based; null = unset) and a
`track_no_reindex_pending` one-time migration flag drives a full re-read after
upgrades.

## TUI

`src/app/` — ratatui/crossterm, three-pane layout: library list, artwork,
details + progress bar.

- `mod.rs` (App state)
- `draw.rs` + `visualizer.rs` (rendering)
- `input.rs` (keys, mouse, dispatch)
- `playback.rs` + `events.rs` (player commands and events)
- `queue_ops.rs` (queue edits)
- `index.rs` (background indexer + stale removal)
- `media.rs` (art, lyrics, kitty)
- `search.rs` (catalog search overlay)
- `menu.rs` (context menus)
- `recovery.rs` (loss-of-control detection + recovery ladder)
- `snapshots.rs` (snapshot golden tests)
- `util.rs`

(Lyrics rendering is documented in [lyrics](lyrics.md).)
