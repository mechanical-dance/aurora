use anyhow::{Context, Result};
use rusqlite::{params, Connection};
use std::path::{Path, PathBuf};

use crate::models::{MediaItem, SourceType};

pub struct Db {
    conn: Connection,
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
    art_path TEXT
);
CREATE TABLE IF NOT EXISTS playlists (
    id TEXT PRIMARY KEY,
    name TEXT UNIQUE NOT NULL
);
CREATE TABLE IF NOT EXISTS playlist_items (
    playlist_id TEXT NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
    media_id TEXT NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    PRIMARY KEY (playlist_id, position)
);
CREATE INDEX IF NOT EXISTS idx_media_source ON media_items(source_type);
CREATE INDEX IF NOT EXISTS idx_media_title ON media_items(title);
";

impl Db {
    pub fn open(path: &Path) -> Result<Db> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
        let conn = Connection::open(path)
            .with_context(|| format!("opening {}", path.display()))?;
        conn.execute_batch(SCHEMA)?;
        Ok(Db { conn })
    }

    pub fn upsert_media(&mut self, item: &MediaItem) -> Result<()> {
        self.conn.execute(
            "INSERT INTO media_items(id,title,artist,album,duration_secs,source_type,file_path,art_path)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
             ON CONFLICT(id) DO UPDATE SET title=excluded.title, artist=excluded.artist,
               album=excluded.album, duration_secs=excluded.duration_secs,
               file_path=excluded.file_path, art_path=excluded.art_path",
            params![
                item.id, item.title, item.artist, item.album, item.duration_secs,
                item.source_type.to_string(),
                item.file_path.as_ref().map(|p| p.to_string_lossy().into_owned()),
                item.art_path.as_ref().map(|p| p.to_string_lossy().into_owned()),
            ],
        )?;
        Ok(())
    }


    pub fn remove_stale_local(&mut self, live_paths: &std::collections::HashSet<PathBuf>) -> Result<usize> {
        let mut stmt = self.conn.prepare("SELECT id, file_path FROM media_items WHERE source_type='local'")?;
        let rows = stmt
            .query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut deleted = 0usize;
        for (id, path) in rows {
            let p = path.map(std::path::PathBuf::from);
            let alive = p.as_ref().map(|p| live_paths.contains(p)).unwrap_or(false);
            if !alive {
                self.conn.execute("DELETE FROM media_items WHERE id=?1", params![id])?;
                deleted += 1;
            }
        }
        Ok(deleted)
    }

    pub fn list(&self, filter: &str) -> Result<Vec<MediaItem>> {
        let needle = format!("%{}%", filter.to_lowercase());
        let mut stmt = self.conn.prepare(
            "SELECT id,title,artist,album,duration_secs,source_type,file_path,art_path
             FROM media_items
             WHERE lower(title||' '||artist||' '||album) LIKE ?1
             ORDER BY artist COLLATE NOCASE, album COLLATE NOCASE, title COLLATE NOCASE",
        )?;
        let rows = stmt.query_map(params![needle], row_to_item)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn count(&self) -> Result<usize> {
        let n: i64 = self.conn.query_row("SELECT COUNT(*) FROM media_items", [], |r| r.get(0))?;
        Ok(n as usize)
    }

    pub fn count_art(&self) -> Result<usize> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM media_items WHERE art_path IS NOT NULL AND art_path != ''",
            [], |r| r.get(0),
        )?;
        Ok(n as usize)
    }
}

fn row_to_item(r: &rusqlite::Row) -> rusqlite::Result<MediaItem> {
    let st: String = r.get(5)?;
    let source_type = if st == "apple_music" { SourceType::AppleMusic } else { SourceType::Local };
    let fp: Option<String> = r.get(6)?;
    let ap: Option<String> = r.get(7)?;
    Ok(MediaItem {
        id: r.get(0)?,
        title: r.get(1)?,
        artist: r.get(2)?,
        album: r.get(3)?,
        duration_secs: r.get(4)?,
        source_type,
        file_path: fp.filter(|s| !s.is_empty()).map(std::path::PathBuf::from),
        art_path: ap.filter(|s| !s.is_empty()).map(std::path::PathBuf::from),
    })
}

impl MediaItem {
    pub fn new(
        title: String, artist: String, album: String, duration_secs: i64,
        source_type: SourceType, file_path: Option<std::path::PathBuf>,
    ) -> MediaItem {
        MediaItem {
            id: uuid::Uuid::new_v4().to_string(),
            title, artist, album, duration_secs, source_type, file_path,
            art_path: None,
        }
    }

}

