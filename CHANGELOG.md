# aurora — release notes

## 0.9.2 — linked songs

Canonical cross-library song grouping: the same song in Apple Music, YouTube
Music and local files shows as one row in the library view.

- **One library, one row per song** — `songs` table + `media_items.link_id`
  (idempotent migration; `first_seen` stamped on insert and never overwritten).
  The grouping is computed by a pure module (normalized triple match, first
  occurrence per library seeds the group, average-duration ±2 s split, zero
  duration never links) and re-derived on every library write.
- **Merged display** — the row shows the highest-priority occurrence (local >
  YouTube Music > Apple Music) with merged art (display occurrence art, else
  best sibling by priority) and the group's source list.
- **Group-aware filtering** — toggling a source in the filter hides a song
  only when none of its linked copies remain.
- **Lyrics served via the group** — any version's lyrics are matched regardless
  of which copy is playing.
- Canonical video provenance (YouTube Music's `yt_video_id` / playback URL /
  thumbnail) is stored per group now, for the future video feature (no
  playback wiring yet).
- 1 ignored + 686 unit tests green.

## 0.9.0 — first public release

Unified macOS TUI music player for Apple Music and local files: a single
"single source of truth" library, a drift-resistant predictive clock, and an
asynchronous, crushed-pixel artwork renderer.

### Highlights

- **Apple Music and local files in one library** — one list, one queue, one
  player core. Local scans (`ffprobe`/`ffmpeg`, symlink-safe) and chunked
  Apple Music indexers stream batches into the UI progressively.
- **Separate, per-occurrence queue** — selections, the play cursor, the Apple
  load start, and the saved session all refer to the same occurrence;
  duplicates are preserved; clear-queue never resurrects old entries.
- **One next-track decision** for playback and the Up Next panel; repeat
  off/all/one, hand-offs between backend paths, and the 50th → 51st Apple
  window are handled deliberately (stale events are discarded).
- **Control ladder for Music.app** — when the mirror breaks, Aurora first
  re-mirrors and reclaims; if the helper is still stale, it takes over
  playback in controlled mode; with `[apple] reclaim = "auto"` (default) it
  restarts Music.app in the background without stealing focus.
  `"manual"` never restarts automatically (status line + palette command
  only).
- **Album track order** — `track_no`/`disc_no` from file tags and Apple
  Music per-track metadata; inside an album drill, Track order is the
  default (numbered tracks first, then unnumbered, then Title) and `s`
  cycles Track → Title → Artist → Duration.
- **Search with top matches** — exact/normalized-name matches are listed in
  a dedicated block (cap 8) before per-kind sections; playlists are searchable.
- **TUI refresh** — plain `aurora` at the left edge, the
  playing/paused/idle status at the right edge (with its lock indicator),
  secondary metadata between them and dropped first on narrow layouts.

### Keys (default)

See [README.md](README.md#keys). Notable: `S` shuffle, `R` repeat,
`a` / `A` add-to-queue / play-next, `x` remove, `K`/`J` reorder queue,
`w` save queue as playlist, `t` selection mode, `Y` copy, `p`/`P`
add-to-playlist / paste-copy, `:` command palette, `o` song menu.

### Config

`~/.config/aurora/config.toml` (all optional; legacy `config.json` still
read when the TOML file is absent). `[apple] reclaim` controls rung-3 of
the control ladder. See README.md for the full set.

### Known limitations

- Apple Music artwork is not available through AppleScript (placeholder grid).
- Apple Music actions require Music.app to be reachable; the driver assumes
  a track with matching name+artist exists.
- Live Music.app checks are not part of the test suite; see
  `docs/LIVE-CHECKS.md`.
- Track numbers come from tags and Apple metadata; unnumbered tracks sort
  after numbered ones.
