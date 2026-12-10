# Getting started

Aurora is a **macOS** TUI music player for **Apple Music** and local files.
It needs a terminal — the default high-resolution visualizer wants kitty or
a halfblock-capable terminal; the half-block aurora and the ratatui fallback
work anywhere.

## Requirements

External tools, used at runtime:

- **local playback and artwork** — `mpv` and `ffprobe` (from ffmpeg/libav)
- **Apple Music** — `osascript` and the installed Music.app (`Music`)
- **image/art pipeline** — the `kitty` graphics protocol for the `highres`
  visualizer (falls back automatically in other terminals)

## Build and verify

```bash
cargo build --release
./target/release/aurora --selftest      # headless sanity checks
```

## First run

On first launch aurora starts an indexer in the background, scans `~/Music`
by default (local files via `ffprobe`), and populates a local SQLite cache at
`~/.local/share/aurora/aurora.db`. The list fills in progressively — it never
blocks the UI.

## Recommended flags

```bash
./target/release/aurora --selftest      # headless sanity checks
./target/release/aurora --draw-once     # single frame, no interactive mode
./target/release/aurora --mpv-smoke     # exercise the mpv driver headlessly
./target/release/aurora --no-apple      # skip Apple Music indexing
./target/release/aurora --no-local      # skip local file indexing
./target/release/aurora --dirs ~/Music,~/Documents/Audio
./target/release/aurora --print-config  # print the effective config as TOML and exit
```
