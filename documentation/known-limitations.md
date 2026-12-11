# Known limitations

- Interactive playback has been verified on local files (mpv) and, by design,
  on Apple Music; Music.app actions are driven through `osascript` and are not
  exercised against a live Music.app in this test suite — only headless smoke
  tests and scratch/fake-driver tests run here. Live checks are recorded
  locally by the user (not part of this repository).
- Apple Music artwork is fetched per-track: album art through Music.app
  (one-shot AppleScript, serialized against the JXA mirror edit) and song
  art through the web-player API when the song has a catalog id; if either
  path fails the track keeps the placeholder grid until the fetch lands.
- The AppleScript driver (`tell application "Music"`) assumes the Music app is
  reachable and that the track with matching name+artist exists.
- Apple playlists are indexed read-only; local playlists and the queue can be
  created, edited, and saved (S/R/x/A/a/K/J, w).
- Track numbers (`disc_no` / `track_no`) come from the tag data inside the
  files (embedded tags via `lofty`) and from Apple Music's per-track `track`/
  `disc` metadata; songs without them are shown after numbered tracks inside
  album drill-ins (and Title order everywhere else).
- Local files are read in-process via `lofty` at index time; Apple Music uses `osascript`.

## Design decisions

- Rust + ratatui for the TUI, SQLite (bundled) for the cache, `image` for
  downsampling, `lofty` for local metadata + embedded art,
  `osascript` for Music.app, mpv IPC for local playback.
- The UI reads exclusively from the local cache: it never blocks on
  AppleScript or the filesystem during render.
