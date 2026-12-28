# aurora

**Unified macOS TUI music player for Apple Music, YouTube Music and local files.**
A single "single source of truth" library, a drift-resistant predictive clock,
and an asynchronous, crushed-pixel artwork renderer — all on your own machine,
no datacenter required.

<p align="center">
  <img src="documentation/screenshot-now-playing.png" alt="Aurora — browse pane, album drill-in, now playing panel, progress bar" width="900">
</p>

## Quick start

```bash
cargo build --release
./target/release/aurora --selftest      # headless sanity checks
./target/release/aurora                  # launch (bare binary)

# Or package as a proper .app — the one-click Accessibility prompt appears
# and aurora shows up in System Settings → Privacy & Security → Accessibility:
./scripts/bundle.sh
open dist/aurora.app
```

Requires macOS, `mpv` for local playback, the Music.app and `osascript` for Apple Music,
and the `kitty` graphics protocol for the default high-resolution visualizer.

## Documentation

| | |
|---|---|
| [Getting started](documentation/getting-started.md) | requirements, build & verify, first run |
| [Code signing](documentation/code-signing.md) | ad-hoc vs Developer ID, and why the tap needs a signature |
| [Keys](documentation/keys.md) | keybindings, visualizer styles, media keys |
| [Lyrics & artwork](documentation/lyrics.md) | lyrics sources, cached TTML, the three visualizer styles |
| [Catalog search](documentation/catalog-search.md) | searching Apple Music + YouTube Music, artist explore, jump to letter |
| [Configuration](documentation/configuration.md) | TOML config, themes, path fields, reload |
| [Architecture](documentation/architecture.md) | drivers, indexer, player core, data layer, TUI |
| [Known limitations](documentation/known-limitations.md) | and design decisions |
| [License](documentation/license.md) | MIT, plus upstream attribution |

## Credits

Developed with love by **mechanical-dance** and **inkling 2 mini**.

See [CHANGELOG.md](CHANGELOG.md) for released versions.
