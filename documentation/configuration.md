# Configuration

`~/.config/aurora/config.toml` (all optional; a legacy `config.json` is still
read when the TOML file is absent):

```toml
local_dirs = ["~/Music"]          # local scan dirs
exclude_dirs = ["~/Music/Samples"] # excluded sub-dirs (any "Samples" segment is skipped too)
index_apple_music = true           # scan Apple Music too
index_youtube_music = true       # scan YouTube Music too (playlists, playback, catalog)
ytm_auth = "~/.config/aurora/ytm-headers.json"  # JSON string or path: header file
                                  # holding the bare __Secure-3PAPISID value
                                  # (mode 0600, never committed). Unset = logged-out
                                  # index; library/history need it
radio_autoplay = false             # top the queue up with YouTube Music `next` songs when it runs low (default false — the queue ends at the end)

visualizer = "highres"             # "highres" (kitty graphics) | "aurora" (half-blocks) | "waves" (original ribbons)
art_protocol = "auto"              # "auto" | "kitty-classic" | "halfblocks" | "ratatui"
auto_lock_secs = 0                 # lock the UI after this many seconds without input (0 = off)

[keys]                             # override any binding; see `aurora --print-config`
"quit" = ["q"]                     # keep / change keys (action name, not a key)
"index" = ["F5"]                   # re-bind the re-index key
"move-up" = []                     # unbind (empty list) — any combination of modifiers:
"toggle-pause" = ["alt+space"]     # "alt+", "ctrl+", "shift+", "meta+", "option+" prefixes
"jump-to-letter" = ["ctrl"]        # rebind the jump modifier ("meta"/"option" aliases work) or [] to unbind

[theme]                            # whole-UI background: "default" (terminal) or "#rrggbb"
background = "default"             # whole-UI background ("default" = terminal, or "#rrggbb")

[apple]
reclaim = "auto"                   # rung-3 control ladder: "auto" (default) = restart Music.app
                                   # in the background when it stops mirroring the queue;
                                   # "manual" = never restart automatically (status line + palette
                                   # command instead)

[media_keys]
enabled = true                     # system media-key tap (macOS): F7/F8/F9-style keys drive
                                   # Aurora directly (play/pause, next, previous) instead of
                                   # Music.app. Needs the Accessibility permission —
                                   # System Settings → Privacy & Security → Accessibility —
                                   # or the tap is skipped and Aurora runs with the plain keybinds.
                                   # Default true; set false to disable entirely.
```

`[keys]` bindings use the action name, not a key; any combination of modifiers
is allowed with `"alt+"`, `"ctrl+"`, `"shift+"`, `"meta+"`, `"option+"`
prefixes. `aurora --print-config` prints the effective config (defaults merged
with yours); a legacy `config.json` is still read when the TOML file is absent.

## Themes

Applies via `: theme <name>` (preset or user file). Bundled presets: `default`,
`nord`, `gruvbox-dark`, `tokyo-night`, `matcha-dark-sea`, `dracula`,
`solarized-dark`, `catppuccin-mocha`, `one-dark`, `kanagawa`, `everforest-dark`,
`btop`, `btop-highcontrast`, `github-light`, `solarized-light`, `one-light`,
`gruvbox-light`, `catppuccin-latte`. Every preset also has a `<name>_transparent`
variant with no background. User themes live in
`~/.config/aurora/themes/<name>.toml`.

Note: `btop` and `btop-highcontrast` are btop-style Aurora presets, not official
upstream themes — the RGB tables in `src/theme.rs` differ from btop's built-in
Default and TTY tables.

## Path fields

`local_dirs` / `exclude_dirs` / `db_path` / `art_cache_dir` / `log_path` /
`telemetry_path` can all be set in `~/.config/aurora/config.toml` (all
optional). A leading `~/` is expanded in `local_dirs` / `exclude_dirs`. See
`aurora --print-config` for the effective values and the effective config with
defaults merged in.

## Reloading

Reload with `r` if the file changes while aurora is running.
