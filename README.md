# aurora

Unified macOS TUI music player for **Apple Music** and **local files**, with a
single "single source of truth" library, a drift-resistant predictive clock,
and an asynchronous, crushed-pixel artwork renderer.

## Quick start

```bash
cargo build --release
./target/release/aurora
```

On first run the app starts an indexer in the background, scans `~/Music` by
default (local files via `ffprobe`), and populates a local SQLite cache at
`~/.local/share/aurora/aurora.db`.

Helper flags:

```bash
./target/release/aurora --selftest      # headless sanity checks
./target/release/aurora --draw-once     # single frame, no interactive mode
./target/release/aurora --mpv-smoke      # exercise the mpv driver headlessly
./target/release/aurora --no-apple      # skip Apple Music indexing
./target/release/aurora --dirs ~/Music,~/Documents/Audio
```

## Keys

| key | action |
|---|---|
| ↑/↓ or j/k | move selection |
| PgUp/PgDn | move a page |
| g / G (home/end) | top / bottom |
| ← / → | move drill or section (Songs / Artists / Albums) |
| Enter | play selected track (first track for album/artist) |
| s | cycle sort order |
| / | search |
| / in artists, albums, playlists | search that list; enter opens the match |
| Space | pause / resume |
| [ / ] | seek ∓10s |
| n/N, b/p | next / previous track |
| S | shuffle (off by default) |
| R | cycle repeat (off → all → one) |
| v | toggle visualizer |
| y | lyrics: off → mini → full (only when the song has lyrics) |
| i / I | incremental / full re-index |
| r | refresh library view |
| ? | help overlay |
| Shift+Enter / o | song menu (go to, queue, playlists, lyrics, track info) |
| : | command palette (all actions) |
| : set-apple-token | store the Apple lyrics token (palette only) |
| : theme <name> | apply a theme (preset or user file: `default`, `nord`, `gruvbox-dark`, `tokyo-night`, `matcha-dark-sea`, plus `dracula`, `solarized-dark`, `catppuccin-mocha`, `one-dark`, `kanagawa`, `everforest-dark`, `btop`, `btop-highcontrast`, `github-light`, `solarized-light`, `one-light`, `gruvbox-light` and `catppuccin-latte` — every preset also has a `<name>_transparent` variant with no background — or a name in `~/.config/aurora/themes/<name>.toml`). Note: `btop` and `btop-highcontrast` are btop-style Aurora presets, not official upstream themes — the RGB tables in `src/theme.rs` differ from btop's built-in Default and TTY tables |
| t | toggle selection mode (first press selects the cursor track and anchors; arrows extend the range; press again to finish) |
| Shift+Up / Shift+Down | select the current track and move up/down |
| Y / P | copy / add the selection (or copied batch) to a playlist |
| w | save queue as a playlist |
| 1 / 2 / 3 | collapse / expand sidebar / library / now playing |
| Q or Ctrl-C | quit |

The `visualizer` option in config has three styles: `"highres"` (default) —
the aurora rendered as a real-pixel image via kitty graphics (falls back to
the half-block aurora in tmux/halfblocks terminals); `"aurora"` — the
half-block aurora curtains in the art pane; `"waves"` — the original
pre-rework ribbon visualizer. A thin aurora ribbon is always drawn under the
title bar regardless of style or backend.

Media keys — next/previous are handled for local playback (mpv IPC) and
Apple Music (via Music.app's `aurora queue` mirror). Previous restarts the
current track from the beginning when it has been playing more than 3
seconds, otherwise returns to the previous track.

All bindings are configurable in `~/.config/aurora/config.toml` under
`[keys]` (see below). `aurora --print-config` prints the effective config
(defaults merged with yours).

### Jump to letter

Press the **jump modifier + a letter** to jump to the first row in the
current list starting with that letter (case-insensitive, headers skipped,
Cursor and viewport move together; no match leaves the cursor alone).
Applies to song titles in Songs / track drill-ins, album names in Albums,
artist names in Artists and playlist names in Playlists — not the queue.
By default the modifier is Alt/Option (terminals deliver Option as
`KeyModifiers::ALT`); change it under `[keys]`:

```toml
[keys]
"jump-to-letter" = ["ctrl"]   # rebind the jump modifier ("meta"/"option" aliases work)
```

An empty list unbinds the jump (`"jump-to-letter" = []`).

## Config

`~/.config/aurora/config.toml` (all optional):

```toml
local_dirs = ["~/Music"]        # local scan dirs
exclude_dirs = ["~/Music/Samples"]  # excluded sub-dirs (any "Samples" segment is skipped too)
index_apple_music = true        # scan Apple Music too

visualizer = "highres"         # "highres" (kitty graphics) | "aurora" (half-blocks) | "waves" (original ribbons)
art_protocol = "auto"          # "auto" | "kitty-classic" | "halfblocks" | "ratatui"

[keys]                          # override any binding; see `aurora --print-config`
"quit" = ["q"]                  # keep / change keys (action name, not a key)
"index" = ["F5"]                # re-bind the re-index key
"move-up" = []                  # unbind (empty list) — any combination of modifiers:
"toggle-pause" = ["alt+space"]  # "alt+", "ctrl+", "shift+", "meta+", "option+" prefixes

[theme]                         # whole-UI background: "default" (terminal) or "#rrggbb"
background = "default"        # whole-UI background ("default" = terminal, or "#rrggbb")
```

Reload with `r` if the file changes while aurora is running.

## Architecture

Before committing: `scripts/check.sh` (build, clippy `-D warnings`, tests).
Regenerate snapshot goldens after an intended UI change: `AURORA_BLESS=1 cargo test --release snap_`.

- **Driver-Based Orchestrator** — `src/driver/`. `Driver` is the single
  abstraction. `apple.rs` drives Music.app via `osascript`; `local.rs` spawns
  mpv headless (`--idle=yes`) with `--input-ipc-server` and speaks
  newline-delimited JSON IPC.
- **Indexer** (`src/indexer.rs`) — background thread. Local files: walk dirs
  (symlink-safe), extract metadata with `ffprobe`, embedded art via `ffmpeg`.
  Apple Music: chunked `osascript` passes (200 tracks each, per-track
  on-error for URL tracks).
  Batches of ~100 items stream into the UI as they're indexed, so the list
  fills up progressively; stale local files are removed once the index
  completes. Artwork is saved to `~/.cache/aurora/art/` (or `art_cache_dir` in config).
- **Player core** (`src/player.rs`) — a dedicated thread owns both drivers.
  The UI sends commands (`LoadAndPlay`, `Pause`, `Resume`, `Seek`, `Shutdown`)
  over a channel and receives events (`Loaded`, `Snapshot`, `TimePos`,
  `PauseChanged`, `Duration`, `TrackEnd`, `AppleState`, `Error`). Local
  playback: a second mpv IPC connection streams `time-pos`/`pause`/`duration`
  events and the `end-file` marker. Apple Music: commands stay one-shot
  `osascript` (it cannot hold a script alive waiting on stdin) while a
  persistent long-lived osascript watcher streams position/duration/state every
  ~1s. The first Apple tick is the playback confirmation; subsequent ticks are a
  hard sync every ~1s.
- **Predictive clock** (`src/orchestrator.rs`) — renders
  `estimated_position()` from a system-clock estimate; hard syncs are driven by
  player-core events (mpv events / Apple watcher ticks) rather than a wall-clock
  interval.
- **Crushed-pixel art renderer** (`src/art.rs`) — nearest-neighbor downsample
  + quantized palette (8 levels/channel) + full-block `█` cells (NOT a
  half-block renderer). Rendering happens on a background thread; the
  last-good grid stays on screen until the new one lands. The visualizer —
  animated aurora curtains + twinkling stars in the art pane — is drawn
  directly with ratatui cells (no image pipeline) while audio plays; `v`
  toggles to the artwork. It has three styles (`visualizer` in config, default
  `"highres"`): `"highres"` renders a real-pixel RGBA image of the aurora and
  shows it through the kitty graphics pipeline (its own image id, id 8 — the
  art pane uses id 7); `"aurora"` is the current half-block aurora curtains
  in the art pane; `"waves"` is the original pre-rework ribbon visualizer.
  Either way, a thin aurora ribbon is drawn in the title bar at all times;
  while paused or idle it freezes and dims (like the art-pane aurora).
- **Data layer** (`src/db.rs`) — SQLite (bundled, no external dependency) with
  the spec schema: `media_items` / `playlists` / `playlist_items`.
- **TUI** (`src/app/`) — ratatui/crossterm, three-pane layout: library list,
  artwork, details + progress bar.
  - `mod.rs` (App state)
  - `draw.rs` + `visualizer.rs` (rendering)
  - `input.rs` (keys, mouse, dispatch)
  - `playback.rs` + `events.rs` (player commands and events)
  - `queue_ops.rs`
  - `index.rs`
  - `media.rs` (art, lyrics, kitty)
  - `util.rs`
- **Lyrics** (`src/lyrics.rs`) — local `.lrc` or embedded tag; Apple Music
  fetched from the signed-in web-player API (TTML, cached forever in the
  `lyrics` table; set the `media-user-token` cookie with the
  `set-apple-token` palette action).

## Configuration

`~/.config/aurora/config.json` (optional, all fields optional):

```json
{
  "local_dirs": ["~/Music"],
  "exclude_dirs": ["~/Music/Samples"],
  "index_apple_music": true,
  "db_path": "~/.local/share/aurora/aurora.db",
  "art_cache_dir": "~/.cache/aurora/art"
}
```

Note: a leading `~/` is expanded (both `local_dirs` and `exclude_dirs`).

## Known limitations (MVP)

- Queue view (S/R/x/A/a/K/J) and save-queue-as-playlist (w) are supported;
  Playlists view (right section) lists local playlists and drills into them;
  Apple playlists are indexed read-only.


- Apple Music tracks can be played, but artwork is not available through
  AppleScript; the UI shows a placeholder grid for them.
- The AppleScript driver (`tell application "Music"`) assumes the Music app is
  reachable and that the track with matching name+artist exists.
- Apple Music indexing emits batches and is streamed in progressively (no
  cap); local scanning streams in batches as well.
  session in an automated harness in this sandbox — only the headless smoke
  tests above.

## Design decisions

- Rust + ratatui for the TUI, SQLite (bundled) for the cache, `image` for
  downsampling, `ffprobe`/`ffmpeg` for local metadata + embedded art,
  `osascript` for Music.app, mpv IPC for local playback.
- The UI reads exclusively from the local cache: it never blocks on
  AppleScript or the filesystem during render.
