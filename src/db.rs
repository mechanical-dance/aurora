use anyhow::{Context, Result};
use rusqlite::{params, Connection};
use std::path::{Path, PathBuf};

use crate::models::{MediaItem, SourceType};

pub struct Db {
    conn: Connection,
    /// Write-operation counter, for tests and the UI-thread-does-no-writes check.
    write_ops: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl Db {
    /// Number of write operations this connection has performed.
    #[cfg(test)]
    pub fn write_op_count(&self) -> usize {
        self.write_ops.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn count_write_op(&self) {
        self.write_ops.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS media_items (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    artist TEXT NOT NULL,
    album TEXT NOT NULL,
    duration_secs INTEGER NOT NULL DEFAULT 0,
    source_type TEXT NOT NULL,
    file_path TEXT,
    art_path TEXT,
    music_id TEXT,
    mtime INTEGER,
    size INTEGER,
    catalog_id TEXT,
    disc_no INTEGER,
    track_no INTEGER,
    album_artist TEXT,
    yt_video_id TEXT,
    thumbnail_url TEXT,
    ytm_playback_url TEXT,
    year INTEGER,
    favorite INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS playlists (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS playlist_items (
    playlist_id TEXT NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
    media_id TEXT NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    PRIMARY KEY (playlist_id, position)
);
CREATE TABLE IF NOT EXISTS meta (
    key TEXT PRIMARY KEY,
    value TEXT
);
CREATE TABLE IF NOT EXISTS lyrics (
    item_id TEXT PRIMARY KEY,
    source TEXT NOT NULL,
    ttml TEXT NOT NULL,
    fetched_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS artists (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS artist_aliases (
    alias_norm TEXT PRIMARY KEY,
    artist_id TEXT NOT NULL REFERENCES artists(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS track_artists (
    media_id TEXT NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    artist_id TEXT NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
    PRIMARY KEY (media_id, position)
);
CREATE INDEX IF NOT EXISTS idx_track_artists_artist ON track_artists(artist_id);
CREATE INDEX IF NOT EXISTS idx_media_source ON media_items(source_type);
CREATE INDEX IF NOT EXISTS idx_media_title ON media_items(title);
";

/// Normalized alias key (A2): NFKD casefold, drop diacritics and punctuation,
/// collapse whitespace, drop a leading "the ". Applied to aliases, never shown.
/// Unicode-aware: non-Latin scripts (Japanese, Cyrillic, Chinese, …) keep
/// their own characters, so CJK-titled albums/artists group with themselves
/// instead of collapsing to "".
pub fn alias_key(name: &str) -> String {
    let folded = unicode_normalization::UnicodeNormalization::nfkd(name)
        .collect::<String>()
        .to_lowercase();
    let mut s = String::new();
    for c in folded.chars() {
        // Any Unicode alphanumeric is kept; after NFKD the combining
        // diacritic marks land outside the alphanumeric range and are
        // skipped (not turned into a space), punctuation collapses to a space.
        if c.is_alphanumeric() {
            s.push(c);
        } else if ('\u{0300}'..='\u{036F}').contains(&c) {
            // skip combining mark
        } else {
            s.push(' ');
        }
    }
    let collapsed = s.split_whitespace().collect::<Vec<_>>().join(" ");
    match collapsed.strip_prefix("the ") {
        Some(rest) => rest.to_string(),
        None => collapsed,
    }
}

impl Db {
    /// Run `f` inside a transaction; commit on success, roll back on error.
    fn in_tx<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        self.conn.execute_batch("BEGIN")?;
        let r = f(self);
        if r.is_ok() {
            self.conn.execute_batch("COMMIT")?;
        } else {
            let _ = self.conn.execute_batch("ROLLBACK");
        }
        r
    }

    /// Open a strictly read-only connection (for the UI thread). Skips
    /// schema creation, migrations and journal_mode — the writer thread and
    /// the startup writes own those. Uses `busy_timeout` like the write
    /// handle so a writer in flight does not block reads.
    pub fn open_read_only(path: &Path) -> Result<Db> {
        let conn = Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .with_context(|| format!("opening read-only {}", path.display()))?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        Ok(Db {
            conn,
            write_ops: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        })
    }

    /// Write handle that applies the full schema + column migrations but
    /// skips the (renumbering, idempotent) dedup pass. The startup write
    /// connection does the one real dedup; the writer thread and short-lived
    /// startup sweeps re-open with this instead, so ids never drift from
    /// what the UI already loaded.
    pub fn open_migrated(path: &Path) -> Result<Db> {
        Self::open_inner(path, false)
    }

    pub fn open(path: &Path) -> Result<Db> {
        Self::open_inner(path, true)
    }

    fn open_inner(path: &Path, dedup: bool) -> Result<Db> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
        let conn = Connection::open(path)
            .with_context(|| format!("opening {}", path.display()))?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA busy_timeout=5000;")?;
        conn.execute_batch(SCHEMA)?;
        // migrate older caches that lack the music_id column
        let needs_migration = {
            let mut stmt = conn.prepare("SELECT name FROM pragma_table_info('media_items')")?;
            let cols: Vec<String> = stmt.query_map([], |r| r.get(0))?.collect::<Result<Vec<_>, _>>()?;
            !cols.contains(&"music_id".to_string())
        };
        if needs_migration {
            conn.execute("ALTER TABLE media_items ADD COLUMN music_id TEXT", [])?;
        }
        let media_cols = {
            let mut stmt = conn.prepare("SELECT name FROM pragma_table_info('media_items')")?;
            let cols: Vec<String> = stmt.query_map([], |r| r.get(0))?.collect::<Result<Vec<_>, _>>()?;
            cols
        };
        if !media_cols.contains(&"mtime".to_string()) {
            conn.execute("ALTER TABLE media_items ADD COLUMN mtime INTEGER", [])?;
        }
        if !media_cols.contains(&"size".to_string()) {
            conn.execute("ALTER TABLE media_items ADD COLUMN size INTEGER", [])?;
        }
        let mut added_track_cols = false;
        if !media_cols.contains(&"catalog_id".to_string()) {
            conn.execute("ALTER TABLE media_items ADD COLUMN catalog_id TEXT", [])?;
        }
        if !media_cols.contains(&"disc_no".to_string()) {
            conn.execute("ALTER TABLE media_items ADD COLUMN disc_no INTEGER", [])?;
            added_track_cols = true;
        }
        if !media_cols.contains(&"track_no".to_string()) {
            conn.execute("ALTER TABLE media_items ADD COLUMN track_no INTEGER", [])?;
            added_track_cols = true;
        }
        if !media_cols.contains(&"album_artist".to_string()) {
            conn.execute("ALTER TABLE media_items ADD COLUMN album_artist TEXT", [])?;
        }
        if !media_cols.contains(&"yt_video_id".to_string()) {
            conn.execute("ALTER TABLE media_items ADD COLUMN yt_video_id TEXT", [])?;
        }
        if !media_cols.contains(&"thumbnail_url".to_string()) {
            conn.execute("ALTER TABLE media_items ADD COLUMN thumbnail_url TEXT", [])?;
        }
        if !media_cols.contains(&"ytm_playback_url".to_string()) {
            conn.execute("ALTER TABLE media_items ADD COLUMN ytm_playback_url TEXT", [])?;
        }
        if !media_cols.contains(&"year".to_string()) {
            conn.execute("ALTER TABLE media_items ADD COLUMN year INTEGER", [])?;
        }
        if !media_cols.contains(&"favorite".to_string()) {
            conn.execute("ALTER TABLE media_items ADD COLUMN favorite INTEGER NOT NULL DEFAULT 0", [])?;
        }
        // Cross-library linking: songs table + media_items.first_seen/link_id.
        conn.execute_batch("CREATE TABLE IF NOT EXISTS songs (
            id INTEGER PRIMARY KEY,
            title TEXT NOT NULL,
            artist TEXT NOT NULL,
            album TEXT NOT NULL,
            duration_secs INTEGER DEFAULT 0,
            display_source TEXT NOT NULL,
            first_seen INTEGER DEFAULT 0,
            video_id TEXT,
            video_url TEXT,
            video_thumb TEXT
        );")?;
        if !media_cols.contains(&"first_seen".to_string()) {
            conn.execute("ALTER TABLE media_items ADD COLUMN first_seen INTEGER NOT NULL DEFAULT 0", [])?;
        }
        if !media_cols.contains(&"link_id".to_string()) {
            conn.execute("ALTER TABLE media_items ADD COLUMN link_id INTEGER", [])?;
        }
        // Backfill first_seen once for legacy rows (inserted by older builds
        // without a first_seen stamp). A stored 0 marks an unstamped row;
        // upserts always write a real timestamp, so 0 can never be a real value.
        let now_epoch = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
        conn.execute("UPDATE media_items SET first_seen=?1 WHERE first_seen=0", params![now_epoch])?;
        // Existing rows are not re-read by an ALTER; flag a one-time
        // re-read so the app can populate disc/track without pressing I.
        if added_track_cols {
            conn.execute(
                "INSERT INTO meta(key, value) VALUES('track_no_reindex_pending', '1') ON CONFLICT(key) DO UPDATE SET value='1'",
                [],
            )?;
        }
        // One-time reset: catalog ids used to be album ids; the format is
        // now song ids, so clear stale ids and the cached TTML to refetch.
        let catalog_ids_v2 = {
            let mut stmt = conn.prepare("SELECT value FROM meta WHERE key='catalog_ids_v2'")?;
            let v = stmt.query_row([], |r| r.get::<_, String>(0)).ok();
            v.as_deref() == Some("1")
        };
        if !catalog_ids_v2 {
            conn.execute("UPDATE media_items SET catalog_id=NULL WHERE catalog_id IS NOT NULL", [])?;
            conn.execute("DELETE FROM lyrics", [])?;
            conn.execute(
                "INSERT INTO meta(key, value) VALUES('catalog_ids_v2', '1') ON CONFLICT(key) DO UPDATE SET value='1'",
                [],
            )?;
        }
        // One-time reset: search hits were read from the wrong key
        // (C1), so every "" is a false "no match" — retry them.
        let catalog_ids_v3 = {
            let mut stmt = conn.prepare("SELECT value FROM meta WHERE key='catalog_ids_v3'")?;
            let v = stmt.query_row([], |r| r.get::<_, String>(0)).ok();
            v.as_deref() == Some("1")
        };
        if !catalog_ids_v3 {
            conn.execute("UPDATE media_items SET catalog_id=NULL WHERE catalog_id=''", [])?;
            conn.execute(
                "INSERT INTO meta(key, value) VALUES('catalog_ids_v3','1') ON CONFLICT(key) DO UPDATE SET value='1'",
                [],
            )?;
        }
        // migrate playlists that lack source_type/music_id
        let playlist_cols = {
            let mut stmt = conn.prepare("SELECT name FROM pragma_table_info('playlists')")?;
            let cols: Vec<String> = stmt.query_map([], |r| r.get(0))?.collect::<Result<Vec<_>, _>>()?;
            cols
        };
        if !playlist_cols.contains(&"source_type".to_string()) {
            conn.execute("ALTER TABLE playlists ADD COLUMN source_type TEXT NOT NULL DEFAULT 'local'", [])?;
        }
        if !playlist_cols.contains(&"music_id".to_string()) {
            conn.execute("ALTER TABLE playlists ADD COLUMN music_id TEXT", [])?;
        }
        if !playlist_cols.contains(&"touched_seq".to_string()) {
            conn.execute("ALTER TABLE playlists ADD COLUMN touched_seq INTEGER NOT NULL DEFAULT 0", [])?;
        }
        // One-time reset: playlists used to be unique by name, which made the
        // per-playlist import fail on any name collision within or across
        // sources. Ids are the dedup key now — drop the name UNIQUE index.
        let playlists_name_unique_v2 = {
            let mut stmt = conn.prepare("SELECT value FROM meta WHERE key='playlists_name_unique_v2'")?;
            let v = stmt.query_row([], |r| r.get::<_, String>(0)).ok();
            v.as_deref() == Some("1")
        };
        if !playlists_name_unique_v2 {
            conn.execute_batch("PRAGMA foreign_keys=OFF;")?;
            let r = (|| -> Result<()> {
                conn.execute_batch("BEGIN;")?;
                // Rebuild without UNIQUE(name); ids stay the dedup key, and
                // playlist_items keep pointing at the same playlist ids.
                conn.execute_batch(
                    "CREATE TABLE playlists_new (
                        id TEXT PRIMARY KEY,
                        name TEXT NOT NULL,
                        source_type TEXT NOT NULL DEFAULT 'local',
                        music_id TEXT,
                        touched_seq INTEGER NOT NULL DEFAULT 0
                    );
                    INSERT INTO playlists_new (id, name, source_type, music_id, touched_seq)
                        SELECT id, name, source_type, music_id, touched_seq FROM playlists;
                    DROP TABLE playlists;
                    ALTER TABLE playlists_new RENAME TO playlists;",
                )?;
                conn.execute(
                    "INSERT INTO meta(key, value) VALUES('playlists_name_unique_v2', '1') ON CONFLICT(key) DO UPDATE SET value='1'",
                    [],
                )?;
                conn.execute_batch("COMMIT;")?;
                Ok(())
            })();
            if r.is_err() {
                let _ = conn.execute_batch("ROLLBACK;");
            }
            conn.execute_batch("PRAGMA foreign_keys=ON;")?;
            r?;
        }
        let mut db = Db { conn, write_ops: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)) };
        if dedup {
            db.dedupe_cache()?;
        }
        Ok(db)
    }

    /// Collapse duplicate rows for the same file/track (legacy uuid-id cache).
    /// Idempotent: with deterministic ids there is nothing to collapse.
    fn dedupe_cache(&mut self) -> Result<usize> {
        self.in_tx(|db| -> Result<usize> {
        let mut stmt = db.conn.prepare(
            "SELECT id, file_path FROM media_items WHERE source_type='local'")?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
        })?.collect::<Result<Vec<_>, _>>()?;
        let mut groups: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
        for (id, path) in rows {
            let key = match path {
                Some(p) => {
                    let pb = std::path::PathBuf::from(p);
                    std::fs::canonicalize(&pb).unwrap_or(pb).to_string_lossy().into_owned()
                }
                None => format!("_id_{}", id),
            };
            groups.entry(key).or_default().push(id);
        }
        let mut deleted = 0usize;
        let mut renumber = Vec::new();
        for (key, ids) in &mut groups {
            let keep_id = ids[0].clone();
            for id in &ids[1..] {
                db.conn.execute("DELETE FROM media_items WHERE id=?1", params![id])?;
                deleted += 1;
            }
            if !key.starts_with("_id_") {
                let new_id = format!("local:{}", key);
                if new_id != keep_id {
                    renumber.push((keep_id.clone(), new_id));
                }
            }
        }
        for (old, new) in renumber {
            db.conn.execute(
                "UPDATE media_items SET id=?1 WHERE id=?2",
                params![new, old],
            )?;
        }
        let mut stmt = db.conn.prepare(
            "SELECT id, title, artist, music_id FROM media_items WHERE source_type='apple_music'")?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?,
                 r.get::<_, Option<String>>(3)?))
        })?.collect::<Result<Vec<_>, _>>()?;
        // Group by identity: music_id when known, else title|artist (legacy rows).
        let mut groups: std::collections::HashMap<String, Vec<(String, Option<String>)>> = std::collections::HashMap::new();
        for (id, title, artist, music_id) in rows {
            let key = music_id.clone().unwrap_or_else(|| format!("title|{}|{}", title, artist));
            groups.entry(key).or_default().push((id, music_id));
        }
        let mut renumber = Vec::new();
        for (_key, mut ids) in groups {
            // Keep the row that carries a music_id if any, else the first.
            ids.sort_by_key(|(_, mid)| if mid.is_some() { 0 } else { 1 });
            let keep = ids[0].0.clone();
            let keep_music_id = ids[0].1.clone();
            for (id, _) in ids.iter().skip(1) {
                db.conn.execute("DELETE FROM media_items WHERE id=?1", params![id])?;
                deleted += 1;
            }
            // Identity: music_id when known, else the legacy title|artist.
            let new_id = match &keep_music_id {
                Some(mid) => format!("apple:{}", mid),
                None => {
                    let s: String = db.conn.query_row("SELECT title FROM media_items WHERE id=?1", params![keep], |r| r.get(0))?;
                    let a: String = db.conn.query_row("SELECT artist FROM media_items WHERE id=?1", params![keep], |r| r.get(0))?;
                    format!("apple:{}|{}", s, a)
                }
            };
            if new_id != keep {
                renumber.push((keep, new_id));
            }
        }
        for (old, new) in renumber {
            db.conn.execute(
                "UPDATE media_items SET id=?1 WHERE id=?2",
                params![new, old],
            )?;
        }
        Ok(deleted)
        })
    }

    pub fn upsert_media(&mut self, item: &MediaItem) -> Result<()> {
        self.count_write_op();
        let (mtime, size): (Option<i64>, Option<i64>) = match &item.file_path {
            Some(p) => {
                let meta = std::fs::metadata(p).ok();
                let mtime = meta.as_ref()
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos() as i64);
                let size = meta.as_ref().map(|m| m.len() as i64);
                (mtime, size)
            }
            None => (None, None),
        };
        let first_seen = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
        self.conn.execute(
            "INSERT INTO media_items(id,title,artist,album,duration_secs,source_type,file_path,art_path,music_id,mtime,size,disc_no,track_no,album_artist,yt_video_id,thumbnail_url,ytm_playback_url,year,first_seen,catalog_id)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20)
             ON CONFLICT(id) DO UPDATE SET title=excluded.title, artist=excluded.artist,
               album=excluded.album, duration_secs=excluded.duration_secs,
               file_path=excluded.file_path, art_path=COALESCE(excluded.art_path, media_items.art_path), music_id=excluded.music_id,
               mtime=excluded.mtime, size=excluded.size,
               disc_no=COALESCE(excluded.disc_no, media_items.disc_no),
               track_no=COALESCE(excluded.track_no, media_items.track_no),
               album_artist=excluded.album_artist,
               yt_video_id=excluded.yt_video_id,
               thumbnail_url=excluded.thumbnail_url,
               ytm_playback_url=excluded.ytm_playback_url,
               year=excluded.year,
               catalog_id=COALESCE(excluded.catalog_id, media_items.catalog_id)",
            params![
                item.id, item.title, item.artist, item.album, item.duration_secs,
                item.source_type.to_string(),
                item.file_path.as_ref().map(|p| p.to_string_lossy().into_owned()),
                item.art_path.as_ref().map(|p| p.to_string_lossy().into_owned()),
                item.music_id,
                mtime, size,
                item.disc_no.map(|n| n as i64), item.track_no.map(|n| n as i64),
                item.album_artist.clone(),
                item.yt_video_id.clone(),
                item.thumbnail_url.clone(),
                item.ytm_playback_url.clone(),
                item.year,
                first_seen,
                item.catalog_id.clone(),
            ],
        )?;
        Ok(())
    }


    /// Insert (or refresh) an artist by its YouTube Music channel id / local id.
    pub fn upsert_artist(&mut self, id: &str, name: &str) -> Result<()> {
        self.count_write_op();
        self.conn.execute(
            "INSERT INTO artists(id, name) VALUES(?1, ?2) ON CONFLICT(id) DO UPDATE SET name=excluded.name",
            params![id, name],
        )?;
        Ok(())
    }

    /// Record which artists played a track (position-ordered). The track_artists
    /// rows cascade with the media item; artists are upserted first so the
    /// FK holds on duplicate re-indexes.
    pub fn set_track_artists(&mut self, media_id: &str, artists: &[(String, String)]) -> Result<()> {
        self.count_write_op();
        self.in_tx(|db| {
            db.conn.execute("DELETE FROM track_artists WHERE media_id=?1", params![media_id])?;
            for (pos, (artist_id, artist_name)) in artists.iter().enumerate() {
                db.upsert_artist(artist_id, artist_name)?;
                db.conn.execute(
                    "INSERT INTO track_artists(media_id, position, artist_id) VALUES(?1, ?2, ?3) ON CONFLICT(media_id, position) DO UPDATE SET artist_id=excluded.artist_id",
                    params![media_id, pos as i64, artist_id],
                )?;
            }
            Ok(())
        })
    }

    /// Aliases learned for an artist (A2). Returns the stored artist name list.
    #[allow(dead_code)] // reserved for the artist-alias UI; unused so far
    pub fn aliases_for_artist(&self, artist_id: &str) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT alias_norm FROM artist_aliases WHERE artist_id=?1 ORDER BY alias_norm",
        )?;
        let rows = stmt.query_map(params![artist_id], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// List every artist known to the index, ordered by name (for the palette's artist picker).
    pub fn list_artists(&self) -> Result<Vec<(String, String)>> {
        let mut stmt = self.conn.prepare("SELECT id, name FROM artists ORDER BY name COLLATE NOCASE")?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<(String, String)>, _>>()?;
        Ok(rows)
    }

    /// Record that `names` are aliases of the artist `artist_id` (A2 alias learning /
    /// the manual merge). Normalized with `alias_key`, and re-pointed on conflict so a
    /// manual merge wins over any earlier recording. Returns how many aliases were written.
    pub fn set_artist_aliases(&mut self, artist_id: &str, names: &[&str]) -> Result<usize> {
        self.count_write_op();
        self.in_tx(|db| {
            let mut written = 0usize;
            for name in names {
                let key = alias_key(name);
                if key.is_empty() { continue; }
                db.conn.execute(
                    "INSERT INTO artist_aliases(alias_norm, artist_id) VALUES(?1, ?2) ON CONFLICT(alias_norm) DO UPDATE SET artist_id=excluded.artist_id",
                    params![key, artist_id],
                )?;
                written += 1;
            }
            Ok(written)
        })
    }

    /// Batch-update a list of items in a single transaction.
    pub fn upsert_many(&mut self, items: &[MediaItem]) -> Result<()> {
        self.count_write_op();
        self.in_tx(|db| {
            for item in items {
                let _ = db.upsert_media(item);
            }
            Ok(())
        })
    }

    pub fn remove_stale_local(&mut self, live_paths: &std::collections::HashSet<PathBuf>) -> Result<usize> {
        self.count_write_op();
        self.in_tx(|db| -> Result<usize> {
        let mut stmt = db.conn.prepare("SELECT id, file_path FROM media_items WHERE source_type='local'")?;
        let rows = stmt
            .query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut deleted = 0usize;
        for (id, path) in rows {
            let p = path.map(std::path::PathBuf::from);
            let alive = p.as_ref().map(|p| {
                // A row is alive when the scan saw it, when the file still
                // exists on disk, or when its parent directory no longer
                // exists (unmounted / missing volume) — the scan cannot
                // distinguish "file deleted" from "dir unmounted", so an
                // absent directory keeps the row.
                live_paths.contains(p)
                    || p.exists()
                    || p.parent().map(|dir| !dir.exists()).unwrap_or(false)
            }).unwrap_or(false);
            if !alive {
                db.conn.execute("DELETE FROM media_items WHERE id=?1", params![id])?;
                deleted += 1;
            }
        }
        Ok(deleted)
        })
    }

    /// Remove YouTube Music rows whose video id is not in `ids`. Returns
    /// rows deleted.
    pub fn remove_stale_youtube_music(&mut self, ids: &std::collections::HashSet<String>) -> Result<usize> {
        self.count_write_op();
        self.in_tx(|db| -> Result<usize> {
        let mut stmt = db.conn.prepare(
            "SELECT id, yt_video_id FROM media_items WHERE source_type='youtube_music'",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut deleted = 0usize;
        for (id, vid) in rows {
            let alive = vid.as_ref().map(|v| {
                let v = v.trim();
                !v.is_empty() && ids.contains(v)
            }).unwrap_or(false);
            if !alive {
                db.conn.execute("DELETE FROM media_items WHERE id=?1", params![id])?;
                deleted += 1;
            }
        }
        Ok(deleted)
        })
    }

    /// Read a scalar meta key (e.g. "last_index_completed_at").
    pub fn get_meta(&self, key: &str) -> Option<String> {
        self.conn.query_row("SELECT value FROM meta WHERE key=?1", params![key], |r| r.get(0)).ok()
    }

    pub fn set_meta(&mut self, key: &str, value: &str) -> Result<()> {
        self.count_write_op();
        self.conn.execute(
            "INSERT INTO meta(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// True when any Apple row carries a music_id that looks like a legacy
    /// database id (all digits). Such rows are stale: the real persistent ID
    /// is hex text, and the old database IDs can change after resyncs.
    pub fn has_legacy_apple_music_ids(&self) -> bool {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM media_items WHERE source_type='apple_music' AND music_id IS NOT NULL AND music_id != '' AND LENGTH(music_id) != 16",
            [],
            |r| r.get(0),
        ).unwrap_or(0);
        count > 0
    }

    /// Delete all Apple rows (used after detecting legacy-id rows).
    pub fn clear_apple_rows(&mut self) -> Result<usize> {
        let n = self.conn.execute("DELETE FROM media_items WHERE source_type='apple_music'", [])?;
        Ok(n)
    }

    /// Delete Apple rows whose persistent ID is not in `ids` (used after a
    /// complete, successful Apple scan to drop stale rows).
    pub fn remove_stale_apple(&mut self, ids: &std::collections::HashSet<String>) -> Result<usize> {
        self.count_write_op();
        self.in_tx(|db| -> Result<usize> {
        // Keep any row that carries a catalog_id: those were added from
        // the catalog and may not have a scanned persistent id (e.g. added
        // before the scan had anything to dedup against). Rows from the
        // scan have music_id == the persistent id and are swept normally.
        let mut stmt = db.conn.prepare(
            "SELECT id, music_id, catalog_id FROM media_items WHERE source_type='apple_music'",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut deleted = 0usize;
        for (id, mid, catalog_id) in rows {
            let catalog_added = catalog_id.as_ref().map(|c| !c.trim().is_empty()).unwrap_or(false);
            let alive = mid.as_ref().map(|m| {
                let m = m.trim();
                !m.is_empty() && ids.contains(m)
            }).unwrap_or(false);
            if !alive && !catalog_added {
                db.conn.execute("DELETE FROM media_items WHERE id=?1", params![id])?;
                deleted += 1;
            }
        }
        Ok(deleted)
        })
    }

    /// Delete local rows whose file is under an excluded dir or has a
    /// `Samples` segment (and their playlist_items). Returns rows deleted.
    pub fn remove_excluded_local(&mut self, local_dirs: &[PathBuf], exclude_dirs: &[PathBuf]) -> Result<usize> {
        self.count_write_op();
        self.in_tx(|db| -> Result<usize> {
        let excludes = crate::indexer::Excludes::new(exclude_dirs);
        let roots: Vec<(PathBuf, PathBuf)> = local_dirs.iter()
            .filter_map(|d| std::fs::canonicalize(d).ok().filter(|c| c != d).map(|c| (d.clone(), c)))
            .collect();
        let mut stmt = db.conn.prepare("SELECT id, file_path FROM media_items WHERE source_type='local'")?;
        let rows = stmt
            .query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut deleted = 0usize;
        for (id, path) in rows {
            let Some(p) = path.as_ref().map(std::path::PathBuf::from) else { continue; };
            let excluded = crate::indexer::is_excluded_path(&p, &excludes) || roots.iter().any(|(raw, canon)| {
                if let Ok(rest) = p.strip_prefix(raw) {
                    crate::indexer::is_excluded_path(&canon.join(rest), &excludes)
                } else {
                    false
                }
            });
            if !excluded { continue; }
            db.conn.execute("DELETE FROM playlist_items WHERE media_id = ?1", params![id])?;
            db.conn.execute("DELETE FROM media_items WHERE id=?1", params![id])?;
            deleted += 1;
        }
        Ok(deleted)
        })
    }

    /// Delete a scalar meta key (e.g. "last_index_completed_at").
    pub fn delete_meta(&mut self, key: &str) -> Result<()> {
        self.count_write_op();
        self.conn.execute("DELETE FROM meta WHERE key=?1", params![key])?;
        Ok(())
    }

    /// Set of canonical local paths currently present in the DB (for incremental indexing).
    /// Canonical path -> (mtime_nanos, size) for every cached local file.
    pub fn existing_local_files(&self) -> std::collections::HashMap<std::path::PathBuf, (i64, i64)> {
        let mut stmt = self.conn.prepare(
            "SELECT file_path, mtime, size FROM media_items WHERE source_type='local' AND file_path IS NOT NULL AND mtime IS NOT NULL AND size IS NOT NULL").unwrap();
        let rows: Vec<(String, i64, i64)> = stmt.query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        }).unwrap().filter_map(|r| r.ok()).collect();
        rows.into_iter().map(|(p, m, s)| {
            let pb = std::path::PathBuf::from(p);
            (std::fs::canonicalize(&pb).unwrap_or(pb), (m, s))
        }).collect()
    }

    pub fn list(&self, filter: &str) -> Result<Vec<MediaItem>> {
        let needle = format!("%{}%", filter.to_lowercase());
        let mut stmt = self.conn.prepare(
            "SELECT id,title,artist,album,duration_secs,source_type,file_path,art_path,music_id,catalog_id,disc_no,track_no,album_artist,yt_video_id,thumbnail_url,ytm_playback_url,year,link_id
             FROM media_items
             WHERE lower(title||' '||artist||' '||album) LIKE ?1
             ORDER BY artist COLLATE NOCASE, album COLLATE NOCASE, title COLLATE NOCASE",
        )?;
        let rows = stmt.query_map(params![needle], row_to_item)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Re-derive the canonical song grouping from raw media items and
    /// rewrite `songs` + `media_items.link_id` to match. Pure: no I/O other
    /// than the DB. Idempotent — writes nothing when the derived mapping
    /// already matches the stored one.
    pub fn relink(&mut self) -> Result<()> {
        self.count_write_op();
        self.in_tx(|db| -> Result<()> {
            // ---- load all items ----
            let mut stmt = db.conn.prepare(
                "SELECT id, source_type, title, artist, album, duration_secs, first_seen, yt_video_id, thumbnail_url, ytm_playback_url FROM media_items",
            )?;
            struct ItemRow {
                id: String, source_type: String, title: String, artist: String, album: String,
                duration_secs: i64, first_seen: i64, yt_video_id: Option<String>,
                ytm_playback_url: Option<String>, thumbnail_url: Option<String>,
            }
            let rows: Vec<ItemRow> = stmt.query_map([], |r| {
                Ok(ItemRow {
                    id: r.get(0)?,
                    source_type: r.get(1)?,
                    title: r.get(2)?,
                    artist: r.get(3)?,
                    album: r.get(4)?,
                    duration_secs: r.get(5)?,
                    first_seen: r.get(6)?,
                    yt_video_id: r.get(7)?,
                    thumbnail_url: r.get(8)?,
                    ytm_playback_url: r.get(9)?,
                })
            })?.collect::<Result<Vec<_>, _>>()?;

            // ---- derive groups ----
            let inputs: Vec<crate::linking::LinkInput> = rows.iter().map(|r| crate::linking::LinkInput {
                id: r.id.clone(),
                source_type: r.source_type.clone(),
                title: r.title.clone(),
                artist: r.artist.clone(),
                album: r.album.clone(),
                duration_secs: r.duration_secs,
                first_seen: r.first_seen,
            }).collect();
            let groups = crate::linking::link_items(&inputs);

            struct Desired {
                title: String, artist: String, album: String,
                duration_secs: i64, display_source: String, first_seen: i64,
                video_id: Option<String>, video_url: Option<String>, video_thumb: Option<String>,
                members: Vec<usize>,
                sid: Option<i64>,
            }
            let member_key = |ids: &[String]| -> String {
                let mut s = ids.to_vec();
                s.sort();
                s.join("\u{1}")
            };

            // current songs + item -> song map
            let mut stmt = db.conn.prepare("SELECT id, title, artist, album, duration_secs, display_source, first_seen, video_id, video_url, video_thumb FROM songs")?;
            struct Existing {
                id: i64, title: String, artist: String, album: String, duration_secs: i64,
                display_source: String, first_seen: i64,
                video_id: Option<String>, video_url: Option<String>, video_thumb: Option<String>,
            }
            let existing: Vec<Existing> = stmt.query_map([], |r| {
                Ok(Existing {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    artist: r.get(2)?,
                    album: r.get(3)?,
                    duration_secs: r.get(4)?,
                    display_source: r.get(5)?,
                    first_seen: r.get(6)?,
                    video_id: r.get(7)?,
                    video_url: r.get(8)?,
                    video_thumb: r.get(9)?,
                })
            })?.collect::<Result<Vec<_>, _>>()?;
            let mut stmt = db.conn.prepare("SELECT id, link_id FROM media_items WHERE link_id IS NOT NULL")?;
            let mut cur_item_links: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
            let mut song_members: std::collections::HashMap<i64, Vec<String>> = std::collections::HashMap::new();
            let member_rows: Vec<(String, i64)> = stmt.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })?.collect::<Result<Vec<_>, _>>()?;
            for (id, link_id) in member_rows {
                cur_item_links.insert(id.clone(), link_id);
                song_members.entry(link_id).or_default().push(id);
            }
            // reuse map: member-set -> existing song id
            let mut reuse: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
            for (song_id, members) in &song_members {
                reuse.insert(member_key(members), *song_id);
            }

            let mut desired: Vec<Desired> = Vec::new();
            for g in &groups {
                let display_idx = crate::linking::display_member(&inputs, &crate::linking::LinkGroup { members: g.clone() });
                let disp = &rows[display_idx];
                let member_ids: Vec<String> = g.iter().map(|&i| rows[i].id.clone()).collect();
                let key = member_key(&member_ids);
                let first_seen = g.iter().map(|&i| rows[i].first_seen).min().unwrap_or(0);
                // canonical video provenance from the YTM occurrence (YTM is
                // the future video source; stored now for the future feature).
                let ytm = g.iter().copied().find(|&i| rows[i].source_type == "youtube_music");
                let video_id = ytm.and_then(|i| rows[i].yt_video_id.clone());
                let video_url = ytm.and_then(|i| rows[i].ytm_playback_url.clone());
                let video_thumb = ytm.and_then(|i| rows[i].thumbnail_url.clone());
                let sid = reuse.get(&key).copied();
                desired.push(Desired {
                    title: disp.title.clone(), artist: disp.artist.clone(), album: disp.album.clone(),
                    duration_secs: disp.duration_secs, display_source: disp.source_type.clone(),
                    first_seen, video_id, video_url, video_thumb,
                    members: g.clone(), sid,
                });
            }

            // ---- unchanged fast path ----
            let desired_ids: std::collections::HashSet<i64> = desired.iter().filter_map(|d| d.sid).collect();
            let mut all_ok = true;
            for d in &desired {
                match d.sid {
                    None => { all_ok = false; break; }
                    Some(sid) => {
                        let Some(es) = existing.iter().find(|s| s.id == sid) else { all_ok = false; break; };
                        if es.title != d.title || es.artist != d.artist || es.album != d.album
                            || es.duration_secs != d.duration_secs || es.display_source != d.display_source
                            || es.first_seen != d.first_seen || es.video_id != d.video_id
                            || es.video_url != d.video_url || es.video_thumb != d.video_thumb
                        { all_ok = false; break; }
                        for &i in &d.members {
                            if cur_item_links.get(&rows[i].id).copied() != Some(sid) { all_ok = false; break; }
                        }
                        if !all_ok { break; }
                    }
                }
            }
            if all_ok {
                for s in &existing {
                    if !desired_ids.contains(&s.id) { all_ok = false; break; }
                }
            }
            if all_ok { return Ok(()); }

            // ---- write ----
            // 1. delete stale songs (not reused by any desired group)
            for s in &existing {
                if !desired_ids.contains(&s.id) {
                    db.conn.execute("DELETE FROM songs WHERE id=?1", params![s.id])?;
                }
            }
            // 2. insert new songs / refresh retained rows
            let mut final_sids: Vec<i64> = Vec::with_capacity(desired.len());
            for d in &desired {
                if let Some(sid) = d.sid {
                    db.conn.execute(
                        "UPDATE songs SET title=?1, artist=?2, album=?3, duration_secs=?4, display_source=?5, first_seen=?6, video_id=?7, video_url=?8, video_thumb=?9 WHERE id=?10",
                        params![d.title, d.artist, d.album, d.duration_secs, d.display_source, d.first_seen, d.video_id, d.video_url, d.video_thumb, sid],
                    )?;
                    final_sids.push(sid);
                } else {
                    db.conn.execute(
                        "INSERT INTO songs(title, artist, album, duration_secs, display_source, first_seen, video_id, video_url, video_thumb) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                        params![d.title, d.artist, d.album, d.duration_secs, d.display_source, d.first_seen, d.video_id, d.video_url, d.video_thumb],
                    )?;
                    final_sids.push(db.conn.last_insert_rowid());
                }
            }
            // 3. update media_items.link_id for rows whose link changed
            for (d, sid) in desired.iter().zip(final_sids.iter()) {
                for &i in &d.members {
                    let cur = cur_item_links.get(&rows[i].id).copied();
                    if cur != Some(*sid) {
                        db.conn.execute("UPDATE media_items SET link_id=?1 WHERE id=?2", params![sid, rows[i].id])?;
                    }
                }
            }
            Ok(())
        })
    }

    /// One MediaItem per canonical song group (the display occurrence, with
    /// merged art and group_sources). Ordered like `list()`.
    pub fn list_songs(&self, filter: &str) -> Result<Vec<MediaItem>> {
        let mut stmt = self.conn.prepare(
            "SELECT id,title,artist,album,duration_secs,source_type,file_path,art_path,music_id,catalog_id,disc_no,track_no,album_artist,yt_video_id,thumbnail_url,ytm_playback_url,year,link_id,first_seen
             FROM media_items",
        )?;
        struct Row { item: MediaItem, first_seen: i64, link_id: Option<i64> }
        let rows: Vec<Row> = stmt.query_map([], |r| {
            let mut it = row_to_item(r)?;
            let link_id: Option<i64> = r.get::<_, Option<i64>>(17).ok().flatten();
            let first_seen: i64 = r.get::<_, Option<i64>>(18).ok().flatten().unwrap_or(0);
            it.link_id = link_id;
            Ok(Row { item: it, first_seen, link_id })
        })?.collect::<Result<Vec<_>, _>>()?;

        // group by link_id; unlinked items each stand alone
        let mut groups: Vec<Vec<usize>> = Vec::new();
        let mut by_link: std::collections::HashMap<i64, usize> = std::collections::HashMap::new();
        for (i, row) in rows.iter().enumerate() {
            match row.link_id {
                Some(lid) => {
                    let gi = match by_link.get(&lid) {
                        Some(&g) => g,
                        None => {
                            groups.push(Vec::new());
                            by_link.insert(lid, groups.len() - 1);
                            groups.len() - 1
                        }
                    };
                    groups[gi].push(i);
                }
                None => groups.push(vec![i]),
            }
        }

        let mut out: Vec<MediaItem> = Vec::new();
        for members in &groups {
            // Build LinkInputs for this group so display/group helpers come
            // from linking.rs — the same tested code the relink path uses.
            let group_inputs: Vec<crate::linking::LinkInput> = members.iter().map(|&i| crate::linking::LinkInput {
                id: rows[i].item.id.clone(),
                source_type: rows[i].item.source_type.to_string(),
                title: rows[i].item.title.clone(),
                artist: rows[i].item.artist.clone(),
                album: rows[i].item.album.clone(),
                duration_secs: rows[i].item.duration_secs,
                first_seen: rows[i].first_seen,
            }).collect();
            let link_group = crate::linking::LinkGroup { members: (0..group_inputs.len()).collect() };
            // display occurrence: highest-priority source, then first-seen
            let best_local = crate::linking::display_member(&group_inputs, &link_group);
            let best = members[best_local];
            let mut display = rows[best].item.clone();
            display.link_id = rows[best].link_id;
            display.group_sources = crate::linking::group_sources(&group_inputs, &link_group);
            // merged art: display occurrence's art, else sibling by priority
            if display.art_path.is_none() && display.thumbnail_url.is_none() {
                let mut ordered: Vec<usize> = members.clone();
                ordered.sort_by(|&a, &b| {
                    crate::linking::source_priority(&rows[a].item.source_type.to_string())
                        .cmp(&crate::linking::source_priority(&rows[b].item.source_type.to_string()))
                        .then_with(|| rows[a].first_seen.cmp(&rows[b].first_seen))
                });
                for &i in &ordered {
                    if rows[i].item.art_path.is_some() || rows[i].item.thumbnail_url.is_some() {
                        display.art_path = rows[i].item.art_path.clone();
                        display.thumbnail_url = rows[i].item.thumbnail_url.clone();
                        break;
                    }
                }
            }
            out.push(display);
        }

        out.sort_by(|a, b| {
            a.artist.to_lowercase().cmp(&b.artist.to_lowercase())
                .then_with(|| a.album.to_lowercase().cmp(&b.album.to_lowercase()))
                .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
        });
        let out: Vec<MediaItem> = out.into_iter().filter(|it| {
            let hay = format!("{} {} {}", it.title, it.artist, it.album).to_lowercase();
            hay.contains(&filter.to_lowercase())
        }).collect();
        Ok(out)
    }

    pub fn delete_source(&mut self, source: SourceType) -> Result<usize> {
        let n = self.conn.execute(
            "DELETE FROM media_items WHERE source_type=?1",
            params![source.to_string()],
        )?;
        Ok(n)
    }

    pub fn count(&self) -> Result<usize> {
        let n: i64 = self.conn.query_row("SELECT COUNT(*) FROM media_items", [], |r| r.get(0))?;
        Ok(n as usize)
    }

    pub fn count_distinct_artists(&self) -> Result<usize> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(DISTINCT artist) FROM media_items", [], |r| r.get(0))?;
        Ok(n as usize)
    }

    pub fn count_apple(&self) -> Result<usize> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM media_items WHERE source_type='apple_music'", [], |r| r.get(0))?;
        Ok(n as usize)
    }

    pub fn count_by_source(&self) -> Result<Vec<(String, usize)>> {
        let mut stmt = self.conn.prepare("SELECT source_type, COUNT(*) FROM media_items GROUP BY source_type")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (source, n) = row?;
            out.push((source, n as usize));
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(out)
    }

    pub fn count_art(&self) -> Result<usize> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM media_items WHERE art_path IS NOT NULL AND art_path != ''",
            [], |r| r.get(0),
        )?;
        Ok(n as usize)
    }
}

#[derive(Debug, Clone)]
pub struct PlaylistSummary {
    pub id: String,
    pub name: String,
    pub source_type: String,
    pub count: usize,
}

/// One Apple playlist discovered by the indexer: a playlist in Music.app with
/// its (persistent-ID) tracks in order. Tracks are matched to media_items by
/// music_id during import.
#[derive(Debug, Clone)]
pub struct ApplePlaylistImport {
    pub pid: String,
    pub name: String,
    pub track_pids: Vec<String>,
}

/// One YouTube Music playlist discovered by the indexer: a grid playlist card
/// plus the video ids of its tracks in order. Tracks are matched to
/// media_items by yt_video_id during import.
#[derive(Debug, Clone)]
pub struct YtmPlaylistImport {
    /// The playlist's browse id (e.g. "VLLM" or "VLPz...").
    pub browse_id: String,
    pub name: String,
    pub track_video_ids: Vec<String>,
}

impl Db {
    /// Set the favorite flag on one media row.
    pub fn set_favorite(&mut self, id: &str, favorite: bool) -> Result<()> {
        self.count_write_op();
        self.conn.execute(
            "UPDATE media_items SET favorite=?1 WHERE id=?2",
            params![favorite as i64, id],
        )?;
        Ok(())
    }

    /// Ids of rows flagged favorite (display-member ids included).
    pub fn favorite_ids(&self) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare("SELECT id FROM media_items WHERE favorite=1")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Rebuild the maintained "Aurora Favorites" local playlist so it mirrors the
    /// given display-member ids. An empty set deletes the playlist.
    pub fn sync_favorites_playlist(&mut self, ids: &[String]) -> Result<()> {
        self.count_write_op();
        self.in_tx(|db| {
            let existing: Option<String> = db.conn.query_row(
                "SELECT id FROM playlists WHERE name='Aurora Favorites' AND source_type='local'",
                [], |r| r.get(0),
            ).ok();
            if ids.is_empty() {
                if let Some(id) = existing {
                    db.conn.execute("DELETE FROM playlist_items WHERE playlist_id=?1", params![id])?;
                    db.conn.execute("DELETE FROM playlists WHERE id=?1", params![id])?;
                }
                return Ok(());
            }
            let id = match existing {
                Some(id) => id,
                None => {
                    let id = format!("local:{}", uuid::Uuid::new_v4());
                    db.conn.execute(
                        "INSERT INTO playlists (id, name, source_type, touched_seq) VALUES (?1, 'Aurora Favorites', 'local', (SELECT COALESCE(MAX(touched_seq), 0) + 1 FROM playlists))",
                        params![id],
                    )?;
                    id
                }
            };
            db.conn.execute("DELETE FROM playlist_items WHERE playlist_id=?1", params![id])?;
            for (pos, mid) in ids.iter().enumerate() {
                let exists: i64 = db.conn.query_row(
                    "SELECT COUNT(*) FROM media_items WHERE id=?1", params![mid], |r| r.get(0),
                )?;
                if exists > 0 {
                    db.conn.execute(
                        "INSERT INTO playlist_items (playlist_id, media_id, position) VALUES (?1, ?2, ?3)",
                        params![id, mid, pos as i64],
                    )?;
                }
            }
            Ok(())
        })
    }

    /// Rename a legacy "Favorites" playlist (created before the name was
    /// changed to "Aurora Favorites") to the current name. Idempotent.
    pub fn migrate_favorites_playlist_name(&mut self) -> Result<()> {
        self.count_write_op();
        self.conn.execute(
            "UPDATE playlists SET name='Aurora Favorites' WHERE name='Favorites' AND source_type='local'",
            [],
        )?;
        Ok(())
    }

    pub fn list_playlists(&self) -> Result<Vec<PlaylistSummary>> {
        let mut stmt = self.conn.prepare(
            "SELECT p.id, p.name, p.source_type, COUNT(pi.media_id) AS c FROM playlists p LEFT JOIN playlist_items pi ON pi.playlist_id = p.id GROUP BY p.id ORDER BY p.name COLLATE NOCASE"
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(PlaylistSummary {
                id: r.get(0)?,
                name: r.get(1)?,
                source_type: r.get(2)?,
                count: r.get::<_, i64>(3)? as usize,
            })
        })?.collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Media ids for a playlist, in playlist order.
    pub fn playlist_items(&self, id: &str) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT media_id FROM playlist_items WHERE playlist_id = ?1 ORDER BY position"
        )?;
        let rows = stmt.query_map(params![id], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Create a local playlist and store the track ids (must already exist in
    /// media_items). Errors if the name is taken. Returns the new id.
    pub fn create_playlist(&mut self, name: &str, ids: &[String]) -> Result<String> {
        let name = name.trim();
        anyhow::ensure!(!name.is_empty(), "playlist name can't be empty");
        // Names are only unique within a source: a local playlist may share
        // its name with an imported (YTM/Apple) playlist.
        let local_exists: Option<String> = self.conn.query_row(
            "SELECT id FROM playlists WHERE name = ?1 AND source_type = 'local'",
            params![name], |r| r.get(0)).ok();
        if local_exists.is_some() {
            anyhow::bail!("playlist exists: {}", name);
        }
        let id = format!("local:{}", uuid::Uuid::new_v4());
        self.in_tx(|db| {
            db.conn.execute(
                "INSERT INTO playlists (id, name, source_type, touched_seq) VALUES (?1, ?2, 'local', (SELECT COALESCE(MAX(touched_seq), 0) + 1 FROM playlists))",
                params![id, name],
            )?;
            for (pos, mid) in ids.iter().enumerate() {
                db.conn.execute(
                    "INSERT INTO playlist_items (playlist_id, media_id, position) VALUES (?1, ?2, ?3)",
                    params![id, mid, pos as i64],
                )?;
            }
            Ok(())
        })?;
        Ok(id)
    }

    /// Append a batch of tracks to a local playlist and mark it most recent.
    /// `ids` keeps its order; empty batches are a no-op.
    pub fn append_tracks_to_playlist(&mut self, id: &str, ids: &[String]) -> Result<()> {
        if ids.is_empty() { return Ok(()); }
        self.in_tx(|db| {
            let src: String = db.conn.query_row(
                "SELECT source_type FROM playlists WHERE id=?1", params![id], |r| r.get(0))?;
            anyhow::ensure!(src == "local", "apple playlists are read-only");
            let base: i64 = db.conn.query_row(
                "SELECT COALESCE(MAX(position) + 1, 0) FROM playlist_items WHERE playlist_id=?1",
                params![id], |r| r.get(0))?;
            for (i, media_id) in ids.iter().enumerate() {
                db.conn.execute(
                    "INSERT INTO playlist_items (playlist_id, media_id, position) VALUES (?1, ?2, ?3)",
                    params![id, media_id, base + i as i64])?;
            }
            db.conn.execute(
                "UPDATE playlists SET touched_seq=(SELECT COALESCE(MAX(touched_seq), 0) + 1 FROM playlists) WHERE id=?1",
                params![id])?;
            Ok(())
        })
    }


    /// Local playlists, most recently created or added to first: (id, name).
    pub fn recent_local_playlists(&self, limit: usize) -> Result<Vec<(String, String)>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name FROM playlists WHERE source_type='local'
             ORDER BY touched_seq DESC, name COLLATE NOCASE LIMIT ?1")?;
        let rows = stmt.query_map(params![limit as i64], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn delete_playlist(&mut self, id: &str) -> Result<usize> {
        self.in_tx(|db| {
            db.conn.execute("DELETE FROM playlist_items WHERE playlist_id = ?1", params![id])?;
            let n = db.conn.execute("DELETE FROM playlists WHERE id = ?1", params![id])?;
            Ok(n)
        })
    }

    /// Replace all apple_music playlists with the given set. Returns the number
    /// of media rows matched to the Apple playlists (for the status line).
    pub fn replace_apple_playlists(&mut self, playlists: &[ApplePlaylistImport]) -> Result<usize> {
        self.count_write_op();
        self.in_tx(|db| {
            db.conn.execute("DELETE FROM playlist_items WHERE playlist_id IN (SELECT id FROM playlists WHERE source_type='apple_music')", [])?;
            db.conn.execute("DELETE FROM playlists WHERE source_type='apple_music'", [])?;
            // map music_id -> media_id
            let mut by_music: std::collections::HashMap<String, String> = std::collections::HashMap::new();
            {
                let mut stmt = db.conn.prepare("SELECT id, music_id FROM media_items WHERE source_type='apple_music' AND music_id IS NOT NULL")?;
                let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                    .collect::<Result<Vec<_>, _>>()?;
                for (id, mid) in rows {
                    by_music.insert(mid, id);
                }
            }
            let mut total_matched = 0usize;
            for p in playlists {
                let id = format!("apple:{}", p.pid);
                db.conn.execute(
                    "INSERT INTO playlists (id, name, source_type, music_id) VALUES (?1, ?2, 'apple_music', ?3)",
                    params![id, p.name, p.pid],
                )?;
                let mut matched = 0usize;
                for (pos, pid) in p.track_pids.iter().enumerate() {
                    if let Some(media_id) = by_music.get(pid) {
                        db.conn.execute(
                            "INSERT OR IGNORE INTO playlist_items (playlist_id, media_id, position) VALUES (?1, ?2, ?3)",
                            params![id, media_id, pos as i64],
                        )?;
                        matched += 1;
                    }
                }
                total_matched += matched;
            }
            Ok(total_matched)
        })
    }

    /// Replace all youtube_music playlists with the given set. Returns the
    /// number of media rows matched to the YouTube Music playlists (for the
    /// status line).
    pub fn replace_ytm_playlists(&mut self, playlists: &[YtmPlaylistImport]) -> Result<usize> {
        self.count_write_op();
        self.in_tx(|db| {
            db.conn.execute("DELETE FROM playlist_items WHERE playlist_id IN (SELECT id FROM playlists WHERE source_type='youtube_music')", [])?;
            db.conn.execute("DELETE FROM playlists WHERE source_type='youtube_music'", [])?;
            // map yt_video_id -> media_id
            let mut by_video_id: std::collections::HashMap<String, String> = std::collections::HashMap::new();
            {
                let mut stmt = db.conn.prepare("SELECT id, yt_video_id FROM media_items WHERE source_type='youtube_music' AND yt_video_id IS NOT NULL")?;
                let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                    .collect::<Result<Vec<_>, _>>()?;
                for (id, vid) in rows {
                    by_video_id.insert(vid, id);
                }
            }
            let mut total_matched = 0usize;
            for p in playlists {
                let id = format!("ytm:{}", p.browse_id);
                db.conn.execute(
                    "INSERT INTO playlists (id, name, source_type, music_id) VALUES (?1, ?2, 'youtube_music', ?3)",
                    params![id, p.name, p.browse_id],
                )?;
                let mut matched = 0usize;
                for (pos, vid) in p.track_video_ids.iter().enumerate() {
                    if let Some(media_id) = by_video_id.get(vid) {
                        db.conn.execute(
                            "INSERT OR IGNORE INTO playlist_items (playlist_id, media_id, position) VALUES (?1, ?2, ?3)",
                            params![id, media_id, pos as i64],
                        )?;
                        matched += 1;
                    }
                }
                total_matched += matched;
            }
            Ok(total_matched)
        })
    }
}

fn row_to_item(r: &rusqlite::Row) -> rusqlite::Result<MediaItem> {
    let st: String = r.get(5)?;
    let source_type = SourceType::from_str_canonical(&st).unwrap_or(SourceType::Local);
    let fp: Option<String> = r.get(6)?;
    let ap: Option<String> = r.get(7)?;
    let mid: Option<String> = r.get::<_, Option<String>>(8).ok().flatten().filter(|s| !s.is_empty());
    let cid: Option<String> = r.get::<_, Option<String>>(9).ok().flatten().filter(|s| !s.is_empty());
    let disc: Option<i64> = r.get::<_, Option<i64>>(10).ok().flatten();
    let track: Option<i64> = r.get::<_, Option<i64>>(11).ok().flatten();
    let album_artist: Option<String> = r.get::<_, Option<String>>(12).ok().flatten().filter(|s| !s.trim().is_empty());
    let yt_video_id: Option<String> = r.get::<_, Option<String>>(13).ok().flatten().filter(|s| !s.trim().is_empty());
    let thumbnail_url: Option<String> = r.get::<_, Option<String>>(14).ok().flatten().filter(|s| !s.trim().is_empty());
    let ytm_playback_url: Option<String> = r.get::<_, Option<String>>(15).ok().flatten().filter(|s| !s.trim().is_empty());
    let year: Option<i32> = r.get::<_, Option<i64>>(16).ok().flatten().filter(|&n| n > 0).map(|n| n as i32);
    let link_id: Option<i64> = r.get::<_, Option<i64>>(17).ok().flatten();
    Ok(MediaItem {
        id: r.get(0)?,
        title: r.get(1)?,
        artist: r.get(2)?,
        album: r.get(3)?,
        duration_secs: r.get(4)?,
        source_type,
        file_path: fp.filter(|s| !s.is_empty()).map(std::path::PathBuf::from),
        art_path: ap.filter(|s| !s.is_empty()).map(std::path::PathBuf::from),
        music_id: mid,
        catalog_id: cid,
        disc_no: disc.filter(|&n| n > 0).map(|n| n as u32),
        track_no: track.filter(|&n| n > 0).map(|n| n as u32),
        album_artist,
        yt_video_id,
        thumbnail_url,
        ytm_playback_url,
        year,
        link_id,
        group_sources: Vec::new(),
    })
}

impl MediaItem {
    pub fn new(
        title: String, artist: String, album: String, duration_secs: i64,
        source_type: SourceType, file_path: Option<std::path::PathBuf>,
    ) -> MediaItem {
        let id = match source_type {
            SourceType::Local => {
                let p = file_path.as_ref().map(|p| std::fs::canonicalize(p).unwrap_or_else(|_| p.clone()));
                match p {
                    Some(p) => format!("local:{}", p.to_string_lossy().into_owned()),
                    None => format!("local:{}|{}|{}", title, artist, album),
                }
            }
            SourceType::AppleMusic => format!("apple:{}|{}", title, artist),
            SourceType::YouTubeMusic => format!("yt:{}|{}|{}", title, artist, album),
        };
        MediaItem {
            id, title, artist, album, duration_secs, source_type, file_path,
            art_path: None,
            music_id: None,
            catalog_id: None,
            disc_no: None,
            track_no: None,
            album_artist: None,
            yt_video_id: None,
            thumbnail_url: None,
            ytm_playback_url: None,
            year: None,
            link_id: None,
            group_sources: Vec::new(),
        }
    }

}


#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn tmp_db() -> (Db, PathBuf) {
        static CTR: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "aurora-test-{}-{}", std::process::id(), CTR.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let db = Db::open(&dir.join("t.db")).unwrap();
        (db, dir)
    }

    #[test]
    fn alias_key_normalizes_nfkd_casefold_and_drops_the() {
        assert_eq!(alias_key("Beyoncé"), "beyonce");
        assert_eq!(alias_key("The Beatles"), "beatles");
        assert_eq!(alias_key("A Perfect Circle"), "a perfect circle");
        assert_eq!(alias_key("Björk (feat.)"), "bjork feat");
        assert_eq!(alias_key("  Artist!!  Name  "), "artist name");
    }

    #[test]
    fn alias_key_keeps_non_ascii_scripts() {
        // Non-Latin scripts must keep their own characters instead of
        // collapsing to "" — otherwise CJK/Cyrillic tracks group together.
        assert_eq!(alias_key("タイトルテスト"), "タイトルテスト");
        assert_eq!(alias_key("Знаешь ли ты"), "знаешь ли ты");
        assert_eq!(alias_key("Beyoncé"), "beyonce", "Latin diacritics still drop");
        assert_ne!(alias_key("タイトル"), "");
        assert_ne!(alias_key("Знаешь ли ты"), "");
        assert_ne!(alias_key("アルカディア"), alias_key("ウスノー"));
    }

    #[test]
    fn track_artists_round_trip_and_upsert_refresh_name() {
        let (mut db, dir) = tmp_db();
        let mut item = MediaItem::new("Song".into(), "A".into(), "al".into(), 10, SourceType::YouTubeMusic, None);
        item.id = "yt:test-track".to_string();
        db.upsert_media(&item).unwrap();
        let credits = vec![
            ("UCaaa".to_string(), "Artist One".to_string()),
            ("UCbbb".to_string(), "Artist Two".to_string()),
        ];
        db.set_track_artists("yt:test-track", &credits).unwrap();
        let rows: Vec<(String, i64)> = {
            let mut stmt = db.conn.prepare(
                "SELECT artist_id, position FROM track_artists WHERE media_id=?1 ORDER BY position").unwrap();
            stmt.query_map(params!["yt:test-track"], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
                .map(|r| r.unwrap()).collect()
        };
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].0, "UCaaa");
        assert_eq!(rows[1].0, "UCbbb");
        // Refreshing the credits replaces the row set, keeping artist names fresh.
        db.set_track_artists("yt:test-track", &[
            ("UCaaa".to_string(), "Artist One (Remastered)".to_string()),
        ]).unwrap();
        let name: String = db.conn.prepare("SELECT name FROM artists WHERE id='UCaaa'").unwrap()
            .query_row([], |r| r.get(0)).unwrap();
        assert_eq!(name, "Artist One (Remastered)");
        let rows: Vec<String> = {
            let mut stmt = db.conn.prepare("SELECT DISTINCT artist_id FROM track_artists WHERE media_id='yt:test-track'").unwrap();
            stmt.query_map([], |r| r.get::<_, String>(0)).unwrap().map(|r| r.unwrap()).collect()
        };
        assert_eq!(rows, vec!["UCaaa".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_artist_aliases_records_and_repoints() {
        let (mut db, dir) = tmp_db();
        db.upsert_artist("UCaaa", "Artist One").unwrap();
        db.upsert_artist("UCbbb", "Artist Two").unwrap();
        let written = db.set_artist_aliases("UCaaa", &["Alias Name", "other alias"]).unwrap();
        assert_eq!(written, 2);
        let aliases = db.aliases_for_artist("UCaaa").unwrap();
        assert_eq!(aliases, vec!["alias name".to_string(), "other alias".to_string()]);
        // A second artist claiming the same alias re-points it to itself.
        db.set_artist_aliases("UCbbb", &["Alias Name"]).unwrap();
        assert_eq!(db.aliases_for_artist("UCaaa").unwrap(), vec!["other alias".to_string()]);
        assert_eq!(db.aliases_for_artist("UCbbb").unwrap(), vec!["alias name".to_string()]);
        // Empty-after-normalization names are skipped.
        assert_eq!(db.set_artist_aliases("UCaaa", &["!!"]).unwrap(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn list_artists_is_sorted_and_complete() {
        let (mut db, dir) = tmp_db();
        db.upsert_artist("UCbbb", "Zeta").unwrap();
        db.upsert_artist("UCaaa", "Alpha").unwrap();
        let artists = db.list_artists().unwrap();
        assert_eq!(artists, vec![
            ("UCaaa".to_string(), "Alpha".to_string()),
            ("UCbbb".to_string(), "Zeta".to_string()),
        ]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn migration_adds_album_artist_column_and_round_trips() {
        let dir = std::env::temp_dir().join(format!(
            "aurora-migration-{}-{:x}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("old.db");
        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE media_items (
                    id TEXT PRIMARY KEY, title TEXT NOT NULL, artist TEXT NOT NULL,
                    album TEXT NOT NULL, duration_secs INTEGER NOT NULL DEFAULT 0,
                    source_type TEXT NOT NULL, file_path TEXT, art_path TEXT, music_id TEXT,
                    mtime INTEGER, size INTEGER, catalog_id TEXT, disc_no INTEGER, track_no INTEGER
                );
                CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT);
                CREATE TABLE playlists (id TEXT PRIMARY KEY, name TEXT UNIQUE NOT NULL);
                CREATE TABLE playlist_items (playlist_id TEXT NOT NULL, media_id TEXT NOT NULL, position INTEGER NOT NULL, PRIMARY KEY (playlist_id, position));
                CREATE TABLE lyrics (item_id TEXT PRIMARY KEY, source TEXT NOT NULL, ttml TEXT NOT NULL, fetched_at INTEGER NOT NULL DEFAULT 0);
                INSERT INTO media_items (id, title, artist, album, duration_secs, source_type)
                VALUES ('apple:old', 'Old Track', 'Old Artist', 'Old Album', 42, 'apple_music');",
            ).unwrap();
        }
        let mut db = Db::open(&path).unwrap();
        let cols: Vec<String> = {
            let mut stmt = db.conn.prepare("SELECT name FROM pragma_table_info('media_items')").unwrap();
            stmt.query_map([], |r| r.get::<_, String>(0)).unwrap().collect::<Result<Vec<_>, _>>().unwrap()
        };
        assert!(cols.contains(&"album_artist".to_string()), "expected album_artist column, got {:?}", cols);
        let rows = db.list("").unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, "Old Track");
        assert_eq!(rows[0].album_artist, None);
        // round trip: upsert a row with an album artist, read it back
        let mut item = MediaItem::new("Fresh Track".into(), "Fresh Artist".into(), "Fresh Album".into(), 10, SourceType::AppleMusic, None);
        item.album_artist = Some("Fresh Album Artist".to_string());
        db.upsert_media(&item).unwrap();
        let rows = db.list("").unwrap();
        let fresh = rows.iter().find(|i| i.title == "Fresh Track").unwrap();
        assert_eq!(fresh.album_artist.as_deref(), Some("Fresh Album Artist"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn migration_drops_playlists_name_unique_and_keeps_rows() {
        let dir = std::env::temp_dir().join(format!(
            "aurora-migration-playlist-{}-{:x}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("old.db");
        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE media_items (
                    id TEXT PRIMARY KEY, title TEXT NOT NULL, artist TEXT NOT NULL,
                    album TEXT NOT NULL, duration_secs INTEGER NOT NULL DEFAULT 0,
                    source_type TEXT NOT NULL, file_path TEXT, art_path TEXT, music_id TEXT,
                    mtime INTEGER, size INTEGER, catalog_id TEXT, disc_no INTEGER, track_no INTEGER
                );
                CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT);
                CREATE TABLE playlists (id TEXT PRIMARY KEY, name TEXT UNIQUE NOT NULL);
                CREATE TABLE playlist_items (playlist_id TEXT NOT NULL, media_id TEXT NOT NULL, position INTEGER NOT NULL, PRIMARY KEY (playlist_id, position));
                CREATE TABLE lyrics (item_id TEXT PRIMARY KEY, source TEXT NOT NULL, ttml TEXT NOT NULL, fetched_at INTEGER NOT NULL DEFAULT 0);
                INSERT INTO playlists (id, name) VALUES ('p1', 'Jazz');
                INSERT INTO playlists (id, name) VALUES ('p2', 'Other');",
            ).unwrap();
        }
        let db = Db::open(&path).unwrap();
        let names: Vec<String> = db.list_playlists().unwrap()
            .into_iter().map(|p| p.name).collect();
        assert!(names.contains(&"Jazz".to_string()));
        assert!(names.contains(&"Other".to_string()));
        // The UNIQUE index on name is gone: a same-name playlist inserts fine.
        db.conn.execute(
            "INSERT INTO playlists (id, name, source_type) VALUES ('p3', 'Jazz', 'local')",
            [],
        ).unwrap();
        let names: Vec<String> = db.list_playlists().unwrap()
            .into_iter().map(|p| p.name).collect();
        assert_eq!(names.iter().filter(|n| *n == "Jazz").count(), 2);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn upsert_clears_album_artist_when_tag_is_removed() {
        let (mut db, dir) = tmp_db();
        let mut a = MediaItem::new("t".into(), "a".into(), "al".into(), 1, SourceType::Local, None);
        a.album_artist = Some("X".to_string());
        let id = a.id.clone();
        db.upsert_media(&a).unwrap();
        let mut b = MediaItem::new("t".into(), "a".into(), "al".into(), 1, SourceType::Local, None);
        b.album_artist = None;
        assert_eq!(b.id, id);
        db.upsert_media(&b).unwrap();
        let rows = db.list("").unwrap();
        let row = rows.iter().find(|i| i.id == id).unwrap();
        assert_eq!(row.album_artist, None, "a cleared tag must replace the stored artist, not keep it");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn upsert_same_path_twice_yields_one_row() {
        let (mut db, dir) = tmp_db();
        let path = PathBuf::from("/tmp/some/track.mp3");
        let a = MediaItem::new("t".into(), "a".into(), "al".into(), 1, SourceType::Local, Some(path.clone()));
        db.upsert_media(&a).unwrap();
        let b = MediaItem::new("t".into(), "a".into(), "al".into(), 1, SourceType::Local, Some(path));
        db.upsert_media(&b).unwrap();
        assert_eq!(db.count().unwrap(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn upsert_without_art_path_keeps_existing() {
        let (mut db, dir) = tmp_db();
        let mut a = MediaItem::new("t".into(), "a".into(), "al".into(), 1, SourceType::Local, None);
        a.art_path = Some(PathBuf::from("/tmp/a.jpg"));
        let id = a.id.clone();
        db.upsert_media(&a).unwrap();
        let mut b = MediaItem::new("t".into(), "a".into(), "al".into(), 1, SourceType::Local, None);
        b.art_path = None;
        assert_eq!(b.id, id);
        db.upsert_media(&b).unwrap();
        let rows = db.list("").unwrap();
        let row = rows.iter().find(|i| i.id == id).unwrap();
        assert_eq!(row.art_path, Some(PathBuf::from("/tmp/a.jpg")));
        let mut c = MediaItem::new("t".into(), "a".into(), "al".into(), 1, SourceType::Local, None);
        c.art_path = Some(PathBuf::from("/tmp/b.jpg"));
        db.upsert_media(&c).unwrap();
        let rows = db.list("").unwrap();
        let row = rows.iter().find(|i| i.id == id).unwrap();
        assert_eq!(row.art_path, Some(PathBuf::from("/tmp/b.jpg")));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn remove_excluded_local_deletes_excluded_and_samples_rows() {
        let (mut db, dir) = tmp_db();
        let root = dir.join("root");
        let excluded = root.join("excluded");
        let samples = root.join("keep").join("Samples");
        let keep = root.join("keep").join("keep");
        std::fs::create_dir_all(&excluded).unwrap();
        std::fs::create_dir_all(&samples).unwrap();
        std::fs::create_dir_all(&keep).unwrap();
        let excluded_file = excluded.join("a.mp3");
        let samples_file = samples.join("b.mp3");
        let keep_file = keep.join("c.mp3");
        std::fs::write(&excluded_file, b"x").unwrap();
        std::fs::write(&samples_file, b"x").unwrap();
        std::fs::write(&keep_file, b"x").unwrap();
        for (title, path) in [
            ("excluded", excluded_file),
            ("samples", samples_file),
            ("keep", keep_file),
        ] {
            db.upsert_media(&MediaItem::new(
                title.into(), "a".into(), "al".into(), 1, SourceType::Local, Some(path),
            )).unwrap();
        }
        let deleted = db.remove_excluded_local(std::slice::from_ref(&root), std::slice::from_ref(&excluded)).unwrap();
        assert_eq!(deleted, 2, "expected 2 rows deleted");
        let remaining = db.list("").unwrap();
        let titles: Vec<&str> = remaining.iter().map(|i| i.title.as_str()).collect();
        assert_eq!(titles, vec!["keep"], "expected only the keep row, got {:?}", titles);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn remove_excluded_local_handles_symlinked_library_root() {
        let (mut db, dir) = tmp_db();
        let real = dir.join("real");
        let ex = real.join("ex");
        let keep = real.join("keep");
        std::fs::create_dir_all(&ex).unwrap();
        std::fs::create_dir_all(&keep).unwrap();
        std::fs::write(ex.join("a.mp3"), b"x").unwrap();
        std::fs::write(keep.join("b.mp3"), b"x").unwrap();
        let link = dir.join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        db.upsert_media(&MediaItem::new(
            "excluded".into(), "a".into(), "al".into(), 1, SourceType::Local, Some(link.join("ex/a.mp3")),
        )).unwrap();
        db.upsert_media(&MediaItem::new(
            "keep".into(), "a".into(), "al".into(), 1, SourceType::Local, Some(link.join("keep/b.mp3")),
        )).unwrap();
        let deleted = db.remove_excluded_local(
            std::slice::from_ref(&link), std::slice::from_ref(&ex),
        ).unwrap();
        assert_eq!(deleted, 1, "expected 1 row deleted");
        let remaining = db.list("").unwrap();
        let titles: Vec<&str> = remaining.iter().map(|i| i.title.as_str()).collect();
        assert_eq!(titles, vec!["keep"], "expected only the keep row, got {:?}", titles);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn catalog_ids_v3_resets_empty_ids_once() {
        let (mut db, dir) = tmp_db();
        let path = dir.join("t.db");
        let item = MediaItem::new("t".into(), "a".into(), "al".into(), 1, SourceType::AppleMusic, None);
        let id = item.id.clone();
        db.upsert_media(&item).unwrap();
        db.set_catalog_id(&id, "").unwrap();
        db.delete_meta("catalog_ids_v3").unwrap();
        drop(db);

        let db = Db::open(&path).unwrap();
        let untried = db.untried_catalog_rows().unwrap();
        assert!(untried.iter().any(|(item_id, _, _, _)| item_id == &id), "expected the item in untried rows");
        drop(db);

        let db = Db::open(&path).unwrap();
        db.set_catalog_id(&id, "").unwrap();
        drop(db);

        let db = Db::open(&path).unwrap();
        let raw: Option<String> = db.conn
            .query_row("SELECT catalog_id FROM media_items WHERE id=?1", params![id], |r| r.get(0))
            .unwrap();
        assert_eq!(raw.as_deref(), Some(""), "expected \"\" to survive the second open");
        drop(db);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn deterministic_id_stable_across_constructions() {
        let a = MediaItem::new("t".into(), "a".into(), "al".into(), 1, SourceType::Local, Some(PathBuf::from("/nope/x.mp3")));
        let b = MediaItem::new("t".into(), "a".into(), "al".into(), 1, SourceType::Local, Some(PathBuf::from("/nope/x.mp3")));
        assert_eq!(a.id, b.id);
        assert!(a.id.starts_with("local:"));
    }

    fn put_3_occurrences(db: &mut Db) -> (String, String, String) {
        let mut local = MediaItem::new("Test Song".into(), "Artist".into(), "Album".into(), 200, SourceType::Local, Some(PathBuf::from("/tmp/fixture-a.mp3")));
        local.id = "local:fixture-a".into();
        let mut am = MediaItem::new("Test Song".into(), "Artist".into(), "Album".into(), 201, SourceType::AppleMusic, None);
        am.id = "apple:fixture-b".into();
        let mut ytm = MediaItem::new("Test Song".into(), "Artist".into(), "Album".into(), 199, SourceType::YouTubeMusic, None);
        ytm.id = "yt:fixture-c".into();
        ytm.yt_video_id = Some("vid123".into());
        ytm.thumbnail_url = Some("https://img/thumb.jpg".into());
        ytm.ytm_playback_url = Some("https://playback/base".into());
        for item in [&local, &am, &ytm] {
            db.upsert_media(item).unwrap();
        }
        ("local:fixture-a".into(), "apple:fixture-b".into(), "yt:fixture-c".into())
    }

    fn song_count(db: &Db) -> usize {
        let mut stmt = db.conn.prepare("SELECT COUNT(*) FROM songs").unwrap();
        stmt.query_row([], |r| r.get::<_, i64>(0)).unwrap() as usize
    }

    fn link_ids(db: &Db) -> Vec<(String, Option<i64>)> {
        let mut stmt = db.conn.prepare("SELECT id, link_id FROM media_items ORDER BY id").unwrap();
        stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?))).unwrap()
            .map(|r| r.unwrap()).collect()
    }

    #[test]
    fn relink_groups_across_sources_and_is_idempotent() {
        let (mut db, dir) = tmp_db();
        let (lid, aid, yid) = put_3_occurrences(&mut db);

        db.relink().unwrap();
        assert_eq!(song_count(&db), 1, "three occurrences of one song must merge into one group");
        let links = link_ids(&db);
        assert_eq!(links.len(), 3);
        let ids: Vec<i64> = links.iter().filter_map(|(_, l)| *l).collect();
        assert_eq!(ids.len(), 3, "every occurrence must carry the group's link_id");
        assert!(ids.iter().all(|&i| i == ids[0]), "all occurrences must share the same link_id");

        // Display occurrence is local; video provenance from the YTM occurrence.
        let (display_source, video_id, video_url, video_thumb) = {
            let mut stmt = db.conn.prepare("SELECT display_source, video_id, video_url, video_thumb FROM songs").unwrap();
            stmt.query_row([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, Option<String>>(3)?))
            }).unwrap()
        };
        assert_eq!(display_source, "local");
        assert_eq!(video_id.as_deref(), Some("vid123"));
        assert_eq!(video_url.as_deref(), Some("https://playback/base"));
        assert_eq!(video_thumb.as_deref(), Some("https://img/thumb.jpg"));

        // Idempotent: a second relink changes nothing.
        let before = link_ids(&db);
        db.relink().unwrap();
        assert_eq!(song_count(&db), 1);
        assert_eq!(link_ids(&db), before, "second relink must not rewrite link_id");

        // Removing an occurrence rebuilds the group: 2 occurrences now, 1 song.
        db.conn.execute("DELETE FROM media_items WHERE id=?1", params![aid]).unwrap();
        db.relink().unwrap();
        assert_eq!(song_count(&db), 1);
        let remaining = link_ids(&db);
        assert_eq!(remaining.len(), 2);
        let ids: Vec<i64> = remaining.iter().filter_map(|(_, l)| *l).collect();
        assert_eq!(ids.len(), 2);
        assert_eq!(ids[0], ids[1]);
        let _ = (lid, yid);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn list_songs_display_priority_merged_art_and_group_sources() {
        let (mut db, dir) = tmp_db();
        put_3_occurrences(&mut db);
        db.relink().unwrap();

        let songs = db.list_songs("").unwrap();
        assert_eq!(songs.len(), 1, "three occurrences must collapse to one display row");
        let song = &songs[0];
        assert_eq!(song.id, "local:fixture-a", "display occurrence must be the local one");
        assert_eq!(song.source_type, SourceType::Local);
        assert_eq!(song.group_sources, vec!["local".to_string(), "apple_music".to_string(), "youtube_music".to_string()]);
        assert!(song.link_id.is_some());

        // The display row (local, no art) falls back to the YTM sibling's
        // thumbnail for its art.
        assert_eq!(song.art_path, None);
        assert_eq!(song.thumbnail_url.as_deref(), Some("https://img/thumb.jpg"), "display row should fall back to the YTM sibling's thumbnail");

        // Filtering still works.
        assert!(db.list_songs("nothing-matches").unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lyrics_resolve_via_group_across_sources() {
        let (mut db, dir) = tmp_db();
        let (lid, _aid, yid) = put_3_occurrences(&mut db);
        db.relink().unwrap();
        db.set_lyrics_ttml(&yid, "ytm", "<ttml>lyrics-via-group</ttml>", 123).unwrap();

        // Ask the local occurrence: no lyrics of its own, but the group
        // resolves to the YTM lyrics.
        assert_eq!(db.get_lyrics_ttml(&lid), Some("<ttml>lyrics-via-group</ttml>".to_string()));

        // Local lyrics win when both exist (higher priority first).
        db.set_lyrics_ttml(&lid, "local", "<ttml>local-wins</ttml>", 124).unwrap();
        assert_eq!(db.get_lyrics_ttml(&lid), Some("<ttml>local-wins</ttml>".to_string()));

        // Unlinked items keep their own lyrics row.
        let mut solo = MediaItem::new("Solo".into(), "A".into(), "al".into(), 100, SourceType::Local, Some(PathBuf::from("/tmp/solo.mp3")));
        solo.id = "local:solo".into();
        db.upsert_media(&solo).unwrap();
        db.set_lyrics_ttml("local:solo", "local", "<ttml>solo</ttml>", 1).unwrap();
        assert_eq!(db.get_lyrics_ttml("local:solo"), Some("<ttml>solo</ttml>".to_string()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lyrics_resolve_prefers_higher_quality_over_source_priority() {
        let (mut db, dir) = tmp_db();
        let (lid, aid, _yid) = put_3_occurrences(&mut db);
        db.relink().unwrap();
        db.set_lyrics_ttml(&lid, "local",
            r#"<ttml><p begin="0.0" end="1.5">hello world</p></ttml>"#, 123).unwrap();
        let apple_ttml = r#"<ttml><p begin="0.0" end="1.5"><span begin="0.0" end="0.5">we</span><span begin="0.5" end="1.5">are</span></p></ttml>"#;
        db.set_lyrics_ttml(&aid, "apple_music", apple_ttml, 124).unwrap();
        // Apple carries syllable-timed TTML; local carries line-timed.
        // Quality wins regardless of source priority.
        assert_eq!(db.get_lyrics_ttml(&lid), Some(apple_ttml.to_string()));
        assert_eq!(db.get_lyrics_ttml(&aid), Some(apple_ttml.to_string()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_lyrics_ttml_never_downgrades() {
        let (mut db, dir) = tmp_db();
        let (lid, _aid, _yid) = put_3_occurrences(&mut db);
        db.relink().unwrap();
        let syllable = r#"<ttml><p begin="0.0" end="1.5"><span begin="0.0" end="0.5">we</span><span begin="0.5" end="1.5">are</span></p></ttml>"#;
        db.set_lyrics_ttml(&lid, "local", syllable, 100).unwrap();
        // A worse (line-timed) write is rejected; the syllable row stays.
        db.set_lyrics_ttml(&lid, "local",
            r#"<ttml><p begin="0.0" end="1.5">hello world</p></ttml>"#, 200).unwrap();
        assert_eq!(db.get_lyrics_ttml(&lid), Some(syllable.to_string()));
        // A same-or-better write replaces.
        let fresh = r#"<ttml><p begin="0.0" end="1.5"><span begin="0.0" end="1.5">fresh</span></p></ttml>"#;
        db.set_lyrics_ttml(&lid, "local", fresh, 300).unwrap();
        assert_eq!(db.get_lyrics_ttml(&lid), Some(fresh.to_string()));
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn remove_stale_local_keeps_rows_under_missing_dirs() {
        let (mut db, dir) = tmp_db();
        let live_dir = dir.join("live");
        std::fs::create_dir_all(&live_dir).unwrap();
        let mounted_dir = dir.join("mounted");
        std::fs::create_dir_all(&mounted_dir).unwrap();
        let missing_dir = dir.join("unmounted"); // never created: unmounted volume
        std::fs::create_dir_all(mounted_dir.join("sub")).unwrap();

        let mk = |id: &str, dir_path: &PathBuf, file: &str| MediaItem {
            id: id.into(), title: id.to_string(), artist: "A".into(), album: "al".into(),
            duration_secs: 10, source_type: SourceType::Local,
            file_path: Some(dir_path.join(file)), art_path: None, music_id: None,
            catalog_id: None, disc_no: None, track_no: None, album_artist: None,
            yt_video_id: None, thumbnail_url: None, ytm_playback_url: None, link_id: None,
            year: None,
            group_sources: Vec::new(),
        };

        // Row whose file exists on disk but is absent from the scan's live set.
        let kept_on_disk = mk("local:kept", &live_dir, "kept.mp3");
        std::fs::write(kept_on_disk.file_path.as_ref().unwrap(), b"x").unwrap();
        db.upsert_media(&kept_on_disk).unwrap();

        // Row under an unmounted dir (parent missing): kept even though the
        // scan saw nothing.
        let kept_unmounted = mk("local:unmounted", &missing_dir, "gone.mp3");
        db.upsert_media(&kept_unmounted).unwrap();

        // Row whose file was genuinely deleted from a live dir: removed.
        let deleted = mk("local:deleted", &mounted_dir.join("sub"), "deleted.mp3");
        std::fs::write(deleted.file_path.as_ref().unwrap(), b"x").unwrap();
        db.upsert_media(&deleted).unwrap();
        std::fs::remove_file(deleted.file_path.as_ref().unwrap()).unwrap();

        // A live row the scan saw: kept.
        let live = mk("local:live", &live_dir, "live.mp3");
        std::fs::write(live.file_path.as_ref().unwrap(), b"x").unwrap();
        db.upsert_media(&live).unwrap();
        let live_paths: std::collections::HashSet<PathBuf> =
            [live.file_path.clone().unwrap()].into_iter().collect();

        let removed = db.remove_stale_local(&live_paths).unwrap();
        assert_eq!(removed, 1, "only the genuinely-deleted row is removed");
        let remaining: Vec<String> = {
            let mut stmt = db.conn.prepare("SELECT id FROM media_items WHERE source_type='local' ORDER BY id").unwrap();
            stmt.query_map([], |r| r.get(0)).unwrap().collect::<Result<Vec<String>, _>>().unwrap()
        };
        assert_eq!(remaining, vec!["local:kept".to_string(), "local:live".to_string(), "local:unmounted".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod playlist_tests {
    use super::*;
    use crate::models::{MediaItem, SourceType};

    fn mk(id: &str, title: &str) -> MediaItem {
        MediaItem {
            id: id.to_string(),
            title: title.to_string(),
            artist: "artist".to_string(),
            album: "album".to_string(),
            duration_secs: 100,
            source_type: SourceType::Local,
            file_path: None,
            art_path: None,
            music_id: None,
            catalog_id: None,
            disc_no: None,
            track_no: None,
            album_artist: None,
        yt_video_id: None,
        thumbnail_url: None,
        ytm_playback_url: None,
        link_id: None,
        year: None,
        group_sources: Vec::new(),
        }
    }

    #[test]
    fn favorites_playlist_is_maintained() {
        let tmp = std::env::temp_dir().join(format!("aurora-test-fav-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        let mut db = Db::open(&tmp).unwrap();
        db.upsert_media(&mk("local:m1", "one")).unwrap();
        db.upsert_media(&mk("local:m2", "two")).unwrap();
        db.set_favorite("local:m1", true).unwrap();
        db.set_favorite("local:m2", true).unwrap();
        assert_eq!(db.favorite_ids().unwrap().len(), 2);
        let ids = vec!["local:m1".to_string(), "local:m2".to_string()];
        db.sync_favorites_playlist(&ids).unwrap();
        let playlists = db.list_playlists().unwrap();
        let fav = playlists.iter().find(|p| p.name == "Aurora Favorites").expect("Aurora Favorites playlist");
        assert_eq!(db.playlist_items(&fav.id).unwrap(), ids);
        // dropping one keeps the playlist with one item
        db.set_favorite("local:m2", false).unwrap();
        db.sync_favorites_playlist(&["local:m1".to_string()]).unwrap();
        let playlists = db.list_playlists().unwrap();
        let fav = playlists.iter().find(|p| p.name == "Aurora Favorites").expect("Aurora Favorites playlist");
        assert_eq!(db.playlist_items(&fav.id).unwrap(), vec!["local:m1".to_string()]);
        // empty set removes the playlist
        db.set_favorite("local:m1", false).unwrap();
        db.sync_favorites_playlist(&[]).unwrap();
        assert!(db.list_playlists().unwrap().iter().all(|p| p.name != "Aurora Favorites"));
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn create_and_list_playlist() {
        let tmp = std::env::temp_dir().join(format!("aurora-test-playlist-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        let mut db = Db::open(&tmp).unwrap();
        let m1 = mk("local:m1", "one");
        let m2 = mk("local:m2", "two");
        db.upsert_media(&m1).unwrap();
        db.upsert_media(&m2).unwrap();
        let id = db.create_playlist("mine", &["local:m1".to_string(), "local:m2".to_string()]).unwrap();
        let playlists = db.list_playlists().unwrap();
        assert_eq!(playlists.len(), 1);
        assert_eq!(playlists[0].name, "mine");
        assert_eq!(playlists[0].source_type, "local");
        assert_eq!(playlists[0].count, 2);
        assert_eq!(db.playlist_items(&id).unwrap(), vec!["local:m1".to_string(), "local:m2".to_string()]);
        // duplicate name fails
        assert!(db.create_playlist("mine", &["local:m1".to_string()]).is_err());
        assert!(db.delete_playlist(&id).unwrap() > 0);
        assert!(db.list_playlists().unwrap().is_empty());
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn recent_local_playlists_and_append() {
        let tmp = std::env::temp_dir().join(format!("aurora-test-recent-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        let mut db = Db::open(&tmp).unwrap();
        db.upsert_media(&mk("local:m1", "one")).unwrap();
        db.upsert_media(&mk("local:m2", "two")).unwrap();
        let a = db.create_playlist("a", &["local:m1".to_string()]).unwrap();
        let b = db.create_playlist("b", &["local:m2".to_string()]).unwrap();
        let recent = db.recent_local_playlists(10).unwrap();
        assert_eq!(recent.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), vec![b.as_str(), a.as_str()]);
        db.append_tracks_to_playlist(&a, &["local:m2".to_string()]).unwrap();
        let recent = db.recent_local_playlists(10).unwrap();
        assert_eq!(recent.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), vec![a.as_str(), b.as_str()]);
        assert_eq!(db.playlist_items(&a).unwrap(), vec!["local:m1".to_string(), "local:m2".to_string()]);
        assert_eq!(db.recent_local_playlists(1).unwrap().len(), 1);
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn replace_apple_playlists_roundtrip() {
        let tmp = std::env::temp_dir().join(format!("aurora-test-applepl-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        let mut db = Db::open(&tmp).unwrap();
        // one Apple track known by music_id
        db.upsert_media(&MediaItem {
            id: "apple:sid".to_string(),
            title: "t".to_string(), artist: "a".to_string(), album: "al".to_string(),
            duration_secs: 60, source_type: SourceType::AppleMusic,
            file_path: None, art_path: None, music_id: Some("sid".to_string()),
            catalog_id: None, disc_no: None, track_no: None, album_artist: None,
        yt_video_id: None,
        thumbnail_url: None,
        ytm_playback_url: None,
        link_id: None,
        year: None,
        group_sources: Vec::new(),
        }).unwrap();
        let pid_import = ApplePlaylistImport {
            pid: "pl1".to_string(),
            name: "Apple favorites".to_string(),
            track_pids: vec!["sid".to_string(), "unknown".to_string()],
        };
        let matched = db.replace_apple_playlists(&[pid_import]).unwrap();
        assert_eq!(matched, 1);
        let playlists = db.list_playlists().unwrap();
        assert_eq!(playlists.len(), 1);
        assert_eq!(playlists[0].source_type, "apple_music");
        assert_eq!(playlists[0].count, 1);
        let items = db.playlist_items(&playlists[0].id).unwrap();
        assert_eq!(items, vec!["apple:sid".to_string()]);
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn replace_ytm_playlists_roundtrip() {
        let tmp = std::env::temp_dir().join(format!("aurora-test-ytmpl-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        let mut db = Db::open(&tmp).unwrap();
        // one YouTube Music track known by yt_video_id
        db.upsert_media(&MediaItem {
            id: "ytm:vid1".to_string(),
            title: "t".to_string(), artist: "a".to_string(), album: "al".to_string(),
            duration_secs: 60, source_type: SourceType::YouTubeMusic,
            file_path: None, art_path: None, music_id: None,
            catalog_id: None, disc_no: None, track_no: None, album_artist: None,
            yt_video_id: Some("vid1".to_string()),
            thumbnail_url: None,
            ytm_playback_url: None,
            link_id: None,
            year: None,
            group_sources: Vec::new(),
        }).unwrap();
        let import = YtmPlaylistImport {
            browse_id: "VLpl1".to_string(),
            name: "YTM favorites".to_string(),
            track_video_ids: vec!["vid1".to_string(), "unknown".to_string()],
        };
        let matched = db.replace_ytm_playlists(&[import]).unwrap();
        assert_eq!(matched, 1);
        let playlists = db.list_playlists().unwrap();
        assert_eq!(playlists.len(), 1);
        assert_eq!(playlists[0].source_type, "youtube_music");
        assert_eq!(playlists[0].count, 1);
        let items = db.playlist_items(&playlists[0].id).unwrap();
        assert_eq!(items, vec!["ytm:vid1".to_string()]);
        // second replace is idempotent and keeps unknown state away from others
        let import2 = YtmPlaylistImport {
            browse_id: "VLpl2".to_string(),
            name: "New set".to_string(),
            track_video_ids: vec!["vid1".to_string()],
        };
        let matched = db.replace_ytm_playlists(&[import2]).unwrap();
        assert_eq!(matched, 1);
        let playlists = db.list_playlists().unwrap();
        assert_eq!(playlists.len(), 1);
        assert_eq!(playlists[0].name, "New set");
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn track_numbers_migrate_old_schema_on_scratch_copy() {
        // Build a scratch DB with the pre-track-number schema and one row.
        let tmp = std::env::temp_dir().join(format!("aurora-test-trackcols-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        let conn = rusqlite::Connection::open(&tmp).unwrap();
        conn.execute_batch(
            "CREATE TABLE media_items (
                id TEXT PRIMARY KEY, title TEXT NOT NULL, artist TEXT NOT NULL, album TEXT NOT NULL,
                duration_secs INTEGER NOT NULL DEFAULT 0, source_type TEXT NOT NULL,
                file_path TEXT, art_path TEXT, music_id TEXT, mtime INTEGER, size INTEGER, catalog_id TEXT);
             CREATE TABLE playlists (id TEXT PRIMARY KEY, name TEXT UNIQUE NOT NULL);
             CREATE TABLE playlist_items (playlist_id TEXT NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
                media_id TEXT NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
                position INTEGER NOT NULL, PRIMARY KEY (playlist_id, position));
             CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT);
             CREATE TABLE lyrics (item_id TEXT PRIMARY KEY, source TEXT NOT NULL, ttml TEXT NOT NULL, fetched_at INTEGER NOT NULL DEFAULT 0);
             INSERT INTO media_items(id,title,artist,album,duration_secs,source_type) VALUES('old-1','T','A','AL',10,'local');",
        ).unwrap();
        drop(conn);

        let mut db = Db::open(&tmp).unwrap();

        // Columns exist after the migration.
        let n_disc: i64 = db.conn.query_row(
            "SELECT count(*) FROM pragma_table_info('media_items') WHERE name='disc_no'", [], |r| r.get(0)).unwrap();
        let n_track: i64 = db.conn.query_row(
            "SELECT count(*) FROM pragma_table_info('media_items') WHERE name='track_no'", [], |r| r.get(0)).unwrap();
        assert!(n_disc > 0, "disc_no must be added");
        assert!(n_track > 0, "track_no must be added");
        // A one-time re-read flag is set for the migration.
        assert_eq!(db.get_meta("track_no_reindex_pending").as_deref(), Some("1"));
        // The old row roundtrips with track/disc unset.
        let rows = db.list("").unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "old-1");
        assert_eq!(rows[0].disc_no, None);
        assert_eq!(rows[0].track_no, None);
        // Consuming the flag (like the app does at startup) leaves it cleared.
        db.delete_meta("track_no_reindex_pending").unwrap();
        assert_eq!(db.get_meta("track_no_reindex_pending"), None);

        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn track_numbers_roundtrip_through_upsert() {
        let tmp = std::env::temp_dir().join(format!("aurora-test-trackround-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        let mut db = Db::open(&tmp).unwrap();
        let path = std::path::PathBuf::from("/tmp/some/track.mp3");
        let mut item = MediaItem::new("n".into(), "a".into(), "al".into(), 60, SourceType::Local, Some(path));
        item.disc_no = Some(2);
        item.track_no = Some(7);
        db.upsert_media(&item).unwrap();
        let rows = db.list("").unwrap();
        assert_eq!(rows[0].disc_no, Some(2));
        assert_eq!(rows[0].track_no, Some(7));
        // Re-upsert with an unset disk must not wipe the stored disc number.
        item.disc_no = None;
        item.track_no = None;
        db.upsert_media(&item).unwrap();
        let rows = db.list("").unwrap();
        assert_eq!(rows[0].disc_no, Some(2));
        assert_eq!(rows[0].track_no, Some(7));
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn remove_stale_apple_keeps_catalog_added_rows_without_persistent_id() {
        let tmp = std::env::temp_dir().join(format!("aurora-test-staleapple-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        let mut db = Db::open(&tmp).unwrap();
        // Scan-created row with a persistent id that is NOT in the fresh scan set.
        let mut dead = MediaItem::new("Dead Track".into(), "Dead Artist".into(), "Dead Album".into(), 10, SourceType::AppleMusic, None);
        dead.id = "apple:dead-pid".to_string();
        dead.music_id = Some("dead-pid".to_string());
        db.upsert_media(&dead).unwrap();
        // Catalog-added row that never resolved (no music_id) but carries a catalog id.
        let mut added = MediaItem::new("Added Track".into(), "Added Artist".into(), "Added Album".into(), 10, SourceType::AppleMusic, None);
        added.id = "apple:added-cat".to_string();
        added.catalog_id = Some("cat-1".to_string());
        db.upsert_media(&added).unwrap();
        // Fresh-scan row (must survive).
        let mut alive = MediaItem::new("Alive Track".into(), "Alive Artist".into(), "Alive Album".into(), 10, SourceType::AppleMusic, None);
        alive.id = "apple:alive-pid".to_string();
        alive.music_id = Some("alive-pid".to_string());
        db.upsert_media(&alive).unwrap();

        let alive_set: std::collections::HashSet<String> = ["alive-pid".to_string()].into_iter().collect();
        let deleted = db.remove_stale_apple(&alive_set).unwrap();
        assert_eq!(deleted, 1, "only the dead scan row may be removed");
        let rows = db.list("").unwrap();
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert!(ids.contains(&"apple:alive-pid"));
        assert!(ids.contains(&"apple:added-cat"), "catalog-added row must survive the sweep");
        assert!(!ids.contains(&"apple:dead-pid"));
        let _ = std::fs::remove_file(&tmp);
    }
}

// ---- catalog id support (F5) ----

/// One Apple track with no catalog id yet: (item_id, title, artist, album).
pub type CatalogRow = (String, String, String, String);

impl Db {
    /// Apple tracks with catalog_id IS NULL, in stable order.
    pub fn untried_catalog_rows(&self) -> Result<Vec<CatalogRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, title, artist, album FROM media_items WHERE source_type='apple_music' AND catalog_id IS NULL ORDER BY album, title")?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Write the catalog id for one track.
    pub fn set_catalog_id(&self, item_id: &str, catalog_id: &str) -> Result<()> {
        self.count_write_op();
        self.conn.execute(
            "UPDATE media_items SET catalog_id=?1 WHERE id=?2",
            params![catalog_id, item_id],
        )?;
        Ok(())
    }

    /// Force-index reset: "" (no match) → NULL so the row is retried.
    pub fn reset_empty_catalog_ids(&mut self) -> Result<()> {
        self.count_write_op();
        self.conn.execute(
            "UPDATE media_items SET catalog_id=NULL WHERE catalog_id=''",
            [],
        )?;
        Ok(())
    }

    /// Fetch the raw TTML for an item, if ever stored (fetched once ever).
    /// Resolve lyrics through the song group (cross-library): every sibling
    /// occurrence carries one row; the best-quality row wins (untimed <
    /// line timed < syllable timed), with source priority then first-seen
    /// breaking ties.
    pub fn get_lyrics_ttml(&self, item_id: &str) -> Option<String> {
        let sid: Option<i64> = self
            .conn
            .query_row("SELECT link_id FROM media_items WHERE id=?1", params![item_id], |r| r.get::<_, Option<i64>>(0))
            .ok()
            .flatten();

        let mut candidates: Vec<(String, String, i64)> = Vec::new();
        if let Some(sid) = sid {
            let mut stmt = self
                .conn
                .prepare("SELECT id, source_type, first_seen FROM media_items WHERE link_id=?1")
                .ok()?;
            let rows = stmt
                .query_map(params![sid], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))
                })
                .ok()?
                .collect::<Result<Vec<_>, _>>()
                .ok()?;
            candidates.extend(rows);
        } else {
            // Unlinked item: its own row only.
            candidates.push((item_id.to_string(), "local".to_string(), 0));
        }

        // quality desc, source priority asc, first-seen asc
        let mut best: Option<((i32, i32, i64), String)> = None;
        for (id, source_type, first_seen) in &candidates {
            let Some(ttml) = self
                .conn
                .query_row("SELECT ttml FROM lyrics WHERE item_id=?1", params![id], |r| r.get::<_, String>(0))
                .ok()
                .filter(|s: &String| !s.is_empty())
            else {
                continue;
            };
            let q = crate::lyrics::quality(&crate::lyrics::parse_ttml(&ttml));
            let prio = crate::linking::source_priority(source_type);
            let key = (i32::from(q), -i32::from(prio), -first_seen);
            match &best {
                Some((bk, _)) if *bk >= key => {}
                _ => best = Some((key, ttml)),
            }
        }
        best.map(|(_, ttml)| ttml)
    }

    /// Store the raw TTML permanently. Never downgrades an existing row:
    /// when the stored TTML is of higher quality than the new one, the new
    /// one is rejected (the better raw row is kept).
    pub fn set_lyrics_ttml(&mut self, item_id: &str, source: &str, ttml: &str, fetched_at: i64) -> Result<()> {
        let existing: Option<String> = self
            .conn
            .query_row("SELECT ttml FROM lyrics WHERE item_id=?1", params![item_id], |r| r.get::<_, String>(0))
            .ok()
            .filter(|s: &String| !s.is_empty());
        if let Some(existing) = existing {
            let existing_q = crate::lyrics::quality(&crate::lyrics::parse_ttml(&existing));
            let new_q = crate::lyrics::quality(&crate::lyrics::parse_ttml(ttml));
            if new_q < existing_q {
                return Ok(()); // keep the better raw TTML
            }
        }
        self.count_write_op();
        self.conn.execute(
            "INSERT OR REPLACE INTO lyrics (item_id, source, ttml, fetched_at) VALUES (?1, ?2, ?3, ?4)",
            params![item_id, source, ttml, fetched_at],
        )?;
        Ok(())
    }
}
