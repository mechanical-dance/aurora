//! Input: key handling, mouse, overlays, dispatch.
use super::*;


/// Delete the previous word (and trailing whitespace) from a single-line
/// text buffer. Option+Backspace.
pub(crate) fn delete_word_back(s: &mut String) {
    let mut i = s.len();
    while i > 0 {
        let c = s[..i].chars().next_back().unwrap();
        if c.is_whitespace() { i -= c.len_utf8(); } else { break; }
    }
    while i > 0 {
        let c = s[..i].chars().next_back().unwrap();
        if c.is_whitespace() { break; }
        i -= c.len_utf8();
    }
    s.truncate(i);
}

impl App {
    /// Handle a single key press. Maps the key to an `Action` and dispatches.
    pub(super) fn handle_overlay_key(&mut self, key: crossterm::event::KeyEvent) {
        let is_palette = matches!(self.overlay, Overlay::Palette { .. });
        let is_help = matches!(self.overlay, Overlay::Help { .. });
        let query = if is_palette {
            match &self.overlay { Overlay::Palette { query, .. } => query.clone(), _ => String::new() }
        } else { String::new() };
        let theme_cmd: Option<String> = if is_palette {
            overlay::palette_command(&query).filter(|(cmd, _)| *cmd == "theme").map(|(_, arg)| arg.to_string())
        } else { None };
        let apple_cmd: Option<String> = if is_palette {
            overlay::palette_command(&query).filter(|(cmd, _)| *cmd == "apple-restart").map(|(_, arg)| arg.to_string())
        } else { None };
        let search_cmd: Option<String> = if is_palette {
            overlay::palette_command(&query).filter(|(cmd, _)| *cmd == "search").map(|(_, arg)| arg.to_string())
        } else { None };
        let merge_cmd: Option<String> = if is_palette {
            overlay::palette_command(&query).filter(|(cmd, _)| *cmd == "merge").map(|(_, arg)| arg.to_string())
        } else { None };
        let merge_rows = if let Some(arg) = merge_cmd.as_deref() { overlay::artist_matches(self, arg, 10) } else { Vec::new() };
        let rows = if is_palette && theme_cmd.is_none() && apple_cmd.is_none() && merge_cmd.is_none() && search_cmd.is_none() { overlay::palette_matches(self, &query, 10) } else { Vec::new() };
        let theme_names = if let Some(arg) = theme_cmd.as_deref() { overlay::theme_rows(arg) } else { Vec::new() };
        let help_flat = if is_help { Some(overlay::help_lines(self)) } else { None };
        let help_settings = if is_help { Some(overlay::settings_rows(self)) } else { None };
        let help_tabs = if is_help { Some(overlay::help_tabs(self)) } else { None };
        let mut needs_theme_restore = false;
        let mut help_toggle: Option<String> = None;
        let in_help = matches!(self.overlay, Overlay::Help { .. });
        let mut help_close_now = false;
        let mut help_apply_theme: Option<String> = None;
        let mut help_open_catalog = false;
        let mut help_auth = false;
        let mut help_accessibility = false;
        let mut help_preview_name: Option<String> = None;
        match &mut self.overlay {
            Overlay::Help { scroll, cursor } => {
                // Help navigation runs through the same actions as the library,
                // so Vim/Emacs style remaps apply inside the help too.
                let flat = help_flat.as_ref().unwrap();
                let settings = help_settings.as_ref().unwrap();
                let tabs = help_tabs.as_ref().unwrap();
                let total = flat.len();
                let page = self.help_page.max(1);
                let mut cur = (*cursor).min(total.saturating_sub(1));
                let tab_idx = overlay::help_tab_index(&tabs, cur);
                let action = self.keymap.get(&crate::action::combo_from_event(key.code, key.modifiers)).copied();
                let toggle_key = &mut help_toggle;
                match action {
                    Some(Action::MoveDown) => cur = step_cursor(cur, 1, total),
                    Some(Action::MoveUp) => cur = step_cursor(cur, -1, total),
                    Some(Action::PageDown) => cur = step_cursor(cur, page as isize, total),
                    Some(Action::PageUp) => cur = step_cursor(cur, -(page as isize), total),
                    Some(Action::Left) => {
                        let t = tab_idx.saturating_sub(1);
                        cur = tabs[t].start + 0;
                        *scroll = 0;
                    }
                    Some(Action::Right) => {
                        let t = (tab_idx + 1).min(tabs.len().saturating_sub(1));
                        cur = tabs[t].start;
                        *scroll = 0;
                    }
                    Some(Action::Help) => { help_close_now = true; }
                    _ => {
                        match key.code {
                            crossterm::event::KeyCode::Esc => { help_close_now = true; }
                            crossterm::event::KeyCode::Enter => {
                                if tabs[tab_idx].name == "Themes" {
                                    if let Some(crate::overlay::FlatItem::Help { keys, .. }) = flat.get(cur) {
                                        if !keys.is_empty() { help_apply_theme = Some(keys.clone()); }
                                    }
                                }
                                if let Some(crate::overlay::FlatItem::Help { keys, .. }) = flat.get(cur) {
                                    if keys == ": catalog-search" { help_open_catalog = true; }
                                }
                                if tabs[tab_idx].name == "Info" {
                                    if let Some(crate::overlay::FlatItem::Help { keys, .. }) = flat.get(cur) {
                                        if keys == "auth" { help_auth = true; }
                                        if keys == "accessibility" { help_accessibility = true; }
                                    }
                                }
                                if help_apply_theme.is_none() && !help_open_catalog && !help_auth && !help_accessibility {
                                    if let Some(idx) = flat.get(cur).and_then(|i| match i {
                                        crate::overlay::FlatItem::Setting(i) => Some(*i),
                                        _ => None,
                                    }) {
                                        let s = &settings[idx];
                                        if s.toggleable && !s.key.is_empty() {
                                            *toggle_key = Some(s.key.to_string());
                                        }
                                    }
                                }
                            }
                            crossterm::event::KeyCode::Char(' ') => {
                                if let Some(idx) = flat.get(cur).and_then(|i| match i {
                                    crate::overlay::FlatItem::Setting(i) => Some(*i),
                                    _ => None,
                                }) {
                                    let s = &settings[idx];
                                    if s.toggleable && !s.key.is_empty() {
                                        *toggle_key = Some(s.key.to_string());
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
                // clamp cursor to the current tab and keep it visible
                let tab_idx = overlay::help_tab_index(&tabs, cur);
                let tab = &tabs[tab_idx];
                cur = cur.clamp(tab.start, tab.end.saturating_sub(1));
                let cur_in = cur - tab.start;
                let tab_page = self.help_page.max(1);
                let tab_max_scroll = (tab.end - tab.start).saturating_sub(tab_page);
                *scroll = keep_visible(*scroll, tab_page, cur_in, tab_max_scroll);
                *cursor = cur;
                if tabs[tab_idx].name == "Themes" {
                    help_preview_name = match flat.get(cur) {
                        Some(crate::overlay::FlatItem::Help { keys, .. }) if !keys.is_empty() => Some(keys.clone()),
                        _ => None,
                    };
                }
            }
            Overlay::Palette { .. } => {
                // Local copies: the overlay borrow ends immediately so the
                // action/key logic can call self-mutating methods freely.
                let (mut query, mut selected) = {
                    let Overlay::Palette { query, selected } = &self.overlay else { unreachable!() };
                    (query.clone(), *selected)
                };
                let mut leave = false;
                let theme_active = theme_cmd.is_some();
                let apple_active = apple_cmd.is_some();
                let merge_active = merge_cmd.is_some();
                let search_active = search_cmd.is_some();
                let max = if theme_active { theme_names.len().saturating_sub(1) } else if apple_active { 0 } else if merge_active { merge_rows.len().saturating_sub(1) } else { rows.len().saturating_sub(1) };
                // Only consult the keymap for navigation when the key is not a
                // plain printable: plain characters always type, whatever any
                // remap says (j/k must type letters in the palette).
                let plain_printable = matches!(key.code, crossterm::event::KeyCode::Char(_))
                    && !key.modifiers.intersects(crossterm::event::KeyModifiers::CONTROL | crossterm::event::KeyModifiers::ALT);
                let combo = crate::action::combo_from_event(key.code, key.modifiers);
                let action = if plain_printable { None } else { self.keymap.get(&combo).copied() };
                // Navigation runs through the configured actions (Vim/Emacs
                // style remaps included); Enter/Esc/backspace stay conventional.
                let mut preview_name: Option<String> = None;
                match action {
                    Some(Action::MoveUp) => {
                        selected = step_cursor(selected, -1, max + 1);
                        if theme_active {
                            if let Some(name) = theme_names.get(selected) { preview_name = Some(name.clone()); }
                        }
                    }
                    Some(Action::MoveDown) => {
                        selected = step_cursor(selected, 1, max + 1);
                        if theme_active {
                            if let Some(name) = theme_names.get(selected) { preview_name = Some(name.clone()); }
                        }
                    }
                    _ => {}
                }
                // Command+Up/Down scrolls the match list (lines) — plain and
                // command-arrow navigation both move the selection.
                if key.modifiers.contains(crossterm::event::KeyModifiers::CONTROL) {
                    match key.code {
                        crossterm::event::KeyCode::Up => {
                            selected = selected.saturating_sub(1);
                            if theme_active {
                                if let Some(name) = theme_names.get(selected) { preview_name = Some(name.clone()); }
                            }
                        }
                        crossterm::event::KeyCode::Down => {
                            selected = (selected + 1).min(max);
                            if theme_active {
                                if let Some(name) = theme_names.get(selected) { preview_name = Some(name.clone()); }
                            }
                        }
                        _ => {}
                    }
                }
                if let Some(name) = preview_name { self.preview_theme(&name); }
                match key.code {
                    crossterm::event::KeyCode::Esc => {
                        self.restore_theme_preview();
                        self.palette_merge_first = None;
                        self.overlay = Overlay::None;
                        leave = true;
                    }
                    crossterm::event::KeyCode::Enter => {
                        if search_active {
                            // `: search [-song|-album|-artist] <query>` —
                            // open the catalog search overlay with the
                            // parsed filter and query.
                            let (filter, q) = overlay::split_search_filter(&search_cmd.clone().unwrap_or_default());
                            self.overlay = Overlay::None;
                            self.open_catalog_search(q, filter);
                            leave = true;
                        } else if apple_active {
                            // `apple-restart` palette command: run the restart
                            // on demand (no rate limit).
                            let reason = apple_cmd.clone().unwrap_or_default();
                            self.overlay = Overlay::None;
                            let reason = reason.trim().to_string();
                            let reason = if reason.is_empty() { "manual palette".to_string() } else { reason };
                            self.run_restart(&reason, true);
                            leave = true;
                        } else if theme_active {
                            if let Some(name) = theme_names.get(selected) {
                                let name = name.clone();
                                self.apply_theme_choice(&name);
                                self.overlay = Overlay::None;
                                leave = true;
                            }
                        } else if merge_active {
                            self.restore_theme_preview();
                            if let Some((id, name)) = merge_rows.get(selected).cloned() {
                                match self.palette_merge_first.clone() {
                                    None => {
                                        // First pick: record the canonical artist and
                                        // reset the search for the alias artist.
                                        self.palette_merge_first = Some((id, name.clone()));
                                        query = "merge ".to_string();
                                        selected = 0;
                                    }
                                    Some((fid, fname)) => {
                                        self.palette_merge_first = None;
                                        self.queue_writer(crate::app::index::WriterCmd::SetArtistAliases {
                                            artist_id: fid,
                                            names: vec![name.clone()],
                                        });
                                        self.overlay = Overlay::None;
                                        self.status = format!("merged \"{name}\" into \"{fname}\" (alias recorded)");
                                        leave = true;
                                    }
                                }
                            }
                        } else {
                            // Leaving the theme preview: revert it before
                            // dispatching (or closing the palette) — an action
                            // must not leak the previewed theme.
                            let idx = selected;
                            self.restore_theme_preview();
                            if let Some((a, _)) = rows.get(idx) {
                                self.overlay = Overlay::None;
                                if *a == Action::Search {
                                    // The palette's search row opens the
                                    // catalog search, not the library search.
                                    self.open_catalog_search(String::new(), None);
                                } else {
                                    self.dispatch(*a);
                                }
                                leave = true;
                            }
                        }
                    }
                    crossterm::event::KeyCode::Tab => {
                        // Autocomplete: the query completes to the selected
                        // row's action name (or the active command word).
                        if !rows.is_empty() {
                            let a = rows[selected.min(rows.len() - 1)].0;
                            query = a.name().to_string();
                        } else if search_active {
                            query = "search".to_string();
                        } else if theme_active {
                            query = "theme".to_string();
                        } else if apple_active {
                            query = "apple-restart".to_string();
                        } else if merge_active {
                            query = "merge".to_string();
                        }
                        selected = 0;
                        if overlay::palette_command(&query).map(|(cmd, _)| cmd) != Some("merge") {
                            self.palette_merge_first = None;
                        }
                        needs_theme_restore = overlay::palette_command(&query).is_none()
                            && self.palette_preview_orig.is_some();
                    }
                    crossterm::event::KeyCode::Delete
                        if key.modifiers.contains(crossterm::event::KeyModifiers::ALT) =>
                    {
                        delete_word_back(&mut query);
                        selected = 0;
                        needs_theme_restore = overlay::palette_command(&query).is_none()
                            && self.palette_preview_orig.is_some();
                    }
                    crossterm::event::KeyCode::Backspace
                        if key.modifiers.contains(crossterm::event::KeyModifiers::ALT) =>
                    {
                        delete_word_back(&mut query);
                        selected = 0;
                        if overlay::palette_command(&query).map(|(cmd, _)| cmd) != Some("merge") {
                            self.palette_merge_first = None;
                        }
                        needs_theme_restore = overlay::palette_command(&query).is_none()
                            && self.palette_preview_orig.is_some();
                    }
                    crossterm::event::KeyCode::Backspace => {
                        query.pop();
                        selected = 0;
                        if overlay::palette_command(&query).map(|(cmd, _)| cmd) != Some("merge") {
                            self.palette_merge_first = None;
                        }
                        needs_theme_restore = overlay::palette_command(&query).is_none()
                            && self.palette_preview_orig.is_some();
                    }
                    crossterm::event::KeyCode::Char(c)
                        if !key.modifiers.intersects(crossterm::event::KeyModifiers::CONTROL | crossterm::event::KeyModifiers::ALT) => {
                            query.push(c);
                            selected = 0;
                            if overlay::palette_command(&query).map(|(cmd, _)| cmd) != Some("merge") {
                                self.palette_merge_first = None;
                            }
                            needs_theme_restore = overlay::palette_command(&query).is_none()
                                && self.palette_preview_orig.is_some();
                        }
                    _ => {}
                }
                if !leave && matches!(self.overlay, Overlay::Palette { .. }) {
                    self.overlay = Overlay::Palette { query, selected };
                }
            }
            Overlay::None => {}
            Overlay::Quit => {
                let combo = crate::action::combo_from_event(key.code, key.modifiers);
                let action = self.keymap.get(&combo).copied();
                match action {
                    Some(Action::Quit) => self.confirm_quit(),
                    _ => match key.code {
                        crossterm::event::KeyCode::Enter
                        | crossterm::event::KeyCode::Char('y')
                        | crossterm::event::KeyCode::Char('Y') => self.confirm_quit(),
                        _ => { self.restore_theme_preview(); self.overlay = Overlay::None; }
                    },
                }
            }
            Overlay::ClearQueueConfirm => {
                match key.code {
                    crossterm::event::KeyCode::Enter
                    | crossterm::event::KeyCode::Char('y')
                    | crossterm::event::KeyCode::Char('Y')
                        => self.confirm_clear_queue(),
                    _ => { self.overlay = Overlay::None; }
                }
            }
            Overlay::Menu { .. } => self.handle_menu_key(key),
            Overlay::TrackInfo { .. } => self.handle_track_info_key(key),
            // The auth gate dismisses on any key press.
            Overlay::AuthGate { .. } => { self.overlay = Overlay::None; }
            // Media-keys Accessibility grant: any key opens the pane.
            Overlay::AccessibilityPrompt => {
                self.overlay = Overlay::None;
                self.accessibility_prompt_open_pane();
                self.record("accessibility-prompt", "opened Accessibility settings");
            }
            Overlay::CatalogSearch { .. } => self.handle_catalog_search_key(key),
            Overlay::HitMenu { .. } => self.handle_hit_menu_key(key),
            Overlay::Prompt { label: _, text, on_enter } => {
                match key.code {
                    crossterm::event::KeyCode::Esc => { self.overlay = Overlay::None; }
                    crossterm::event::KeyCode::Backspace
                        if key.modifiers.contains(crossterm::event::KeyModifiers::ALT) =>
                    { delete_word_back(text); }
                    crossterm::event::KeyCode::Delete
                        if key.modifiers.contains(crossterm::event::KeyModifiers::ALT) =>
                    { delete_word_back(text); }
                    crossterm::event::KeyCode::Enter => {
                        let on_enter = on_enter.clone();
                        let text = text.clone();
                        self.overlay = Overlay::None;
                        match on_enter {
                            crate::overlay::PromptAction::SaveQueue => { self.save_queue(text); }
                            crate::overlay::PromptAction::SetAppleToken => { self.save_apple_token(text); }
                            crate::overlay::PromptAction::NewPlaylist(batch) => { self.new_playlist_with(text, batch); }
                        }
                    }
                    crossterm::event::KeyCode::Backspace => { text.pop(); }
                    crossterm::event::KeyCode::Char(c)
                        if !key.modifiers.intersects(crossterm::event::KeyModifiers::CONTROL | crossterm::event::KeyModifiers::ALT) => {
                            text.push(c);
                        }
                    _ => {}
                }
            }
        }
        if help_close_now {
            self.restore_theme_preview();
            self.overlay = Overlay::None;
            return;
        }
        if let Some(name) = help_apply_theme.take() {
            self.apply_theme_choice(&name);
            return;
        }
        if help_open_catalog {
            self.restore_theme_preview();
            self.overlay = Overlay::None;
            self.open_catalog_search(String::new(), None);
            return;
        }
        if help_auth {
            self.restore_theme_preview();
            self.kick_auth_flow();
            return;
        }
        if help_accessibility {
            self.restore_theme_preview();
            self.open_accessibility_from_menu();
            return;
        }
        if in_help {
            if let Some(name) = help_preview_name { self.preview_theme(&name); } else { self.restore_theme_preview(); }
        }
        if let Some(k) = help_toggle { self.toggle_help_setting(&k); }
        if needs_theme_restore {
            self.restore_theme_preview();
        }
    }

    /// On the quit dialog, "Yes": stop the player and its driver, remove the
    /// Apple marker, save the session, record the final telemetry line, quit.
    pub(super) fn confirm_quit(&mut self) {
        self.shutdown("quit");
    }

    /// Clean shutdown: stop the drivers, save the session, record the final
    /// telemetry line and set the quit flag. `reason` is logged as
    /// `session-save` (quit, signal, ...) and the path is shared with the
    /// signal-driven shutdown so terminal restore stays on the normal path.
    pub fn shutdown(&mut self, reason: &str) {
        self.overlay = Overlay::None;
        // Apple Music: pause and detach so Music.app stays on the track,
        // paused. Local: full stop as before.
        let is_apple = self.current.as_ref().map(|c| c.item.source_type == crate::models::SourceType::AppleMusic).unwrap_or(false);
        if is_apple {
            let _ = self.players.tx.send(crate::player::Command::Pause);
            let _ = self.players.tx.send(crate::player::Command::Detach);
        } else {
            let _ = self.players.tx.send(crate::player::Command::Stop);
        }
        remove_apple_marker();
        // Shutdown path: bound the writer ack so a wedged writer can never
        // hold the terminal (and the pane) hostage on the way out.
        self.save_session_bounded(reason, std::time::Duration::from_secs(1));
        self.record("session-end", "");
        self.quit = true;
    }

    /// Wheel → move the help selection (and keep it visible).
    fn help_wheel(&mut self, delta: isize) {
        if !matches!(self.overlay, Overlay::Help { .. }) { return; }
        let tabs = overlay::help_tabs(self);
        let total = overlay::help_lines(self).len();
        let mut changed = false;
        {
            let Overlay::Help { scroll, cursor } = &mut self.overlay else { return };
            let mut cur = step_cursor(*cursor, delta, total);
            let tab_idx = overlay::help_tab_index(&tabs, cur);
            let tab = &tabs[tab_idx];
            cur = cur.clamp(tab.start, tab.end.saturating_sub(1));
            let cur_in = cur - tab.start;
            let page = self.help_page.max(1);
            let tab_max_scroll = (tab.end - tab.start).saturating_sub(page);
            *scroll = keep_visible(*scroll, page, cur_in, tab_max_scroll);
            *cursor = cur;
            changed = true;
        }
        if changed { self.needs_draw = true; }
    }

    /// Wheel → scroll the viewport. Ignored while an overlay is open.
    pub fn handle_mouse(&mut self, m: crossterm::event::MouseEvent) {
        if self.locked { return; }
        self.last_input = std::time::Instant::now();
        if matches!(self.overlay, Overlay::Help { .. }) {
            match m.kind {
                crossterm::event::MouseEventKind::ScrollUp | crossterm::event::MouseEventKind::ScrollDown => {
                    let delta = if matches!(m.kind, crossterm::event::MouseEventKind::ScrollDown) { 1 } else { -1 };
                    self.help_wheel(delta);
                    self.needs_draw = true;
                    return;
                }
                _ => return,
            }
        }
        if self.overlay.is_open() { return; }
        let pane = self.panes.contains(m.column, m.row);
        match (m.kind, pane) {
            (crossterm::event::MouseEventKind::ScrollUp, Some(Pane::List)) if self.lyrics_view() == crate::app::LyricsMode::Full => {
                self.lyrics_manual_scroll = true;
                self.lyrics_scroll = self.lyrics_scroll.saturating_sub(3);
            }
            (crossterm::event::MouseEventKind::ScrollDown, Some(Pane::List)) if self.lyrics_view() == crate::app::LyricsMode::Full => {
                self.lyrics_manual_scroll = true;
                self.lyrics_scroll = self.lyrics_scroll.saturating_add(3).min(self.lyrics_scroll_max);
            }
            (crossterm::event::MouseEventKind::ScrollUp, Some(Pane::List)) => {
                self.wheel_scroll(-3);
            }
            (crossterm::event::MouseEventKind::ScrollDown, Some(Pane::List)) => {
                self.wheel_scroll(3);
            }
            _ => {}
        }
        self.needs_draw = true;
    }

    /// Bracketed paste (a file dropped on the terminal arrives as its path).
    /// The text goes into the open prompt, palette or search box; anywhere
    /// else it is ignored, so pasted characters never run as commands.
    pub fn handle_paste(&mut self, text: String) {
        self.needs_draw = true;
        if self.locked { return; }
        let clean: String = text.chars().filter(|c| !c.is_control()).collect();
        if matches!(self.overlay, Overlay::Prompt { .. } | Overlay::Palette { .. }) {
            for c in clean.chars() {
                self.handle_overlay_key(crossterm::event::KeyEvent::new(
                    crossterm::event::KeyCode::Char(c), crossterm::event::KeyModifiers::NONE));
            }
        } else if self.search_mode && !self.overlay.is_open() {
            let any = !clean.is_empty();
            self.nav.search.push_str(&clean);
            self.rebuild_view();
            if any {
                self.selected = first_selectable(&self.view, &self.nav);
                self.ensure_selection_visible();
            }
        } else {
            self.record("input-paste-ignored", &format!("{} chars", text.chars().count()));
        }
    }

    /// Keys in the artist-explore catalog view: navigation and play are
    /// library-like; every library-scoped operation is blocked (play adds the
    /// track to the library) and Esc/Left close the view.
    fn handle_catalog_view_key(&mut self, key: crossterm::event::KeyEvent, combo: &crate::action::KeyCombo) {
        if key.code == crossterm::event::KeyCode::Esc {
            self.close_catalog_artist();
            return;
        }
        // Plain printable keys are ignored (typing belongs to search mode).
        if matches!(key.code, crossterm::event::KeyCode::Char(_))
            && !key.modifiers.intersects(crossterm::event::KeyModifiers::CONTROL | crossterm::event::KeyModifiers::ALT)
        {
            return;
        }
        let Some(a) = self.keymap.get(combo).copied() else { return };
        match a {
            Action::Left => self.close_catalog_artist(),
            Action::Right | Action::Tab | Action::ToggleSidebar | Action::ToggleLibrary | Action::ToggleNowPlaying => {
                self.close_catalog_artist();
                self.dispatch(a);
            }
            Action::Play | Action::TogglePause | Action::Next | Action::Prev | Action::CycleRepeat
            | Action::ToggleShuffle | Action::SeekBack | Action::SeekForward
            | Action::VolumeUp | Action::VolumeDown | Action::ToggleMute
            | Action::ToggleVisualizer | Action::ToggleLyrics | Action::ToggleLock
            | Action::Help | Action::Palette | Action::Theme | Action::JumpToLetter
            | Action::Index | Action::ForceIndex | Action::Refresh
            | Action::MoveUp | Action::MoveDown | Action::PageUp | Action::PageDown | Action::Top | Action::Bottom
            | Action::CycleSort | Action::Quit => self.dispatch(a),
            _ => {
                self.status = "not available in the catalog view".to_string();
                self.needs_draw = true;
            }
        }
    }

    pub fn handle_key(&mut self, key: crossterm::event::KeyEvent) {
        self.needs_draw = true;
        self.clear_error();

        let combo = crate::action::combo_from_event(key.code, key.modifiers);
        let mark_press = matches!(self.keymap.get(&combo), Some(Action::Mark));

        // Catalog (artist explore) view: library-style navigation and play,
        // but no library-scoped operations — and no Mark mode, which would
        // mark tracks that do not exist in the library.
        let ctrl_c = key.code == crossterm::event::KeyCode::Char('c')
            && key.modifiers.contains(crossterm::event::KeyModifiers::CONTROL);
        if self.catalog_artist.is_some() && !ctrl_c {
            self.handle_catalog_view_key(key, &combo);
            return;
        }
        // Lock mode: ignore everything except the lock key and Ctrl+C.
        // Selection mode cannot live through lock mode, so it ends, keeping
        // the selected tracks.
        if self.locked {
            self.exit_selection();
            if matches!(self.keymap.get(&combo), Some(Action::ToggleLock)) {
                self.locked = false;
                self.last_input = std::time::Instant::now();
                self.status = "unlocked".to_string();
                self.needs_draw = true;
                return;
            }
            if !ctrl_c {
                self.status = "locked — ctrl+l to unlock".to_string();
                self.needs_draw = true;
                return;
            }
            // Ctrl+C falls through to the quit handling below.
        } else {
            self.last_input = std::time::Instant::now();
        }

        // Selection mode: the Mark key toggles it. First press selects the
        // cursor track, anchors there, and shows selection mode; a second
        // press exits selection mode and keeps the selected tracks. Key
        // release events are not involved — this must work with plain presses.
        // Keys while an overlay or the search box owns input are left alone.
        let selection_keys_allowed = !self.overlay.is_open() && !self.search_mode;
        if mark_press && selection_keys_allowed {
            if key.kind == crossterm::event::KeyEventKind::Repeat {
                // Auto-repeat is not a second toggle.
                return;
            }
            if self.selection.is_some() {
                self.finish_selection();
            } else if self.toggle_cursor_selection() {
                // Re-pressing the mark key on an already-marked track
                // toggles it off instead of starting a new selection.
                return;
            } else {
                self.start_selection();
            }
            return;
        }

        // Quit is intercepted before any dialog or search-mode handler.
        // Ctrl+C always intercepts. The Quit key intercepts everywhere except
        // while typing in the search box — then it is an ordinary search char.
        let typing_search = self.search_mode && !self.overlay.is_open();
        let is_quit = ctrl_c
            || (!typing_search && matches!(self.keymap.get(&combo), Some(Action::Quit)));
        let prompt_open = matches!(self.overlay, Overlay::Prompt { .. } | Overlay::Palette { .. });
        if is_quit && (ctrl_c || !prompt_open) {
            if matches!(self.overlay, Overlay::Quit) {
                // Dialog already open — the dialog handles the key.
                self.handle_overlay_key(key);
            } else if ctrl_c || !self.search_mode {
                // Close any other overlay, then open the quit dialog.
                self.restore_theme_preview();
                self.overlay = Overlay::Quit;
            }
            return;
        }

        // The effective Context menu action toggles the song menu: a second
        // press dismisses it outright, from any level — root or submenu.
        // Checked before the overlay handler so the key isn't swallowed.
        let context_menu_key = matches!(self.keymap.get(&combo), Some(Action::ContextMenu))
            || (key.code == crossterm::event::KeyCode::Enter
                && key.modifiers.contains(crossterm::event::KeyModifiers::SHIFT));
        if context_menu_key && matches!(self.overlay, Overlay::Menu { .. }) {
            self.overlay = Overlay::None;
            self.needs_draw = true;
            return;
        }

        if self.overlay.is_open() {
            // An open overlay keeps selection mode; the menu/selection flows
            // dispatch actions that apply the span themselves.
            self.handle_overlay_key(key);
            return;
        }

        if self.search_mode {
            self.exit_selection();
            // Command+Up/Down scrolls the result list (nearest selectable row).
            if key.modifiers.contains(crossterm::event::KeyModifiers::CONTROL)
                && matches!(key.code, crossterm::event::KeyCode::Up | crossterm::event::KeyCode::Down)
            {
                let delta: i32 = if key.code == crossterm::event::KeyCode::Down { 1 } else { -1 };
                self.move_selection(delta);
                self.view_rebuilt = false;
                return;
            }
            match key.code {
                crossterm::event::KeyCode::Esc => {
                    self.search_mode = false;
                    self.nav.search.clear();
                    self.rebuild_view();
                    self.restore_pre_search_position();
                }
                crossterm::event::KeyCode::Enter => {
                    self.search_mode = false;
                    if self.search_scoped() && !self.nav.search.is_empty() { self.play_selected(); }
                }
                crossterm::event::KeyCode::Char('/') => { self.search_mode = false; }
                crossterm::event::KeyCode::Backspace
                    if key.modifiers.contains(crossterm::event::KeyModifiers::ALT) =>
                { delete_word_back(&mut self.nav.search); self.rebuild_view(); }
                crossterm::event::KeyCode::Delete
                    if key.modifiers.contains(crossterm::event::KeyModifiers::ALT) =>
                { delete_word_back(&mut self.nav.search); self.rebuild_view(); }
                crossterm::event::KeyCode::Backspace => { self.nav.search.pop(); self.rebuild_view(); }
                crossterm::event::KeyCode::Char(c) => {
                    self.nav.search.push(c);
                    self.rebuild_view();
                    self.selected = first_selectable(&self.view, &self.nav);
                    self.ensure_selection_visible();
                }
                _ => {}
            }
            self.view_rebuilt = false;
            return;
        }

        // Shift+Enter (kitty keyboard protocol) opens the song menu; plain
        // Enter stays `play`. Shift is now part of KeyCombo, but keep this Enter/Shift special case: it opens the song menu.
        if key.code == crossterm::event::KeyCode::Enter
            && key.modifiers.contains(crossterm::event::KeyModifiers::SHIFT)
        {
            self.armed_delete = None;
            self.dispatch(Action::ContextMenu);
            return;
        }

        let selected_before = self.selected;
        if let Some(a) = self.keymap.get(&combo) {
            // Any key other than the confirming x clears the two-step delete arm.
            if !(matches!(*a, Action::QueueRemove) && self.nav.section == Section::Playlists) {
                self.armed_delete = None;
            }
            self.dispatch(*a);
        } else if let Some(jm) = self.jump_modifier {
            // Jump-to-letter: modifier + ascii letter. The cursor and the
            // viewport move only when a match exists; headers are skipped;
            // an explicitly bound key (handled above) never triggers the jump.
            if jm.matches(key.modifiers) {
                if let crossterm::event::KeyCode::Char(c) = combo.code {
                    if c.is_ascii_alphabetic() {
                        self.jump_to_letter(c);
                    }
                }
            }
        }
        let view_rebuilt = self.view_rebuilt;
        self.view_rebuilt = false;
        if self.selected != selected_before || view_rebuilt {
            self.refresh_selection_span();
        }
    }

    /// Jump to the first row in the current list whose label starts with
    /// `letter` (case-insensitive), skipping headers. No match or queue
    /// section: cursor and viewport stay put.
    pub fn jump_to_letter(&mut self, letter: char) {
        if self.nav.section == Section::Queue { return; }
        let target = letter.to_ascii_lowercase();
        let pos = self.view.iter().position(|row| {
            crate::nav::row_selectable(row, &self.nav)
                && row.label.trim_start().chars().next().map(|c| c.to_ascii_lowercase() == target).unwrap_or(false)
        });
        let Some(pos) = pos else { return };
        self.selected = pos;
        self.ensure_selection_visible();
        self.needs_draw = true;
    }

    /// One arm per `Action`, called by `handle_key`.
    pub fn dispatch(&mut self, a: Action) {
        self.needs_draw = true;
        match a {
            Action::Quit => { self.overlay = Overlay::Quit; }
            Action::Tab => {
                // Tab on a content-section row opens the section menu;
                // the queue row gets its own queue menu (clear queue),
                // other content rows get the shuffle menu; control rows
                // keep the sidebar-toggle behavior.
                if matches!(self.sidebar_cursor, crate::nav::SidebarCursor::Section(crate::nav::Section::Queue)) {
                    self.open_queue_menu();
                } else if crate::shuffle::ShuffleCategory::from_app(self).is_some() {
                    self.open_shuffle_menu();
                } else {
                    self.sidebar_toggle();
                }
            }
            Action::MoveDown => {
                if self.lyrics_view() == crate::app::LyricsMode::Full { self.lyrics_scroll_by(3); } else { self.move_selection(1); }
            }
            Action::MoveUp => {
                if self.lyrics_view() == crate::app::LyricsMode::Full { self.lyrics_scroll_by(-3); } else { self.move_selection(-1); }
            }
            Action::PageDown => self.move_selection_pages(1),
            Action::PageUp => self.move_selection_pages(-1),
            Action::Top => self.move_selection_extreme(true),
            Action::Bottom => self.move_selection_extreme(false),
            // Left / Right: back out of drill, clear search, or switch sections.
            Action::Left => {
                if self.nav.search.is_empty() && self.nav.drill.is_some() {
                    self.nav.drill = None;
                    self.reset_drill_sort();
                    self.selected = 0;
                    self.rebuild_view();
                } else if !self.nav.search.is_empty() {
                    self.nav.search.clear();
                    self.rebuild_view();
                } else {
                    self.step_sidebar_cursor(false);
                }
            }
            Action::Right => {
                if !self.nav.search.is_empty() {
                    self.nav.search.clear();
                    self.rebuild_view();
                } else {
                    self.step_sidebar_cursor(true);
                }
            }
            Action::Play => self.play_selected(),
            Action::TogglePause => self.toggle_pause(),
            Action::Next => self.next_item(),
            Action::Prev => self.prev_item(),
            Action::SeekBack => self.seek_delta(-10.0),
            Action::SeekForward => self.seek_delta(10.0),
            Action::CycleSort => {
                // Inside an album drill the view sorts by the songs sort —
                // s cycles track → title → artist → duration.
                if matches!(self.nav.drill, Some(crate::nav::Drill::Album(_)) | Some(crate::nav::Drill::Artist(_))) {
                    self.nav.song_sort = self.nav.song_sort.next_in_drill();
                } else {
                    match self.nav.section {
                        Section::Songs | Section::Favorites => self.nav.song_sort = self.nav.song_sort.next(),
                        Section::Artists => self.nav.artists_sort = self.nav.artists_sort.next(),
                        Section::Albums => self.nav.albums_sort = self.nav.albums_sort.next(),
                        Section::Playlists | Section::Queue => {}
                    }
                }
                self.selected = 0;
                self.rebuild_view();
            }
            Action::ToggleShuffle => self.toggle_shuffle(),
            Action::CycleRepeat => self.cycle_repeat(),
            Action::ToggleVisualizer => { self.show_visualizer = !self.show_visualizer; }
            Action::ToggleLyrics => {
                let Some(current) = self.current.clone() else {
                    self.show_fade("nothing playing".to_string());
                    return;
                };
                let id = current.item.id.clone();
                let has_lyrics = self.lyrics.is_some()
                    || self.lyrics_cache.get(&id).map(|l| l.is_some()).unwrap_or(false);
                if has_lyrics {
                    // Tracks with lyrics: existing controls. An explicit
                    // toggle re-attaches the pane even when it was detached.
                    self.lyrics_mode = self.lyrics_mode.next();
                    if self.lyrics_mode != crate::app::LyricsMode::Off {
                        self.lyrics_detached = false;
                    }
                    return;
                }
                // Tracks without lyrics: an explicit request — show the
                // notice once for this request, whether the result is
                // cached or arrives later.
                self.lyrics_request_id = Some(id.clone());
                if self.lyrics_cache.contains_key(&id) {
                    // Result already known (no lyrics) — nothing in flight;
                    // show the notice right away.
                    self.lyrics_request_id = None;
                    self.show_lyrics_unavailable();
                    return;
                }
                if self.lyrics_rx.is_none() {
                    self.lyrics_rx = Some(crate::lyrics::spawn_load(current.item.clone(), self.db_path.clone(), self.ytm_auth.clone()));
                }
                // If a fetch is already in flight, its reply will show the notice.
            }
            Action::ToggleLock => {
                self.locked = !self.locked;
                self.last_input = std::time::Instant::now();
                self.status = if self.locked { "locked".to_string() } else { "unlocked".to_string() };
            }
            Action::ToggleSidebar | Action::ToggleLibrary | Action::ToggleNowPlaying => {
                self.toggle_collapsed(a);
            }
            Action::AddToQueue => {
                let ids = self.marks_or_cursor_batch().unwrap_or_default();
                if ids.is_empty() {
                    self.status = "select a song first".to_string();
                    self.needs_draw = true;
                    return;
                }
                let items: Vec<MediaItem> = ids.iter().filter_map(|id| self.menu_item(id)).collect();
                if items.is_empty() {
                    self.status = "select a song first".to_string();
                    self.needs_draw = true;
                    return;
                }
                let (first, rest) = (items[0].clone(), items[1..].to_vec());
                self.add_to_queue_item(&first);
                for it in &rest {
                    if !self.queue_contains(it) {
                        if let Some(q) = self.queue.as_mut() { q.append(it.clone()); }
                    }
                }
                if !rest.is_empty() {
                    self.rebuild_view();
                    self.queue_sync_window_if_current_apple();
                    self.maybe_save_session_throttled("queue-change");
                    self.status = format!("added {} songs to queue", items.len());
                }
            }
            Action::PlayNext => {
                let Some(row) = self.view.get(self.selected).cloned() else { return };
                let Some(item) = self.row_item(&row) else { return };
                self.play_next_item(&item);
            }
            Action::QueueRemove => {
                if self.nav.section == Section::Playlists { self.playlist_remove(); } else { self.queue_remove(); }
            }
            Action::ClearQueue => { self.open_confirm_clear_queue(); }
            Action::QueueMoveUp => { self.queue_move(-1); }
            Action::QueueMoveDown => { self.queue_move(1); }
            Action::SaveQueue => {
                if self.nav.section != crate::nav::Section::Queue {
                    self.status = "queue view only".to_string();
                } else {
                    self.open_prompt_save_queue();
                }
            }
            Action::SetAppleToken => { self.open_prompt_set_apple_token(); }
            // Theme: keep the palette open and switch it to the theme picker.
            Action::Theme => {
                self.palette_merge_first = None;
                self.overlay = Overlay::Palette { query: "theme".to_string(), selected: 0 };
            }
            Action::VolumeUp => self.adjust_volume(5),
            Action::VolumeDown => self.adjust_volume(-5),
            Action::ToggleMute => self.toggle_mute(),
            Action::Search => {
                if !self.search_mode {
                    self.pre_search = Some((self.selected, self.list_start));
                }
                self.search_mode = !self.search_mode;
            }
            Action::Index => {
                self.queue_delete_meta(crate::picker_cache::cache_key());
                if let Some((dirs, exclude, apple, cache)) = self.index_config.clone() {
                    self.start_index(dirs, exclude, apple, cache, false);
                } else {
                    self.status = "no index configuration".to_string();
                }
            }
            Action::ForceIndex => {
                if let Some((dirs, exclude, apple, cache)) = self.index_config.clone() {
                    self.start_index(dirs, exclude, apple, cache, true);
                } else {
                    self.status = "no index configuration".to_string();
                }
            }
            Action::Refresh => {
                self.status = "refreshing library".to_string();
                self.refresh_list();
            }
            Action::Help => {
                let flat = overlay::help_flat(self);
                let first = flat.iter().position(|i| matches!(i, overlay::FlatItem::Setting(_) | overlay::FlatItem::Help { .. })).unwrap_or(0);
                self.overlay = Overlay::Help { scroll: 0, cursor: first };
            }
            Action::Palette => { self.palette_merge_first = None; self.overlay = Overlay::Palette { query: String::new(), selected: 0 }; }
            Action::ContextMenu => self.open_context_menu(),
            Action::ToggleFavorite => self.toggle_favorite(),
            Action::Mark => {}
            Action::RangeMarkUp => self.range_mark_step(-1),
            Action::RangeMarkDown => self.range_mark_step(1),
            Action::CopyTracks => self.copy_batch(),
            Action::ClearMarks => {
                self.selection = None;
                if self.marks.is_empty() {
                    self.status = "no selection".to_string();
                } else {
                    self.marks.clear();
                    self.status = "cleared selection".to_string();
                }
                self.needs_draw = true;
            }
            Action::AddToPlaylist => self.open_batch_picker(self.marks_or_cursor_batch()),
            Action::PasteCopy => {
                if self.copied.is_empty() {
                    self.status = "nothing copied".to_string();
                    self.needs_draw = true;
                    return;
                }
                let batch = self.copied.clone();
                self.open_batch_picker(Some(batch));
            }
            Action::JumpToLetter => {
                // The letter is a separate key press (modifier+letter); the
                // palette has no letter to pass. Show the effective modifier.
                if let Some(jm) = self.jump_modifier {
                    self.status = format!("press {}+letter to jump", jm.describe());
                } else {
                    self.status = "jump is disabled".to_string();
                }
                self.needs_draw = true;
            }
        }
    }

    /// Volume up/down ±5, clamp 0–100. Sends SetVolume to the driver,
    /// persists to meta.
    pub fn adjust_volume(&mut self, delta: i32) {
        let cur = self.volume as i32;
        self.volume = (cur + delta).clamp(0, 100) as u8;
        self.queue_writer(crate::app::index::WriterCmd::SetMeta("volume".to_string(), self.volume.to_string()));
        let _ = self.players.tx.send(crate::player::Command::SetVolume(self.volume));
        self.show_volume_overlay();
        self.needs_draw = true;
    }

    pub fn toggle_mute(&mut self) {
        self.muted = !self.muted;
        let _ = self.players.tx.send(crate::player::Command::SetMute(self.muted));
        if !self.muted {
            // The unmute is followed by a volume restore to the current
            // volume (the driver's mute is volume-based for Apple Music).
            let _ = self.players.tx.send(crate::player::Command::SetVolume(self.volume));
        }
        self.show_volume_overlay();
        self.needs_draw = true;
    }

    /// Send SetVolume (+ SetMute if muted) after a load is confirmed.
    pub(super) fn apply_volume_on_load(&self) {
        let _ = self.players.tx.send(crate::player::Command::SetVolume(self.volume));
        if self.muted {
            let _ = self.players.tx.send(crate::player::Command::SetMute(true));
        }
    }

    /// Keep the selection inside the viewport: scroll the viewport at most
    /// far enough to show the selected row (never pins it to the centre or
    /// the bottom edge). No-op when the list is empty.
    pub(super) fn ensure_selection_visible(&mut self) {
        let len = self.view.len();
        if len == 0 { self.list_start = 0; return; }
        if self.list_height == 0 { self.list_start = self.list_start.min(len.saturating_sub(1)); return; }
        let h = self.list_height;
        let max_start = len.saturating_sub(h);
        let mut start = self.list_start.min(max_start);
        if self.selected < start {
            start = self.selected;
        } else if self.selected >= start + h {
            start = self.selected + 1 - h;
        }
        self.list_start = start;
    }

    /// Mouse wheel over the list: move the viewport (not the cursor). The
    /// selection is clamped into the rendered rows (never a header) when it
    /// falls outside the viewport.
    pub(super) fn wheel_scroll(&mut self, delta: isize) {
        if self.view.is_empty() { return; }
        let h = self.list_height.max(1);
        let max_start = self.view.len().saturating_sub(h);
        let mut start = self.list_start as isize + delta;
        start = start.clamp(0, max_start as isize);
        self.list_start = start as usize;
        let end = (self.list_start + h).min(self.view.len());
        if self.selected < self.list_start {
            for pos in self.list_start..end {
                if crate::nav::row_selectable(&self.view[pos], &self.nav) { self.selected = pos; break; }
            }
        } else if self.selected >= end {
            for pos in (self.list_start..end).rev() {
                if crate::nav::row_selectable(&self.view[pos], &self.nav) { self.selected = pos; break; }
            }
        }
        // A clamp that moved the cursor re-applies the selection span; pure
        // viewport scrolls are idempotent and never add marks.
        self.refresh_selection_span();
    }

    /// Move the selection by `delta` rows, skipping headers.
    /// Restore the cursor position captured when the search box was opened,
    /// so closing the box does not snap the cursor to the top of the list.
    fn restore_pre_search_position(&mut self) {
        let Some((sel, start)) = self.pre_search.take() else { return };
        self.selected = sel.min(self.view.len().saturating_sub(1));
        self.list_start = start.min(self.view.len().saturating_sub(1));
        self.ensure_selection_visible();
    }

    /// Scroll the full-lyrics pane (j/k). Marks the user as having taken
    /// over the view so it no longer auto-centers on the current line.
    pub(super) fn lyrics_scroll_by(&mut self, delta: i32) {
        self.lyrics_manual_scroll = true;
        if delta < 0 {
            self.lyrics_scroll = self.lyrics_scroll.saturating_sub((-delta) as u16);
        } else {
            self.lyrics_scroll = self.lyrics_scroll.saturating_add(delta as u16).min(self.lyrics_scroll_max);
        }
        self.needs_draw = true;
    }

    pub(super) fn move_selection(&mut self, delta: i32) {
        let len = self.view.len();
        if len == 0 { return; }
        let mut pos = self.selected as i32;
        for _ in 0..len {
            pos += delta;
            if pos < 0 || pos >= len as i32 { return; }
            let row = &self.view[pos as usize];
            if crate::nav::row_selectable(row, &self.nav) {
                self.selected = pos as usize;
                self.ensure_selection_visible();
                return;
            }
        }
    }

    /// Start selection mode: mark the cursor track, anchor there, and show
    /// selection mode. Time-based; no key-release events involved.
    pub fn start_selection(&mut self) {
        let Some(row) = self.view.get(self.selected) else { return };
        if row.kind != RowKind::Song { return; }
        let Some(it) = self.row_item(row) else { return };
        let id = it.id.clone();
        let fresh = !self.marks.contains(&id);
        if fresh {
            self.marks.push(id.clone());
        }
        self.selection = Some(crate::app::SelectionSession {
            anchor: id.clone(),
            owned: if fresh { vec![id] } else { Vec::new() },
        });
        self.status = format!("selecting — {} selected", self.marks.len());
        self.needs_draw = true;
    }

    /// Re-pressing the mark key on an already-marked track toggles it off.
    /// Returns true when the marks were toggled (selection unchanged).
    fn toggle_cursor_selection(&mut self) -> bool {
        let Some(row) = self.view.get(self.selected) else { return false };
        if row.kind != RowKind::Song { return false }
        let Some(it) = self.row_item(row) else { return false };
        let id = it.id.clone();
        if !self.marks.contains(&id) { return false }
        self.marks.retain(|m| m != &id);
        self.status = format!("{} selected", self.marks.len());
        self.needs_draw = true;
        true
    }

    /// Exit selection mode and keep the selected tracks.
    pub fn exit_selection(&mut self) {
        if self.selection.is_none() { return; }
        self.selection = None;
        self.needs_draw = true;
    }

    /// Finish selection mode with the short confirmation status.
    pub fn finish_selection(&mut self) {
        self.exit_selection();
        let n = self.marks.len();
        self.status = format!("{n} selected");
        self.needs_draw = true;
    }

    /// Re-resolve the anchor by track id and apply the current span.
    /// Safe no-op when selection mode is off. Called after cursor moves,
    /// wheel scrolls, and view rebuilds.
    pub(super) fn refresh_selection_span(&mut self) {
        if self.selection.is_none() { return; }
        self.reanchor_selection();
    }

    /// Re-resolve the selection anchor by track id (never by row, so sorts /
    /// filters / section changes cannot silently retarget it). If the
    /// anchor track vanishes (filtered out), selection mode ends, keeping
    /// the marks. Otherwise re-apply the span to the current cursor.
    pub fn reanchor_selection(&mut self) {
        let Some(sess) = self.selection.clone() else { return };
        let anchor = sess.anchor.clone();
        let anchor_pos = self.view.iter().position(|r| {
            r.kind == RowKind::Song && self.row_item_id(r).map(|id| id == anchor.as_str()).unwrap_or(false)
        });
        match anchor_pos {
            Some(pos) => self.apply_span_from(pos),
            None => {
                self.selection = None;
                self.needs_draw = true;
            }
        }
    }

    /// Apply the span between the anchor row and the current cursor row:
    /// songs in the inclusive span are marked (without disturbing independent
    /// marks outside it); owned rows that left the span are removed. Reversal
    /// shrinks the span only to what just left it.
    pub(super) fn apply_span_from(&mut self, anchor_pos: usize) {
        let Some(mut sess) = self.selection.clone() else { return };
        let lo = anchor_pos.min(self.selected);
        let hi = anchor_pos.max(self.selected);
        let mut span: Vec<String> = Vec::new();
        for pos in lo..=hi {
            let Some(row) = self.view.get(pos) else { continue };
            if row.kind != RowKind::Song { continue; }
            if let Some(id) = self.row_item_id(row) { span.push(id.to_string()); }
        }
        // Remove the session's own tracks that left the span; independent
        // marks outside the span are untouched.
        let owned_gone: Vec<String> = sess.owned.iter().filter(|id| !span.contains(id)).cloned().collect();
        for id in &owned_gone {
            self.marks.retain(|m| m != id);
        }
        sess.owned.retain(|m| span.contains(m));
        // Add tracks newly entered by the span.
        for id in &span {
            if !self.marks.contains(id) {
                self.marks.push(id.clone());
                sess.owned.push(id.clone());
            }
        }
        self.selection = Some(sess);
        self.needs_draw = true;
    }

    /// The batch for `p`: selected tracks, or the cursor track when unselected.
    pub(super) fn marks_or_cursor_batch(&self) -> Option<Vec<String>> {
        if !self.marks.is_empty() { return Some(self.marks.clone()); }
        self.cursor_track_batch()
    }

    /// The track under the cursor (song rows only).
    pub(super) fn cursor_track_batch(&self) -> Option<Vec<String>> {
        let row = self.view.get(self.selected)?;
        if row.kind != RowKind::Song { return None; }
        let it = self.row_item(row)?;
        Some(vec![it.id])
    }

    /// Yank the current batch into the copy buffer (non-cutting, no source
    /// or queue change). Nothing to copy when the cursor has no song and no
    /// selected tracks.
    fn copy_batch(&mut self) {
        match self.marks_or_cursor_batch() {
            Some(batch) if !batch.is_empty() => {
                let n = batch.len();
                self.copied = batch;
                self.status = format!("copied {n} track{}", if n == 1 { "" } else { "s" });
            }
            _ => { self.status = "select a song first".to_string(); }
        }
        self.needs_draw = true;
    }

    /// Fallback stepwise range marking: mark the current song, then move.
    fn range_mark_step(&mut self, delta: i32) {
        if let Some(row) = self.view.get(self.selected) {
            if row.kind == RowKind::Song {
                if let Some(it) = self.row_item(row) {
                    if !self.marks.contains(&it.id) { self.marks.push(it.id.clone()); }
                }
            }
        }
        self.move_selection(delta);
        self.needs_draw = true;
    }

    /// Open the destination picker (AddToPlaylist overlay) for a batch.
    /// `Some(batch)` captures the batch and must be used as-is through confirmation.
    fn open_batch_picker(&mut self, batch: Option<Vec<String>>) {
        let Some(batch) = batch else {
            self.status = "select a song first".to_string();
            self.needs_draw = true;
            return;
        };
        if batch.is_empty() {
            self.status = "select a song first".to_string();
            self.needs_draw = true;
            return;
        }
        self.armed_delete = None;
        self.overlay = Overlay::Menu {
            item_id: String::new(),
            level: crate::overlay::MenuLevel::AddToPlaylist,
            selected: 0,
            parent_selected: 0,
            batch: Some(batch),
        };
        self.needs_draw = true;
    }


    /// Move by a page (list height).
    pub(super) fn move_selection_pages(&mut self, pages: i32) {
        let page = self.list_height.max(1) as i32;
        self.move_selection(pages * page);
    }

    /// Jump to the first (`top == true`) or last non-header row.
    pub(super) fn move_selection_extreme(&mut self, top: bool) {
        if self.view.is_empty() { return; }
        let mut pos = if top { 0usize } else { self.view.len() - 1 };
        while (top && pos < self.view.len()) || (!top && pos < self.view.len()) {
            let row = &self.view[pos];
            if crate::nav::row_selectable(row, &self.nav) {
                self.selected = pos;
                self.ensure_selection_visible();
                return;
            }
            if top { pos += 1; } else { if pos == 0 { return; } pos -= 1; }
        }
    }


    /// Search inside the artists/albums/playlists list (not drilled): the
    /// result rows are groups, the best match is row 0, Enter opens it.
    fn search_scoped(&self) -> bool {
        self.nav.drill.is_none()
            && matches!(self.nav.section, Section::Artists | Section::Albums | Section::Playlists | Section::Queue)
    }

    /// Library and now playing can't both be collapsed.
    pub(super) fn toggle_collapsed(&mut self, a: Action) {
        let mut c = self.collapsed;
        match a {
            Action::ToggleSidebar => c.sidebar = !c.sidebar,
            Action::ToggleLibrary => c.library = !c.library,
            Action::ToggleNowPlaying => c.now_playing = !c.now_playing,
            _ => return,
        }
        // Hiding both library and now playing is impossible; the toggle
        // switches instead — hiding the library shows Now Playing, and
        // hiding Now Playing shows the library.
        if c.library && c.now_playing {
            if matches!(a, Action::ToggleLibrary) { c.now_playing = false; } else { c.library = false; }
        }
        self.collapsed = c;
        self.queue_writer(crate::app::index::WriterCmd::SetMeta("collapsed".to_string(), c.to_meta()));
    }

    /// Keys for the track info overlay (M3c): scroll, close.
    fn handle_track_info_key(&mut self, key: crossterm::event::KeyEvent) {
        let ti_total = overlay::track_info_lines(self).len();
        let max_scroll = ti_total.saturating_sub(self.info_page.max(1));
        let Overlay::TrackInfo { scroll } = &self.overlay else { return };
        let mut scroll = *scroll;
        let prev = scroll;
        let combo = crate::action::combo_from_event(key.code, key.modifiers);
        let action = self.keymap.get(&combo).copied();
        match action {
            Some(Action::MoveDown) => scroll = (scroll + 1).min(max_scroll),
            Some(Action::MoveUp) => scroll = scroll.saturating_sub(1),
            Some(Action::PageDown) => scroll = (scroll + 8).min(max_scroll),
            Some(Action::PageUp) => scroll = scroll.saturating_sub(8),
            Some(Action::Left) => {
                self.overlay = Overlay::None;
                self.track_info = None;
                self.track_info_rx = None;
                return;
            }
            _ => {
                if key.code == crossterm::event::KeyCode::Esc {
                    self.overlay = Overlay::None;
                    self.track_info = None;
                    self.track_info_rx = None;
                    return;
                }
            }
        }
        if scroll != prev {
            self.overlay = Overlay::TrackInfo { scroll };
            self.needs_draw = true;
        }
    }

    /// Live-preview a theme from the palette. Saves the original theme only
    /// on the first preview; Esc/restore reverts it.
    fn preview_theme(&mut self, name: &str) {
        if self.palette_preview_orig.is_none() {
            self.palette_preview_orig = Some((self.theme.clone(), self.theme_name.clone()));
        }
        let found = crate::config::theme_by_name(name);
        let mut theme = found.unwrap_or_default();
        crate::config::apply_overrides(&mut theme, &self.theme_overrides);
        self.theme = theme;
        self.theme_name = name.to_string();
    }

    /// Revert an active palette theme preview to the original theme.
    fn restore_theme_preview(&mut self) {
        if let Some((theme, name)) = self.palette_preview_orig.take() {
            self.theme = theme;
            self.theme_name = name;
        }
    }

    /// Apply a theme (preset or user file) from the palette: clear preview
    /// bookkeeping, re-apply config overrides, persist the name, update the
    /// status line.
    fn apply_theme_choice(&mut self, name: &str) {
        self.palette_preview_orig = None;
        let found = crate::config::theme_by_name(name);
        let resolved = if found.is_some() { name.to_string() } else { "default".to_string() };
        let mut theme = found.unwrap_or_default();
        crate::config::apply_overrides(&mut theme, &self.theme_overrides);
        self.queue_writer(crate::app::index::WriterCmd::SetMeta("theme".to_string(), resolved.clone()));
        self.theme = theme;
        self.theme_name = resolved;
        self.status = format!("theme: {}", self.theme_name);
    }

}

/// First row that carries a real item (skips section headers); 0 when the
/// view has no selectable row.
fn first_selectable(view: &[crate::nav::ViewRow], nav: &crate::nav::Nav) -> usize {
    view.iter().position(|r| crate::nav::row_selectable(r, nav)).unwrap_or(0)
}
