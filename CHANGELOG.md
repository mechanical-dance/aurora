# aurora — release notes

## 0.9.96 — mirror retry

- Mirror delete/duplicate steps retry transient "Message not understood" failures instead of failing the whole load (the error was killing the mirror, the loss ladder, and the next-track load).

## 0.9.95 — queue dedupe, session autosave, media keys

- Queue never holds the same track twice: adds reject duplicates, build/restore dedupe (first occurrence wins).
- Session autosave defers on writer timeout instead of dropping the save.
- Media-key tap requests Accessibility permission at launch (CGRequestListenEventAccess).

## 0.9.94 — help menu polish

Highlighting a Themes row previews the theme live; Esc/Help restores the original. Obvious keybinds (backspace) and the j/k split rows are dropped from Help; move-up/down is a single row. Help, context menu and palette route clamp/scroll through the shared `step_cursor` / `keep_visible` helpers.

## 0.9.93 - menu-driven auth/accessibility + themes

The Info tab gains `auth` (apple-token prompt when missing, else auth gate) and `accessibility` (opens the System Settings pane) action rows; a new Themes section lists every available theme (Enter applies it). Settings/Info/Themes remain non-keybind tabs.

## 0.9.92 - Info tab & keybind-tab labels

`?` now prefixes keybind tabs with `keys:`, adds an Info tab (version, config path, telemetry path, YouTube Music auth state, thanks line), and shows auth/telemetry as read-only rows in Settings.

## 0.9.91 — clock survives unknown watcher ticks

- Watcher ticks reporting state `unknown` (Music.app busy) no longer freeze the clock / block end-of-track advance; new tick/freeze/resume metrics.

## 0.9.88 — settings-first ? menu

`?` Now opens a settings-first help menu: a Settings section lists the boolean toggles (index Apple Music/YouTube Music, system media keys, auto-reclaim Music on loss, radio autoplay) and applies them in place, saving back to config.toml. The command list is streamlined: palette-only actions, fallback selection bindings and obscure keys are hidden (still reachable via the command palette).

## 0.9.87 — clock resumes when a loss episode ends

`end_loss_episode` resumes the clock and restores the playing status; the status was frozen/stale after a loss episode.

## 0.9.86 — publish/apple-latency gaps

Library gauges re-publish after any index (TUI and headless). New `aurora_apple_call_seconds` histogram (JXA helper calls, by source). Dropped legacy `count_apple`.

## 0.9.85 — artists metric covers all sources

`aurora_library_artists` now counts DISTINCT artists across every source instead of only the YouTube/local credit table.

## 0.9.80 — standardized telemetry labels

All source-bearing metrics now use a single `source` label (`apple_music` / `youtube_music` / `local`) instead of `service`. Library tracks are emitted per source instead of apple/other.

## 0.9.76 — valid histogram scrape

Histogram buckets render as a single label group (`name{source=…,le=…}`) with cumulative counts, fixing broken Grafana latency panels.

## 0.9.71 — media-key tap drop fix

Dropping a dead media-key tap (e.g. after an Accessibility failure) no longer waits the full 2s run-loop poll before joining; the earlier 1ms loop could also stall poll_messages for seconds and froze the UI.

## 0.9.70 — light UI loop: sidebar counts

Sidebar/top-bar artist/album/favorite counts now come from the counts recomputed once per view rebuild, instead of per-frame scans and grouping construction. Favorite toggles mark counts dirty so the cache stays fresh. Sidebar scroll cost drops materially with a large library.

## 0.9.67 — light UI loop

Per-frame UI-thread work cut: visualizer lines cached per tick, highres aurora capped at 420 px / 130 ms cadence, ensure_art early-outs once settled, source_count memoized per frame, lyrics/up-next/marquee no longer clone per frame.

## 0.9.68 — Victoria push telemetry

Aurora now pushes its event log (kind=play/track-end/loss-rung/...) to VictoriaLogs (source=aurora) and a counter sample per auto-advance (aurora_auto_advance{result=next|end}) to VictoriaMetrics. Best-effort, disabled via [telemetry] push = false, never breaks playback.

## 0.9.66 — one-click Accessibility prompt

Media-key tap failure now calls AXIsProcessTrustedWithOptions with the prompt option, showing macOS's one-click 'Turn on' dialog (pane-open fallback kept). Still needs a grant per rebuild under ad-hoc signing.

## 0.9.65 — tap failure opens Accessibility

When the media-key tap fails to install (e.g. Accessibility permission missing), the app now opens the Accessibility settings pane once per failure episode instead of only showing a status line.

## 0.9.64 — media-key tap retry

When the media-key tap could not be created at startup (e.g. missing
Accessibility permission), aurora now drops the dead tap and re-installs it
every 2s until it works, instead of running with keys dead for the whole session.

## 0.9.62 — seek-in-place rung-1 recovery

When rung 1 of the loss ladder fired for a track already playing, it
re-loaded the track from 0 and then sought back. Rung 1 now re-mirrors
with a QueueSync and seeks in place (confirmed position, then the restored
resume point, then the clock estimate). Fresh telemetry: a `mirror-protocol`
line when the persistent JXA helper is stale (`Message not understood`).

## 0.9.34 — clippy clean (release gate)

- `src/app/draw.rs`: drop an unnecessary `.clone()` on the `Copy` RowKind
  and a useless `format!` — `cargo clippy --release --all-targets -D warnings`
  is clean again (the gate in `scripts/check.sh`). No behavior change.

## 0.9.33 — live auth probe for the startup gate

The 0.9.28 auth gate reported only tokens that are *absent* (no Keychain
entry, unusable YTM spec) — an instant, certain verdict. This release
verifies tokens that are *present*, in the background:

- New `src/auth_probe.rs`: a pure verdict-mapping core (`apple_status_to_verdict`,
  `probe_apple`, `classify_ytm`) plus one `spawn` worker that wires the real
  transports. Apple verifies the Keychain user token against the one read
  route that exercises it (the lyrics endpoint on the first song that has a
  catalog id — no probe without a catalog id, never a fake verdict). YTM
  verifies the session with one bounded `browse` first-page request.
- Verdicts: 2xx/404 (or a worked request) = alive; a confirmed 401/403 (after
  one web-player bearer refresh, the same flow as lyrics) = dead; network
  errors, timeouts, missing catalog ids = unknown — a token is never called
  broken because the network is down.
- The app drains the probe in `poll_messages`. A confirmed-dead Apple token
  clears the lyrics hint (`has_apple_token = false`) and the gate overlay is
  re-shown; a confirmed-dead YTM flag likewise. A verdict that finds everything
  alive changes nothing. If the user has an open menu/search, the finding goes
  to the status line instead of stealing the screen — the modal only opens
  when the overlay layer is free.
- Telemetry: one `auth-probe` line records the verdicts; dead sides add one more.

- Tests: the module's verdict mapping and both probes against fake transports
  (200/404/401-with-refresh/401-with-failed-refresh/500/transport-error,
  YTM 200/401/403/Auth/Transport/Parse) and app-level apply-probe behavior
  (dead apple forces the gate + clears the hint, all-alive is a no-op, an open
  menu is never stomped, a missing side stays missing) — 892 tests pass.

## 0.9.32 — catalog view polish: honest hints, persistent context, auto-dismiss, auto-index

The artist-explore catalog view now says what it is: the title bar shows a
persistent `◂ catalog: <artist>` segment while the view is open, and the
footer hints match the rows — `esc back`, `enter add` on song rows (Enter adds
the track to the library, not play), `enter collapse` on album headers,
`enter back` on the back header, `↑↓ move`. Catalog rows render real durations
(Apple song + album-track `durationInMillis`) and album rows show their year.
A successful external library add now re-scans the library automatically, so
the added album shows up without a restart or a manual re-index; the
"added to library" title-bar notice fades away after a few seconds instead
of sticking forever. The shift+enter hit context menu now shows only its own
keys in the footer (move / enter select / esc close), with a full-path
regression test through `handle_key`.

## 0.9.31 — add songs/albums to the real Apple Music library

Entering a catalog hit now writes the hit to the user's real Apple Music
library (iCloud/web library via `amp-api.music.apple.com`), in addition to
the local aurora library. The verified route is one POST per add:
`POST /v1/me/library?ids[songs]=<id>` / `?ids[albums]=<id>` — the query-string
payload form the web player uses for the "Add to Library" the controls do.

- New `src/library_add.rs`: `ExternalLibrary` (Apple Music today, extensible
  to other backends), one POST per request, Keychain user token in
  `media-user-token`/`Cookie` with the web-player bearer in `Authorization`,
  same token-refresh flow as lyrics (single 401/403 retry). Honest outcomes:
  2xx = added, 429 = rate-limited, 401/403 = token expired (`: set-apple-token`),
  other HTTP codes reported as-is.
- `CatalogTransport::post` on the trait (curl-backed, fake in tests).
- Song adds (Enter, context menu, catalog view row) and album-add completions
  (background fetch resolves → single album POST) write to the cloud library.
  The cloud add is independent of the local Music.app resolution — the song
  lands in the Apple Music library even when Music.app doesn't have it (the
  local add still requires it to be playable there). Album adds fire when the album is
  resolved, regardless of which tracks Music.app lists.
- YouTube Music hits never touch a cloud library (no such endpoint).
- One add at a time; the completion (or honest failure) shows as a bold
  notice segment on the title bar (highest priority) plus the status line and
  overlay notes.
- Verified live against the real API on 2026-12-10 (items already in the
  library — nothing was added): song add (1513610989) → **202 Accepted**;
  album add (61018952, the FINAL FANTASY VII soundtrack) → **202 Accepted**.

- Tests: the module (URL building, header shape, verdicts, single-retry
  token refresh) and app (song/album fire the cloud add, YouTube Music does
  not, already-in-library skip, poll success/failure/worker-end, title-bar
  notice render) — 858 tests pass.

## 0.9.30 — apple bulk parser tolerates null durations

The Apple Music bulk scan
(`Music.libraryPlaylists[0].tracks`) now parses whatever Music.app returns,
including `urlTrack` stream entries that have no duration — a handful of
unplayable link-tracks would otherwise fail the whole index with
``apple bulk failed to parse: invalid type: null, expected f64``.

- `parse_apple_bulk_output` — `duration` is now `Vec<Option<f64>>`; a null
  duration falls back to 0 rather than aborting the parse.
- New unit test for the null-duration case.

## 0.9.29 — catalog adds resolve against Music.app (playable, not "catalog only")

Catalog adds are no longer "catalog only" placeholder rows. Every Apple Music
track that gets added is now resolved against Music.app's library first —
the add only lands when the track is there, and the added item carries the
persistent `music_id` it resolves to, so it plays.

- `Driver::find_tracks` (new): one batched JXA call per add, returning one
  persistent id per requested track (`None` = not in the library). `AppleDriver`
  implements it; the payload/response parsing is a pure helper with unit tests.
- Player thread gains `Command::FindTracks` (one-shot channel reply) — the UI
  never blocks on Music.app.
- Single-song adds (search overlay and context menu) and album-add completions
  (YouTube Music items go straight through; Apple items resolve) go through one
  `start_apple_lookup` path: in-flight status is "checking Music.app…", and
  when the lookup lands, resolved tracks are added with the honest id and the
  overlay notes say what happened.
- Honest notes: songs not in Music.app are not added at all ("not in Music.app
  — not added"); album adds skip missing tracks and report them; lookup
  failures report honestly instead of silently dropping.
- `apply_added_items` returns the number added so the album-add path only opens
  the album when nothing was added but everything was found (already-in-library).
- Tests: song add resolves + adds with persistent id, song not in the library is
  rejected, album add resolves found tracks and skips absent ones, lookup
  failure is honest, album already in library opens after resolution, all
  absent adds nothing and doesn't open the album, parse helper tests.

## 0.9.28 — auth gate at startup

At launch, aurora checks both auth sides before the interactive loop starts.
If either side isn't authed, a modal popup lists what's missing, the fix for
each side, and "press any key" to dismiss — the app keeps running with
whatever auth is present.

- `Overlay::AuthGate` + `draw_auth_gate` in `src/overlay.rs`: centered popup,
  one line per missing side with its fix, dismiss hint.
- `ytm_auth_usable()` in `src/ytm/client.rs` mirrors the `client_for_auth`
  fallback — `None` / garbage / unparseable specs report "not usable";
  browser specs with `__Secure-3PAPISID` report usable (cookie-less specs
  don't).
- Dismissal goes through the overlay key handler like every other modal;
  `overlay_hides_art` treats it as a modal; quit keys still quit.

Tests: `ytm_auth_usable`, dismiss-on-any-key, popup render, modals hide the cover.

## 0.9.27 — dedup persisted and applied on load

The cross-source track deduplication is now persisted and applied at startup
instead of only after a manual index (`i`):

- `startup_init` runs the `relink()` song-grouping pass (songs +
  `media_items.link_id`), idempotent on an already-up-to-date cache, so the
  grouping survives between launches and the next manual index.
- The startup load (`main` / `--shot` / `--draw-once`) now reads
  `list_songs("")` — one display row per song group — instead of the raw
  per-source rows. Launching aurora no longer shows duplicate Apple/YouTube
  Music occurrences until you press `i`.
- `list_songs` read the `link_id` column where the `year` column was
  expected (every post-index album header was showing the group id as its
  year); the SELECT now carries `year` before `link_id`, and `row_to_item`
  reads the `link_id` directly.
- Sessions saved before this change (raw occurrence ids like
  `apple:<music_id>`) are remapped in-memory to the grouped display ids on
  restore, so the queue and cursor survive the upgrade instead of being
  silently dropped. The remap is in-memory; the next save rewrites the
  session with normalized ids.


## 0.9.26 — catalog refactor: fake-transport tests, no dead code

The catalog search paths are now signal-tested end to end with fake transports
(no network), and the `cfg_attr(test, allow(dead_code))` gates that hid real
functions in test builds are gone:

- `YtmClient` is now `Clone` (shared `Arc<dyn Transport>`), and the catalog
  search worker holds a `YtmClient` + a shared `Arc<dyn CatalogTransport>`
  directly — no per-thread client construction, no cfg-gated network code.
- `catalog.rs`: a `CatalogTransport` trait is threaded through
  `fetch_amp_token` / `search_catalog` / `fetch_album_tracks` /
  `spawn_catalog_pass` (production: `CurlCatalogTransport`). Tests serve fake
  200/4xx bodies and assert full signal flow.
- `catalog_search.rs`: `spawn_search` / `resolve_album_hit` /
  `fetch_album_items` / `spawn_album_add` / `spawn_artist_explore` all take
  the fake transport; `spawn_search` and `spawn_artist_explore` drive the
  worker via injected receivers.
- Album-track items synthesized from an album-hit context now carry the
  album name (`apple_song_item` falls back to the parent album), so album
  adds render correctly in the library view.
- All `cfg_attr(test, allow(dead_code))` gates removed; test builds use the
  real code paths.


## 0.9.25 — catalog search: explore view + album adds from songs

Catalog search is now a real feature, not a half-wired overlay:

- Catalog hits carry their source: `[apple]` / `[ytm]` tags, and hits are
  ranked with the top hits of each source interleaved (Apple first), so
  YouTube Music's top hits still surface while its deeper junk sorts below
  Apple's and other sources.
- Hits now carry an album id when resolvable (YouTube `browseId`).
- `shift+enter` in the search overlay opens a per-hit context menu with:
  **add to library**, **add album to library** (song hits only — resolves
  the song → album, fetches the album's tracks in the background),
  **explore artist (catalogs)**, and **view artist in library**.
- Pressing Enter on a song/album hit adds it; a full-album add that lands
  while every track is already in the library opens the album in the
  library (instead of a silent skip).
- Pressing Enter on an artist hit (or the context-menu artist entry) opens
  the artist-explore view: the library navigates to the Artists section in
  a drill backed by the catalog. The worker fetches the artist's albums and
  top songs from Apple Music + YouTube Music, renders them in the library
  view (albums sorted chronologically, collapsible, year labels) — the same
  rendering as the regular artist drill. The artist is also explorable from
  the library context menu (`explore artist (catalogs)`).
- Album adds are now cfg-gated so unit tests never fire a network fetch;
  tests inject the receiver directly.
- View-vs-library resolution is consistent: rows always resolve through
  `view_items()`, so the catalog view renders through the same code paths as
  the library (album headers, collapse, chronological sort, year labels).

## 0.9.24 — search overlay + artist-drill finish

Search overlay is now usable past 12 hits and ships a per-hit context menu:

- Windowed results: the hits list keeps the cursor visible (no more
  vanished cursor at the bottom of long lists), plus a dimmed position
  indicator (`▲ n above · ▼ n below`) and a sized box.
- Footer hints now highlight `enter`, `shift+enter`, `esc` and `↑/↓` (bold)
  so the keys read as actions, not noise.
- `shift+enter` opens a hit context menu (over the search box) with
  **add to library** and **view artist in library**. Both close the menu;
  the add path reuses the standard add-hit flow (notes and in-library
  dedup included); the artist path drills into the artist in the library,
  showing a `artist not in library yet — add some tracks first` note if the
  artist is absent.
- Help overlay lists the hit menu (`shift+enter`) and the album drill
  (`enter` collapse/expand); the footer gains a context-sensitive
  `enter collapse` hint when the cursor is on an album header in the
  artist drill.

Library view (artist drill + albums section):

- Album headers in the artist drill are collapsible — `enter` toggles the
  album, the header keeps its `▸/▾` marker, the drill keeps the cursor on
  the header row. Album display labels carry the year in parentheses
  (`Diamond Life (1984)`).
- The albums section sorts chronologically (dated albums first, oldest
  first, undated last), using each album's minimum track year, and its
  rows carry the year. The artist drill does the same.

## 0.9.23 — catalog search: source tags and Apple-first ranking

Catalog search rows now carry a source tag — `[apple]` / `[ytm]` — so the
catalog a hit came from is visible at a glance (Apple Music tags in the
accent, YouTube Music tags dim). Hits are also ranked: Apple Music hits sort
above YouTube Music hits (stable within each source — top hits keep their
native shelf order), since YouTube Music returns a lot of non-music junk.

## 0.9.22 — signing script for the media-key tap

New `scripts/sign.sh`: builds the release binary and signs it. Defaults to an
ad-hoc signature (`codesign --sign -`) — free, no account, but the signature
changes on every build, so the Accessibility grant for the media-key tap may
need re-granting after each rebuild. `--developer-id "<identity>"` (or
`AURORA_SIGN_IDENTITY`) signs with a Developer ID identity instead, which
keeps the Accessibility grant stable across rebuilds and releases.
Notarization is deliberately not done here — see README "Code signing".

README: new "Code signing" section explaining what the Accessibility grant
is tied to, what ad-hoc vs Developer ID signing entails, and what's left to
the releaser.

## 0.9.21 — system media-key tap (hardware keys drive aurora)

New `[media_keys]` config table (`enabled = true | false`, default true on
macOS). Aurora now installs a `CGEventTap` for the hardware media keys and
takes them over itself instead of racing Music.app: play/pause, next,
previous and the fast/rewind variants all route through aurora's existing
`handle_media_key` (the same path the mpv keybind stream uses), so the keys
work consistently regardless of what Music.app or mpv do. Keys aurora does
not own (volume, brightness, …) pass straight through to the system.

- Down-edge only, auto-repeat filtered; the whole event is consumed for
  owned keys so Music.app never sees it.
- Requires the Accessibility permission (System Settings → Privacy &
  Security → Accessibility). If the tap cannot be created, the status line
  reports it and aurora runs with the plain keybind path — not fatal.
- `[media_keys] enabled = false` disables the tap entirely.
- Tap is installed for the interactive run only (headless/test entry
  points never install one).

## 0.9.20 — catalog search: search the upstream catalogs and add to the library

New `: search` palette command. It opens a search box that queries the two
upstream catalogs in one background search — Apple Music (amp-api, using the
bearer token set with `: set-apple-token`) and YouTube Music (the ported
ytmusicapi client, no auth needed). Type at least 2 characters
(debounced ~350 ms; the list is refetched on each keystroke) and the overlay
lists the hits — song / album / artist, title and artist, with an
`[in library]` marker for hits that are already in the library.

- **Enter** adds the selected hit: song hits land immediately (`yt:<videoId>`
  for YouTube Music, the Apple catalog id for Apple Music) through the same
  upsert the indexer uses, so existing rows are updated in place.
- **Album** hits fetch their tracks in the background and upsert each one
  (existing rows are skipped). Album adds report progress in the overlay
  notes; a second album add while one is in flight is rejected.
- **Artist** hits are listed but not addable — the catalogs expose no
  "add artist" action.
- Stale searches are dropped by a sequence number; closing the overlay
  (`Esc`) drops the in-flight search.
- Type `: search -song <query>` / `: search -album <query>` / `: search -artist <query>`
  to filter the overlay to a kind while typing (no flag = all kinds). The
  flag is shown in the overlay title (`: search (albums)`).

Added tracks appear in the Songs section and play like any other library
track: YouTube Music tracks drive through the YouTube Music driver and show
their thumbnail, Apple Music tracks keep their catalog id so Apple Music art
and credits work.

## 0.9.19 — dedup works on non-Latin names, playlist names no longer unique

The cross-source song grouping and the artist/album consolidation used to
fold every title, artist and album through an ASCII-only key — non-Latin
characters were dropped entirely, so CJK and Cyrillic tracks folded to ""
and grouped together with unrelated tracks. The folds are now Unicode-
aware: Japanese titles/artists keep their own characters, "Знаешь ли ты"
stays distinct from "アルカディア", and Latin diacritics still collapse
("Beyoncé" → "beyonce"). Disc-suffix splitting now also recognizes
fullwidth digits ("Disc １").

The playlists table no longer has a UNIQUE index on name. The original
constraint was what made the YouTube Music playlist import die with
"UNIQUE constraint failed: playlists.name" on any same-name collision —
inside the same source ("Jazz" x2) or across sources (a local playlist
named "Jazz" with a YouTube Music playlist of the same name). The table
is rebuilt without the constraint on first open; ids are the dedup key.

Local playlist creation still refuses a duplicate name within the local
source (same-source UX preserved); imported playlists may share names.

## 0.9.18 — indexing progress is one consolidated line in the top bar

The title bar shows a single live line for the current index run —
"indexing songs · 1,500/8,100 · local" — instead of the per-source
status chatter and the transient lines ("catalog ids…", "apple
music: 12/40 tracks") that popped up briefly and vanished before the run
finished.

- The number is live: local sends it every 100 files, Apple every 100
  tracks (chunk size lowered from 500 so the number moves more often), YTM
  per batch. Total = sum of running sources' totals.
- The source field cycles every 3 seconds through the sources still
  indexing; the number never cycles.
- When a source's total is unknown (Apple's scan in flight, YouTube Music's
  fetch in flight), the line shows "indexing · <source>" with no number.
- Sidebar source rows are back to box-mark + label + count, no per-source
  suffix (the suffix was too small to read and cropped the label).
- The empty pane shows the same line instead of the old "indexing:" text.
- Headless paths print "progress: done/total" (when known) and status
  lines with source labels; the app ignores free-form status lines.
- Apple progress chunks are now 100 tracks (was 500) so the number moves
  more often.

## 0.9.17 — artists and albums consolidate under one album-artist

Artist rows, album rows and the sidebar counts now collapse the tracks of a
single album into one artist grouping and one album row whenever the tracks
carry one album-level artist. The rule, in order:

- the album artist tag wins when present and is not a Various Artists marker;
- a Various Artists tag is an explicit compositional fact — tracks keep their
  own identity, no album-level fallback;
- with no tag, the album's modal track artist stands in for the album when
  the album's track artists are one lineage — every track artist is a
  substring of the modal or vice versa (punctuation-insensitive). "2 Chainz &
  Lil Wayne" vs "2 Chainz, Lil Wayne & 21 Savage" collapses to one artist;
  "Ada Artist" vs "Bo Band" does not.

The modal artist is also what the album row displays as its artist. Grouping
is computed once per view (a `Grouping` pass) and shared by the songs/artists/
albums views, the search block, the drills, the shuffle (artist and album
categories) and the cached counts, so every surface agrees.

Album rows also merge disc/CD/part variants of the same album name
("(Disc 1)", " - Disc 2", " CD 2") into one row, keeping the raw name with the
disc marker stripped for display — "-Devil and Freud-" is one row, not
two. Disc-suffix splitting stays grouping-time only: per-song rows keep the
raw album name verbatim.

## 0.9.16 — YouTube Music playlists actually import on index

The YouTube Music playlist import never landed: the index channel disconnects
when the per-source jobs exit — while the writer is still applying earlier
writes — and the drain loop treated that disconnect as "run over" (setting
index_rx to None). From then on `maybe_finish` was a no-op, so the index-done
record never fired, the YouTube Music playlist import was never spawned, and the
sidebar kept showing the previously-imported playlists (one, at best).

The disconnect now just breaks: index_rx survives until the writer drains, then
the run completes normally — index-done is recorded, the YouTube Music playlist
import is spawned, and the sidebar reloads with the fresh playlists. A regression
test drives the post-disconnect path directly.

Also adds `--ytm-playlists`, a headless authenticated probe of the playlist import
(fetches the playlists grid + per-playlist tracks, prints counts, exits non-zero
on empty) for hands-on checking of the fetch path.

## 0.9.15 — radio autoplay is now off by default

The radio auto-advance (the N3 trigger) has been disabled by default. It
used to fetch YouTube Music's `next` endpoint when the queue ran out and
append the related songs — songs outside your library, never indexed,
never persisted — to the queue. The queue now ends at the end and no songs
are fetched. Set `radio_autoplay = true` in the config to opt back in. The
trigger is gated in one place (`extend_radio_queue`), so all call sites
(auto-advance and tests) observe the same behavior; the production seam and
the `--print-config` output both reflect the new default.

## 0.9.14 — YouTube Music playlist rows label the real source

YouTube Music playlists were labeled "local" in the playlist row details —
`playlist_source_label` only special-cased `apple_music` and fell back to
"local" for every other source, so every YouTube Music playlist read as a
local one. Playlist rows now show "youtube music" for YouTube Music playlists
(and keep "apple" for Apple Music playlists). Unknown future sources are
shown under their real name rather than being mislabeled "local".

## 0.9.13 — YouTube Music progress bar, albums shuffle starts at track one, queue library menus removed

YouTube Music playback no longer estimates the progress bar before the stream
starts: the clock is held at the load position until the first real time-pos
event — the moment audio actually begins — then starts filling. Previously the
bar filled against a wall-clock estimate from the Loaded event, which fires
before the URL resolves and playback begins, so the bar ran ahead of the audio.

Albums shuffle now begins with track one of the first chosen album instead of
a random track. The queue still plays the remaining tracks of each album in
track order after the first track of the first album.

The queue row no longer carries per-library source menus: the sidebar's queue
children (one per source, with inclusion boxes) are gone, and the queue section
is filtered by the same library collapse menu that gates the library and the
rest of the app. Excluded sources remain in the queue, hidden, and skipped on
advance.

Apple Music track numbers are fetched again. The bulk index script used the
per-track loop with a `try/catch` that swallowed the JXA error (`trackNumber`
is not a method on the track collection) and returned zeroes for every track,
so the album drill showed no track numbers. The script now uses the collection
getter (`T.trackNumber()`), which returns the numbers for the whole library in
one call — verified live: 20,272 tracks, 19,903 with a valid track number.

## 0.9.12 — Album drill track numbers, artist drill album grouping, Tab shuffle menu

The album view now sorts by track number by default (entering an album drill
switches the sort back to `Track`, alongside the existing behavior for the
songs section) and draws a right-aligned track-number gutter in the title
column, with unnumbered tracks aligned by blanks. The artist drill now groups
the artist's tracks by album — an album header per album in natural
(first-appearance) order, tracks within each album in the effective sort —
with the sort defaulting to track order, matching the album drill.

Tab on a content-section row (songs, artists, albums, playlists) now opens a
context menu: Enter replaces the queue with a shuffled order for that category
and plays a random entry. Songs: a flat
shuffle of the visible library. Albums: albums shuffled, tracks kept in track
order within each album. Artists: artists grouped (albums within each artist
kept in natural order, tracks within each album in track order). Playlists:
visible playlists shuffled, track order kept within each playlist.

The playlists row no longer toggles its children via Tab — the shuffle menu
overrides it (the queue row keeps its expansion toggle).


## 0.9.11 — Better lyrics selection

Duplicate lyric candidates now rank by quality instead of first-seen:
untimed < line timed < syllable timed. Applies everywhere candidates exist —
local `.lrc` vs. embedded tag, Apple endpoint fallback, and cross-library
sibling lyrics (a syllable-timed Apple TTML now beats a local line-timed one).
A stored lyrics row is never downgraded by a worse write, and an Apple endpoint
that returns a 200 with an unusable body no longer latches it — the other
endpoint is tried instead.


## 0.9.10 — YouTube Music playlist import

YouTube Music playlists now import on index — the sidebar shows every YouTube
Music playlist (with track counts) instead of only the one local playlist.
The playlists are fetched from the `FEmusic_liked_playlists` browse page
(legacy continuation tokens), de-duplicated by browseId, and re-imported
on every successful index; a failed import is recorded and leaves the
previous playlists untouched.

- YouTube Music playback passes the session cookies to yt-dlp, fixing tracks
  that failed fast instead of playing.
- The sidebar library fraction always uses the total number of libraries as
  the denominator (e.g. `2/3` with one library unselected), instead of the
  expected/scanned sources.


## 0.9.9 — YouTube Music playback, sidebar loaded tag, fullscreen lyrics

YouTube Music plays through its own mpv instance with its own IPC socket (it
used to share the local mpv's socket, so loading a YouTube Music track knocked
the socket away from the local driver and playback/state never updated). The
YouTube Music load now spawns the same event reader as the local load — position,
pause, duration and end-of-track events flow, the clock advances, the queue
advances on track end, and a failed track surfaces as an error instead of a
permanent "playing" status (a reader-died pause now freezes the clock the same
way the local path does).

The sidebar library row shows how many source libraries are loaded (e.g. `library  3/3`,
or `1/3` while an index is running) and keeps its ▾/▸ disclosure marker.

Fullscreen Now Playing shows lyrics in place of the queue (narrow layout: the
mini-lyrics row takes the queue slot; wide layout: the Up Next section yields).
The full lyrics pane is now a scrollable list — the current line is emphasized
and auto-centers until the user scrolls (j/k or the mouse wheel), and a
scrollbar on the right edge marks the viewport position. Between songs the
lyrics pane detaches: the pane shows the library/selection instead of a
"fetching lyrics" message, and reattaches as soon as lyrics land — or stays
detached (library shown) for tracks without lyrics. Pressing `y` for a track
with lyrics reattaches the pane explicitly. The sidebar (tab 1) is renamed to
"browse". The fullscreen Now Playing fade overlay is anchored to the bottom
of the info area, so the album art stays visible for the whole fade instead of
being covered mid-fade.

## 0.9.8 — sidebar tidy-up, session cursor restore, art under menu

The sidebar library row no longer shows the track count (the songs row already
does), the library starts collapsed, and the per-source library rows show
condensed track counts (20k, 13k). The session saved at quit now records the
row selected at save time, so the list cursor returns to the same place on the
next launch instead of the playing track. The context menu is a non-modal
list-pane overlay now: the cover and the visualizer stay visible under it (previously
any open overlay hid the art), while the modal overlays (help, palette, quit,
clear-queue confirm, track info) still take the media space over.

## 0.9.7 — dead watcher detection

The Apple watcher is silent or gone while aurora keeps believing a track is
playing: previously the clock ticked forever and the recovery ladder never
engaged, so nothing stopped the track or re-requested the play. The watcher
now reports clean process exits (not just read failures) as an error; the app
tracks the last tick and treats 6+ s of silence as a loss condition — the
clock freezes immediately and the recovery ladder engages on its normal rules
(rung 1 re-mirrors and re-dispatches the cursor track), so a broken play is
stopped and re-requested to Apple Music. The pending-load case is covered too:
a load whose watcher never confirms no longer sticks forever.

## 0.9.6 — compact mode wiring

Compact narrow/short layouts now honor the sidebar toggle (`1`) and the
library toggle (`2`) — the tab strip is the compact-mode sidebar, and the
list hides when the library is collapsed. There is always a one-row tab
strip with all five sections (songs/artists/albums/playlists/queue) over
the list, so the queue is reachable without blind arrows — it wraps to keep
the active section visible. The footer is pinned to the bottom row
everywhere in compact mode; fullscreen Now Playing fills the space where
the list would be instead of leaving dead rows; idle and no-cover compact
windows give the whole region to the list instead of a phantom media strip.

## 0.9.5 — footer stays at bottom in fullscreen NP

Compact narrow/short layouts now pin the hints row as the last layout row (no more mid-panel footer with dead space below). Narrow fullscreen Now Playing renders the queue below the NP block; the cover is capped with a 4-row list minimum. Short layouts hand the remainder to the media strip when a meaningful list can't fit.

## 0.9.4 — layout, data and tooling fixes

The F3/F4/F5/F7 fix round — the ledger in `docs/FIX-PLAN.md`, all items DONE.

### Layout and art (F3)
- Compact mode no longer resets the section, cursor or drill on entry/exit;
  it honors the collapsed panes instead of forcing Now Playing off.
- `1`/`2`/`3` now switch panes instead of refusing when the library and Now
  Playing would both be hidden (toggling the library shows Now Playing, and
  vice versa).
- Short layouts (window too short for the full cover) show a small 1x1 cover
  centered over the visualizer; the visualizer keeps its wide aspect. Cover
  and visualizer are no longer exclusive when the window is short.

### Index and data (F4)
- `remove_stale_local` keeps rows whose file is gone because the directory is
  unmounted or symlinked away (by checking disk + parent existence), and
  only deletes rows under a live directory.
- Session saves now route through the shared writer thread
  (`WriterCmd::SaveSession`) instead of opening a fresh write connection on
  the UI thread (5 s timeout, mapped to anyhow).
- Startup restore uses an `items_by_id` HashMap instead of a quadratic
  `.find` per id.
- The Up Next section caps the per-frame build (64 items); the uncapped
  builder is gone.
- The picker cache is read-only; the caller persists through the writer
  thread (`queue_set_meta` / `queue_delete_meta`).
- `rebuild_view` only recomputes library counts when dirty
  (`counts_dirty`), so search keystrokes and cursor moves no longer trigger
  a full recount.
- Albums are grouped by artist (composite key) — two artists sharing an
  album name stay separate rows, with the detail showing the artist. Search
  and sort score the album name only.

### Tooling (F5)
- The two JXA_LOCK-sensitive art tests now poll against a real 30 s deadline
  with an early break instead of a fixed 6 s / iteration budget — the full
  suite is stable under parallel load.
- `cargo clippy --release --all-targets -- -D warnings` passes.

### Screenshot fixes (F7)
- Narrow queue rows show title + artist (~60/40 split) instead of a
  title-only row; album and duration drop out.
- `/` search filters the queue in place (title/artist/album) while keeping
  `queue_idx` for Enter; no longer a no-op.
- Narrow compact opens on the Now Playing pane with the queue behind a key;
  section/cursor/drill are preserved.
- Karaoke view reversed: current line on top (next line below it), bright words
  as they are sung, sung lines not drawn.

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
