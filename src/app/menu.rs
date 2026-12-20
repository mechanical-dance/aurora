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

    /// Tab on the queue row: open the queue menu (clear queue).
    pub(super) fn open_queue_menu(&mut self) {
        self.overlay = Overlay::Menu {
            item_id: String::new(),
            level: MenuLevel::Queue,
            selected: 0,
            parent_selected: 0,
            batch: None,
        };
    }

    /// Tab on a content-section row: open the shuffle context menu for
    /// that category.
    pub(super) fn open_shuffle_menu(&mut self) {
        // The category comes from the sidebar cursor, not the list row.
        if crate::shuffle::ShuffleCategory::from_app(self).is_none() { return; }
        self.overlay = Overlay::Menu {
            item_id: String::new(),
            level: MenuLevel::Shuffle,
            selected: 0,
            parent_selected: 0,
            batch: None,
        };
    }

    /// Replace the queue with the category's shuffled items and play a
    /// random entry of it.
    pub(super) fn shuffle_by_category(&mut self, category: crate::shuffle::ShuffleCategory) {
        use rand::RngExt;
        let items = if category == crate::shuffle::ShuffleCategory::Songs
            && self.nav.section == crate::nav::Section::Favorites
        {
            self.favorited_items()
        } else {
            self.filtered_items()
        };
        let visible: Vec<crate::db::PlaylistSummary> = self.playlists.iter()
            .filter(|p| self.library_sources.playlist_visible(&p.source_type))
            .cloned()
            .collect();
        let shuffled = crate::shuffle::category_items(&items, &visible, &self.playlist_items, category);
        if shuffled.is_empty() {
            self.status = "nothing to shuffle".to_string();
            return;
        }
        // Albums always begin with track one of the first chosen album:
        // the queue starts at the first track, not a random one.
        let start = match category {
            crate::shuffle::ShuffleCategory::Albums => 0,
            _ => rand::rng().random_range(0..shuffled.len()),
        };
        let mut q = crate::queue::Queue::new(shuffled.clone(), start);
        q.shuffle = true;
        self.queue = Some(q);
        let item = shuffled[start].clone();
        self.play_item(&item, Some(start));
        self.sync_selection_to_current();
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
                let sel = step_cursor(selected, 1, entries.len());
                self.set_menu(item_id, level, sel, parent_selected, batch);
            }
            Some(crate::action::Action::MoveUp) => {
                let sel = step_cursor(selected, -1, entries.len());
                self.set_menu(item_id, level, sel, parent_selected, batch);
            }
            Some(crate::action::Action::Right) => {
                let entry = entries[selected.min(max)].0.clone();
                self.run_menu_entry(&item_id, entry, selected.min(max), batch.clone());
            }
            Some(crate::action::Action::Left) => {
                if level != MenuLevel::Root && level != MenuLevel::Shuffle && level != MenuLevel::Queue {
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
                        // Shuffle is a leaf menu with no root parent.
                        if level != MenuLevel::Root && level != MenuLevel::Shuffle && level != MenuLevel::Queue {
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
            MenuEntry::Shuffle { category } => {
                self.overlay = Overlay::None;
                self.shuffle_by_category(category);
                return;
            }
            MenuEntry::Favorite => {
                self.overlay = Overlay::None;
                if !item_id.is_empty() {
                    self.toggle_favorite_id(item_id);
                }
                return;
            }
            MenuEntry::ClearQueue => {
                self.overlay = Overlay::None;
                self.open_confirm_clear_queue();
                return;
            }
            MenuEntry::CatalogSearch { query } => {
                // Close the menu and open the catalog search overlay
                // pre-filled with the artist/album names — the user picks
                // a hit and presses Enter to add it.
                self.overlay = Overlay::None;
                self.open_catalog_search(query.clone(), None);
                return;
            }
            MenuEntry::ExploreArtist { artist } => {
                // Close the menu and open the artist-explore catalog view
                // directly.
                self.overlay = Overlay::None;
                self.open_catalog_artist(artist);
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
                self.queue_reply(|tx| crate::app::index::WriterCmd::AppendToPlaylist {
                    id: id.clone(),
                    name: name.clone(),
                    ids: batch,
                    reply: tx,
                });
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
            MenuEntry::Lyrics => self.lyrics_mode = crate::app::LyricsMode::Full,
            MenuEntry::TrackInfo => self.open_track_info(item),
            _ => {}
        }
    }

    fn go_to(&mut self, item: &MediaItem, target: MenuEntry) {
        self.nav.search.clear();
        self.search_mode = false;
        let g = crate::nav::Grouping::new(&self.items);
        match target {
            MenuEntry::GoArtist => {
                self.nav.section = Section::Artists;
                self.nav.drill = Some(Drill::Artist(g.artist_key(item)));
                self.nav.song_sort = crate::nav::SongSort::Track;
            }
            MenuEntry::GoAlbum => {
                self.nav.section = Section::Albums;
                self.nav.drill = Some(Drill::Album(g.album_key(item)));
                self.nav.song_sort = crate::nav::SongSort::Track;
            }
            _ => { self.nav.section = Section::Songs; self.nav.drill = None; self.reset_drill_sort(); }
        }
        self.sidebar_cursor = crate::nav::SidebarCursor::Section(self.nav.section);
        self.rebuild_view();
        self.selected = self.view.iter()
            .position(|r| r.item_idx.and_then(|i| self.view_items().get(i)).is_some_and(|it| it.id == item.id))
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
        self.queue_reply(|tx| crate::app::index::WriterCmd::CreatePlaylist {
            name: name.clone(),
            ids: batch.clone(),
            replay: crate::app::index::PlaylistPrompt::NewPlaylist(batch),
            reply: tx,
        });
    }

    /// Toggle a help-overlay setting: persist it to config.toml and apply it
    /// immediately to the app state.
    pub(crate) fn toggle_help_setting(&mut self, key: &str) {
        let settings = crate::overlay::settings_rows(self);
        let Some(row) = settings.iter().find(|s| s.key == key) else { return; };
        let next = !row.on;
        if let Err(e) = crate::config::save_bool(key, next) {
            self.status = format!("config save failed: {e}");
            return;
        }
        match key {
            "index_apple_music" => self.no_apple = !next,
            "index_youtube_music" => self.index_youtube_music = next,
            "media_keys_enabled" => self.media_key_enabled = next,
            "reclaim_auto" => self.reclaim_auto = next,
            "radio_autoplay" => self.radio_autoplay = next,
            _ => {}
        }
        let desc = row.desc.to_string();
        self.status = format!("{}: {}", desc, if next { "on" } else { "off" });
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
