# Catalog search

`: search` opens a search box and queries the upstream catalogs — Apple Music
(amp-api) and YouTube Music (ytmusicapi-style endpoints) — in one background
search. YouTube Music needs no auth; Apple Music uses the bearer token from
the `set-apple-token` palette action (or the token cached from a prior search).

Type at least 2 characters (results are dropped after every keystroke and
re-fetched ~350 ms after you stop); Enter adds the selected hit to the library,
Esc closes the overlay.

## Filtering by kind

Add a kind flag to filter the hits while typing:

```
: search -song <query>
: search -album <query>
: search -artist <query>
```

(optionally without a query — the flag is kept as a filter). The active flag
is shown in the overlay title (`: search (songs)`, `: search (albums)`,
`: search (artists)`).

## Hits

Hits show kind (`song` / `album` / `artist`), a source tag (`[apple]` /
`[ytm]`), title and artist, with an `[in library]` marker for hits that already
exist. The top hits of each source are interleaved (Apple Music first), then
the rest follow in Apple-first order — YouTube Music returns lots of non-music
junk, so its deeper hits rank below Apple Music's hits.

Enter adds the selected hit to the library; Shift+Enter opens a per-hit context
menu over the overlay.

- **Song hits** add immediately (`yt:<videoId>` / the Apple catalog id).
- **Album hits** fetch their tracks in the background and add each one
  (skips existing ones) — and if every track is already in the library, the
  album opens in the library instead of silently skipping.
- **Artist hits** open the artist-explore view (see below).

Apple Music adds also write to the real Apple Music library (iCloud/web
library, `amp-api.music.apple.com`) — the song or album lands in the user's
Apple Music library via `POST /v1/me/library?ids[songs]=<id>` /
`?ids[albums]=<id>`. This is separate from aurora's local library and from
Music.app resolution: the song is added to aurora's library only when Music.app
lists it. One add at a time; the completion (or honest failure) shows on the
title bar as a notice. YouTube Music hits only touch the local library —
YouTube Music has no cloud library endpoint here.

The completion (or an honest failure) shows on the title bar as a notice for a
few seconds, then it fades; a successful add also re-scans the library so the
added album shows up without a restart or manual index. While the artist-explore
view is open the title bar keeps a persistent `◂ catalog: <artist>` context
segment, so the list is never ambiguous. The footer hints match the context: in
the catalog view only `esc back`, `enter add` (on song rows; `enter collapse`
on album headers) and `↑↓ move` are shown, and while the context menu is open
only its own keys (`move` / `enter select` / `esc close`).

The shift+enter context menu offers: **add to library**, **add album to library**
(song hits — resolves song → album and fetches the album's tracks), **explore
artist (catalogs)** and **view artist in library**.

## Artist explore view

Artist hits (Enter), the context-menu **explore artist** entry, and the
library's `explore artist (catalogs)` context-menu entry all open the
artist-explore view: the library navigates to the Artists section, drills the
artist, and is backed by the catalog instead of the library's rows.

The background worker fetches the artist's albums and top songs from Apple
Music + YouTube Music (deduped) and renders them exactly like the regular
artist drill — albums sorted chronologically, collapsible at the album name,
with the year in parentheses (`Diamond Life (1984)`). Enter on a song adds it
to the library; Esc or Left closes the view and restores the library.

Added tracks are shown in the Songs section and play like any other library
track: YouTube Music tracks drive through the YouTube Music driver (mpv +
yt-dlp) and show their thumbnail; Apple Music tracks keep their catalog id, so
Apple Music art and credits work for them. YouTube Music song hits added this
way carry their video id and thumbnail URL, matching what the indexed library
rows carry.

## Jump to letter

Press the **jump modifier + a letter** to jump to the first row in the current
list starting with that letter (case-insensitive, headers skipped, Cursor and
viewport move together; no match leaves the cursor alone).

Applies to song titles in Songs / track drill-ins, album names in Albums,
artist names in Artists and playlist names in Playlists — not the queue.

By default the modifier is Alt/Option (terminals deliver Option as
`KeyModifiers::ALT`); change it under `[keys]`:

```toml
[keys]
"jump-to-letter" = ["ctrl"]   # rebind the jump modifier ("meta"/"option" aliases work)
```

An empty list unbinds the jump (`"jump-to-letter" = []`).
