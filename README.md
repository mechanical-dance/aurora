# aurora

Unified macOS TUI music player for **Apple Music** and **local files**, with a
single "single source of truth" library, a drift-resistant predictive clock,
and an asynchronous, crushed-pixel artwork renderer.

## Installation

Requires macOS and a terminal (kitty or a halfblock-capable terminal for the
default high-resolution visualizer — the half-block aurora and ratatui
fallbacks work in any terminal). External tools used at runtime:

- **local playback and artwork** — `mpv` and `ffprobe` (from ffmpeg/libav)
- **Apple Music** — `osascript` and the installed Music.app (`Music`)
- **image/art pipeline** — the `kitty` graphics protocol for the `highres`
  visualizer (falls back automatically in other terminals)

Build and verify:

```bash
cargo build --release
./target/release/aurora --selftest      # headless sanity checks
```

On first run the app starts an indexer in the background, scans `~/Music` by
default (local files via `ffprobe`), and populates a local SQLite cache at
`~/.local/share/aurora/aurora.db`.

## Code signing

Aurora's media-key tap (`CGEventTap`, enabled by default — see `[media_keys]`
in the config table below) needs the Accessibility permission, and that
grant is tied to the binary's **code signature**. That is the whole reason a
signed binary matters here.

What the two signing options mean:

- **Ad-hoc** (`./scripts/sign.sh`) — free, no account. `codesign --sign -`
  self-signs the binary. The grant for the tap works, but the signature is
  recomputed from the binary's contents on every build, so after each rebuild
  the user may be asked to re-allow the tap in System Settings → Privacy &
  Security → Accessibility. Fine for local/FOSS development.
- **Developer ID** (`./scripts/sign.sh --developer-id "<identity>"`, or
  `AURORA_SIGN_IDENTITY=<identity> ./scripts/sign.sh`) — the signature is
  stable across rebuilds and releases, so the Accessibility grant survives
  them. Requires the paid Apple Developer Program ($99/yr) and a *signed*
  binary; distribution to other machines also needs notarization
  (`xcrun notarytool submit … --staple`), which needs the same account and
  credentials. This is the stable-signature path
  the media-key notes (`docs/ref/nowplaying-spike.md`) recommend.

There is no free way to get an Apple Developer ID; ad-hoc is the honest
FOSS default option. Notarization and shipping to the world is a release
decision for the releaser, not a default for local builds.

## Quick start

```bash
cargo build --release
./target/release/aurora
```

Helper flags:

```bash
./target/release/aurora --selftest      # headless sanity checks
./target/release/aurora --draw-once     # single frame, no interactive mode
./target/release/aurora --mpv-smoke      # exercise the mpv driver headlessly
./target/release/aurora --no-apple      # skip Apple Music indexing
./target/release/aurora --no-local      # skip local file indexing
./target/release/aurora --dirs ~/Music,~/Documents/Audio
./target/release/aurora --print-config  # print the effective config as TOML and exit
```

## Keys

| key | action |
|---|---|
| ↑/↓ or j/k | move selection |
| PgUp/PgDn | move a page |
| g / G (home/end) | top / bottom |
| ← / → | move drill or section (Songs / Artists / Albums / Playlists / Queue) |
| Enter | play selected track (first track for album/artist) |
| s | cycle sort order — inside an album drill this is Track order first (track/disc, unnumbered tracks after) |
| / | search (top matches first — exact-name matches are listed in a dedicated block) |
| / in artists, albums, playlists | search that list; enter opens the match |
| Space | pause / resume |
| [ / ] | seek ∓10s |
| n / N, b | next / previous track (previous restarts the current track when it has played more than 3 s) |
| S | shuffle (off by default) |
| R | cycle repeat (off → all → one) |
| a / A | add to queue / play next |
| x | remove the selected track from the queue |
| K / J | move the selected track up / down in the queue |
| = / - | volume up / volume down |
| m | mute / unmute |
| v | toggle visualizer |
| y | lyrics: off → mini → full (only when the song has lyrics) |
| i / I | incremental / full re-index |
| r | refresh library view |
| ? | help overlay |
| o | song menu (go to, queue, playlists, lyrics, track info) |
| : | command palette (all actions) |
| : set-apple-token | store the Apple lyrics token (palette only) |
| : search [-song\|-album\|-artist] <query> | search the upstream catalogs (Apple Music + YouTube Music) and add results to the library (palette only); the flag filters hits by kind |
| : theme <name> | apply a theme (preset or user file: `default`, `nord`, `gruvbox-dark`, `tokyo-night`, `matcha-dark-sea`, plus `dracula`, `solarized-dark`, `catppuccin-mocha`, `one-dark`, `kanagawa`, `everforest-dark`, `btop`, `btop-highcontrast`, `github-light`, `solarized-light`, `one-light`, `gruvbox-light` and `catppuccin-latte` — every preset also has a `<name>_transparent` variant with no background — or a name in `~/.config/aurora/themes/<name>.toml`). Note: `btop` and `btop-highcontrast` are btop-style Aurora presets, not official upstream themes — the RGB tables in `src/theme.rs` differ from btop's built-in Default and TTY tables |
| t | toggle selection mode (first press selects the cursor track and anchors; arrows extend the range; press again to finish) |
| Shift+Up / Shift+Down | select the current track and move up/down |
| Y | copy the selection |
| C | clear the selection |
| p / P | add the selection (to a playlist) / paste the copied batch |
| w | save queue as a playlist |
| 1 / 2 / 3 | collapse / expand sidebar / library / now playing |
| ctrl+l | lock the UI (auto-locks after `auto_lock_secs` seconds of inactivity when configured) |
| q / Ctrl-C | quit |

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

On macOS, aurora can also take over the hardware media keys itself with a
`CGEventTap` (see `[media_keys]` below): the play/pause/next/previous (and
fast/rewind) keys drive aurora directly instead of Music.app, which needs
the Accessibility permission. If the tap cannot be created the status line
says so and aurora runs with the plain keybind path — that is not fatal.

All bindings are configurable in `~/.config/aurora/config.toml` under
`[keys]` (see below). `aurora --print-config` prints the effective config
(defaults merged with yours).

## Catalog search

`: search` opens a search box and queries the upstream catalogs — Apple Music
(amp-api) and YouTube Music (ytmusicapi-style endpoints) — in one background
search. YouTube Music needs no auth; Apple Music uses the bearer token from
the `set-apple-token` palette action (or the token cached from a prior
search). Type at least 2 characters (results are dropped after every keystroke
and re-fetched ~350 ms after you stop); Enter adds the selected hit to the
library, Esc closes the overlay.

Add a kind flag to filter the hits while typing: `: search -song <query>`,
`: search -album <query>` or `: search -artist <query>` (optionally without a
query — the flag is kept as a filter). The active flag is shown in the overlay
title (`: search (songs)`, `: search (albums)`, `: search (artists)`).

Hits show kind (`song` / `album` / `artist`), a source tag (`[apple]` /
`[ytm]`), title and artist, with an `[in library]` marker for hits that
already exist. The top hits of each source are interleaved (Apple Music
first), then the rest follow in Apple-first order — YouTube Music returns
lots of non-music junk, so its deeper hits rank below Apple Music's hits.

Enter adds the selected hit to the library; Shift+Enter opens a per-hit
context menu over the overlay. Song hits add immediately
(`yt:<videoId>` / the Apple catalog id). Album hits fetch their tracks in
the background and add each one (skips existing ones) — and if every track
is already in the library, the album opens in the library instead of
silently skipping. Artist hits open the artist-explore view (see below).

Apple Music adds also write to the real Apple Music library (iCloud/web
library, `amp-api.music.apple.com`) — the song or album lands in the
user's Apple Music library via `POST /v1/me/library?ids[songs]=<id>` /
`?ids[albums]=<id>` (verified 2026-12-10: 202 Accepted for a song and an album already in the library). This is separate
from aurora's local library and from Music.app resolution: the song is
added to aurora's library only when Music.app lists it. One add at a time;
the completion (or honest failure) shows on the title bar as a notice.
YouTube Music hits only touch the local library — YouTube Music has no
cloud library endpoint here.

The completion (or an honest failure) shows on the title bar as a notice
for a few seconds, then it fades; a successful add also re-scans the
library so the added album shows up without a restart or manual index.
While the artist-explore view is open the title bar keeps a persistent
`◂ catalog: <artist>` context segment, so the list is never ambiguous.
The footer hints match the context: in the catalog view only `esc back`,
`enter add` (on song rows; `enter collapse` on album headers) and `↑↓ move` are
shown, and while the context menu is open only its own keys (`move` / `enter select` / `esc close`).

The shift+enter context menu offers: **add to library**, **add album to
library** (song hits — resolves song → album and fetches the album's
tracks), **explore artist (catalogs)** and **view artist in library**.

### Artist explore view

Artist hits (Enter), the context-menu **explore artist** entry, and the
library's `explore artist (catalogs)` context-menu entry all open the
artist-explore view: the library navigates to the Artists section, drills
the artist, and is backed by the catalog instead of the library's rows.
The background worker fetches the artist's albums and top songs from
Apple Music + YouTube Music (deduped) and renders them exactly like the
regular artist drill — albums sorted chronologically, collapsible at the
album name, with the year in parentheses (`Diamond Life (1984)`). Enter on
a song adds it to the library; Esc or Left closes the view and restores
the library.

Added tracks are shown in the Songs section and play like any other library
track: YouTube Music tracks drive through the YouTube Music driver (mpv +
yt-dlp) and show their thumbnail; Apple Music tracks keep their catalog id,
so Apple Music art and credits work for them. YouTube Music song hits added
this way carry their video id and thumbnail URL, matching what the indexed
library rows carry.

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

`~/.config/aurora/config.toml` (all optional; a legacy `config.json` is still
read when the TOML file is absent):

```toml
local_dirs = ["~/Music"]        # local scan dirs
exclude_dirs = ["~/Music/Samples"]  # excluded sub-dirs (any "Samples" segment is skipped too)
index_apple_music = true        # scan Apple Music too
radio_autoplay = false          # top the queue up with YouTube Music `next` songs when it runs low (default false — the queue ends at the end)

visualizer = "highres"         # "highres" (kitty graphics) | "aurora" (half-blocks) | "waves" (original ribbons)
art_protocol = "auto"          # "auto" | "kitty-classic" | "halfblocks" | "ratatui"
auto_lock_secs = 0              # lock the UI after this many seconds without input (0 = off)

[keys]                          # override any binding; see `aurora --print-config`
"quit" = ["q"]                  # keep / change keys (action name, not a key)
"index" = ["F5"]                # re-bind the re-index key
"move-up" = []                  # unbind (empty list) — any combination of modifiers:
"toggle-pause" = ["alt+space"]  # "alt+", "ctrl+", "shift+", "meta+", "option+" prefixes
"jump-to-letter" = ["ctrl"]     # rebind the jump modifier ("meta"/"option" aliases work) or [] to unbind

[theme]                         # whole-UI background: "default" (terminal) or "#rrggbb"
background = "default"        # whole-UI background ("default" = terminal, or "#rrggbb")

[apple]
reclaim = "auto"               # rung-3 control ladder: "auto" (default) = restart Music.app
                               # in the background when it stops mirroring the queue;
                               # "manual" = never restart automatically (status line + palette
                               # command instead)

[media_keys]
enabled = true                 # system media-key tap (macOS): F7/F8/F9-style keys drive
                               # Aurora directly (play/pause, next, previous) instead of
                               # Music.app. Needs the Accessibility permission —
                               # System Settings → Privacy & Security → Accessibility —
                               # or the tap is skipped and Aurora runs with the plain keybinds.
                               # Default true; set false to disable entirely.
```

Paths in `local_dirs` / `exclude_dirs` expand a leading `~/`. Reload with `r`
if the file changes while aurora is running. `aurora --print-config` prints
the effective config (defaults merged with yours).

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
  `media_items` carries `disc_no` / `track_no` (1-based; null = unset) and a
  `track_no_reindex_pending` one-time migration flag drives a full re-read
  after upgrades.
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

## Configuration (path fields)

`local_dirs` / `exclude_dirs` / `db_path` / `art_cache_dir` / `log_path` /
`telemetry_path` can all be set in `~/.config/aurora/config.toml` (all
optional). A leading `~/` is expanded in `local_dirs` / `exclude_dirs`. See
`aurora --print-config` for the effective values and the effective config with
defaults merged in.

## Known limitations

- Interactive playback has been verified on local files (mpv) and, by
  design, on Apple Music; Music.app actions are driven through
  `osascript` and are not exercised against a live Music.app in this test
  suite — only headless smoke tests and scratch/fake-driver tests run here.
  Live checks are recorded in `docs/LIVE-CHECKS.md` (user-run).
- Apple Music tracks can be played, but artwork is not available through
  AppleScript; the UI shows a placeholder grid for them.
- The AppleScript driver (`tell application "Music"`) assumes the Music app is
  reachable and that the track with matching name+artist exists.
- Apple playlists are indexed read-only; local playlists and the queue can be
  created, edited, and saved (S/R/x/A/a/K/J, w).
- Track numbers (`disc_no`/`track_no`) come from the tag data inside the
  files (embedded tags via `lofty`) and from Apple Music's per-track `track`/
  `disc` metadata; songs without them are shown after numbered tracks inside
  album drill-ins (and Title order everywhere else).
- Local files use `ffprobe`/`ffmpeg` at index time; Apple Music uses `osascript`.

## Design decisions

- Rust + ratatui for the TUI, SQLite (bundled) for the cache, `image` for
  downsampling, `ffprobe`/`ffmpeg` for local metadata + embedded art,
  `osascript` for Music.app, mpv IPC for local playback.
- The UI reads exclusively from the local cache: it never blocks on
  AppleScript or the filesystem during render.

## License

Aurora is released under the MIT License. See [LICENSE](LICENSE).

The YouTube Music parsers in `src/ytm/parse/` are ported from
[ytmusicapi](https://github.com/sigma67/ytmusicapi) (MIT licensed, copyright
(c) 2026 sigma67); the upstream MIT notice is reproduced in [NOTICE](NOTICE).
Fixture data under `tests/ytm/` is not included in this repository.
