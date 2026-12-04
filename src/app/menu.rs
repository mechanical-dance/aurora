//! Song context menu (M2): open, keys, dispatch.
use super::*;
use crate::overlay::{MenuEntry, MenuLevel};

/// (item_id, level, selected, parent_selected, batch) for the open menu.
type MenuState = (String, MenuLevel, usize, usize, Option<Vec<String>>);

impl App {
    /// The menu's song by id: the library copy, falling back to the queue.
    pub(crate) fn menu_item(&self, id: &str) -> Option<MediaItem> {
        if let Some(it) = self.items.iter().find(|it| it.id == id) { return Some(it.clone()); }
        if let Some(q) = &self.queue {
            if let Some(it) = q.items.iter().find(|it| it.id == id) { return Some(it.clone()); }
        }
        None
    }

    pub(super) fn open_context_menu(&mut self) {
        self.overlay = Overlay::None;
        let Some(row) = self.view.get(self.selected).cloned() else { return; };
        if row.kind != nav::RowKind::Song {
            self.status = "select a song first".to_string();
            return;
        }
        let Some(item) = self.row_item(&row) else {
            self.status = "select a song first".to_string();
            return;
        };
        self.overlay = Overlay::Menu {
            item_id: item.id.clone(),
            level: MenuLevel::Root,
            selected: 0,
            parent_selected: 0,
            batch: None,
        };
    }

    fn set_menu(&mut self, item_id: String, level: MenuLevel, selected: usize, parent_selected: usize, batch: Option<Vec<String>>) {
        self.overlay = Overlay::Menu { item_id, level, selected, parent_selected, batch };
    }

    /// (item_id, level, selected, parent_selected, batch) for the open menu.
    fn menu_state(&self) -> Option<MenuState> {
        match &self.overlay {
            Overlay::Menu { item_id, level, selected, parent_selected, batch } => {
                Some((item_id.clone(), *level, *selected, *parent_selected, batch.clone()))
            }
            _ => None,
        }
    }

    /// The track ids for the current playlist-add batch: the picker batch if
    /// set (marks or copied), else marks, else the menu's single item.
    fn menu_batch(&self, batch: &Option<Vec<String>>, item_id: &str) -> Option<Vec<String>> {
        if let Some(b) = batch {
            if !b.is_empty() { return Some(b.clone()); }
        }
        if !self.marks.is_empty() { return Some(self.marks.clone()); }
        if item_id.is_empty() { return self.cursor_track_batch(); }
        Some(vec![item_id.to_string()])
    }

    pub(super) fn handle_menu_key(&mut self, key: crossterm::event::KeyEvent) {
        let Some((item_id, level, selected, parent_selected, batch)) = self.menu_state() else { return; };
        let entries = overlay::menu_entries(self, &item_id, level);
        if entries.is_empty() { self.overlay = Overlay::None; return; }
        let max = entries.len() - 1;
        let combo = crate::action::combo_from_event(key.code, key.modifiers);
        let action = self.keymap.get(&combo).copied();
        match action {
            Some(crate::action::Action::MoveDown) => {
                let sel = (selected + 1).min(max);
                self.set_menu(item_id, level, sel, parent_selected, batch);
            }
            Some(crate::action::Action::MoveUp) => {
                let sel = selected.saturating_sub(1);
                self.set_menu(item_id, level, sel, parent_selected, batch);
            }
            Some(crate::action::Action::Right) => {
                let entry = entries[selected.min(max)].0.clone();
                self.run_menu_entry(&item_id, entry, selected.min(max), batch.clone());
            }
            Some(crate::action::Action::Left) => {
                if level != MenuLevel::Root {
                    self.set_menu(item_id, MenuLevel::Root, parent_selected, 0, batch.clone());
                } else {
                    self.overlay = Overlay::None;
                }
            }
            _ => {
                // Conventional accept/back — every menu level uses Enter to
                // run and Esc to close.
                match key.code {
                    crossterm::event::KeyCode::Enter => {
                        let entry = entries[selected.min(max)].0.clone();
                        self.run_menu_entry(&item_id, entry, selected.min(max), batch.clone());
                    }
                    crossterm::event::KeyCode::Esc => {
                        if level != MenuLevel::Root {
                            self.set_menu(item_id, MenuLevel::Root, parent_selected, 0, batch.clone());
                        } else {
                            self.overlay = Overlay::None;
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    fn run_menu_entry(&mut self, item_id: &str, entry: MenuEntry, selected: usize, batch: Option<Vec<String>>) {
        match entry {
            MenuEntry::GoTo => {
                self.set_menu(item_id.to_string(), MenuLevel::GoTo, 0, selected, batch.clone());
                return;
            }
            MenuEntry::AddToPlaylist => {
                // Marks-in-menu: the submenu works on the marked batch, not
                // the single menu item.
                let batch = if self.marks.is_empty() { None } else { Some(self.marks.clone()) };
                self.set_menu(item_id.to_string(), MenuLevel::AddToPlaylist, 0, selected, batch);
                return;
            }
            _ => {}
        }
        self.overlay = Overlay::None;
        match entry {
            MenuEntry::Playlist { id, name } => {
                let Some(batch) = self.menu_batch(&batch, item_id) else {
                    self.status = "select a song first".to_string();
                    return;
                };
                let n = batch.len();
                match self.db.append_tracks_to_playlist(&id, &batch) {
                    Ok(()) => {
                        self.status = format!("added {} track{} to {}", n, if n == 1 { "" } else { "s" }, name);
                        self.reload_playlists();
                        self.rebuild_view();
                    }
                    Err(e) => self.status = format!("add failed: {}", e),
                }
                return;
            }
            MenuEntry::NewPlaylist => {
                let Some(batch) = self.menu_batch(&batch, item_id) else {
                    self.status = "select a song first".to_string();
                    return;
                };
                self.overlay = Overlay::Prompt {
                    label: "new playlist".to_string(),
                    text: String::new(),
                    on_enter: crate::overlay::PromptAction::NewPlaylist(batch),
                };
                return;
            }
            _ => {}
        }
        let Some(item) = self.menu_item(item_id) else {
            self.status = "song not found".to_string();
            return;
        };
        match entry {
            MenuEntry::GoSong => self.go_to(&item, MenuEntry::GoSong),
            MenuEntry::GoArtist => self.go_to(&item, MenuEntry::GoArtist),
            MenuEntry::GoAlbum => self.go_to(&item, MenuEntry::GoAlbum),
            MenuEntry::PlayNext => self.play_next_item(&item),
            MenuEntry::AddToQueue => self.add_to_queue_item(&item),
            MenuEntry::ClearQueue => self.open_confirm_clear_queue(),
            MenuEntry::Lyrics => self.lyrics_mode = crate::app::LyricsMode::Full,
            MenuEntry::TrackInfo => self.open_track_info(item),
            _ => {}
        }
    }

    fn go_to(&mut self, item: &MediaItem, target: MenuEntry) {
        self.nav.search.clear();
        self.search_mode = false;
        match target {
            MenuEntry::GoArtist => {
                self.nav.section = Section::Artists;
                self.nav.drill = Some(Drill::Artist(item.artist.trim().to_lowercase()));
                self.nav.song_sort = crate::nav::SongSort::Title;
            }
            MenuEntry::GoAlbum => {
                self.nav.section = Section::Albums;
                self.nav.drill = Some(Drill::Album(item.album.trim().to_lowercase()));
                self.nav.song_sort = crate::nav::SongSort::Track;
            }
            _ => { self.nav.section = Section::Songs; self.nav.drill = None; self.reset_drill_sort(); }
        }
        self.sidebar_cursor = crate::nav::SidebarCursor::Section(self.nav.section);
        self.rebuild_view();
        self.selected = self.view.iter()
            .position(|r| r.item_idx.and_then(|i| self.items.get(i)).is_some_and(|it| it.id == item.id))
            .unwrap_or(0);
        self.ensure_selection_visible();
    }

    /// Create a new playlist with the given tracks in it.
    pub(super) fn new_playlist_with(&mut self, text: String, batch: Vec<String>) {
        let name = text.trim().to_string();
        if name.is_empty() {
            self.status = "playlist name required".to_string();
            self.overlay = Overlay::Prompt {
                label: "new playlist".to_string(),
                text: String::new(),
                on_enter: crate::overlay::PromptAction::NewPlaylist(batch),
            };
            return;
        }
        match self.db.create_playlist(&name, &batch) {
            Ok(_) => {
                let n = batch.len();
                self.status = format!("created playlist {} ({} track{})", name, n, if n == 1 { "" } else { "s" });
                self.reload_playlists();
                self.rebuild_view();
            }
            Err(e) => {
                let msg = e.to_string();
                if msg.contains("playlist exists") {
                    self.status = format!("playlist exists: {}", name);
                    self.overlay = Overlay::Prompt {
                        label: "new playlist".to_string(),
                        text: name,
                        on_enter: crate::overlay::PromptAction::NewPlaylist(batch),
                    };
                } else {
                    self.status = format!("save failed: {}", msg);
                    self.overlay = Overlay::None;
                }
            }
        }
    }

    /// Track info overlay for the given item (M3c).
    pub(super) fn open_track_info(&mut self, item: MediaItem) {
        let cached = self.credits_cache.contains_key(&item.id);
        let credits = self.credits_cache.get(&item.id).cloned().map(Ok::<_, String>);
        self.track_info = Some(TrackInfo {
            item: item.clone(),
            props: None,
            credits,
        });
        self.track_info_rx = Some(crate::trackinfo::spawn(item, self.db_path.clone(), cached));
        self.overlay = Overlay::TrackInfo { scroll: 0 };
    }
}
