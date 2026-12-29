mod draw;
mod menu;
mod events;
mod index;
mod input;
mod media;
mod playback;
mod queue_ops;
mod recovery;
mod util;
mod visualizer;
mod search;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod snapshots;

use util::*;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};

use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph},
    Frame,
};

use crate::art::{spawn_load, spawn_apple_art, spawn_song_art, music_is_running, album_art_key, fetch_apple_art};
use crate::catalog::{self, CatalogMsg};
use crate::lyrics::{self, Lyrics, LyricsMsg};
use ratatui_image::protocol::StatefulProtocol;
use crate::db::Db;
use crate::indexer;
use crate::models::{MediaItem, SourceType};
use crate::orchestrator::PredictiveClock;
use crate::action::{default_keymap, Action, Keymap};
use crate::overlay::{self, Overlay};
use crate::nav::{self, Drill, Nav, RowKind, Section, ViewRow};

/// Which panels are collapsed. Library and now playing are mutually exclusive.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Collapsed { pub sidebar: bool, pub library: bool, pub now_playing: bool }
impl Collapsed {
    /// meta value: comma list of collapsed names, e.g. "sidebar,library".
    pub fn to_meta(self) -> String {
        let mut v = Vec::new();
        if self.sidebar { v.push("sidebar"); }
        if self.library { v.push("library"); }
        if self.now_playing { v.push("now-playing"); }
        v.join(",")
    }
    pub fn from_meta(s: &str) -> Self {
        let has = |n: &str| s.split(',').any(|p| p.trim() == n);
        let c = Collapsed { sidebar: has("sidebar"), library: has("library"), now_playing: has("now-playing") };
        if c.library && c.now_playing { Collapsed { library: false, ..c } } else { c }
    }
}

/// Lyrics display mode: `y` cycles off → mini → full (only when the song has lyrics).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LyricsMode {
    #[default]
    Off,
    Mini,
    Full,
}

impl LyricsMode {
    pub fn next(self) -> Self {
        match self {
            LyricsMode::Off => LyricsMode::Mini,
            LyricsMode::Mini => LyricsMode::Full,
            LyricsMode::Full => LyricsMode::Off,
        }
    }
}

/// Source-tagged index event (per-source job).
pub enum IndexMsg {
    /// Structured progress for a running source: `done` items out of
    /// `total` (total 0 = total not known yet).
    Progress { source: indexer::IndexSource, done: usize, total: usize },
    Batch { source: indexer::IndexSource, items: Vec<MediaItem> },
    Done { source: indexer::IndexSource, live_paths: std::collections::HashSet<PathBuf>, apple_ok: bool, apple_ids: Option<std::collections::HashSet<String>>, ytm_ids: Option<std::collections::HashSet<String>> },
    /// A2: per-song artist credits from the YouTube Music library. Forwarded
    /// to the writer thread so the track_artists rows are written in the
    /// same writer-owned flow as the items (one DB connection).
    YtmCredits { credits: Vec<(String, Vec<(String, String)>)> },
    Failed { source: indexer::IndexSource, error: String },
}

/// Result of the deferred play-confirmation (Apple Music path). Carries the
/// target item so the event loop can apply the confirmed state.
#[derive(Clone)]
pub(crate) struct CurrentPlay {
    pub item: MediaItem,
    pub paused: bool,
    /// When set, the clock was frozen because the driver stopped: resume
    /// back here on unpause. None on a normally-playing track.
    pub resume_from: Option<f64>,
}

/// Pause/play intent from a toggle (item 13). Fresh while younger than 2 s:
/// the Apple watcher's stale `paused` is ignored (unless it matches the intent).
#[derive(Clone)]
pub(crate) struct PauseIntent {
    /// The paused state we want (after the toggle).
    pub paused: bool,
    pub since: std::time::Instant,
    /// How many times Pause/Resume has been re-sent.
    pub resent: u8,
    pub last_resend_at: Option<std::time::Instant>,
}

/// How the art pane renders. KittyClassic sends kitty graphics escapes
/// out-of-band and the pane interior stays blank; Ratatui renders in-buffer
/// via ratatui-image (optionally forced to half-blocks).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtBackend {
    Ratatui,
    KittyClassic,
}

/// Rectangles captured in the last `draw` call — hit-tested on mouse scroll.
#[derive(Debug, Clone, Copy, Default)]
pub struct Panes {
    pub list: Rect,
    pub sidebar: Rect,
    pub right: Rect,
    pub hints: Rect,
}

impl Panes {
    fn contains(&self, col: u16, row: u16) -> Option<Pane> {
        let pos = ratatui::layout::Position::new(col, row);
        if self.list.width > 0 && self.list.contains(pos) { return Some(Pane::List); }
        if self.sidebar.width > 0 && self.sidebar.contains(pos) { return Some(Pane::Sidebar); }
        if self.right.width > 0 && self.right.contains(pos) { return Some(Pane::Right); }
        if self.hints.width > 0 && self.hints.contains(pos) { return Some(Pane::Hints); }
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane { List, Sidebar, Right, Hints }

/// What the track info overlay shows; None fields are still loading.
pub struct TrackInfo {
    pub item: MediaItem,
    pub props: Option<Result<crate::trackinfo::Rows, String>>,
    pub credits: Option<Result<Vec<crate::trackinfo::CreditGroup>, String>>,
}

/// Active selection session (selection mode is on): the anchor is keyed by
/// track id, never by row, so sorts/filters/sections cannot silently retarget
/// it. `owned` holds the track ids this session added to `marks`; on reversal
/// only those rows that just left the span are removed, so independent marks
/// made before the session are never erased.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectionSession {
    pub anchor: String,
    pub owned: Vec<String>,
}

/// Per-frame memo for sidebar counts; cleared at the top of draw.
#[derive(Default)]
pub struct FrameCounts {
    pub filtered_n: Option<usize>,
    pub loaded_tag: Option<String>,
    pub queue_n: Option<usize>,
}

/// In-flight or completed artist-explore state for the catalog view.
/// While this is `Some`, `App::view_items` returns the catalog's track
/// list instead of the library.
pub struct CatalogArtistView {
    /// The artist name as entered (or returned by search).
    pub artist: String,
    /// The artist's tracks (search hits + album fetches, deduped).
    pub items: Vec<MediaItem>,
    /// Coverage/failure notes shown in the pane footer.
    pub notes: Vec<String>,
    /// True while the background worker is fetching.
    pub loading: bool,
    /// Background receiver; cleared once the message lands.
    pub rx: Option<std::sync::mpsc::Receiver<crate::catalog_search::ArtistExploreMsg>>,
}

impl App {
    /// The items backing the current view: the catalog view's track list
    /// when it is active, otherwise the library. Row indices into
    /// `self.view` refer to THIS list.
    pub fn view_items(&self) -> &[MediaItem] {
        match &self.catalog_artist {
            Some(v) => &v.items,
            None => &self.items,
        }
    }
}

pub struct App {
    pub db: Db,
    /// Path to the SQLite database (reopened by the lyrics thread for TTML cache).
    pub db_path: std::path::PathBuf,
    /// Library source filter (which sources the library views read).
    /// Persisted in the session. Never touches the queue.
    pub library_sources: crate::source_set::SourceSet,
    /// Whether the library row's children are shown in the sidebar.
    pub library_expanded: bool,
    /// Queue source filter (which queue entries are included). Independent
    /// of the library filter — excluded entries stay in the queue, hidden
    /// and skipped on advance. Persisted in the session.
    /// Whether the queue row's children are shown in the sidebar.
    /// Whether the playlists row's children (the individual playlists) are
    /// shown in the sidebar.
    pub playlists_expanded: bool,
    /// Whether the YouTube Music index job is enabled (mirrors the
    /// `index_youtube_music` config). Set by main at startup.
    pub index_youtube_music: bool,
    /// Whether the radio auto-advance fetches YouTube Music's `next`
    /// endpoint and appends the songs when the queue runs low (mirrors
    /// the `radio_autoplay` config, default false). Set by main at startup.
    pub radio_autoplay: bool,
    /// YouTube Music auth specification (JSON string or file path) or
    /// `None` to skip the YouTube Music index job. Set by main at startup.
    pub ytm_auth: Option<String>,
    /// True when the Apple Music scan failed (no permission/failed JXA). Unavailable
    /// sources are dimmed in the sidebar — they cannot be indexed either way.
    pub apple_unavailable: bool,
    /// Live indexing status per source (e.g. "indexing: 3/42 files"). Cleared
    /// when the source's job finishes.
    /// Per-source progress for the current run, keyed by source.
    pub index_progress: std::collections::HashMap<crate::source_set::SourceId, (usize, usize)>,
    /// Sources still running this run, in stable order. Drives which
    /// fields the top-bar line cycles through.
    pub index_active: Vec<crate::source_set::SourceId>,
    /// Index into `index_active` for the 3-second top-bar cycle.
    pub index_cycle_index: usize,
    /// When the 3-second cycle last advanced.
    pub index_cycle_at: Option<std::time::Instant>,
    /// Where the sidebar cursor is: the library row, one of its source
    /// children, or one of the content sections. Control rows (library +
    /// children) are not list views — the pane keeps the last content
    /// section while the cursor is on them.
    pub sidebar_cursor: crate::nav::SidebarCursor,
    /// Set once per run when an apple-token status line is shown.
    pub apple_token_hint_shown: bool,
    pub items: Vec<MediaItem>,
    pub nav: Nav,
    /// Which panels are collapsed (persisted in meta `collapsed`).
    pub collapsed: Collapsed,
    /// Current help page size (lines per page); input clamps scroll against it.
    pub help_page: usize,
    /// Height of the terminal area (set each draw); the menu sizes itself off it.
    pub frame_h: u16,
    /// Index of the first row rendered by the list (set each draw).
    pub list_start: usize,
    /// Track info overlay state (M3c). `track_info_rx` drives the background load.
    pub track_info: Option<TrackInfo>,
    pub track_info_rx: Option<Receiver<crate::trackinfo::TrackInfoMsg>>,
    /// Credits already fetched for an item id (Ok results only).
    pub credits_cache: std::collections::HashMap<String, Vec<crate::trackinfo::CreditGroup>>,
    /// Page height of the last drawn track info box.
    pub info_page: usize,
    pub search_mode: bool,
    /// Cursor position (row index and viewport start) captured when the search
    /// box was opened; restored when the box closes so closing does not snap
    /// the cursor to the top of the list. Transient, not persisted.
    pub pre_search: Option<(usize, usize)>,
    pub view: Vec<ViewRow>,
    /// Set by rebuild_view; consumed by handle_key so the selection span
    /// is only re-resolved when the view actually changed.
    pub view_rebuilt: bool,
    /// Whether the last draw was in compact mode. Compact mode switches to
    /// the Queue once — entering it — not on every ordinary redraw.
    pub compact_mode_active: bool,
    pub selected: usize,
    pub current: Option<CurrentPlay>,
    pub clock: PredictiveClock,
    pub players: crate::player::PlayerHandle,
    /// Play command in flight: an event has not arrived yet.
    pub pending_load: Option<MediaItem>,
    /// When the in-flight load was dispatched (for the load-time histogram).
    pub pending_load_started: Option<std::time::Instant>,
    /// Supersession token for the in-flight load dispatched at play_item.
    /// Any Loaded/TrackEnd event whose seq is older is discarded — a late
    /// event from a superseded load must never apply or advance the queue.
    pub pending_load_seq: Option<u64>,
    /// Supersession token of the load currently confirmed as `current`.
    pub current_load_seq: Option<u64>,
    /// Set when the user cleared the queue: the Next/Previous library
    /// fallback must not resurrect entries the user explicitly discarded.
    /// Cleared whenever a new, non-empty queue is built or restored.
    pub queue_cleared: bool,
    /// Identity of the load most recently superseded by the current
    /// dispatch. A tick carrying this identity belongs to a dead load —
    /// it must be discarded entirely, never followed, confirmed, or
    /// counted toward the pending load's attempts.
    superseded_ids: Vec<String>,
    /// Monotonic per-load sequence source (never reused within a session).
    load_seq_counter: u64,
    /// Token of the track whose Apple `stopped` tick has already been
    /// consumed; a repeat/late stopped tick must never re-arm the advance.
    apple_end_consumed_for: Option<u64>,
    /// End-file arrived before the Loaded event (sub-second local files),
    /// tagged with the load seq it belongs to. Consumed by the Loaded
    /// handler, which then calls auto_next.
    pub pending_eof: Option<u64>,
    /// Last auto-save wall-clock time (queue-change throttle, 5 s).
    pub last_session_save: Option<std::time::Instant>,
    /// A throttled save was dropped; end_of_update must retry it once the
    /// throttle clears.
    pub session_save_pending: bool,
    /// Last position-refresh wall-clock time (15 s while playing).
    pub last_position_save: Option<std::time::Instant>,
    /// Snapshot request in flight.
    pub pending_snapshot: bool,
    /// Last time-pos tick applied to the clock (local event throttle).
    /// Set when the next redraw is warranted (state change, or the
    /// whole second shown on screen moved). Consumed by the main loop.
    pub needs_draw: bool,
    pub panes: Panes,
    /// Last whole-second shown in the clock; TimePos events only set
    /// `needs_draw` when this changes.
    pub last_drawn_second: Option<u64>,
    pub art: Option<StatefulProtocol>,
    // Key tag identifies the track whose art this in-flight load serves —
    // a late result for a different track is ignored in poll_messages.
    pub art_rx: Option<Receiver<(String, anyhow::Result<image::DynamicImage>)>>,
    /// In-flight system media-key tap receiver (src/media_keys.rs). None when
    /// the tap was not started (disabled, or unsupported platform) or has
    /// died; the drain in poll_messages drops it once the sender is gone.
    pub media_key_rx: Option<std::sync::mpsc::Receiver<crate::media_keys::TapMsg>>,
    /// Owns the hardware media-key tap while it is live; dropped on retry/quit.
    pub media_key_tap: Option<crate::media_keys::MediaKeyTap>,
    /// Configured by main (media_keys_enabled). Retries only make sense if set.
    pub media_key_enabled: bool,
    /// When set, the tap failed and should be re-created once this instant passes.
    pub media_key_retry_at: Option<std::time::Instant>,
    /// True once the Accessibility pane has been opened for this failure
    /// episode; reset when keys work again.
    pub media_key_settings_opened: bool,
    pub art_key: Option<String>,
    /// Key of the last failed art decode: ensure_art must not retry it.
    pub art_failed_key: Option<String>,
    pub art_cache_dir: std::path::PathBuf,
    pub picker: ratatui_image::picker::Picker,
    /// Kitty-classic state: the decoded image, its cache-file key, the
    /// last-placed rect, and what we last attempted to place.
    pub art_image: Option<image::DynamicImage>,
    pub kitty_sent_key: Option<String>,
    pub kitty_placed: Option<ratatui::layout::Rect>,
    pub kitty_want: Option<ratatui::layout::Rect>,
    /// When the art was last placed (for the 1 s periodic re-place safety net).
    pub kitty_last_place: Option<std::time::Instant>,
    /// Cached lyrics for the current track (None while loading or if absent).
    pub lyrics: Option<Lyrics>,
    /// Per-item-id lyrics cache (None = no lyrics).
    pub lyrics_cache: std::collections::HashMap<String, Option<Lyrics>>,
    /// Line offset into the plain-text lyrics view (0 = top).
    pub lyrics_scroll: u16,
    /// Max lyrics_scroll value: wrapped line count minus pane height.
    pub lyrics_scroll_max: u16,
    /// Last item id seen by ensure_lyrics (resets lyrics_scroll on change).
    pub lyrics_last_id: Option<String>,
    /// In-flight lyrics load.
    pub lyrics_rx: Option<Receiver<LyricsMsg>>,
    /// Explicit `y` request for a track with no lyrics: the transient
    /// "lyrics unavailable" notice shows once for this request, when the
    /// result arrives (or is already cached). Cleared once the reply is
    /// handled.
    pub lyrics_request_id: Option<String>,
    /// Per-item-id status from the last fetch (e.g. "no lyrics for this
    /// song" or ": set-apple-token"). Rendered in the lyrics pane when the
    /// track has no lyrics. The ~5 s "lyrics unavailable" message is a
    /// transient overlay, not a pane status.
    pub lyrics_status: std::collections::HashMap<String, String>,
    /// Set on track change until the new track's lyrics are known (fetched
    /// or cached). Detached means the lyrics view collapses back to the list
    /// (or whatever was selected) instead of flashing a "fetching lyrics…"
    /// pane. Cleared when a lyrics result lands.
    pub lyrics_detached: bool,
    /// True once the user scrolls the lyrics pane (mouse wheel or j/k), so
    /// the pane stays on that position instead of auto-centering on the
    /// current line.
    pub lyrics_manual_scroll: bool,
    /// Progress from the catalog pass (albums done / albums total), parsed
    /// from the pass's status lines. None when the pass hasn't started.
    pub catalog_progress: Option<(usize, usize)>,
    pub prefetch_rx: Option<std::sync::mpsc::Receiver<String>>,
    pub prefetch_cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    pub catalog_rx: Option<std::sync::mpsc::Receiver<CatalogMsg>>,
    /// Catalog search overlay: the in-flight background search receiver.
    pub catalog_search_rx: Option<std::sync::mpsc::Receiver<crate::catalog_search::CatalogSearchMsg>>,
    /// Sequence number of the last spawned catalog search (echoed by the
    /// worker so stale results can be dropped).
    pub catalog_search_seq: u64,
    /// Set when the overlay query changed; the debounce timer spawns the
    /// background search once it elapses.
    pub catalog_search_dirty_at: Option<std::time::Instant>,
    /// Background album-add fetch (one at a time).
    pub catalog_add_rx: Option<std::sync::mpsc::Receiver<crate::catalog_search::CatalogAddMsg>>,
    /// In-flight batched Apple-library resolution (one FindTracks command
    /// on the player thread; the result lands asynchronously).
    pub apple_lookup: Option<crate::app::search::PendingAppleLookup>,
    /// Apple lookups queued while one is in flight; started in order as
    /// the in-flight one lands.
    pub apple_lookup_pending: Vec<(Vec<(String, String)>, crate::app::search::AppleLookupKind)>,
    /// Background external-library add (e.g. Apple Music's iCloud library).
    /// One at a time; the current completion is reported on the title bar.
    pub library_add_rx: Option<std::sync::mpsc::Receiver<crate::library_add::Msg>>,
    /// Test-only: records the last external-library add intent.
    #[cfg(test)]
    pub library_add_stub: Option<(
        crate::library_add::ExternalLibrary,
        crate::library_add::AddKind,
        String,
        String,
    )>,
    /// One-shot notice for the title bar: "<title> added to <library> library"
    /// (or the honest failure message). Auto-dismisses after a few seconds;
    /// also cleared by the next library add.
    pub library_add_notice: Option<String>,
    /// When `library_add_notice` was set (drives the auto-dismiss timer).
    pub library_add_notice_at: Option<std::time::Instant>,
    /// Test-only: canned resolution results for the in-flight lookup.
    #[cfg(test)]
    pub apple_lookup_stub: Option<Result<Vec<Option<String>>, String>>,
    /// Active artist-explore view (catalog). While `Some`, the view reads
    /// `catalog_artist.items` instead of the library, and playback/queues
    /// never touch it.
    pub catalog_artist: Option<CatalogArtistView>,
    pub art_backend: ArtBackend,
    /// Deferred play-confirmation channel: after load_and_play we wait
    /// ~1.5s and only then trust the state Music.app reports.
    pub index_rx: Option<Receiver<IndexMsg>>,
    /// Post-index completion/failure message (empty during a run).
    pub index_status: String,
    /// Command channel to the DB writer thread. The writer applies all
    /// writes for the index run; the UI never writes during a run.
    pub writer_cmd_tx: Option<std::sync::mpsc::Sender<crate::app::index::WriterCmd>>,
    /// Ack channel from the writer thread (one ack per command).
    pub writer_ack_rx: Option<Receiver<(&'static str, Result<(), String>)>>,
    /// Writer commands sent but not yet acked.
    pub pending_writer: usize,
    /// Receivers for reply-carrying writer commands (create/delete/append/
    /// replace). The reply is consumed in poll_messages exactly once.
    pub pending_replies: Vec<Receiver<crate::app::index::WriterReply>>,
    /// Expected per-source jobs for the current run (local + optional apple).
    pub expected_sources: u8,
    /// Per-source jobs completed (done or failed).
    pub sources_done: u8,
    /// Whether the Apple job completed; gates the final follow-ups.
    pub apple_ok_pending: bool,
    /// Whether the YouTube Music job completed; gates the playlist import.
    pub ytm_ok_pending: bool,
    /// True once the final meta writes were queued this run.
    pub final_metas_queued: bool,
    /// A failing source's note (surfaced in the final status).
    pub failure_note: Option<String>,
    pub status: String,
    /// Visible error persisting until a key is pressed (or play succeeds).
    pub error: Option<String>,
    /// Timestamped error log path; set once from main.
    pub log_path: std::path::PathBuf,
    /// Append-only telemetry log for monitoring playback from another process.
    pub telemetry_path: std::path::PathBuf,
    pub quit: bool,
    pub index_config: Option<(Vec<PathBuf>, Vec<PathBuf>, bool, PathBuf)>,
    /// The active queue built from the visible song rows. None when nothing
    /// is loaded or the visible list is empty.
    /// One-shot seek request: set by the resume-track in toggle_pause, then
    /// sent to the driver after the next load confirms.
    pub pending_seek: Option<f64>,
    /// Mid-track seek in flight: the target position we asked the driver to
    /// seek to. Position ticks are ignored until the reported position lands
    /// near it — the clock follows Music.app, never our prediction.
    pub seek_in_flight: Option<f64>,
    /// True while an explicit queue edit (a mirror sync) is in flight — an
    /// in-flight sync is not a loss condition.
    pub queue_sync_in_flight: bool,
    /// Last position confirmed by Music.app's watcher (or the local player's
    /// confirmed state). Session-restore and pending-seek paths must use this
    /// rather than a predicted clock position.
    pub confirmed_position: Option<f64>,
    /// --no-apple: local-only mode — never send Music.app commands.
    pub no_apple: bool,
    pub queue: Option<crate::queue::Queue>,
    /// Playlists from the local cache (name-sorted). Loaded on entry to the Playlists section.
    pub playlists: Vec<crate::db::PlaylistSummary>,
    /// Display-member media ids flagged favorited. Synced from the DB at
    /// refresh time and re-synced on every toggle.
    pub favorites: std::collections::HashSet<String>,
    /// Cached per-playlist media-id lists (id → ordered media ids). Refreshed
    /// alongside `playlists`, not on every rebuild_view.
    pub playlist_items: std::collections::HashMap<String, Vec<String>>,
    /// Channel for the in-flight Apple playlist import (spawned at index Done).
    pub apple_import_rx: Option<Receiver<anyhow::Result<Vec<crate::db::ApplePlaylistImport>>>>,
    /// Channel for the in-flight YouTube Music playlist import (spawned at index Done).
    pub ytm_import_rx: Option<Receiver<anyhow::Result<Vec<crate::db::YtmPlaylistImport>>>>,
    /// Visualizer toggle: false = show artwork; true = aurora waves.
    /// Defaults to on while playing.
    pub show_visualizer: bool,
    /// Visualizer style from config: "highres" | "aurora" | "waves".
    /// Unknown values are normalized to "highres" at load time.
    pub visualizer_style: String,
    /// High-resolution aurora frame state (kitty backend only): the last
    /// rendered image, the last-transmitted cache key, and the last rect.
    pub aurora_image: Option<image::DynamicImage>,
    pub aurora_sent_key: Option<String>,
    pub aurora_placed: Option<ratatui::layout::Rect>,
    pub aurora_want: Option<ratatui::layout::Rect>,
    /// When the aurora image was last placed (periodic re-place safety net).
    pub aurora_last_place: Option<std::time::Instant>,
    /// Last time the high-res aurora image was rendered (cadence gate).
    pub aurora_last_render: Option<std::time::Instant>,
    /// Playing state at the last render — flipping it forces a re-render
    /// (dim the image when paused, restore full brightness when playing).
    pub aurora_last_playing: Option<bool>,
    /// Set when the aurora image was re-rendered and needs a kitty re-transmit.
    pub aurora_dirty: bool,
    /// Lyrics display mode (off → mini → full).
    pub lyrics_mode: LyricsMode,
    /// Output volume 0–100. Loaded from meta at startup, saved on change.
    pub volume: u8,
    /// Muted state, saved alongside volume.
    pub muted: bool,
    pub list_height: usize,
    pub overlay: Overlay,
    /// Two-step delete arm for a Playlists row (P4).
    pub armed_delete: Option<(String, String)>,
    pub theme: crate::theme::Theme,
    /// Raw `[theme]` config overrides re-applied on theme switches.
    pub theme_overrides: crate::config::PartialTheme,
    /// Name of the active theme (preset or user file); set at startup/apply.
    pub theme_name: String,
    /// Original theme + name while the palette is live-previewing a theme.
    pub palette_preview_orig: Option<(crate::theme::Theme, String)>,
    /// First artist picked in the `merge` palette flow: (id, name) — the
    /// canonical artist. The second pick is recorded as its alias.
    pub palette_merge_first: Option<(String, String)>,
    pub keymap: Keymap,
    /// Configured jump-to-letter modifier (`None` disables the jump).
    /// `Some(JumpModifier::default())` is the default Alt/Option binding.
    pub jump_modifier: Option<crate::action::JumpModifier>,
    /// Selected track ids (in selection order). Empty = nothing selected.
    pub marks: Vec<String>,
    /// Track ids yanked by the copy action (non-cutting).
    pub copied: Vec<String>,
    /// Active selection session (selection mode on). `None` = selection mode off.
    pub selection: Option<SelectionSession>,
    /// Start instant for the visualizer animation clock.
    pub anim_start: std::time::Instant,
    /// Per-launch random seed for the aurora visualizer (0 = deterministic).
    pub aurora_seed: u64,
    /// Set when items or the library filter change; rebuild_view drains it
    /// by recomputing the cached counts (search keystrokes never do).
    /// Marks the cached counts stale; consumed by rebuild_view.
    pub counts_dirty: bool,
    /// Cached (filtered items + grouping + index map) from the last rebuild.
    /// Invalidated whenever `counts_dirty` is set.
    prepared: Option<nav::Prepared>,
    /// Cached counts for the top bar — recomputed only when stale.
    pub cached_artist_count: usize,
    pub cached_album_count: usize,
    pub cached_favorite_count: usize,
    pub cached_art_count: usize,
    /// True once the player thread is known to be dead. All send arms
    /// short-circuit while this is set.
    pub player_dead: bool,
    /// How many ticks the current load has been confirmed with without a
    /// matching persistent ID; reset on each new load.
    pending_confirm_attempts: u8,
    /// Last state reported by the Apple watcher (e.g. "playing", "stopped").
    last_watcher_state: Option<String>,
    /// Last time the Apple watcher delivered a tick — a stale timestamp
    /// makes the watcher look dead even mid-load; ticks arrive every ~1 s.
    last_watcher_tick_at: Option<std::time::Instant>,
    /// When the current pending load was dispatched (watcher has not
    /// ticked yet) — used for the silent-watcher loss reason.
    pending_since: Option<std::time::Instant>,
    /// When the current Apple track first reached `pos >= dur - 0.4`; used to
    /// distinguish "stuck at the end" from "at the end" (estimated_position
    /// is capped at the duration).
    apple_end_since: Option<std::time::Instant>,
    /// Pause/play intent from a toggle (item 13); cleared when Music.app agrees
    /// or when the intent is older than 2 s (or its resend budget is exhausted).
    pub(crate) pause_intent: Option<PauseIntent>,
    /// Pid list of the queue window last VERIFIED as mirrored into
    /// Music.app's `aurora queue` playlist — set only when the mirror reply
    /// confirms the window actually landed. Never set optimistically.
    pub mirror_sync_key: Option<Vec<String>>,
    /// Supersession token for the mirror window. Bumped on every queue
    /// mutation, load, restore or clear. Any mirror verification event
    /// whose epoch is older than this was superseded and is discarded.
    pub mirror_epoch: u64,
    /// Locked UI: ignore everything except the lock key and Ctrl+C.
    pub locked: bool,
    /// Last accepted-input instant (drives auto_lock_secs).
    last_input: std::time::Instant,
    /// Auto-lock after this many seconds without input (0 = off).
    pub auto_lock_secs: u64,
    /// Clock for the long-title marquee (reset when the selected row, the current
    /// track or the menu overlay changes).
    marquee_since: std::time::Instant,
    /// (selected row, current track id, context menu open) the marquee was started for.
    marquee_key: Option<(usize, Option<String>, bool)>,
    /// Item id whose art pipeline is already ensured (skips ensure_art's
    /// per-frame checks once the track is stable).
    art_ensured_track: Option<String>,
    /// Cached half-block visualizer lines keyed by (cols, rows, playing, tick).
    vis_cache: Option<(usize, usize, bool, u64, Vec<Line<'static>>)>,
    /// Per-frame `source_count` memo (reset at the top of draw).
    frame_counts: std::cell::RefCell<std::collections::HashMap<crate::source_set::SourceId, usize>>,
    frame_cache: std::cell::RefCell<FrameCounts>,
    /// True while the Apple lyrics token is stored in the Keychain. Set at
    /// startup and after a successful `set-apple-token` save; the lyrics
    /// pane shows the no-token hint instead of an empty pane when it's
    /// false.
    pub has_apple_token: bool,
    /// True when the Apple user token was absent at launch (instant gate).
    /// Unprobed: the live probe never runs against a missing side.
    pub auth_missing_apple: bool,
    /// True when the YouTube Music source is enabled but its spec is
    /// unusable at launch (instant gate). Unprobed, as above.
    pub auth_missing_ytm: bool,
    /// Background live-auth probe for the startup gate (spawned in main.rs).
    /// Drained in `poll_messages`; a finished probe applies its verdicts.
    pub auth_probe_rx: Option<std::sync::mpsc::Receiver<crate::auth_probe::AuthProbeMsg>>,
    /// Transient overlay shown in place of the volume/mute state and token
    /// feedback. Drawn last, over everything (including the Kitty image).
    /// None when the overlay has faded out.
    pub fade_overlay: Option<FadeOverlay>,
    /// Rect the fade overlay box was drawn at (stored by draw_fade_overlay);
    /// used by flush_kitty to decide whether to hide the art behind it.
    /// None when no overlay is drawn this frame.
    pub fade_overlay_rect: Option<ratatui::layout::Rect>,
    /// Active loss-of-control episode (C3 ladder). None while healthy.
    pub loss: Option<recovery::LossState>,
    /// Controlled playback (rung 2): plain single-track loads, no mirror
    /// window. Cleared when a mirror verifies again.
    pub controlled_mode: bool,
    /// Consecutive JXA timeouts surfaced through Error/QueueSyncFailed.
    pub consecutive_timeouts: u32,
    /// Last mirror failure message (cleared on a verified mirror).
    pub mirror_failure: Option<String>,
    /// True while a rung-3 restart is in flight.
    pub restart_in_flight: bool,
    /// Outcome channel for the in-flight restart.
    pub restart_rx: Option<Receiver<recovery::RestartOutcome>>,
    /// Pre-restart snapshot for the post-restart restore.
    pub(crate) restart_pre: Option<recovery::PreRestartState>,
    /// Reason of the in-flight restart (telemetry).
    pub(crate) restart_reason: Option<String>,
    /// When the last rung-3 restart dispatched — 10-minute rate guard.
    pub rung3_last: Option<std::time::Instant>,
    /// When rung-3 restarts were dispatched in the last hour — 3/hour cap.
    pub rung3_history: Vec<std::time::Instant>,
    /// Background process control seam (fake in tests).
    pub(crate) music_process: std::sync::Arc<dyn crate::music_process::MusicProcess + Send + Sync>,
    /// N3 — radio fetch seam (fake in tests). A one-shot stub: when set,
    /// the radio trigger (auto-advance at the end of the queue, or with a
    /// low queue) fetches this list instead of hitting the network.
    /// Production leaves this `None` — this run never fetches live radio
    /// playlists (no recorded fixture, no auth) — so the seam is inert in
    /// production and the queue simply ends at the end.
    pub(crate) radio_stub: Option<Vec<crate::models::MediaItem>>,
    /// Test-overridable probe for Music.app's current playlist (one-shot
    /// JXA call by default).
    pub(crate) playlist_probe: std::sync::Arc<dyn Fn() -> Option<String> + Send + Sync>,
    /// In-flight playlist probe result (receiver for the worker thread).
    pub(crate) playlist_rx: Option<std::sync::mpsc::Receiver<Option<String>>>,
    /// Last completed probe result.
    pub(crate) playlist_name: Option<String>,
    /// When the in-flight probe was spawned.
    pub(crate) playlist_checked_at: Option<std::time::Instant>,
    /// Rung-3 timing knobs; tests shrink them.
    pub(crate) restart_timing: crate::app::recovery::RestartTiming,
    /// Whether rungs may fire without user confirmation (auto).
    pub reclaim_auto: bool,
    /// Sticky flag set when an Apple play failed — keeps the recovery
    /// ladder engaged even though belief was cleared.
    pub play_failed: bool,
}

/// A small fading message box (volume, mute, token feedback).
#[derive(Debug, Clone)]
pub struct FadeOverlay {
    /// When the overlay was started (each key press restarts it).
    pub started: std::time::Instant,
    /// Pre-computed one-line text, e.g. `vol 70  ███████░░░` or `muted`.
    pub text: String,
    /// Total visible window in seconds; the box fades over the last stretch.
    pub secs: f32,
}

/// Live Apple-track marker so the panic hook can stop Music.app only when
/// aurora actually loaded a track there. The hook reads this file.
fn write_apple_marker() {
    let path = std::env::temp_dir().join(format!("aurora-{}.state", std::process::id()));
    let _ = std::fs::write(&path, "apple");
}

fn remove_apple_marker() {
    let path = std::env::temp_dir().join(format!("aurora-{}.state", std::process::id()));
    let _ = std::fs::remove_file(&path);
}

impl App {
    pub fn new(
        db: Db,
        items: Vec<MediaItem>,
        db_path: std::path::PathBuf,
        ytm_auth: Option<String>,
        ytm_source: Option<crate::driver::ytm::AuthSource>,
    ) -> App {
        let (rung3_last, rung3_history) = crate::app::recovery::load_restart_rate_limit(&db);
        let mut app = App {
            db,
            db_path,
            apple_token_hint_shown: false,
            items,
            nav: Nav::default(),
            library_sources: crate::source_set::SourceSet::ALL,
            library_expanded: false,
            playlists_expanded: false,
            index_youtube_music: true,
            radio_autoplay: false,
            ytm_auth: ytm_auth.clone(),
            apple_unavailable: false,
            index_progress: std::collections::HashMap::new(),
            index_active: Vec::new(),
            index_cycle_index: 0,
            index_cycle_at: None,
            sidebar_cursor: crate::nav::SidebarCursor::Section(crate::nav::Section::Songs),
            collapsed: Collapsed::default(),
            help_page: 0,
            frame_h: 0,
            list_start: 0,
            track_info: None,
            track_info_rx: None,
            credits_cache: std::collections::HashMap::new(),
            info_page: 0,
            search_mode: false,
            pre_search: None,
            view: Vec::new(),
            view_rebuilt: false,
            compact_mode_active: false,
            selected: 0,
            current: None,
            clock: PredictiveClock::new(),
            players: crate::player::spawn(ytm_auth.clone(), ytm_source),
            pending_load: None,
            pending_load_started: None,
            pending_load_seq: None,
            current_load_seq: None,
            queue_cleared: false,
            superseded_ids: Vec::new(),
            load_seq_counter: 0,
            apple_end_consumed_for: None,
            pending_eof: None,
            last_session_save: None,
            session_save_pending: false,
            last_position_save: None,
            pending_seek: None,
            seek_in_flight: None,
            queue_sync_in_flight: false,
            confirmed_position: None,
            no_apple: false,
            pending_snapshot: false,
            needs_draw: true,
            panes: Panes::default(),
        last_drawn_second: None,
            art: None,
            art_rx: None,
            media_key_rx: None,
            media_key_tap: None,
            media_key_enabled: false,
            media_key_retry_at: None,
            media_key_settings_opened: false,
            art_key: None,
            art_failed_key: None,
            art_cache_dir: std::path::PathBuf::new(),
            picker: ratatui_image::picker::Picker::from_fontsize((8, 16)),
            art_image: None,
            kitty_sent_key: None,
            kitty_placed: None,
            kitty_want: None,
            kitty_last_place: None,
            lyrics: None,
            lyrics_cache: std::collections::HashMap::new(),
            lyrics_scroll: 0,
            lyrics_scroll_max: 0,
            lyrics_last_id: None,
            lyrics_rx: None,
            lyrics_request_id: None,
            lyrics_status: std::collections::HashMap::new(),
            lyrics_detached: false,
            lyrics_manual_scroll: false,
            catalog_progress: None,
            prefetch_rx: None,
            prefetch_cancel: None,
            catalog_rx: None,
            catalog_search_rx: None,
            catalog_search_seq: 0,
            catalog_search_dirty_at: None,
            catalog_add_rx: None,
            library_add_rx: None,
            library_add_notice: None,
            library_add_notice_at: None,
            #[cfg(test)]
            library_add_stub: None,
            apple_lookup: None,
            apple_lookup_pending: Vec::new(),
            #[cfg(test)]
            apple_lookup_stub: None,
            catalog_artist: None,
            art_backend: ArtBackend::Ratatui,
            index_rx: None,
            index_status: String::new(),
            writer_cmd_tx: None,
            writer_ack_rx: None,
            pending_writer: 0,
            pending_replies: Vec::new(),
            expected_sources: 0,
            sources_done: 0,
            apple_ok_pending: false,
            ytm_ok_pending: false,
            final_metas_queued: false,
            failure_note: None,
            status: String::new(),
            error: None,
            log_path: std::path::PathBuf::from("/dev/null"),
            telemetry_path: std::path::PathBuf::from("/dev/null"),
            index_config: None,
            quit: false,
            queue: None,
            playlists: Vec::new(),
            favorites: std::collections::HashSet::new(),
            playlist_items: std::collections::HashMap::new(),
            apple_import_rx: None,
            ytm_import_rx: None,
            show_visualizer: false,
            visualizer_style: "highres".to_string(),
            aurora_image: None,
            aurora_sent_key: None,
            aurora_placed: None,
            aurora_want: None,
            aurora_last_place: None,
            aurora_last_render: None,
            aurora_last_playing: None,
            aurora_dirty: false,
            lyrics_mode: LyricsMode::Off,
            list_height: 0,
            volume: 100,
            muted: false,
            overlay: Overlay::None,
            armed_delete: None,
            theme: crate::theme::default_theme(),
            theme_overrides: crate::config::PartialTheme::default(),
            theme_name: "default".to_string(),
            palette_preview_orig: None,
            palette_merge_first: None,
            keymap: default_keymap(),
            jump_modifier: Some(crate::action::JumpModifier::default()),
            marks: Vec::new(),
            copied: Vec::new(),
            selection: None,
            counts_dirty: true,
            prepared: None,
            cached_artist_count: 0,
            cached_album_count: 0,
            cached_favorite_count: 0,
            cached_art_count: 0,
            anim_start: std::time::Instant::now(),
            aurora_seed: std::env::var("AURORA_SEED").ok().and_then(|v| v.parse().ok()).unwrap_or_else(|| {
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
                let pid = std::process::id() as u64;
                (now as u64) ^ pid.wrapping_mul(0x9E3779B97F4A7C15)
            }),
            player_dead: false,
            pending_confirm_attempts: 0,
            last_watcher_state: None,
            last_watcher_tick_at: None,
            pending_since: None,
            apple_end_since: None,
            pause_intent: None,
            mirror_sync_key: None,
            mirror_epoch: 0,
            locked: false,
            last_input: std::time::Instant::now(),
            auto_lock_secs: 0,
            marquee_since: std::time::Instant::now(),
            marquee_key: None,
            art_ensured_track: None,
            vis_cache: None,
            frame_counts: std::cell::RefCell::new(std::collections::HashMap::new()),
            frame_cache: std::cell::RefCell::new(FrameCounts::default()),
            has_apple_token: false,
            auth_missing_apple: false,
            auth_missing_ytm: false,
            auth_probe_rx: None,
            fade_overlay: None,
            fade_overlay_rect: None,
            loss: None,
            controlled_mode: false,
            consecutive_timeouts: 0,
            mirror_failure: None,
            restart_in_flight: false,
            restart_rx: None,
            restart_pre: None,
            restart_reason: None,
            rung3_last,
            rung3_history,
            music_process: std::sync::Arc::new(crate::music_process::LiveMusicProcess),
            radio_stub: None,
            playlist_probe: std::sync::Arc::new(crate::art::apple_current_playlist),
            playlist_rx: None,
            playlist_name: None,
            playlist_checked_at: None,
            restart_timing: crate::app::recovery::RestartTiming::default(),
            reclaim_auto: true,
            play_failed: false,
        };
        // Load persisted volume (default 100). Mute is not persisted —
        // it starts off each launch.
        if let Some(v) = app.db.get_meta("volume") {
            if let Ok(n) = v.parse::<u8>() { app.volume = n.min(100); }
        }
        if let Some(v) = app.db.get_meta("collapsed") {
            app.collapsed = Collapsed::from_meta(&v);
        }
        app.reload_playlists();
        app.favorites = app.db.favorite_ids().unwrap_or_default().into_iter().collect();
        app.rebuild_view();
        app
    }

    /// Reload the playlist cache (playlists + per-playlist item lists). Called
    /// whenever playlists change: startup, save_queue, delete_playlist, Apple import.
    fn reload_playlists(&mut self) {
        if let Ok(ps) = self.db.list_playlists() { self.playlists = ps; }
        let mut cache = std::collections::HashMap::new();
        for p in &self.playlists {
            if let Ok(ids) = self.db.playlist_items(&p.id) {
                if !ids.is_empty() { cache.insert(p.id.clone(), ids); }
            }
        }
        self.playlist_items = cache;
    }

    /// Count artists/albums/art once per data refresh — never per frame.
    pub fn recompute_counts(&mut self) {
        let mut artists = std::collections::HashSet::new();
        let mut albums = std::collections::HashSet::new();
        let g = crate::nav::Grouping::new(self.view_items());
        for it in self.view_items() {
            if !self.library_sources.contains_item(it) { continue; }
            let key = g.artist_key(it);
            if !key.is_empty() { artists.insert(key); }
            let canon = g.album_key(it);
            if !canon.is_empty() { albums.insert(canon); }
        }
        self.cached_artist_count = artists.len();
        self.cached_album_count = albums.len();
        self.cached_favorite_count = self.view_items().iter().filter(|it| {
            self.favorites.contains(&it.id) && self.library_sources.contains_group(it)
        }).count();
        self.cached_art_count = self.db.count_art().unwrap_or(0);
    }

    /// Reset the songs sort back to title — used when the album drill
    /// (which defaults to track order) is dropped.
    fn reset_drill_sort(&mut self) {
        self.nav.song_sort = crate::nav::SongSort::Title;
    }

    /// Indices/items of the current view that pass the source filter.
    /// The library views read this; the queue never does.
    pub fn filtered_items(&self) -> Vec<MediaItem> {
        self.view_items().iter().filter(|it| self.library_sources.contains_group(it)).cloned().collect()
    }

    /// Count of items passing the library source filter (cached per frame).
    pub fn filtered_count(&self) -> usize {
        let mut c = self.frame_cache.borrow_mut();
        if let Some(n) = c.filtered_n { return n; }
        let n = self.view_items().iter().filter(|it| self.library_sources.contains_group(it)).count();
        c.filtered_n = Some(n);
        n
    }

    /// Favorited items passing the library source filter.
    pub fn favorited_items(&self) -> Vec<MediaItem> {
        self.view_items().iter().filter(|it| {
            self.favorites.contains(&it.id) && self.library_sources.contains_group(it)
        }).cloned().collect()
    }

    pub fn favorites_count(&self) -> usize {
        self.cached_favorite_count
    }

    /// Visible playlists (not hidden by the library filter), in the
    /// playlists shown in the pane.
    pub fn visible_playlist_ids(&self) -> Vec<String> {
        self.playlists.iter()
            .filter(|p| self.library_sources.playlist_visible(&p.source_type))
            .map(|p| p.id.clone())
            .collect()
    }

    /// Visible sidebar rows, in order. The library children appear only
    /// while the library row is expanded; the playlist children only while
    /// the playlists row is expanded; the sidebar hidden (compact or
    /// collapsed) shows only the content sections.
    pub fn sidebar_visible_rows(&self) -> Vec<crate::nav::SidebarCursor> {
        let sidebar_hidden = self.compact_mode_active || self.collapsed.sidebar;
        let ids = self.visible_playlist_ids();
        crate::nav::SidebarCursor::visible_rows(self.library_expanded, self.playlists_expanded, &ids, !sidebar_hidden)
    }


    /// Set the sidebar cursor. Landing on a content section switches the
    /// list pane to it; landing on a control row leaves the last content
    /// section on screen.
    pub fn set_sidebar_cursor(&mut self, target: crate::nav::SidebarCursor) {
        use crate::nav::{Section, SidebarCursor};
        if let SidebarCursor::Section(s) = target {
            self.nav.drill = None;
            self.reset_drill_sort();
            if self.nav.section != s {
                self.nav.section = s;
                self.selected = 0;
                self.rebuild_view();
                if s == Section::Queue { self.sync_selection_to_current(); }
            } else {
                self.rebuild_view();
            }
        }
        self.sidebar_cursor = target;
        self.needs_draw = true;
    }

    /// Move the sidebar cursor one row forward or back (wrapping at the
    /// edges, like the old section-cycle).
    pub fn step_sidebar_cursor(&mut self, forward: bool) {
        let rows = self.sidebar_visible_rows();
        let Some(idx) = rows.iter().position(|r| *r == self.sidebar_cursor) else {
            // Cursor fell out of the visible set (e.g. collapsed children)
            // — re-anchor on the last content section.
            self.set_sidebar_cursor(crate::nav::SidebarCursor::Section(self.nav.section));
            return;
        };
        let next = if forward {
            (idx + 1) % rows.len()
        } else {
            (idx + rows.len() - 1) % rows.len()
        };
        self.set_sidebar_cursor(rows[next].clone());
    }

    /// Toggle include/exclude for a source child (or expand the library /
    /// queue row when the cursor is on their rows).
    pub fn sidebar_toggle(&mut self) {
        use crate::nav::SidebarCursor;
        match self.sidebar_cursor.clone() {
            SidebarCursor::Library => {
                self.library_expanded = !self.library_expanded;
                self.needs_draw = true;
            }
            SidebarCursor::LibraryChild(id) => {
                self.library_sources = self.library_sources.toggle(id);
                self.apply_library_filter_change();
            }
            SidebarCursor::Section(crate::nav::Section::Playlists) => {
                self.playlists_expanded = !self.playlists_expanded;
                self.needs_draw = true;
            }
            SidebarCursor::PlaylistChild(_) => {}
            SidebarCursor::Section(_) => {}
        }
    }

    /// Count of queue entries currently included (cached per frame).
    pub fn queue_count(&self) -> usize {
        let mut c = self.frame_cache.borrow_mut();
        if let Some(n) = c.queue_n { return n; }
        let n = self.queue.as_ref().map(|q| {
            q.items.iter().filter(|it| self.library_sources.contains_item(it)).count()
        }).unwrap_or(0);
        c.queue_n = Some(n);
        n
    }

    /// Queue entries that are currently included (the library filter —
    /// the library collapse menu is the single source-inclusion toggle).
    #[allow(dead_code)]
    pub fn filtered_queue_items(&self) -> Vec<crate::models::MediaItem> {
        self.queue.as_ref().map(|q| {
            q.items.iter().filter(|it| self.library_sources.contains_item(it)).cloned().collect()
        }).unwrap_or_default()
    }

    /// After the filter changed: rebuild the view, refresh counts, save
    /// the session (throttled), and keep the selection in range.
    fn apply_library_filter_change(&mut self) {
        // Hide the drill if the playlist it points at is now filtered out
        // (a local playlist is never filtered).
        if let Some(crate::nav::Drill::Playlist(id)) = &self.nav.drill {
            let hidden = self.playlists.iter()
                .find(|p| &p.id == id)
                .map(|p| !self.library_sources.playlist_visible(&p.source_type))
                .unwrap_or(false);
            if hidden {
                self.nav.drill = None;
                self.reset_drill_sort();
                self.selected = 0;
            }
        }
        self.counts_dirty = true;
        self.rebuild_view();
        self.maybe_save_session_throttled("library-filter");
    }

    /// Recompute the section view from the items + nav state.
    pub fn rebuild_view(&mut self) {
        self.view_rebuilt = true;
        let is_fav = self.nav.section == nav::Section::Favorites;
        let stale = self.counts_dirty || self.prepared.as_ref().map(|p| {
            p.source_filter != self.library_sources || p.favorites_only != is_fav || p.favorites != self.favorites
        }).unwrap_or(true);
        if stale {
            self.prepared = Some(nav::prepare(self.view_items(), &self.library_sources, is_fav, &self.favorites));
        }
        let prepared = self.prepared.as_ref().expect("prepared above");
        let full_items = self.view_items();
        self.view = nav::rows(prepared, full_items, &self.nav, self.queue.as_ref(), &self.playlists, &self.playlist_items, &self.library_sources);
        if self.selected >= self.view.len() {
            self.selected = self.view.len().saturating_sub(1);
        }
        if self.list_height > 0 {
            self.ensure_selection_visible();
        }
        if self.counts_dirty {
            self.recompute_counts();
            self.counts_dirty = false;
        }
        if self.selection.is_some() {
            self.reanchor_selection();
        }
    }

    /// Startup sweep: legacy Apple rows keyed by a library-local database ID
    /// are dead after a library rebuild. Clear them and mark the Apple scan
    /// stale (delete apple_indexed_at) so the next `i` re-scans with
    /// persistent IDs.
    pub fn ensure_apple_ids_fresh(&mut self) {
        let stale = self.db.has_legacy_apple_music_ids();
        if !stale { return; }
        // Startup writes use a short-lived write connection; the App keeps
        // its read-only handle.
        let cleared = match crate::db::Db::open_migrated(&self.db_path) {
            Ok(mut w) => {
                let cleared = w.clear_apple_rows().unwrap_or(0);
                let _ = w.delete_meta("apple_indexed_at");
                cleared
            }
            Err(e) => {
                self.record("startup", &format!("clearing stale Apple rows failed: {}", e));
                0
            }
        };
        self.items.retain(|it| it.source_type != SourceType::AppleMusic);
        self.counts_dirty = true;
        self.rebuild_view();
        self.record(
            "startup",
            &format!("cleared {} Apple rows keyed by old database IDs — next i re-scans (persistent IDs)", cleared),
        );
    }

    /// Status line shown at startup when the cache is not empty:
    /// "last indexed <N> <unit> ago (<count> items) — i to re-index".
    pub fn startup_index_status(&self) -> String {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
        let ago = self.db.get_meta("last_index_completed_at")
            .and_then(|ts| ts.parse::<u64>().ok())
            .map(|epoch| now.saturating_sub(epoch));
        let count = self.db.get_meta("last_index_count").unwrap_or_else(|| self.items.len().to_string());
        let ago_str = match ago {
            Some(secs) if secs < 3600 => format!("{} minutes ago", secs / 60),
            Some(secs) if secs < 48 * 3600 => format!("{}h ago", secs / 3600),
            Some(secs) => format!("{} days ago", secs / 86400),
            None => "never".to_string(),
        };
        format!("last indexed {} ({} items) — i to re-index", ago_str, count)
    }

    /// True while the fade overlay exists and is within its 0.8 s window.
    /// Expires (and clears) the overlay past that window.
    pub fn fade_overlay_active(&mut self) -> bool {
        let Some(o) = &self.fade_overlay else { return false };
        if o.started.elapsed().as_secs_f32() >= o.secs {
            self.fade_overlay = None;
            return false;
        }
        true
    }

    /// Start (restart) the fading overlay with `text` (short window).
    pub fn show_fade(&mut self, text: String) {
        self.show_fade_long(text, 0.8);
    }

    /// Start (restart) the fading overlay with `text` over the given window
    /// in seconds (short boxes fade over the last half, long boxes over 1 s).
    pub fn show_fade_long(&mut self, text: String, secs: f32) {
        self.fade_overlay = Some(FadeOverlay { started: std::time::Instant::now(), text, secs });
        self.needs_draw = true;
    }

    /// The transient "lyrics unavailable" overlay (~5 s), shown only after an
    /// explicit `y` request for a track without lyrics.
    pub fn show_lyrics_unavailable(&mut self) {
        self.show_fade_long("lyrics unavailable".to_string(), 5.0);
    }

    /// Start the volume overlay (`vol N  ███████░░░` bar) or `muted`.
    pub fn show_volume_overlay(&mut self) {
        let text = if self.muted {
            "muted".to_string()
        } else {
            let filled = ((self.volume as f32 / 100.0) * 10.0).round() as usize;
            let filled = filled.min(10);
            let bar = format!("{}{}", "█".repeat(filled), "░".repeat(10 - filled));
            format!("vol {}  {}", self.volume, bar)
        };
        self.show_fade(text);
    }

    /// True while the durable marker exists: the Accessibility dialog has
    /// been shown for the current grant.
    /// Path to the durable marker for the Accessibility dialog. Lives next to
    /// the telemetry log (no new config field).
    fn accessibility_prompt_marker_path(&self) -> std::path::PathBuf {
        let base = self.telemetry_path.parent().map(|p| p.to_path_buf())
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        base.join("accessibility-prompt.flag")
    }
    pub(crate) fn accessibility_prompt_marker_exists(&self) -> bool {
        self.accessibility_prompt_marker_path().exists()
    }
    pub(crate) fn accessibility_prompt_marker_write(&self) {
        let _ = std::fs::write(self.accessibility_prompt_marker_path(), "");
    }
    pub(crate) fn accessibility_prompt_marker_clear(&self) {
        let _ = std::fs::remove_file(self.accessibility_prompt_marker_path());
    }
    /// Open the Accessibility settings pane and persist the marker so the
    /// dialog does not re-open until media keys actually start working.
    pub(crate) fn accessibility_prompt_open_pane(&self) {
        crate::media_keys::open_accessibility_settings();
        self.accessibility_prompt_marker_write();
    }

/// Record a telemetry event. Never breaks playback.
    pub fn record(&self, kind: &str, msg: &str) {
        crate::log::write_log_line(&self.telemetry_path, kind, msg);
        crate::metrics::counter_inc("aurora_events_total", &[("kind", kind)], 1.0);
    }

    /// Bump the mirror-window supersession token — the mirror now reflects
    /// the new intention. Does NOT clear the verified key: a bump paired with
    /// no resync must not leave the key stale. Callers that dispatch a resync
    /// clear the key explicitly (see queue_sync_window, play_item,
    /// restore_session_with).
    pub(super) fn bump_mirror_epoch(&mut self) -> u64 {
        self.mirror_epoch += 1;
        self.mirror_epoch
    }

    /// Allocate a fresh per-load sequence token. Every dispatched load
    /// carries it; late events with an older token are discarded.
    pub(super) fn bump_load_seq(&mut self) -> u64 {
        self.load_seq_counter += 1;
        self.load_seq_counter
    }

    /// Find the queue position of `pid` IF it occurs exactly once.
    /// Returns None for zero or multiple occurrences — never guess
    /// which duplicate played.
    pub(super) fn unique_queue_occurrence(&self, pid: &str) -> Option<usize> {
        let q = self.queue.as_ref()?;
        let matches: Vec<usize> = q.items.iter().enumerate()
            .filter(|(_, it)| {
                it.music_id.as_deref()
                    .map(|m| m.trim().eq_ignore_ascii_case(pid))
                    .unwrap_or(false)
            })
            .map(|(i, _)| i)
            .collect();
        if matches.len() == 1 { Some(matches[0]) } else { None }
    }

    fn clear_current_belief(&mut self) {
        self.current = None;
        self.pause_intent = None;
        self.clear_art_pipeline();
        self.art_key = None;
        self.art_failed_key = None;
        self.lyrics = None;
        self.lyrics_rx = None;
        self.lyrics_request_id = None;
        self.lyrics_scroll = 0;
        self.lyrics_scroll_max = 0;
        self.lyrics_last_id = None;
        self.lyrics_detached = false;
        self.lyrics_manual_scroll = false;
        self.last_watcher_state = None;
        self.apple_end_since = None;
        self.pending_eof = None;
        self.current_load_seq = None;
        self.apple_end_consumed_for = None;
        self.superseded_ids.clear();
        self.pending_since = None;
    }

    /// Surface an error: write it to the log file and keep it visible in
    /// the status line until the user acts on it.
    pub fn set_error(&mut self, kind: &str, msg: &str) {
        crate::log::write_log_line(&self.log_path, kind, msg);
        self.error = Some(format!("{kind}: {msg}"));
        self.status = self.error.clone().unwrap();
    }

    /// Any key press counts as the user acting on an error.
    fn clear_error(&mut self) { self.error = None; }

}

/// Drain the DB writer thread before the App goes away. Keeps any queued
/// write from being lost — tests reopen the DB right after dropping the
/// App and expect the write to have landed.
impl Drop for App {
    fn drop(&mut self) {
        let _ = self.writer_cmd_tx.take();
        if let Some(rx) = self.writer_ack_rx.take() {
            while rx.recv().is_ok() {}
        }
        self.pending_writer = 0;
        self.pending_replies.clear();
    }
}

#[cfg(test)]
impl App {
    /// Block until every queued writer command has been applied and every
    /// reply-carrying command's follow-up has run. Tests call this before
    /// asserting on state that a key press (which queues writes) must have
    /// landed. Production code does not block on this — the main loop calls
    /// poll_messages every tick instead.
    pub(crate) fn drain_writer(&mut self) {
        loop {
            self.poll_messages();
            if self.pending_writer == 0 && self.pending_replies.is_empty() { return; }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

// ---- shared navigation primitives ----

/// Clamp a cursor position after moving by `delta`.
pub(super) fn step_cursor(cur: usize, delta: isize, total: usize) -> usize {
    if total == 0 { return 0; }
    (cur as isize + delta).clamp(0, total as isize - 1) as usize
}

/// Keep `cur_in` (a cursor's index inside the tab) visible inside the viewport.
pub(super) fn keep_visible(scroll: usize, page: usize, cur_in: usize, max_scroll: usize) -> usize {
    let scroll = scroll.min(max_scroll);
    let mut s = scroll;
    if cur_in >= s + page { s = cur_in - page + 1; }
    if cur_in < s { s = cur_in; }
    s.min(max_scroll)
}
