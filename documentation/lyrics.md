# Lyrics

![Lyrics line over the progress bar](screenshot-lyrics.png)

Lyrics come from two sources, merged by the cache:

- **Local files** — a sibling or embedded `.lrc` tag (embedded tags via `lofty`).
- **Apple Music** — fetched from the signed-in web-player API (TTML), cached
  forever in the `lyrics` table. Set the `media-user-token` cookie with the
  `: set-apple-token` palette action.

Press `y` to cycle `off → mini → full` (only when the song has lyrics). The
current line is shown over the progress bar while the song plays; the full
view renders the whole song in the now-playing panel.

## Artwork & visualizer (the right pane)

The art pane renders the current track's artwork while paused or idle, and
the visualizer while audio plays.

### Artwork

The crushed-pixel art renderer (`src/art.rs`) is nearest-neighbor downsample
+ quantized palette (8 levels per channel) + full-block `█` cells — not a
half-block renderer. Rendering happens on a background thread; the last-good
grid stays on screen until the new one lands. Artwork is stored under
`~/.cache/aurora/art/` (`art_cache_dir` in [configuration](configuration.md)
overrides it).

### Visualizer

Three styles (`visualizer` in config, default `highres`):

| style | rendering |
|---|---|
| `highres` (default) | real-pixel RGBA image of the aurora, drawn via the kitty graphics pipeline (its own image id, id 8 — the art pane uses id 7) |
| `aurora` | the half-block aurora curtains drawn with ratatui cells in the art pane |
| `waves` | the original pre-rework ribbon visualizer |

In every case a thin aurora ribbon is drawn in the title bar — freezing and
dimming while paused or idle, the same way as the art pane. See
[keys](keys.md) for the `v` toggle and the full keybind list.
