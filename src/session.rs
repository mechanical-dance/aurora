//! Session restore: save/restore the current track across runs.
//!
//! Stored in the `meta` table under key `session` as JSON. Written on quit
//! (or cleared when nothing is playing), read at startup.

use serde::{Deserialize, Serialize};

use crate::db::Db;
use crate::source_set::SourceSet;

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct SessionState {
    pub item_id: String,
    pub position: f64,
    pub duration: f64,
    pub queue_ids: Vec<String>,         // queue order as played
    pub original_ids: Option<Vec<String>>, // pre-shuffle order
    pub pos: usize,
    pub shuffle: bool,
    pub repeat: String,                 // RepeatMode::label()
    pub volume: u8,
    pub muted: bool,
    /// Locked state saved alongside the session.
    #[serde(default)]
    pub locked: bool,
    /// Was the session playing at save time. Defaults to paused for
    /// sessions saved before the flag existed — restoring must never
    /// auto-play an old session.
    #[serde(default = "default_paused")]
    pub paused: bool,
    /// Library source filter. Sessions saved before the filter existed
    /// gain "all sources" defaults for every missing field.
    #[serde(default)]
    pub library_sources: SourceSet,
    /// Queue source filter. Sessions saved before the filter existed
    /// gain "all sources" defaults for every missing field.
    #[serde(default)]
    pub queue_sources: SourceSet,
    /// Id of the row selected at save time (the cursor the user was on).
    /// Sessions saved before this field existed restore the current behavior
    /// (cursor on the current track).
    #[serde(default)]
    pub selected_item_id: Option<String>,
}

fn default_paused() -> bool { true }

pub fn save(db: &mut Db, state: &SessionState) -> anyhow::Result<()> {
    let json = serde_json::to_string(state)?;
    db.set_meta("session", &json)?;
    Ok(())
}

pub fn load(db: &Db) -> Option<SessionState> {
    let json = db.get_meta("session")?;
    serde_json::from_str(&json).ok()
}

pub fn delete(db: &mut Db) -> anyhow::Result<()> {
    db.delete_meta("session")?;
    Ok(())
}
