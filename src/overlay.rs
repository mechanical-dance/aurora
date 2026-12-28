//! Centered overlays — help and the command palette.
use ratatui::{
    layout::Rect,
    style::Style,
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph},
    Frame,
};

use crate::action::Action;
use unicode_width::UnicodeWidthStr;
use crate::app::App;

/// Clear `area` and repaint it with the theme background (if any), so
/// overlay boxes sit on the theme colour instead of the terminal default.
pub fn clear_themed(f: &mut Frame, area: Rect, theme: &crate::theme::Theme) {
    f.render_widget(Clear, area);
    f.render_widget(
        Block::default().style(Style::default().bg(crate::theme::bg(theme.background))),
        area,
    );
}

#[derive(Debug, Clone)]
pub enum Overlay {
    None,
    Help { scroll: usize, cursor: usize },
    /// Command palette state (kept for D1; unused until then).
    Palette { query: String, selected: usize },
    /// Yes/no confirmation before tearing the app down.
    Quit,
    /// Yes/no confirmation before the queue is emptied (destructive).
    ClearQueueConfirm,
    /// One-line text prompt (e.g. "save queue as: <text>▍").
    Prompt { label: String, text: String, on_enter: PromptAction },
    /// Song context menu (M2). `parent_selected` restores the root
    /// selection when a submenu is closed. `batch` carries the track ids for
    /// the add-to-playlist flow (marks, or the copied batch); `None` means
    /// the single-item flow resolved via `item_id`.
    Menu { item_id: String, level: MenuLevel, selected: usize, parent_selected: usize, batch: Option<Vec<String>> },
    /// Track info for one song (M3).
    TrackInfo { scroll: usize },
    /// Search upstream catalogs (Apple Music + YouTube Music). `searching`
    /// is true while a query is in flight; the list may be empty. Stale
    /// results (superseded searches) are dropped by the receiver.
    CatalogSearch {
        query: String,
        hits: Vec<crate::catalog_search::CatalogHit>,
        selected: usize,
        searching: bool,
        notes: Vec<String>,
        /// Kind filter applied after the search lands (e.g. "-album").
        filter: Option<crate::catalog_search::HitKind>,
    },
    /// Context menu for a catalog hit (shift+enter in the search overlay).
    /// Holds the search overlay it was opened from so it can be restored on
    /// close; `selected` is the highlighted entry.
    HitMenu {
        search: CatalogSearchSnapshot,
        selected: usize,
    },
    /// Media keys need the Accessibility grant: one modal box, any key
    /// opens the Accessibility pane and dismisses. Durable at the call site.
    AccessibilityPrompt,
    /// Startup auth warning: one of the two tokens is missing or unusable.
    /// `apple` and `ytm` are the flags for which side is missing — the
    /// popup lists what to fix and dismisses on any key.
    AuthGate { apple: bool, ytm: bool },
}

/// A snapshot of the catalog search overlay, saved when the hit context
/// menu opens so the search state survives the menu.
#[derive(Debug, Clone)]
pub struct CatalogSearchSnapshot {
    pub query: String,
    pub hits: Vec<crate::catalog_search::CatalogHit>,
    pub selected: usize,
    pub searching: bool,
    pub notes: Vec<String>,
    pub filter: Option<crate::catalog_search::HitKind>,
}

/// The hit context menu's entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HitMenuEntry {
    AddToLibrary,
    AddAlbum,
    ExploreArtist,
    ViewArtist,
}

/// Levels of the song context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuLevel { Root, GoTo, AddToPlaylist, Shuffle, Queue }

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuEntry {
    GoTo, GoSong, GoArtist, GoAlbum,
    PlayNext, AddToQueue, ClearQueue, Favorite,
    AddToPlaylist, Playlist { id: String, name: String }, NewPlaylist,
    Lyrics, TrackInfo,
    Shuffle { category: crate::shuffle::ShuffleCategory },
    /// Open the catalog search overlay pre-filled with `query` (catalogs
    /// search doesn't need a configurable key — the menu entry is how it
    /// gets there from a song).
    CatalogSearch { query: String },
    /// Open the artist-explore catalog view directly.
    ExploreArtist { artist: String },
}

/// Entries (with their lowercase labels) for one menu level.
pub fn menu_entries(app: &App, item_id: &str, level: MenuLevel) -> Vec<(MenuEntry, String)> {
    let s = |e: MenuEntry, l: &str| (e, l.to_string());
    match level {
        MenuLevel::Root => {
            let marks_label = if app.marks.is_empty() { "Add to playlist" } else { "Add selected tracks" };
            let mut v = vec![
                s(MenuEntry::GoTo, "go to"),
                s(MenuEntry::PlayNext, "play next"),
                s(MenuEntry::AddToQueue, "add to queue"),
                s(MenuEntry::AddToPlaylist, marks_label),
            ];
            // Catalog search: the artist's and the album's catalogs,
            // pre-filled with their names. The user picks an album hit and
            // presses Enter to add the album.
            if let Some(item) = app.menu_item(item_id) {
                let artist = item.artist.trim();
                if !artist.is_empty() {
                    v.push(s(MenuEntry::ExploreArtist { artist: artist.to_string() }, "explore artist (catalogs)"));
                }
                let album = item.album.trim();
                if !album.is_empty() && album != artist {
                    v.push(s(MenuEntry::CatalogSearch { query: album.to_string() }, "add album (catalogs)"));
                }
            }
            // Lyrics follow the playing song, so offer them only for it.
            if app.current.as_ref().is_some_and(|c| c.item.id == item_id) && app.lyrics.is_some() {
                v.push(s(MenuEntry::Lyrics, "lyrics"));
            }
            v.push(s(MenuEntry::TrackInfo, "track info"));
            let fav = app.favorites.contains(item_id);
            v.push(s(MenuEntry::Favorite, if fav { "unfavorite" } else { "favorite" }));
            v
        }
        MenuLevel::GoTo => vec![
            s(MenuEntry::GoSong, "song"),
            s(MenuEntry::GoArtist, "artist"),
            s(MenuEntry::GoAlbum, "album"),
        ],
        MenuLevel::Shuffle => {
            // One entry: the shuffle the user just asked for. The category
            // comes from the sidebar section row that opened the menu.
            // Selected rows are songs/artists/albums/playlists; the menu
            // falls back to songs if the section doesn't map (shouldn't
            // happen — the menu is only opened from these sections).
            let category = crate::shuffle::ShuffleCategory::from_app(app).unwrap_or(crate::shuffle::ShuffleCategory::Songs);
            vec![(MenuEntry::Shuffle { category }, category.label().to_string())]
        }
        MenuLevel::Queue => vec![
            s(MenuEntry::ClearQueue, "clear queue"),
        ],
        MenuLevel::AddToPlaylist => {
            // As many recent playlists as fit: frame minus box borders,
            // margins and the "new playlist…" row.
            let fit = (app.frame_h as usize).saturating_sub(5).max(1);
            let mut v: Vec<(MenuEntry, String)> = app.db
                .recent_local_playlists(fit)
                .unwrap_or_default()
                .into_iter()
                .map(|(id, name)| (MenuEntry::Playlist { id, name: name.clone() }, name))
                .collect();
            v.push(s(MenuEntry::NewPlaylist, "new playlist…"));
            v
        }
    }
}

/// Actions the prompt overlay can run on Enter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptAction {
    SaveQueue,
    /// Masked prompt — the token is never rendered.
    SetAppleToken,
    /// Create a new playlist and add the given tracks to it.
    NewPlaylist(Vec<String>),
}

impl Overlay {
    pub fn is_open(&self) -> bool {
        !matches!(self, Overlay::None)
    }
}

/// Mode-key groups shown in the help overlay after the settings section.
/// Labels come from the effective keymap, so the help shows the same bindings
/// that actually work.
fn mode_keys(app: &App) -> Vec<(&'static str, Vec<(String, String)>)> {
    let labels = |a: crate::action::Action| crate::action::key_labels(&app.keymap, a).join(" ");
    let first = |a: crate::action::Action| crate::action::key_labels(&app.keymap, a).first().cloned().unwrap_or_default();
    vec![
        ("search box", vec![
            ("enter /".to_string(), "keep the search".to_string()),
            ("esc".to_string(), "clear the search".to_string()),
        ]),
        ("palette", vec![
            ("type".to_string(), "filter actions".to_string()),
            ("theme <name>".to_string(), "apply a theme".to_string()),
            (format!("{} {}", first(crate::action::Action::MoveUp), first(crate::action::Action::MoveDown)), "select".to_string()),
            ("enter".to_string(), "run".to_string()),
            ("esc".to_string(), "close".to_string()),
        ]),
        ("song menu", vec![
            (format!("shift+enter {}", labels(crate::action::Action::ContextMenu)), "open".to_string()),
            (format!("{} {}", first(crate::action::Action::MoveDown), first(crate::action::Action::MoveUp)), "move".to_string()),
            (format!("enter {}", labels(crate::action::Action::Right)), "open / run".to_string()),
            (format!("{} esc", labels(crate::action::Action::Left)), "back / close".to_string()),
        ]),
        ("album drill", vec![
            ("enter".to_string(), "collapse / expand the album header".to_string()),
            ("esc".to_string(), "back out of the drill".to_string()),
        ]),
        ("track info", vec![
            (format!("{} {}", first(crate::action::Action::MoveDown), first(crate::action::Action::MoveUp)), "scroll".to_string()),
            (format!("{} esc", labels(crate::action::Action::Left)), "close".to_string()),
        ]),
        ("catalog search", vec![
            (format!("{} {}", first(crate::action::Action::MoveUp), first(crate::action::Action::MoveDown)), "move".to_string()),
            ("enter".to_string(), "add hit to library".to_string()),
            ("shift+enter".to_string(), "context menu (add to library / view artist)".to_string()),
            ("esc".to_string(), "close".to_string()),
            ("-song/-album/-artist".to_string(), "filter hits by kind".to_string()),
        ]),
        ("text prompt", vec![
            ("enter".to_string(), "save".to_string()),
            ("esc".to_string(), "cancel".to_string()),
        ]),
        ("quit dialog", vec![
            ("y enter".to_string(), "quit".to_string()),
            ("other keys".to_string(), "stay".to_string()),
        ]),
        ("help", vec![
            (format!("{} {}", first(crate::action::Action::MoveDown), first(crate::action::Action::MoveUp)), "move".to_string()),
            (format!("{} {}", first(crate::action::Action::PageUp), first(crate::action::Action::PageDown)), "scroll a page".to_string()),
            ("enter".to_string(), "toggle a setting".to_string()),
            (format!("esc {}", labels(crate::action::Action::Help)), "close".to_string()),
        ]),
    ]
}

/// One row in the help body.
pub enum FlatItem {
    Section(&'static str),
    /// A non-tab sub-header inside a tab (e.g. a mode group within "Modes").
    SubHeader(&'static str),
    Setting(usize),
    Help { keys: String, desc: String, sec: usize },
}

/// Toggleable settings shown at the top of the help overlay. The booleans are
/// surfaced from the app's effective config; the index toggles are stored on
/// the config and mirrored to the app as `no_apple` / `index_youtube_music`.
pub struct Setting {
    pub key: &'static str,
    pub desc: String,
    pub on: bool,
    /// Read-only rows (e.g. auth presence) are not toggleable with Enter.
    pub toggleable: bool,
}

pub fn settings_rows(app: &App) -> Vec<Setting> {
    let auth = if app.ytm_auth.is_some() { "set" } else { "missing" };
    let telemetry = app.telemetry_path.to_string_lossy().into_owned();
    vec![
        Setting { key: "index_apple_music", desc: "Apple Music index".into(), on: !app.no_apple, toggleable: true },
        Setting { key: "index_youtube_music", desc: "YouTube Music index".into(), on: app.index_youtube_music, toggleable: true },
        Setting { key: "media_keys_enabled", desc: "System media keys".into(), on: app.media_key_enabled, toggleable: true },
        Setting { key: "reclaim_auto", desc: "Auto-reclaim Music on loss".into(), on: app.reclaim_auto, toggleable: true },
        Setting { key: "radio_autoplay", desc: "Radio autoplay when queue ends".into(), on: app.radio_autoplay, toggleable: true },
        Setting { key: "", desc: format!("YouTube Music auth — {auth}"), on: false, toggleable: false },
        Setting { key: "", desc: format!("Telemetry log — {telemetry}"), on: false, toggleable: false },
    ]
}

/// Actions hidden from the help list: palette-only commands, fallback
/// bindings and self-referential/obscure keys — all still reachable via the
/// command palette (`:`), whose own row stays in the help.
const HIDDEN_HELP: &[crate::action::Action] = &[
    crate::action::Action::SetAppleToken,
    crate::action::Action::Theme,
    crate::action::Action::RangeMarkUp,
    crate::action::Action::RangeMarkDown,
    crate::action::Action::JumpToLetter,
    crate::action::Action::Help,
];

/// The help body as a flat list: the Settings section first, then one section
/// per action group + the mode groups.
pub fn help_flat(app: &App) -> Vec<FlatItem> {
    let mut out: Vec<FlatItem> = Vec::new();
    let settings = settings_rows(app);
    if !settings.is_empty() {
        out.push(FlatItem::Section("Settings"));
        for (i, _) in settings.iter().enumerate() {
            out.push(FlatItem::Setting(i));
        }
    }
    // Info tab: static version/config/credits, read-only.
    let version = env!("CARGO_PKG_VERSION").to_string();
    let config_path = std::env::var("HOME").map(|h| format!("{}/.config/aurora/config.toml", h)).unwrap_or_else(|_| ".config/aurora/config.toml".into());
    let telemetry_path = app.telemetry_path.to_string_lossy().into_owned();
    let auth = if app.ytm_auth.is_some() { "set" } else { "missing" };
    // Themes section: every available theme; Enter applies it.
    let themes = crate::config::available_theme_names();
    out.push(FlatItem::Section("Themes"));
    for name in themes {
        let desc = if name == app.theme_name { "active".into() } else { "".into() };
        out.push(FlatItem::Help { keys: name, desc, sec: 0 });
    }
    out.push(FlatItem::Section("Info"));
    out.push(FlatItem::Help { keys: "version".into(), desc: format!("aurora {version}"), sec: 0 });
    out.push(FlatItem::Help { keys: "config".into(), desc: config_path, sec: 0 });
    out.push(FlatItem::Help { keys: "telemetry".into(), desc: telemetry_path, sec: 0 });
    out.push(FlatItem::Help { keys: "auth".into(), desc: format!("kick off auth — Apple set locally, YTM spec: {auth}"), sec: 0 });
    out.push(FlatItem::Help { keys: "accessibility".into(), desc: format!("open {} settings", crate::media_keys::permission_pane_name()), sec: 0 });
    out.push(FlatItem::Help { keys: "thanks".into(), desc: "Developed with love by mechanical-dance and inkling 2 mini.".into(), sec: 0 });
    let mut groups: Vec<(&'static str, Vec<(String, String)>)> = Vec::new();
    for a in crate::action::ALL {
        if HIDDEN_HELP.contains(a) { continue; }
        if *a == crate::action::Action::MoveUp || *a == crate::action::Action::MoveDown { continue; }
        let g = a.group();
        if !groups.iter().any(|(name, _)| *name == g) {
            groups.push((g, Vec::new()));
        }
        let keys: String = crate::action::key_labels(&app.keymap, *a).join(" ");
        let (keys, desc) = if keys.is_empty() {
            (format!(": {}", a.name()), a.describe().to_string())
        } else if *a == crate::action::Action::Palette {
            (keys, "command palette (all actions)".to_string())
        } else {
            (keys, a.describe().to_string())
        };
        groups.iter_mut().find(|(name, _)| *name == g).unwrap().1.push((keys, desc));
    }
    out.push(FlatItem::Section("Keys"));
    {
        let mut keys = Vec::new();
        for a in [crate::action::Action::MoveUp, crate::action::Action::MoveDown] {
            for k in crate::action::key_labels(&app.keymap, a) {
                if keys.first() != Some(&k) && !keys.contains(&k) { keys.push(k); }
            }
        }
        out.push(FlatItem::Help { keys: keys.join(" "), desc: "move up/down".into(), sec: 0 });
    }
    let mut sec = 0usize;
    for (g, mut rows) in groups {
        rows.sort_by(|a, b| a.1.cmp(&b.1));
        out.push(FlatItem::SubHeader(g));
        for (keys, desc) in rows {
            out.push(FlatItem::Help { keys, desc, sec });
        }
        sec += 1;
    }
    // Mode-key groups: one subheader per mode group, inside the Keys tab.
    for (name, rows) in mode_keys(app) {
        out.push(FlatItem::SubHeader(name));
        for (keys, desc) in rows {
            out.push(FlatItem::Help { keys, desc, sec: sec });
        }
    }
    out
}

/// Flattened help body (section headers + rows), kept for the page size in input.
pub fn help_lines(app: &App) -> Vec<FlatItem> {
    help_flat(app)
}

/// One tab of the help menu: the content rows [start, end) of the flattened list.
#[derive(Debug, Clone)]
pub struct HelpTab {
    pub name: &'static str,
    pub start: usize,
    pub end: usize,
}

/// Tabs derived from the flattened help list (one per section).
pub fn help_tabs(app: &App) -> Vec<HelpTab> {
        let flat = help_flat(app);
    let mut tabs = Vec::new();
    let mut i = 0;
    while i < flat.len() {
        if let FlatItem::Section(name) = flat[i] {
            let mut j = i + 1;
            while j < flat.len() && !matches!(flat[j], FlatItem::Section(_)) { j += 1; }
            tabs.push(HelpTab { name, start: i + 1, end: j });
            i = j;
        } else {
            i += 1;
        }
    }
    tabs
}

/// Index of the tab containing `cursor` (falls back to the nearest preceding tab, else 0).
pub fn help_tab_index(tabs: &[HelpTab], cursor: usize) -> usize {
    for (i, t) in tabs.iter().enumerate() {
        if cursor >= t.start && cursor < t.end { return i; }
    }
    tabs.iter().rposition(|t| cursor >= t.start).unwrap_or(0)
}

/// Draw the help overlay (the whole screen minus a 2-column / 1-row margin):
/// a tab strip across the top, one tab's rows below, footer at the bottom.
/// Returns the page size in lines, which input uses to clamp scrolling.
pub fn draw_help(f: &mut Frame, area: Rect, app: &App) -> usize {
    let box_area = Rect::new(
        area.x + 2,
        area.y + 1,
        area.width.saturating_sub(4),
        area.height.saturating_sub(2),
    );

    clear_themed(f, box_area, &app.theme);
    let block = Block::default()
        .title(Line::styled(" help ", Style::default().fg(crate::theme::color(app.theme.section_header))))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(crate::theme::color(app.theme.overlay_border)));
    f.render_widget(block.clone(), box_area);

    let inner = Rect::new(
        box_area.x + 1,
        box_area.y + 1,
        box_area.width.saturating_sub(2),
        box_area.height.saturating_sub(2),
    );
    let tab_strip_h = 1u16;
    let body_h_full = inner.height.saturating_sub(tab_strip_h) as usize;
    let body_h = body_h_full.saturating_sub(1) as usize; // one footer row

    let flat = help_flat(app);
    let settings = settings_rows(app);
    let tabs = help_tabs(app);
    let (mut scroll, cursor) = match &app.overlay {
        Overlay::Help { scroll, cursor } => (*scroll, *cursor),
        _ => (0usize, 0usize),
    };
    let tab_idx = help_tab_index(&tabs, cursor);
    let tab = &tabs[tab_idx];
    let rows: Vec<&FlatItem> = flat.iter().skip(tab.start).take(tab.end - tab.start).collect();
    let row_count = rows.len();
    scroll = scroll.min(row_count.saturating_sub(body_h.max(1)));

    // Tab strip.
    let total_tab_w = tabs.iter().map(|t| t.name.len() + 2).sum::<usize>();
    let tabs_width = inner.width.saturating_sub(2) as usize;
    let mut tab_spans: Vec<Span> = Vec::new();
    for (i, t) in tabs.iter().enumerate() {
        let name = format!(" {} {} ", i + 1, t.name);
        let active = i == tab_idx;
        let style = if active {
            Style::default().fg(crate::theme::color(app.theme.overlay_selected)).add_modifier(ratatui::style::Modifier::BOLD)
        } else {
            Style::default().fg(crate::theme::color(app.theme.dim))
        };
        let avail = tabs_width.saturating_sub(tab_spans.iter().map(|s| unicode_width::UnicodeWidthStr::width(s.content.as_ref())).sum::<usize>());
        if avail < 4 { break; }
        let width = unicode_width::UnicodeWidthStr::width(name.as_str()).min(avail);
        if width == 0 { break; }
        tab_spans.push(Span::styled(truncate_to_width(&name, width), style));
    }
    let _ = total_tab_w;
    f.render_widget(
        Paragraph::new(Line::from(tab_spans)),
        Rect::new(inner.x, inner.y, inner.width, 1),
    );

    // Body: left list panel, right description panel (btop-style).
    let left_w = (inner.width as usize * 45 / 100).clamp(28, inner.width as usize - 20);
    let right_w = inner.width as usize - left_w - 1;
    let left_rect = Rect::new(inner.x, inner.y + tab_strip_h, left_w as u16, body_h as u16);
    let right_rect = Rect::new(inner.x + left_w as u16 + 1, inner.y + tab_strip_h, right_w.max(1) as u16, body_h as u16);
    f.render_widget(
        ratatui::widgets::Block::default().borders(ratatui::widgets::Borders::LEFT).border_style(Style::default().fg(crate::theme::color(app.theme.border))),
        Rect::new(inner.x + left_w as u16, inner.y + tab_strip_h, 1, body_h as u16),
    );

    let mut key_w: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    for item in &rows {
        if let FlatItem::Help { keys, sec, .. } = item {
            let entry = key_w.entry(*sec).or_insert(0);
            *entry = (*entry).max(UnicodeWidthStr::width(keys.as_str()).min(18));
        }
    }

    let mut col_lines: Vec<Line> = Vec::new();
    for (i, item) in rows.iter().enumerate().skip(scroll).take(body_h) {
        let global_idx = tab.start + i;
        let is_cursor = global_idx == cursor;
        let sel = Style::default().fg(crate::theme::color(app.theme.overlay_selected)).add_modifier(ratatui::style::Modifier::BOLD);
        match item {
            FlatItem::Section(name) => {
                col_lines.push(Line::from(Span::styled(truncate_to_width(&format!("  {}", name), left_w), Style::default().fg(crate::theme::color(app.theme.section_header)).add_modifier(ratatui::style::Modifier::BOLD))));
            }
            FlatItem::SubHeader(name) => {
                col_lines.push(Line::from(Span::styled(
                    truncate_to_width(&format!("— {} —", name), left_w),
                    Style::default().fg(crate::theme::color(app.theme.dim)).add_modifier(ratatui::style::Modifier::ITALIC),
                )));
            }
            FlatItem::Setting(i) => {
                let s = &settings[*i];
                let mark = if s.toggleable { if s.on { "[x]" } else { "[ ]" } } else { " ·" };
                let line = format!("  {} {:<width$}", mark, s.desc, width = left_w.saturating_sub(6));
                let span = truncate_to_width(&line, left_w);
                let style = if is_cursor { sel } else if s.toggleable && s.on {
                    Style::default().fg(crate::theme::color(app.theme.overlay_playing))
                } else {
                    Style::default().fg(crate::theme::color(app.theme.dim))
                };
                col_lines.push(Line::from(Span::styled(span, style)));
            }
            FlatItem::Help { keys, desc, sec } => {
                let w = key_w.get(sec).copied().unwrap_or(4);
                let label = match tabs[tab_idx].name {
                    "Themes" => if desc.is_empty() { keys.clone() } else { format!("{}  {}", keys, desc) },
                    "Info" => format!("{:<width$}", keys, width = 16),
                    _ => format!("{:<w$}", keys, w = w.max(4)),
                };
                let value = match tabs[tab_idx].name {
                    "Themes" => String::new(),
                    "Info" => {
                        let avail = left_w.saturating_sub(18);
                        truncate_to_width(desc, avail.max(4))
                    }
                    _ => {
                        let avail = left_w.saturating_sub(w + 2);
                        truncate_to_width(desc, avail.max(6))
                    }
                };
                let text = if value.is_empty() { label } else { format!("{label}{value}") };
                let style = if is_cursor { sel } else { Style::default().fg(crate::theme::color(app.theme.overlay_key)) };
                col_lines.push(Line::from(Span::styled(truncate_to_width(&text, left_w), style)));
            }
        }
    }
    f.render_widget(Paragraph::new(col_lines), left_rect);

    // Right description panel for the selected row.
    let right_lines: Vec<Line> = if let Some(flat_item) = flat.get(cursor) {
        let mut out = Vec::new();
        match flat_item {
            FlatItem::Setting(i) => {
                let s = &settings[*i];
                out.push(Line::from(Span::styled(s.desc.clone(), Style::default().fg(crate::theme::color(app.theme.overlay_key)).add_modifier(ratatui::style::Modifier::BOLD))));
                let state = if s.toggleable { if s.on { "ON" } else { "OFF" } } else { "" };
                if !state.is_empty() {
                    out.push(Line::from(Span::styled(state, Style::default().fg(crate::theme::color(app.theme.overlay_playing)))));
                }
                out.push(Line::from(""));
                let hint = match s.key {
                    "index_apple_music" => "Index Apple Music tracks for playback history and the queue.",
                    "index_youtube_music" => "Index YouTube Music library for local history.",
                    "media_keys_enabled" => "Respond to system media keys (fn keys).",
                    "reclaim_auto" => "Reclaim Apple Music playback when the stream is lost.",
                    "radio_autoplay" => "Keep playing similar music when the queue ends.",
                    _ => "Read-only: shown to keep the relevant facts close at hand.",
                };
                for line in truncate_to_width(hint, right_w).chars().collect::<Vec<_>>().chunks(right_w.max(4)).map(|c| c.into_iter().collect::<String>()) {
                    out.push(Line::from(Span::styled(line, Style::default().fg(crate::theme::color(app.theme.dim)))));
                }
            }
            FlatItem::Help { keys, desc, .. } => {
                out.push(Line::from(Span::styled(keys.clone(), Style::default().fg(crate::theme::color(app.theme.overlay_key)).add_modifier(ratatui::style::Modifier::BOLD))));
                out.push(Line::from(Span::styled(desc.clone(), Style::default().fg(crate::theme::color(app.theme.dim)))));
            }
            _ => {
                out.push(Line::from(Span::styled(" ", Style::default())));
            }
        }
        out
    } else {
        Vec::new()
    };
    f.render_widget(Paragraph::new(right_lines), right_rect);

    // Footer — btop-style page indicator when the tab scrolls, plus what Enter does.
    let page = body_h.max(1);
    let total = row_count;
    let more = scroll < total.saturating_sub(page.max(1));
    let page_count = total.div_ceil(page.max(1));
    let cur_page = scroll / page.max(1) + 1;
    let footer_y = box_area.y + box_area.height.saturating_sub(1);
    let first = |a: crate::action::Action| crate::action::key_labels(&app.keymap, a).first().cloned().unwrap_or_else(|| "?".to_string());
    let footer_text = if more {
        format!("{} page {}/{} · {} · enter toggle · esc close", "↓ more", cur_page, page_count, first(crate::action::Action::MoveDown))
    } else {
        "enter toggle · esc close".to_string()
    };
    let footer = Line::from(Span::styled(
        truncate_to_width(&footer_text, box_area.width as usize),
        Style::default().fg(crate::theme::color(app.theme.overlay_outline)),
    ));
    f.render_widget(Paragraph::new(footer), Rect::new(box_area.x + 1, footer_y, box_area.width.saturating_sub(2), 1));
    page
}

/// Match actions against a query using the E1 fuzzy helper.
pub fn palette_matches(_app: &App, query: &str, max_rows: usize) -> Vec<(Action, u32)> {
    if query.is_empty() {
        return crate::action::ALL.iter().copied().map(|a| (a, 0)).collect();
    }
    let mut m = nucleo_matcher::Matcher::new(nucleo_matcher::Config::DEFAULT);
    let p = nucleo_matcher::pattern::Pattern::parse(query, nucleo_matcher::pattern::CaseMatching::Ignore, nucleo_matcher::pattern::Normalization::Smart);
    let mut buf: Vec<char> = Vec::new();
    let mut out: Vec<(Action, u32)> = Vec::new();
    for a in crate::action::ALL {
        let name = format!("{} {}", a.label(), a.name());
        let name_score = p.score(nucleo_matcher::Utf32Str::new(&name, &mut buf), &mut m);
        let desc = a.describe();
        let desc_score = p.score(nucleo_matcher::Utf32Str::new(desc, &mut buf), &mut m);
        // Name matches always outrank description matches: description hits
        // get a plain score, name hits get a large bonus.
        if let Some(score) = name_score {
            out.push((*a, score + 1_000_000));
        } else if let Some(score) = desc_score {
            out.push((*a, score));
        }
    }
    out.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.name().cmp(b.0.name())));
    out.truncate(max_rows);
    out
}

/// A leading command word followed by a space or end of query. The
/// supported commands:
///   * `theme <arg>` — shows themes instead of actions (argument is the text
///     after the space; empty when the query is exactly `theme`).
///   * `apple-restart [<reason>]` — shows the restart row, on-demand
///     Music.app restart (argument is the reason; empty = manual palette).
///
/// Returns ("theme", argument), ("apple-restart", argument), or ("merge", argument).
pub fn palette_command(query: &str) -> Option<(&'static str, &str)> {
    for word in ["apple-restart", "merge", "search", "theme"] {
        let Some(rest) = query.strip_prefix(word) else { continue };
        if rest.is_empty() { return Some((word, "")); }
        if let Some(after) = rest.strip_prefix(' ') {
            return Some((word, after.trim_start()));
        }
    }
    // Partial command word: `:sea` while typing `search` must route to the
    // search command (with an empty argument), not fuzzy-match an action.
    // Only search gets the fallback — prefixes of theme/merge/apple-restart
    // must stay in the ordinary action list so the theme preview can be
    // restored on backspace.
    if !query.is_empty() && !query.contains(' ') && "search".starts_with(query) {
        return Some(("search", ""));
    }
    None
}

/// Split a `: search` argument into a kind filter and the query. The flag
/// is `-song` / `-album` / `-artist`, either alone (filter only, empty
/// query) or followed by the query. An unknown or incomplete prefix is
/// left as the query (the overlay re-searches it normally).
pub fn split_search_filter(arg: &str) -> (Option<crate::catalog_search::HitKind>, String) {
    let arg = arg.trim();
    for (flag, kind) in [
        ("-song", crate::catalog_search::HitKind::Song),
        ("-album", crate::catalog_search::HitKind::Album),
        ("-artist", crate::catalog_search::HitKind::Artist),
    ] {
        if arg == flag {
            return (Some(kind), String::new());
        }
        if let Some(rest) = arg.strip_prefix(flag) {
            if rest.starts_with(' ') {
                return (Some(kind), rest.trim_start().to_string());
            }
        }
    }
    (None, arg.to_string())
}

/// Theme names matching the argument (empty argument lists everything).
pub fn theme_rows(arg: &str) -> Vec<String> {
    let mut rows = crate::config::available_theme_names();
    if !arg.is_empty() {
        rows.retain(|n| n.starts_with(arg));
    }
    rows
}

/// Artist rows for the `merge` palette command: the `(id, name)` of every
/// artist in the artist table whose name contains `arg` (case-insensitive,
/// empty arg lists everything), capped at `max_rows`. The already-picked
/// first artist is excluded, so each pick cannot be re-picked.
pub fn artist_matches(app: &App, arg: &str, max_rows: usize) -> Vec<(String, String)> {
    let needle = arg.trim().to_lowercase();
    let first = app.palette_merge_first.as_ref().map(|(id, _)| id.clone());
    let mut out: Vec<(String, String)> = app.db.list_artists().unwrap_or_default()
        .into_iter()
        .filter(|(id, _)| Some(id.as_str()) != first.as_deref())
        .filter(|(_, name)| needle.is_empty() || name.to_lowercase().contains(&needle))
        .collect();
    out.truncate(max_rows);
    out
}

/// Draw the command palette (box above the hints line).
pub fn draw_palette(f: &mut Frame, area: Rect, app: &App) {
    let query = match &app.overlay {
        Overlay::Palette { query, .. } => query.clone(),
        _ => String::new(),
    };
    let palette_cmd = palette_command(&query);
    let theme_cmd = palette_cmd.filter(|(cmd, _)| *cmd == "theme").map(|(_, arg)| arg.to_string());
    let apple_cmd = palette_cmd.filter(|(cmd, _)| *cmd == "apple-restart").map(|(_, arg)| arg.to_string());
    let merge_cmd = palette_cmd.filter(|(cmd, _)| *cmd == "merge").map(|(_, arg)| arg.to_string());
    let search_cmd = palette_cmd.filter(|(cmd, _)| *cmd == "search").map(|(_, arg)| arg.to_string());
    let theme_list: Option<Vec<String>> = theme_cmd.as_deref().map(theme_rows);
    let merge_rows: Option<Vec<(String, String)>> = merge_cmd.as_deref().map(|arg| artist_matches(app, arg, 10));
    let search_rows: Option<Vec<String>> = search_cmd.as_ref().map(|arg| {
        let (filter, _q) = split_search_filter(arg);
        let suffix = match filter {
            Some(crate::catalog_search::HitKind::Song) => " (songs)",
            Some(crate::catalog_search::HitKind::Album) => " (albums)",
            Some(crate::catalog_search::HitKind::Artist) => " (artists)",
            None => "",
        };
        vec![format!("search — upstream catalogs{suffix}")]
    });
    let rows = match (&theme_list, &apple_cmd, &merge_rows, &search_rows) {
        (Some(_), _, _, _) => Vec::new(), // actions are not used in theme mode
        (None, Some(_), _, _) => Vec::new(), // single apple row, drawn separately
        (None, None, Some(_), _) => Vec::new(), // merge rows are drawn separately
        (None, None, None, Some(_)) => Vec::new(), // search row, drawn separately
        (None, None, None, None) => palette_matches(app, &query, 10),
    };
    let apple_rows: Option<Vec<String>> = apple_cmd.as_ref().map(|reason| {
        let reason = reason.trim();
        let suffix = if reason.is_empty() {
            String::new()
        } else {
            format!(" ({})", reason)
        };
        vec![format!("apple-restart — restart Music.app to regain control{}", suffix)]
    });
    let n_rows = match (&theme_list, &apple_rows, &merge_rows, &search_rows) {
        (Some(r), _, _, _) => r.len(),
        (None, Some(r), _, _) => r.len(),
        (None, None, Some(r), _) => r.len(),
        (None, None, None, Some(r)) => r.len(),
        (None, None, None, None) => rows.len(),
    };
    let selected = match &app.overlay {
        Overlay::Palette { selected, .. } => *selected,
        _ => 0,
    };
    let box_width = area.width.saturating_sub(4).min(60);
    let box_height = (n_rows.max(1) + 3) as u16;
    let box_area = Rect::new(area.x + 2, area.y + area.height.saturating_sub(box_height + 1), box_width, box_height.min(area.height.saturating_sub(1)));
    clear_themed(f, box_area, &app.theme);

    let palette_box_title = if merge_rows.is_some() {
        match &app.palette_merge_first {
            Some((_, name)) => format!(" : merge {} → ", name),
            None => " : merge ".to_string(),
        }
    } else if search_rows.is_some() {
        " : search ".to_string()
    } else {
        " :  ".to_string()
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(crate::theme::color(app.theme.overlay_border)))
        .title(Line::styled(palette_box_title, Style::default().fg(crate::theme::color(app.theme.section_header))));
    f.render_widget(block, box_area);

    let inner = Rect::new(box_area.x + 1, box_area.y + 1, box_area.width.saturating_sub(2), box_area.height.saturating_sub(2));
    let mut lines: Vec<Line> = Vec::new();
    if let Some(search_rows) = &search_rows {
        for (i, row) in search_rows.iter().enumerate() {
            let selected_row = i == selected;
            let fg = if selected_row { crate::theme::color(app.theme.overlay_selected) } else { crate::theme::color(app.theme.overlay_unselected) };
            let marker = if selected_row { "▶ " } else { "  " };
            lines.push(Line::from(Span::styled(
                format!("{marker}{row}"),
                Style::default().fg(fg).add_modifier(ratatui::style::Modifier::BOLD),
            )));
        }
    } else if let Some(apple_rows) = &apple_rows {
        if apple_rows.is_empty() {
            lines.push(Line::from(Span::styled(
                "  no match",
                Style::default().fg(crate::theme::color(app.theme.dim)),
            )));
        }
        for (i, row) in apple_rows.iter().enumerate() {
            let selected_row = i == selected;
            let fg = if selected_row { crate::theme::color(app.theme.overlay_selected) } else { crate::theme::color(app.theme.overlay_unselected) };
            let marker = if selected_row { "▶ " } else { "  " };
            lines.push(Line::from(Span::styled(
                format!("{marker}{row}"),
                Style::default().fg(fg).add_modifier(ratatui::style::Modifier::BOLD),
            )));
        }
    } else if let Some(artists) = &merge_rows {
        if artists.is_empty() {
            lines.push(Line::from(Span::styled(
                "  no match",
                Style::default().fg(crate::theme::color(app.theme.dim)),
            )));
        }
        for (i, (_id, name)) in artists.iter().enumerate() {
            let selected_row = i == selected;
            let fg = if selected_row { crate::theme::color(app.theme.overlay_selected) } else { crate::theme::color(app.theme.overlay_unselected) };
            let marker = if selected_row { "▶ " } else { "  " };
            let row = format!("{marker}{name}");
            lines.push(Line::from(Span::styled(row, Style::default().fg(fg).add_modifier(ratatui::style::Modifier::BOLD))));
        }
    } else if let Some(theme_names) = &theme_list {
        if theme_names.is_empty() {
            lines.push(Line::from(Span::styled(
                "  no match",
                Style::default().fg(crate::theme::color(app.theme.dim)),
            )));
        }
        for (i, name) in theme_names.iter().enumerate() {
            let selected_row = i == selected;
            let fg = if selected_row { crate::theme::color(app.theme.overlay_selected) } else { crate::theme::color(app.theme.overlay_unselected) };
            let marker = if name == &app.theme_name { "● " } else { "  " };
            let row = format!("{marker}{name}");
            let mut spans = vec![Span::styled(row.clone(), Style::default().fg(fg).add_modifier(ratatui::style::Modifier::BOLD))];
            // The btop rows are Aurora presets, not official upstream themes.
            if name == "btop" || name == "btop-highcontrast" {
                let suffix = " btop-style Aurora preset";
                let remaining = (inner.width as usize).saturating_sub(row.chars().count());
                if remaining > 1 {
                    let mut s: String = suffix.chars().take(remaining - 1).collect();
                    if s.chars().count() < suffix.chars().count() {
                        s.push('…');
                    }
                    if !s.is_empty() {
                        spans.push(Span::styled(s, Style::default().fg(crate::theme::color(app.theme.overlay_desc))));
                    }
                }
            }
            lines.push(Line::from(spans));
        }
    } else {
        if rows.is_empty() {
            lines.push(Line::from(Span::styled(
                "  no match",
                Style::default().fg(crate::theme::color(app.theme.dim)),
            )));
        }
        for (i, (a, _)) in rows.iter().enumerate() {
            let keys: String = if *a == crate::action::Action::JumpToLetter {
                match app.jump_modifier {
                    Some(jm) => format!("{}+letter", jm.describe()),
                    None => "disabled".to_string(),
                }
            } else {
                crate::action::key_labels(&app.keymap, *a).join(" ")
            };
            let selected_row = i == selected;
            let fg = if selected_row { crate::theme::color(app.theme.overlay_selected) } else { crate::theme::color(app.theme.overlay_unselected) };
            lines.push(Line::from(vec![
                Span::styled(format!("{:<16}", a.label()), Style::default().fg(fg).add_modifier(ratatui::style::Modifier::BOLD)),
                Span::styled(format!("  {:<22}", a.describe()), Style::default().fg(crate::theme::color(app.theme.overlay_desc))),
                Span::styled(format!("  {}", keys), Style::default().fg(crate::theme::color(app.theme.search_hint))),
            ]));
        }
    }
    let inner_h = inner.height as usize;
    let take = inner_h.saturating_sub(1); // reserve bottom row for the prompt
    // Keep the highlighted row inside the visible slice: show the rows from
    // the bottom up so the selected row is the last visible row at most.
    let offset = if selected < take { 0 } else { selected + 1 - take };
    let rendered: Vec<Line> = lines.into_iter().skip(offset).take(take).collect();
    let para = Paragraph::new(rendered);
    f.render_widget(para, Rect::new(inner.x, inner.y, inner.width, inner.height.saturating_sub(1)));

    // Bottom row: the `:<query>▍` prompt
    let query = match &app.overlay {
        Overlay::Palette { query, .. } => query.as_str(),
        _ => "",
    };
    let prompt = Line::from(Span::styled(
        truncate_to_width(&format!(":{}▍", query), inner.width as usize),
        Style::default().fg(crate::theme::color(app.theme.overlay_key)).add_modifier(ratatui::style::Modifier::BOLD),
    ));
    f.render_widget(Paragraph::new(prompt), Rect::new(inner.x, inner.y + inner.height.saturating_sub(1), inner.width, 1));
}

/// Truncate to display width.
fn truncate_to_width(s: &str, max_w: usize) -> String {
    if UnicodeWidthStr::width(s) <= max_w { return s.to_string(); }
    let mut out = String::new();
    let mut w = 0;
    for c in s.chars() {
        let cw = UnicodeWidthStr::width(c.to_string().as_str());
        if w + cw > max_w.saturating_sub(1) { break; }
        out.push(c); w += cw;
    }
    out.push('…');
    out
}

/// Draw the clear-queue confirmation dialog (centered, like the quit dialog).
pub fn draw_clear_queue_confirm(f: &mut Frame, area: Rect, app: &App) {
    let w = area.width.saturating_sub(20).max(30);
    let h = 7;
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 3;
    let box_area = Rect::new(x, y, w, h);

    clear_themed(f, box_area, &app.theme);
    let block = Block::default()
        .title(Line::styled(" clear queue? ", Style::default().fg(crate::theme::color(app.theme.section_header))))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(crate::theme::color(app.theme.overlay_border)));
    f.render_widget(block.clone(), box_area);
    let inner = block.inner(box_area);

    let count = app.queue.as_ref().map(|q| q.items.len()).unwrap_or(0);
    let msg = Line::from(Span::styled(
        format!("remove {} songs? the current track keeps playing.", count),
        Style::default().fg(crate::theme::color(app.theme.panel_fg)),
    ));
    f.render_widget(Paragraph::new(msg), Rect::new(inner.x, inner.y + 1, inner.width, 1));

    let keys = Line::from(vec![
        Span::styled(" y ", Style::default().fg(crate::theme::color(app.theme.overlay_playing))),
        Span::styled("yes   ", Style::default().fg(crate::theme::color(app.theme.dim))),
        Span::styled(" n/esc ", Style::default().fg(crate::theme::color(app.theme.overlay_key))),
        Span::styled("no", Style::default().fg(crate::theme::color(app.theme.dim))),
    ]);
    f.render_widget(Paragraph::new(keys), Rect::new(inner.x, inner.y + 3, inner.width, 1));
}

/// Draw the accessibility-prompt box: one modal box for the media-key
/// Accessibility grant. Dismissed on any key (the caller opens the pane).
pub fn draw_accessibility_prompt(f: &mut Frame, area: Rect, app: &App) {
    let Overlay::AccessibilityPrompt = &app.overlay else { return };
    let h = 6;
    let w = area.width.saturating_sub(20).max(30);
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 3;
    let box_area = Rect::new(x, y, w, h);
    clear_themed(f, box_area, &app.theme);
    let block = Block::default()
        .title(Line::styled(" media keys ", Style::default().fg(crate::theme::color(app.theme.section_header))))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(crate::theme::color(app.theme.overlay_border)));
    f.render_widget(block.clone(), box_area);
    let inner = block.inner(box_area);
    let head = Line::from(Span::styled(
        format!("aurora needs {} permission for media keys.", crate::media_keys::permission_pane_name()),
        Style::default().fg(crate::theme::color(app.theme.panel_fg)),
    ));
    f.render_widget(Paragraph::new(head), Rect::new(inner.x, inner.y + 1, inner.width, 1));
    let hint = Line::from(Span::styled(
        format!("grant it in System Settings → Privacy & Security → {}", crate::media_keys::permission_pane_name()),
        Style::default().fg(crate::theme::color(app.theme.dim)),
    ));
    f.render_widget(Paragraph::new(hint), Rect::new(inner.x, inner.y + 2, inner.width, 1));
    let keys = Line::from(vec![
        Span::styled(" any key ", Style::default().fg(crate::theme::color(app.theme.overlay_playing))),
        Span::styled(format!("to open {} settings", crate::media_keys::permission_pane_name()), Style::default().fg(crate::theme::color(app.theme.dim))),
    ]);
    f.render_widget(Paragraph::new(keys), Rect::new(inner.x, inner.y + 4, inner.width, 1));
}

/// Draw the startup auth-gate popup: one modal box listing which token(s)
/// are missing and how to re-auth. Dismiss is any key press; the caller
/// sets the flags before showing it.
pub fn draw_auth_gate(f: &mut Frame, area: Rect, app: &App) {
    let Overlay::AuthGate { apple, ytm } = &app.overlay else { return };
    let fix_lines: Vec<(&str, &str)> = [
        if *apple { Some(("apple music", ": set-apple-token  (stores the lyrics token)")) } else { None },
        if *ytm { Some(("youtube music", "set ytm_auth in config.toml  (header file or JSON)")) } else { None },
    ]
    .into_iter()
    .flatten()
    .collect();

    let h = (5 + fix_lines.len() * 2) as u16;
    let w = area.width.saturating_sub(20).max(30);
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 3;
    let box_area = Rect::new(x, y, w, h);

    clear_themed(f, box_area, &app.theme);
    let block = Block::default()
        .title(Line::styled(" auth needed ", Style::default().fg(crate::theme::color(app.theme.section_header))))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(crate::theme::color(app.theme.overlay_border)));
    f.render_widget(block.clone(), box_area);
    let inner = block.inner(box_area);

    let head = Line::from(Span::styled(
        "aurora is missing an authenticated token.",
        Style::default().fg(crate::theme::color(app.theme.panel_fg)),
    ));
    f.render_widget(Paragraph::new(head), Rect::new(inner.x, inner.y + 1, inner.width, 1));

    let mut row = inner.y + 2;
    for (name, fix) in fix_lines {
        let line = Line::from(vec![
            Span::styled(format!(" {} ", name), Style::default().fg(crate::theme::color(app.theme.accent))),
            Span::styled("— ".to_string(), Style::default().fg(crate::theme::color(app.theme.dim))),
            Span::styled(fix.to_string(), Style::default().fg(crate::theme::color(app.theme.panel_fg))),
        ]);
        f.render_widget(Paragraph::new(line), Rect::new(inner.x, row, inner.width, 1));
        row += 2;
    }

    let keys = Line::from(vec![
        Span::styled(" any key ", Style::default().fg(crate::theme::color(app.theme.overlay_playing))),
        Span::styled("to dismiss", Style::default().fg(crate::theme::color(app.theme.dim))),
    ]);
    f.render_widget(Paragraph::new(keys), Rect::new(inner.x, row, inner.width, 1));
}

/// Draw the quit confirmation dialog (centered, dim backdrop).
pub fn draw_quit(f: &mut Frame, area: Rect, app: &App) {
    let w = area.width.saturating_sub(20).max(30);
    let h = 7;
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 3;
    let box_area = Rect::new(x, y, w, h);

    clear_themed(f, box_area, &app.theme);
    let block = Block::default()
        .title(Line::styled(" quit aurora? ", Style::default().fg(crate::theme::color(app.theme.section_header))))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(crate::theme::color(app.theme.overlay_border)));
    f.render_widget(block.clone(), box_area);
    let inner = block.inner(box_area);

    let msg = Line::from(Span::styled(
        "stop the music and quit?",
        Style::default().fg(crate::theme::color(app.theme.panel_fg)),
    ));
    f.render_widget(Paragraph::new(msg), Rect::new(inner.x, inner.y + 1, inner.width, 1));

    let keys = Line::from(vec![
        Span::styled(" y ", Style::default().fg(crate::theme::color(app.theme.overlay_playing))),
        Span::styled("yes   ", Style::default().fg(crate::theme::color(app.theme.dim))),
        Span::styled(" n/esc ", Style::default().fg(crate::theme::color(app.theme.overlay_key))),
        Span::styled("no", Style::default().fg(crate::theme::color(app.theme.dim))),
    ]);
    f.render_widget(Paragraph::new(keys), Rect::new(inner.x, inner.y + 3, inner.width, 1));
}

/// Draw the one-line text prompt (e.g. "save queue as: <text>▍").
/// Drawn in the hints row (replacing the hints line, like the search box).
pub fn draw_prompt(f: &mut Frame, area: Rect, app: &App) {
    let Some((label, text, masked)) = (match &app.overlay {
        Overlay::Prompt { label, text, on_enter } => {
            let masked = matches!(on_enter, PromptAction::SetAppleToken);
            Some((label, text, masked))
        }
        _ => None,
    }) else {
        return;
    };
    let text_display: String = if masked {
        "•".repeat(text.chars().count())
    } else {
        text.to_string()
    };
    let text_ref = &text_display;
    let label_part = format!(" {}: ", label);
    let mut text_out = text_ref.to_string();
    text_out.push('▍');
    let max_w = area.width as usize;
    let mut kept = String::new();
    let mut w = 0usize;
    for c in label_part.chars().chain(text_out.chars()) {
        let cw = unicode_width::UnicodeWidthStr::width(c.to_string().as_str());
        if w + cw > max_w.saturating_sub(1) { break; }
        w += cw;
        kept.push(c);
    }
    let label_part_cut = kept[..label_part.chars().count().min(kept.chars().count())].to_string();
    let text_part = kept[label_part_cut.chars().count()..].to_string();
    let spans = vec![
        Span::styled(
            label_part_cut,
            Style::default()
                .fg(crate::theme::color(app.theme.hover))
                .bg(crate::theme::bg(app.theme.background))
                .add_modifier(ratatui::style::Modifier::BOLD),
        ),
        Span::styled(
            text_part,
            Style::default()
                .fg(crate::theme::color(app.theme.panel_fg))
                .bg(crate::theme::bg(app.theme.background))
                .add_modifier(ratatui::style::Modifier::BOLD),
        ),
    ];
    let prompt = Line::from(spans);
    let row = Rect::new(area.x, area.y, area.width, 1);
    f.render_widget(
        Paragraph::new(prompt).style(Style::default().bg(crate::theme::bg(app.theme.background))),
        row,
    );
}

/// Title of the add-to-playlist picker: `N selected` only when the batch is
/// exactly the marked selection, `N copied` when it is exactly the copy
/// buffer, otherwise a plain ` add to playlist `.
pub fn add_to_playlist_title(app: &App, batch: &Option<Vec<String>>) -> String {
    let Some(b) = batch.as_ref().filter(|b| !b.is_empty()) else {
        return " add to playlist ".to_string();
    };
    let n = b.len();
    if !app.marks.is_empty() && b == &app.marks {
        format!(" add to playlist — {n} selected ")
    } else if !app.copied.is_empty() && b == &app.copied {
        format!(" add to playlist — {n} copied ")
    } else {
        " add to playlist ".to_string()
    }
}

/// Draw the song context menu next to the selected row.
pub fn draw_menu(f: &mut Frame, area: Rect, app: &mut App) {
    let Overlay::Menu { item_id, level, selected, batch, .. } = &app.overlay else { return; };
    let item_id = item_id.clone();
    let level = *level;
    let entries = menu_entries(app, &item_id, level);
    if entries.is_empty() { return; }
    let raw_title = match level {
        MenuLevel::Root => app.menu_item(&item_id).map(|it| it.title).unwrap_or_else(|| "menu".to_string()),
        MenuLevel::GoTo => " go to ".to_string(),
        MenuLevel::AddToPlaylist => add_to_playlist_title(app, batch),
        MenuLevel::Shuffle => " shuffle ".to_string(),
        MenuLevel::Queue => " queue ".to_string(),
    };
    let w = entries.iter().map(|(e, l)| {
        // Marker (2) + label + room for a right-edge arrow on submenu rows.
        let base = UnicodeWidthStr::width(l.as_str()) as u16 + 4;
        if matches!(e, MenuEntry::GoTo | MenuEntry::AddToPlaylist) { base + 1 } else { base }
    }).max().unwrap_or(0);
    let w = w.clamp(18, area.width.max(1));
    let h = entries.len() as u16 + 2;
    // The menu takes over the marquee: long song titles scroll across the
    // menu title while the library row under it stays still.
    let title = if level == MenuLevel::Root {
        let (t, scrolling) = app.marquee_title(&raw_title, w.saturating_sub(4));
        if scrolling { app.needs_draw = true; }
        truncate_to_width(&t, w.saturating_sub(4) as usize)
    } else {
        raw_title
    };
    let list = app.panes.list;
    let row_y = list.y + 1 + (app.selected.saturating_sub(app.list_start)) as u16;
    let y = if row_y + 1 + h <= area.bottom() {
        row_y + 1
    } else {
        row_y.saturating_sub(h)
    };
    let x = (list.x + 3).min(area.x + area.width.saturating_sub(w));

    let box_area = Rect::new(x, y, w, h);
    clear_themed(f, box_area, &app.theme);
    let block = Block::default()
        .title(Line::styled(
            title,
            Style::default().fg(crate::theme::color(app.theme.section_header)),
        ))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(crate::theme::color(app.theme.overlay_border)));
    f.render_widget(block, box_area);

    let inner = Rect::new(box_area.x + 1, box_area.y + 1, w.saturating_sub(2), h.saturating_sub(2));
    let mut lines = Vec::new();
    for (i, (_, label)) in entries.iter().enumerate() {
        let style = if i == *selected {
            Style::default().fg(crate::theme::color(app.theme.overlay_selected)).add_modifier(ratatui::style::Modifier::BOLD)
        } else {
            Style::default().fg(crate::theme::color(app.theme.overlay_unselected))
        };
        let marker = if i == *selected { "› " } else { "  " };
        // Submenu entries get a clear arrow at the right edge of the menu.
        let submenu = matches!(entries[i].0, MenuEntry::GoTo | MenuEntry::AddToPlaylist);
        let right_arrow = if submenu { "›" } else { "" };
        let inner_w = w.saturating_sub(2) as usize;
        let used = UnicodeWidthStr::width(format!("{}{}", marker, label).as_str())
            + UnicodeWidthStr::width(right_arrow);
        let pad = inner_w.saturating_sub(used);
        let text = format!("{}{}{}{}", marker, label, " ".repeat(pad), right_arrow);
        lines.push(Line::from(Span::styled(
            truncate_to_width(&text, inner_w),
            style,
        )));
    }
    f.render_widget(Paragraph::new(lines), inner);
}

/// Lines for the track info box, in the `help_lines` convention (key `""` = section header).
pub fn track_info_lines(app: &App) -> Vec<(String, String)> {
    let Some(ti) = &app.track_info else { return Vec::new() };
    let item = &ti.item;
    let mut out: Vec<(String, String)> = Vec::new();
    out.push(("".to_string(), item.title.clone()));
    out.push(("artist".to_string(), item.artist.clone()));
    out.push(("album".to_string(), item.album.clone()));
    match &ti.props {
        None => {
            let pending = match item.source_type {
                crate::models::SourceType::Local => "reading tags…",
                crate::models::SourceType::AppleMusic => "asking music.app…",
                crate::models::SourceType::YouTubeMusic => "loading youtube music metadata…",
            };
            out.push(("".to_string(), pending.to_string()));
        }
        Some(Ok(rows)) => {
            for (k, v) in rows {
                out.push((k.clone(), v.clone()));
            }
        }
        Some(Err(e)) => out.push(("".to_string(), e.clone())),
    }
    if item.source_type == crate::models::SourceType::AppleMusic {
        out.push(("".to_string(), "credits".to_string()));
        match item.catalog_id.as_deref() {
            None => out.push(("".to_string(), "matching apple catalog ids…".to_string())),
            Some("") => out.push(("".to_string(), "no apple catalog match".to_string())),
            Some(_) => match &ti.credits {
                None => out.push(("".to_string(), "fetching credits…".to_string())),
                Some(Ok(groups)) if groups.is_empty() => {
                    out.push(("".to_string(), "no credits for this song".to_string()));
                }
                Some(Err(e)) => out.push(("".to_string(), e.clone())),
                Some(Ok(groups)) => {
                    for g in groups {
                        out.push(("".to_string(), g.title.clone()));
                        for (name, roles) in &g.credits {
                            out.push((name.clone(), roles.clone()));
                        }
                    }
                }
            },
        }
    }
    out
}

/// Draw the track info box (same shell as the help box, one column).
/// Returns the page height (stored in `app.info_page` by the draw arm).
pub fn draw_track_info(f: &mut Frame, area: Rect, app: &App) -> usize {
    let box_area = Rect::new(
        area.x + 2,
        area.y + 1,
        area.width.saturating_sub(4),
        area.height.saturating_sub(2),
    );
    clear_themed(f, box_area, &app.theme);
    let block = Block::default()
        .title(Line::styled(" track info ", Style::default().fg(crate::theme::color(app.theme.section_header))))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(crate::theme::color(app.theme.overlay_border)));
    f.render_widget(block.clone(), box_area);

    let inner = Rect::new(
        box_area.x + 1,
        box_area.y + 1,
        box_area.width.saturating_sub(2),
        box_area.height.saturating_sub(2),
    );
    let body_h = inner.height as usize;
    let lines = track_info_lines(app);
    let total = lines.len();
    let mut scroll = 0usize;
    if let Overlay::TrackInfo { scroll: s } = &app.overlay {
        scroll = *s;
    }
    scroll = scroll.min(total.saturating_sub(body_h));

    let key_w = lines.iter()
        .filter(|(k, _)| !k.is_empty())
        .map(|(k, _)| UnicodeWidthStr::width(k.as_str()))
        .max().unwrap_or(0).min(16);

    let mut col_lines: Vec<Line> = Vec::new();
    for (keys, desc) in lines.iter().skip(scroll).take(body_h) {
        if keys.is_empty() {
            col_lines.push(Line::from(Span::styled(
                truncate_to_width(&format!("  {}", desc), inner.width as usize),
                Style::default().fg(crate::theme::color(app.theme.overlay_playing)).add_modifier(ratatui::style::Modifier::BOLD),
            )));
        } else {
            let keys_str = format!("  {:<w$} ", keys, w = key_w);
            let avail = (inner.width as usize).saturating_sub(UnicodeWidthStr::width(keys_str.as_str()));
            let desc_trunc = truncate_to_width(desc, avail);
            col_lines.push(Line::from(vec![
                Span::styled(keys_str, Style::default().fg(crate::theme::color(app.theme.overlay_key))),
                Span::styled(desc_trunc, Style::default().fg(crate::theme::color(app.theme.panel_fg))),
            ]));
        }
    }
    let para = Paragraph::new(col_lines);
    f.render_widget(para, inner);

    let more = scroll < total.saturating_sub(body_h);
    let footer_y = box_area.y + box_area.height.saturating_sub(1);
    let first = |a: crate::action::Action| crate::action::key_labels(&app.keymap, a).first().cloned().unwrap_or_else(|| "?".to_string());
    let footer_text = if more {
        format!("↓ more ({}/{}) · esc close", first(crate::action::Action::MoveDown), first(crate::action::Action::MoveUp))
    } else {
        "esc close".to_string()
    };
    let footer = Line::from(Span::styled(
        truncate_to_width(&footer_text, box_area.width as usize),
        Style::default().fg(crate::theme::color(app.theme.overlay_outline)),
    ));
    f.render_widget(Paragraph::new(footer), Rect::new(box_area.x + 1, footer_y, box_area.width.saturating_sub(2), 1));
    body_h
}


/// Draw the catalog search overlay box (above the hints line, like the
/// palette). `app.overlay` must be `Overlay::CatalogSearch`.
pub fn draw_catalog_search(f: &mut Frame, area: Rect, app: &App) {
    let (query, hits, selected, searching, notes, filter) = match &app.overlay {
        Overlay::CatalogSearch { query, hits, selected, searching, notes, filter } => {
            (query.clone(), hits.clone(), *selected, *searching, notes.clone(), *filter)
        }
        _ => return,
    };
    let max_visible = 12usize;
    // Window: keep the selected row inside [start, end).
    let (start, end) = crate::catalog_search::search_window(hits.len(), selected, max_visible);
    let visible = end - start;
    let notes_shown = notes.iter().take(2).count();
    let indicator = hits.len() > visible;
    let n_lines = 1 + if hits.is_empty() { 1 } else { end - start } + notes_shown + usize::from(indicator) + 1;
    let box_width = area.width.saturating_sub(4).min(74);
    let box_height = (n_lines + 2) as u16; // borders
    let box_area = Rect::new(
        area.x + 2,
        area.y + area.height.saturating_sub(box_height + 1),
        box_width,
        box_height.min(area.height.saturating_sub(1)),
    );
    clear_themed(f, box_area, &app.theme);

    let filter_chip = match filter {
        Some(crate::catalog_search::HitKind::Song) => " (songs) ",
        Some(crate::catalog_search::HitKind::Album) => " (albums) ",
        Some(crate::catalog_search::HitKind::Artist) => " (artists) ",
        None => " ",
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(crate::theme::color(app.theme.overlay_border)))
        .title(Line::styled(format!(" : search{filter_chip}"), Style::default().fg(crate::theme::color(app.theme.section_header))));
    f.render_widget(block, box_area);

    let inner = Rect::new(box_area.x + 1, box_area.y + 1, box_area.width.saturating_sub(2), box_area.height.saturating_sub(2));
    let mut lines: Vec<Line> = Vec::new();

    // Query line (always the first row).
    let prompt = if searching { format!("{query}▍ searching…") } else { format!("{query}▍") };
    lines.push(Line::from(Span::styled(
        truncate_to_width(&prompt, inner.width as usize),
        Style::default().fg(crate::theme::color(app.theme.overlay_key)).add_modifier(ratatui::style::Modifier::BOLD),
    )));

    if searching && hits.is_empty() {
        lines.push(Line::from(Span::styled(
            "  searching Apple Music + YouTube Music…".to_string(),
            Style::default().fg(crate::theme::color(app.theme.dim)),
        )));
    } else if hits.is_empty() {
        lines.push(Line::from(Span::styled(
            "  no matches".to_string(),
            Style::default().fg(crate::theme::color(app.theme.dim)),
        )));
    } else {
        for (i, hit) in hits.iter().enumerate().take(end).skip(start) {
            let selected_row = i == selected;
            let fg = if selected_row { crate::theme::color(app.theme.overlay_selected) } else { crate::theme::color(app.theme.overlay_unselected) };
            let marker = if selected_row { "▶ " } else { "  " };
            let kind = hit.kind.label();
            let tag = crate::catalog_search::source_tag(&hit.source);
            let artist = hit.artist.as_deref().unwrap_or("");
            let in_lib = if hit.in_library { " [in library]" } else { "" };
            let content = if artist.is_empty() {
                format!("{}{}", hit.title, in_lib)
            } else {
                format!("{} — {}{}", hit.title, artist, in_lib)
            };
            // Fixed prefix (marker + kind + tag) - truncate only the content.
            let prefix_width = 2 + 6 + 1 + tag.chars().count() + 1;
            let budget = (inner.width as usize).saturating_sub(prefix_width);
            let content_trunc = truncate_to_width(&content, budget);
            let bold = if selected_row { ratatui::style::Modifier::BOLD } else { ratatui::style::Modifier::empty() };
            let tag_fg = match hit.source {
                crate::models::SourceType::AppleMusic => crate::theme::color(app.theme.overlay_key),
                _ => crate::theme::color(app.theme.dim),
            };
            lines.push(Line::from(vec![
                Span::styled(format!("{marker}{kind:<6}"), Style::default().fg(fg).add_modifier(bold)),
                Span::styled(format!(" {tag} "), Style::default().fg(tag_fg)),
                Span::styled(content_trunc, Style::default().fg(fg).add_modifier(bold)),
            ]));
        }
        // Position indicator so you can see how many hits sit above/below the window.
        if indicator {
            let mut parts = Vec::new();
            if start > 0 { parts.push(format!("▲ {} above", start)); }
            if hits.len() > end { parts.push(format!("▼ {} below", hits.len() - end)); }
            let text = format!("  {}", parts.join(" · "));
            lines.push(Line::from(Span::styled(
                text,
                Style::default().fg(crate::theme::color(app.theme.dim)).add_modifier(ratatui::style::Modifier::DIM),
            )));
        }
    }
    // Notes (search problems, album-add progress).
    for note in notes.iter().take(2) {
        lines.push(Line::from(Span::styled(
            format!("  {}", note),
            Style::default().fg(crate::theme::color(app.theme.dim)),
        )));
    }

    // Footer hints: highlighted keys so they stand out from the results.
    let hint = Line::from(vec![
        Span::styled("enter", Style::default().fg(crate::theme::color(app.theme.overlay_key)).add_modifier(ratatui::style::Modifier::BOLD)),
        Span::styled(" add   ", Style::default().fg(crate::theme::color(app.theme.dim))),
        Span::styled("shift+enter", Style::default().fg(crate::theme::color(app.theme.overlay_key)).add_modifier(ratatui::style::Modifier::BOLD)),
        Span::styled(" menu   ", Style::default().fg(crate::theme::color(app.theme.dim))),
        Span::styled("esc", Style::default().fg(crate::theme::color(app.theme.overlay_key)).add_modifier(ratatui::style::Modifier::BOLD)),
        Span::styled(" close   ", Style::default().fg(crate::theme::color(app.theme.dim))),
        Span::styled("↑/↓", Style::default().fg(crate::theme::color(app.theme.overlay_key)).add_modifier(ratatui::style::Modifier::BOLD)),
        Span::styled(" move", Style::default().fg(crate::theme::color(app.theme.dim))),
    ]);

    let mut y = inner.y;
    for line in lines {
        f.render_widget(Paragraph::new(line), Rect::new(inner.x, y, inner.width, 1));
        y = y.saturating_add(1);
        if y >= inner.y + inner.height.saturating_sub(1) { break; }
    }
    f.render_widget(Paragraph::new(hint), Rect::new(inner.x, inner.y + inner.height.saturating_sub(1), inner.width, 1));
}

/// The entries of the hit context menu, in display order. Single source of
/// truth for both the draw and the key handling: the two must agree.
pub fn hit_menu_entries(hit: &crate::catalog_search::CatalogHit) -> Vec<(HitMenuEntry, &'static str)> {
    use crate::catalog_search::HitKind;
    let artist = hit.artist.as_deref().unwrap_or("");
    let has_artist = !artist.trim().is_empty();
    let mut entries: Vec<(HitMenuEntry, &'static str)> = Vec::new();
    match hit.kind {
        HitKind::Artist => {
            // An artist hit has no addable payload - explore / view.
            entries.push((HitMenuEntry::ExploreArtist, "explore artist (catalogs)"));
            entries.push((HitMenuEntry::ViewArtist, "view artist in library"));
        }
        HitKind::Song => {
            entries.push((HitMenuEntry::AddToLibrary, "add to library"));
            entries.push((HitMenuEntry::AddAlbum, "add album to library"));
            if has_artist {
                entries.push((HitMenuEntry::ExploreArtist, "explore artist (catalogs)"));
                entries.push((HitMenuEntry::ViewArtist, "view artist in library"));
            }
        }
        HitKind::Album => {
            entries.push((HitMenuEntry::AddToLibrary, "add to library"));
            if has_artist {
                entries.push((HitMenuEntry::ExploreArtist, "explore artist (catalogs)"));
                entries.push((HitMenuEntry::ViewArtist, "view artist in library"));
            }
        }
    }
    entries
}

/// Hit context menu (shift+enter in the search overlay). Drawn as its own box
/// pinned to the bottom of the screen, replacing the search overlay visually.
/// `app.overlay` must be `Overlay::HitMenu`.
pub fn draw_hit_menu(f: &mut Frame, area: Rect, app: &App) {
    let (search, menu_selected) = match &app.overlay {
        Overlay::HitMenu { search, selected } => (search.clone(), *selected),
        _ => return,
    };
    let Some(hit) = search.hits.get(search.selected) else { return };
    let kind = hit.kind.label();
    let source_tag = crate::catalog_search::source_tag(&hit.source);
    let artist = hit.artist.as_deref().unwrap_or("");
    let has_artist = !artist.trim().is_empty();
    let entries = hit_menu_entries(hit);
    let box_width = area.width.saturating_sub(4).min(74);
    let box_height = entries.len() as u16 + 6; // borders + title + meta + entries + footer
    let box_area = Rect::new(
        area.x + 2,
        area.y + area.height.saturating_sub(box_height + 1),
        box_width,
        box_height.min(area.height.saturating_sub(1)),
    );
    clear_themed(f, box_area, &app.theme);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(crate::theme::color(app.theme.overlay_border)))
        .title(Line::styled(
            truncate_to_width(&format!(" hit menu — {}", hit.title), box_width.saturating_sub(4) as usize),
            Style::default().fg(crate::theme::color(app.theme.section_header)),
        ));
    f.render_widget(block, box_area);

    let inner = Rect::new(box_area.x + 1, box_area.y + 1, box_area.width.saturating_sub(2), box_area.height.saturating_sub(2));
    let mut y = inner.y;

    // Meta line: kind · source · artist.
    let meta = format!("  {kind} · {source_tag}{}", if has_artist { format!(" · {artist}") } else { String::new() });
    let meta_line = Line::from(Span::styled(
        truncate_to_width(&meta, inner.width as usize),
        Style::default().fg(crate::theme::color(app.theme.dim)),
    ));
    f.render_widget(Paragraph::new(meta_line), Rect::new(inner.x, y, inner.width, 1));
    y = y.saturating_add(1);

    for (i, (_, label)) in entries.iter().enumerate() {
        let selected_entry = i == menu_selected;
        let fg = if selected_entry { crate::theme::color(app.theme.overlay_selected) } else { crate::theme::color(app.theme.overlay_unselected) };
        let marker = if selected_entry { "▸ " } else { "  " };
        let bold = if selected_entry { ratatui::style::Modifier::BOLD } else { ratatui::style::Modifier::empty() };
        let line = Line::from(vec![
            Span::styled(marker.to_string(), Style::default().fg(fg).add_modifier(bold)),
            Span::styled(label.to_string(), Style::default().fg(fg).add_modifier(bold)),
        ]);
        f.render_widget(Paragraph::new(line), Rect::new(inner.x, y, inner.width, 1));
        y = y.saturating_add(1);
    }

    let hint = Line::from(vec![
        Span::styled("enter", Style::default().fg(crate::theme::color(app.theme.overlay_key)).add_modifier(ratatui::style::Modifier::BOLD)),
        Span::styled(" select   ", Style::default().fg(crate::theme::color(app.theme.dim))),
        Span::styled("esc", Style::default().fg(crate::theme::color(app.theme.overlay_key)).add_modifier(ratatui::style::Modifier::BOLD)),
        Span::styled(" back", Style::default().fg(crate::theme::color(app.theme.dim))),
    ]);
    let footer_y = inner.y + inner.height.saturating_sub(1);
    f.render_widget(Paragraph::new(hint), Rect::new(inner.x, footer_y, inner.width, 1));
}
