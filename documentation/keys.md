# Keys

## Keybindings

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
| : theme <name> | apply a theme (see [configuration](configuration.md)) |
| t | toggle selection mode (first press selects the cursor track and anchors; arrows extend the range; press again to finish) |
| Shift+Up / Shift+Down | select the current track and move up/down |
| Y | copy the selection |
| C | clear the selection |
| p / P | add the selection (to a playlist) / paste the copied batch |
| w | save queue as a playlist |
| 1 / 2 / 3 | collapse / expand sidebar / library / now playing |
| ctrl+l | lock the UI (auto-locks after `auto_lock_secs` seconds of inactivity when configured) |
| q / Ctrl-C | quit |

All bindings are configurable in `~/.config/aurora/config.toml` under `[keys]`
(see [configuration](configuration.md)); `aurora --print-config` prints the
effective config.

## Visualizer

`visualizer` in config has three styles:

- **`"highres"`** (default) — the aurora rendered as a real-pixel image via
  kitty graphics (falls back to the half-block aurora in tmux/halfblocks
  terminals)
- **`"aurora"`** — the half-block aurora curtains in the art pane
- **`"waves"`** — the original pre-rework ribbon visualizer

A thin aurora ribbon is always drawn under the title bar regardless of style or
backend.

## Media keys

Next/previous are handled for local playback (mpv IPC) and Apple Music (via
Music.app's `aurora queue` mirror). Previous restarts the current track from
the beginning when it has been playing more than 3 seconds, otherwise returns
to the previous track.

On macOS, aurora can also take over the hardware media keys itself with a
`CGEventTap` (see `[media_keys]` in [configuration](configuration.md)):
play/pause/next/previous (and fast/rewind) drive aurora directly instead of
Music.app. The tap needs the Accessibility permission — see
[code signing](code-signing.md). If the tap cannot be created the status line
says so and aurora runs with the plain keybind path — that is not fatal.
