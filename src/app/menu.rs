//! Song context menu (M2): open, keys, dispatch.
use super::*;
use crate::overlay::{MenuEntry, MenuLevel};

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
        };
    }

    fn set_menu(&mut self, item_id: String, level: MenuLevel, selected: usize, parent_selected: usize) {
        self.overlay = Overlay::Menu { item_id, level, selected, parent_selected };
    }

    fn menu_state(&self) -> Option<(String, MenuLevel, usize, usize)> {
        match &self.overlay {
            Overlay::Menu { item_id, level, selected, parent_selected } => {
                Some((item_id.clone(), *level, *selected, *parent_selected))
            }
            _ => None,
        }
    }

    pub(super) fn handle_menu_key(&mut self, key: crossterm::event::KeyEvent) {
        let Some((item_id, level, selected, parent_selected)) = self.menu_state() else { return; };
        let entries = overlay::menu_entries(self, &item_id, level);
        if entries.is_empty() { self.overlay = Overlay::None; return; }
        let max = entries.len() - 1;
        match key.code {
            crossterm::event::KeyCode::Down | crossterm::event::KeyCode::Char('j') => {
                let sel = (selected + 1).min(max);
                self.set_menu(item_id, level, sel, parent_selected);
            }
            crossterm::event::KeyCode::Up | crossterm::event::KeyCode::Char('k') => {
                let sel = selected.saturating_sub(1);
                self.set_menu(item_id, level, sel, parent_selected);
            }
            crossterm::event::KeyCode::Enter
            | crossterm::event::KeyCode::Char('l')
            | crossterm::event::KeyCode::Right => {
                let entry = entries[selected.min(max)].0.clone();
                self.run_menu_entry(&item_id, entry, selected.min(max));
            }
            crossterm::event::KeyCode::Char('h')
            | crossterm::event::KeyCode::Left
            | crossterm::event::KeyCode::Esc => {
                if level != MenuLevel::Root {
                    self.set_menu(item_id, MenuLevel::Root, parent_selected, 0);
                } else {
                    self.overlay = Overlay::None;
                }
            }
            _ => {}
        }
    }

    fn run_menu_entry(&mut self, item_id: &str, entry: MenuEntry, selected: usize) {
        match entry {
            MenuEntry::GoTo => {
                self.set_menu(item_id.to_string(), MenuLevel::GoTo, 0, selected);
                return;
            }
            MenuEntry::AddToPlaylist => {
                self.set_menu(item_id.to_string(), MenuLevel::AddToPlaylist, 0, selected);
                return;
            }
            _ => {}
        }
        self.overlay = Overlay::None;
        let Some(item) = self.menu_item(item_id) else {
            self.status = "song not found".to_string();
            return;
        };
        match entry {
            MenuEntry::GoSong => self.go_to(&item, MenuEntry::GoSong),
            MenuEntry::GoArtist => self.go_to(&item, MenuEntry::GoArtist),
            MenuEntry::GoAlbum => self.go_to(&item, MenuEntry::GoAlbum),
            MenuEntry::PlayNext => self.play_next(),
            MenuEntry::AddToQueue => self.add_to_queue(),
            MenuEntry::ClearQueue => self.open_confirm_clear_queue(),
            MenuEntry::Lyrics => self.lyrics_mode = crate::app::LyricsMode::Full,
            MenuEntry::TrackInfo => self.open_track_info(item),
            MenuEntry::Playlist { id, name } => {
                match self.db.append_to_playlist(&id, &item.id) {
                    Ok(()) => {
                        self.status = format!("added to {}: {}", name, item.title);
                        self.reload_playlists();
                        self.rebuild_view();
                    }
                    Err(e) => self.status = format!("add failed: {}", e),
                }
            }
            MenuEntry::NewPlaylist => {
                self.overlay = Overlay::Prompt {
                    label: "new playlist".to_string(),
                    text: String::new(),
                    on_enter: crate::overlay::PromptAction::NewPlaylist(item.id.clone()),
                };
            }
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
            }
            MenuEntry::GoAlbum => {
                self.nav.section = Section::Albums;
                self.nav.drill = Some(Drill::Album(item.album.trim().to_lowercase()));
            }
            _ => { self.nav.section = Section::Songs; self.nav.drill = None; }
        }
        self.rebuild_view();
        self.selected = self.view.iter()
            .position(|r| r.item_idx.and_then(|i| self.items.get(i)).is_some_and(|it| it.id == item.id))
            .unwrap_or(0);
        self.ensure_selection_visible();
    }

    /// Create a new playlist with the given item in it.
    pub(super) fn new_playlist_with(&mut self, text: String, item_id: String) {
        let name = text.trim().to_string();
        if name.is_empty() {
            self.status = "playlist name required".to_string();
            self.overlay = Overlay::Prompt {
                label: "new playlist".to_string(),
                text: String::new(),
                on_enter: crate::overlay::PromptAction::NewPlaylist(item_id),
            };
            return;
        }
        match self.db.create_playlist(&name, std::slice::from_ref(&item_id)) {
            Ok(_) => {
                self.status = format!("created playlist {}", name);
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
                        on_enter: crate::overlay::PromptAction::NewPlaylist(item_id),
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
