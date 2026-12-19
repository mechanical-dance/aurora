//! Drawing: top bar, sidebar, list, right column, gauge, hints.
use super::*;
use unicode_segmentation::UnicodeSegmentation;

/// Bar cell for fractional fill `filled_f` cells across `bar_w` cells: a solid
/// block in the gradient color for filled cells; the exact boundary cell is a
/// block dimmed by the unfilled remainder (no glyph hard-edge, no black block);
/// empty cells stay dotted.
fn bar_cell(i: usize, bar_w: usize, filled_f: f64) -> (char, Color) {
    let base = crate::theme::aurora_gradient(i as f32 / bar_w.max(1) as f32);
    if (i as f64) < filled_f {
        let frac = (filled_f - i as f64).clamp(0.0, 1.0);
        let dim = (1.0 - frac).clamp(0.0, 0.85);
        let fg = match base {
            Color::Rgb(r, g, b) => crate::theme::mix((r, g, b), (0x1a, 0x1a, 0x1e), dim as f32),
            _ => base,
        };
        ('█', fg)
    } else {
        ('░', base)
    }
}

impl App {
    /// btop-style pane title: a superscript digit (¹ ² ³) in the key style for the
    /// pane's toggle key, then the word (bold when the pane is focused), then
    /// `rest` dimmer.
    pub(super) fn hot_title(&self, num: Option<char>, word: &str, rest: &str, focused: bool) -> Line<'static> {
        let mut head = Style::default().fg(crate::theme::color(self.theme.section_header));
        if focused { head = head.add_modifier(Modifier::BOLD); }
        let key = Style::default().fg(crate::theme::color(self.theme.accent)).add_modifier(Modifier::BOLD);
        let mut spans = vec![Span::styled(" ", head)];
        if let Some(n) = num {
            let superscript = match n {
                '1' => "¹",
                '2' => "²",
                '3' => "³",
                _ => "?",
            };
            spans.push(Span::styled(format!("{superscript} "), key));
        }
        spans.push(Span::styled(word.to_string(), head));
        if !rest.is_empty() {
            spans.push(Span::styled(rest.to_string(), Style::default().fg(crate::theme::color(self.theme.label_dim))));
        }
        spans.push(Span::styled(" ", head));
        Line::from(spans)
    }

    /// Whether the open overlay hides the cover/visualizer (modals only).
    /// The context menu is a non-modal list-pane overlay, so the cover stays
    /// visible; the visualizer keeps its own rule for the same reason.
    pub(super) fn overlay_hides_art(&self) -> bool {
        matches!(self.overlay,
            crate::overlay::Overlay::Help { .. }
            | crate::overlay::Overlay::Palette { .. }
            | crate::overlay::Overlay::Quit
            | crate::overlay::Overlay::ClearQueueConfirm
            | crate::overlay::Overlay::TrackInfo { .. }
            | crate::overlay::Overlay::AuthGate { .. }
            | crate::overlay::Overlay::AccessibilityPrompt)
    }

    /// Which non-hints pane has focus. Aurora keeps all selection in the list
    /// column, so it is the focused section; the lyrics pane is the list
    /// column too.
    pub(super) fn focused_pane(&self) -> Pane {
        Pane::List
    }

    /// Border/title styles for a non-hints pane: accent + bold when focused,
    /// dim border + regular title otherwise.
    pub(super) fn pane_chrome(&self, pane: Pane) -> (Style, bool) {
        if pane == self.focused_pane() {
            (Style::default().fg(crate::theme::color(self.theme.accent)), true)
        } else {
            (Style::default().fg(crate::theme::color(self.theme.border)), false)
        }
    }

    pub fn draw(&mut self, f: &mut Frame, _size_note: &str) {
        let area = f.area();
        if area.width == 0 || area.height == 0 { return; }

        // Solid background: painted first so the whole UI sits on it.
        // Surface widgets (top bar, sidebar, search) paint the same value;
        // the kitty art/aurora panes also repaint the theme background under
        // the image/aurora (the image shows through).
        if let Some(bg) = self.theme.background {
            f.render_widget(
                ratatui::widgets::Block::default()
                    .style(ratatui::style::Style::default().bg(crate::theme::bg(Some(bg)))),
                area,
            );
        }

        self.frame_h = area.height;
        self.frame_counts.borrow_mut().clear();
        *self.frame_cache.borrow_mut() = crate::app::FrameCounts::default();

        self.ensure_marquee();

        let compact = area.width < 64 || area.height < 14;

        // Compact mode must not reset the section, cursor or drill the
        // user left behind: we only remember the mode.
        self.compact_mode_active = compact;

        if compact {
            // Narrow and tall (>= 14 rows, below 64 cols) with a current
            // track: Now Playing above the list — cover, three info lines
            // and playback progress. The cover is capped near 40% of the
            // terminal height and is the first thing dropped when tight.
            if area.width < 64 && area.height >= 14 && self.current.is_some()
                && !self.collapsed.now_playing
            {
                self.draw_narrow_compact(f, area);
                return;
            }
            // Short pane (below 14 rows): top bar, one-row status line,
            // list, hints. No cover, no mini-lyrics.
            if area.height < 14 {
                self.draw_short_compact(f, area);
                return;
            }
            // Narrow/short pane: top bar, tab strip, single column list, hints.
            // No art, no gauge. The footer always lands at the last row.
            let mini_h = if self.mini_rows(area.height) > 0 { 1 } else { 0 };
            let tabs_h: u16 = if self.collapsed.sidebar { 0 } else { 1 };
            let top_h: u16 = 1;
            let hints_h: u16 = 1;
            let free = area.height.saturating_sub(top_h + tabs_h + mini_h + hints_h);
            let lyrics_full = self.lyrics_view() == crate::app::LyricsMode::Full;
            let show_list = lyrics_full || !self.collapsed.library;
            let list_h = if show_list && free >= 3 { free } else { 0 };
            let layout = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(top_h),
                    Constraint::Length(tabs_h),
                    Constraint::Length(list_h),
                    Constraint::Length(mini_h),
                    Constraint::Length(hints_h),
                ])
                .split(area);
            self.draw_top(f, layout[0]);
            if tabs_h > 0 {
                self.draw_tab_strip(f, layout[1]);
            } else {
                self.panes.sidebar = Rect::default();
            }
            if list_h > 0 {
                if lyrics_full {
                    self.draw_lyrics_full(f, layout[2]);
                } else {
                    self.draw_list(f, layout[2]);
                }
                self.panes.list = layout[2];
            } else {
                self.panes.list = Rect::default();
            }
            if mini_h > 0 {
                self.draw_mini_lyrics(f, layout[3]);
            }
            if matches!(self.overlay, Overlay::Prompt { .. }) {
                overlay::draw_prompt(f, layout[4], self);
            } else {
                self.draw_hints(f, layout[4]);
            }
            self.panes.hints = layout[4];
            self.panes.sidebar = if tabs_h > 0 { layout[1] } else { Rect::default() };
            self.panes.right = Rect::default();
            self.kitty_want = None;
            self.aurora_want = None;
            match self.overlay {
                Overlay::None => {}
                Overlay::Help { .. } => { let p = overlay::draw_help(f, area, self); self.help_page = p; }
                Overlay::Palette { .. } => overlay::draw_palette(f, area, self),
                Overlay::CatalogSearch { .. } => overlay::draw_catalog_search(f, area, self),
                Overlay::HitMenu { .. } => overlay::draw_hit_menu(f, area, self),
                Overlay::Quit => overlay::draw_quit(f, area, self),
                Overlay::ClearQueueConfirm => overlay::draw_clear_queue_confirm(f, area, self),
                Overlay::AuthGate { .. } => overlay::draw_auth_gate(f, area, self),
                Overlay::AccessibilityPrompt => overlay::draw_accessibility_prompt(f, area, self),
                Overlay::Prompt { .. } => {}
                Overlay::Menu { .. } => overlay::draw_menu(f, area, self),
                Overlay::TrackInfo { .. } => { let p = overlay::draw_track_info(f, area, self); self.info_page = p; }
            }
            self.draw_fade_overlay(f, area);
            return;
        }

        // Explicit fixed heights so the bottom row is never cut off.
        let top_h: u16 = 1;
        let gauge_h: u16 = 3 + self.mini_rows(area.height);      // bordered gauge + mini lyrics rows
        let hints_h: u16 = 1;
        let fixed = top_h + gauge_h + hints_h;
        let main_h = area.height.saturating_sub(fixed).max(1);

        let layout = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(top_h),
                Constraint::Length(main_h),
                Constraint::Length(gauge_h),
                Constraint::Length(hints_h),
            ])
            .split(area);

        self.draw_top(f, layout[0]);
        self.draw_main(f, layout[1]);
        self.draw_bottom_gauge(f, layout[2]);
        if matches!(self.overlay, Overlay::Prompt { .. }) {
            overlay::draw_prompt(f, layout[3], self);
        } else {
            self.draw_hints(f, layout[3]);
        }

        self.panes.hints = layout[3];

        // Overlay above everything (help/palette/prompt/quit).
        match self.overlay {
            Overlay::None => {}
            Overlay::Help { .. } => { let p = overlay::draw_help(f, area, self); self.help_page = p; }
            Overlay::Palette { .. } => overlay::draw_palette(f, area, self),
            Overlay::CatalogSearch { .. } => overlay::draw_catalog_search(f, area, self),
            Overlay::HitMenu { .. } => overlay::draw_hit_menu(f, area, self),
            Overlay::Quit => overlay::draw_quit(f, area, self),
            Overlay::ClearQueueConfirm => overlay::draw_clear_queue_confirm(f, area, self),
            Overlay::AuthGate { .. } => overlay::draw_auth_gate(f, area, self),
                Overlay::AccessibilityPrompt => overlay::draw_accessibility_prompt(f, area, self),
            Overlay::Prompt { .. } => {}
            Overlay::Menu { .. } => overlay::draw_menu(f, area, self),
            Overlay::TrackInfo { .. } => { let p = overlay::draw_track_info(f, area, self); self.info_page = p; }
        }
        self.draw_fade_overlay(f, area);
    }

    /// Draw the transient volume/mute/token fading overlay, last in the
    /// frame and over everything. Bright for the first stretch of the
    /// window, then fades through 4 progressively dimmer steps.
    pub(super) fn draw_fade_overlay(&mut self, f: &mut Frame, area: Rect) {
        const STEP_SECS: f32 = 0.1;
        const SCALES: [f32; 4] = [1.0, 0.66, 0.4, 0.2];
        if !self.fade_overlay_active() {
            self.fade_overlay_rect = None;
            return;
        }
        self.needs_draw = true;
        let secs = self.fade_overlay.as_ref().unwrap().secs;
        let fade_secs = if secs >= 2.0 { 1.0 } else { 0.3 };
        let bright_end = (secs - fade_secs).max(0.5);
        let elapsed = self.fade_overlay.as_ref().unwrap().started.elapsed().as_secs_f32();
        let step = if elapsed < bright_end { 0 } else { ((elapsed - bright_end) / STEP_SECS) as usize + 1 };
        let step = step.min(SCALES.len() - 1);
        let text = self.fade_overlay.as_ref().unwrap().text.clone();
        let scale = |c: (u8, u8, u8)| (
            (c.0 as f32 * SCALES[step]) as u8,
            (c.1 as f32 * SCALES[step]) as u8,
            (c.2 as f32 * SCALES[step]) as u8,
        );
        let w = (unicode_width::UnicodeWidthStr::width(text.as_str()) as u16) + 4;
        let fullscreen_np = self.collapsed.library && !self.collapsed.now_playing;
        // In fullscreen Now Playing the box is anchored in the details/info
        // area below the art so the album art stays visible for the whole
        // fade instead of disappearing behind the box.
        let box_area = if fullscreen_np {
            let y = area.y + area.height.saturating_sub(4);
            Rect::new(area.x + area.width.saturating_sub(w) / 2, y, w, 3)
        } else {
            Rect::new(
                area.x + area.width.saturating_sub(w) / 2,
                area.y + area.height.saturating_sub(3) / 2,
                w,
                3,
            )
        };
        self.fade_overlay_rect = Some(box_area);
        crate::overlay::clear_themed(f, box_area, &self.theme);
        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(crate::theme::color(scale(self.theme.overlay_border))));
        f.render_widget(block, box_area);
        let inner = Rect::new(box_area.x + 1, box_area.y + 1, box_area.width.saturating_sub(2), 1);
        let para = Paragraph::new(text)
            .alignment(ratatui::layout::Alignment::Center)
            .style(Style::default().fg(crate::theme::color(scale(self.theme.accent))).add_modifier(Modifier::BOLD));
        f.render_widget(para, inner);
    }

    /// Thousands-separated number, e.g. 8100 -> "8,100".
    fn grouped(n: usize) -> String {
        let s = n.to_string();
        let mut out = String::new();
        for (i, ch) in s.chars().enumerate() {
            if i > 0 && (s.len() - i).is_multiple_of(3) { out.push(','); }
            out.push(ch);
        }
        out
    }

    /// The consolidated top-bar progress line for the current index run,
    /// e.g. "indexing songs · 3,000/8,100 · local". Returns None when no
    /// index is running. The number part is live; the source field cycles
    /// every 3 seconds through the still-indexing sources.
    pub(super) fn index_top_line(&mut self) -> Option<String> {
        self.index_rx.as_ref()?;
        let now = std::time::Instant::now();
        match self.index_cycle_at {
            Some(t) if now.duration_since(t) >= std::time::Duration::from_secs(3) => {
                self.index_cycle_at = Some(now);
                if !self.index_active.is_empty() {
                    self.index_cycle_index = (self.index_cycle_index + 1) % self.index_active.len();
                }
            }
            Some(_) => {}
            None => self.index_cycle_at = Some(now),
        }
        let total: usize = self.index_progress.values().map(|(_, t)| *t).sum();
        let done: usize = self.index_progress.values().map(|(d, _)| *d).sum();
        let source_label = if self.index_active.is_empty() {
            "indexing".to_string()
        } else {
            let idx = self.index_cycle_index % self.index_active.len();
            self.index_active[idx].label().to_string()
        };
        if total == 0 {
            return Some(format!("indexing · {}", source_label));
        }
        Some(format!("indexing songs · {}/{} · {}", Self::grouped(done), Self::grouped(total), source_label))
    }

    pub(super) fn draw_top(&mut self, f: &mut Frame, area: Rect) {
        let (status, status_style) = match self.current.as_ref() {
            Some(c) if c.paused => (" ❚❚ paused",
                Style::default().fg(crate::theme::color(self.theme.accent)).add_modifier(Modifier::BOLD)),
            Some(_) => (" ▶ playing",
                Style::default().fg(crate::theme::color(self.theme.playing)).add_modifier(Modifier::BOLD)),
            None => (" idle", Style::default().fg(crate::theme::color(self.theme.dim))),
        };
        let vol_bit = if self.muted { "muted".to_string() } else { format!("vol {}", self.volume) };
        let track_count = self.items.len();
        let artist_count = self.cached_artist_count;
        let album_count = self.cached_album_count;
        let art_count = self.cached_art_count;
        let status_seg = if self.locked { format!("{} locked", status) } else { status.to_string() };
        // Secondary metadata, left to right, priorities (higher = kept longer).
        // The left label is fixed and the status is right-anchored; this group
        // is what gets dropped first when the bar gets narrow.
        let marks_seg = if self.selection.is_some() {
            format!("selecting · {} selected", self.marks.len())
        } else if self.marks.is_empty() {
            String::new()
        } else {
            format!("selected {}", self.marks.len())
        };
        let indexing_line = self.index_top_line();
        let counts_seg = indexing_line.unwrap_or_else(|| {
            format!("{} tracks, {} artists, {} albums, {} art", compact(track_count), compact(artist_count), compact(album_count), compact(art_count))
        });
        // One-shot library-add notice ("<title> added to <library> library")
        // — shown over the bar for a few seconds.
        let notice_seg = self.library_add_notice.clone().unwrap_or_default();
        // Persistent catalog context: while the artist-explore catalog view is
        // open, the bar shows which artist you are browsing so the list is
        // never ambiguous. Higher priority than the notice.
        let catalog_seg = self.catalog_artist.as_ref().map(|v| {
            format!("◂ catalog: {}", truncate_to_width(&v.artist, 28))
        }).unwrap_or_default();
        let secondary: Vec<(String, u8, ratatui::style::Style)> = vec![
            (catalog_seg, 5, Style::default().fg(crate::theme::color(self.theme.accent)).add_modifier(Modifier::BOLD)),
            (notice_seg, 4, Style::default().fg(crate::theme::color(self.theme.accent)).add_modifier(Modifier::BOLD)),
            (marks_seg, 1, Style::default().fg(crate::theme::color(self.theme.accent))),
            (counts_seg, 3, Style::default().fg(crate::theme::color(self.theme.label_dim))),
            (vol_bit, 2, Style::default().fg(crate::theme::color(self.theme.label_dim))),
        ];
        let left_label = "aurora";
        let left_w = unicode_width::UnicodeWidthStr::width(left_label) as u16;
        let status_w = unicode_width::UnicodeWidthStr::width(status_seg.as_str()) as u16;
        const GAP: u16 = 3;
        // Space between the left label and the status; the secondary group
        // lives in the middle of it, centered.
        let free = area.width.saturating_sub(left_w).saturating_sub(status_w);
        // Room for the group minus a minimum gap on each side.
        let mid_budget = free.saturating_sub(2 * GAP) as usize;
        let mut segs: Vec<(usize, u8)> = Vec::new();
        for (text, prio, _) in &secondary {
            if text.is_empty() { continue; }
            segs.push((unicode_width::UnicodeWidthStr::width(text.as_str()), *prio));
        }
        let keep = fit_segments(&segs, 3, mid_budget);
        let mut kept: Vec<(String, ratatui::style::Style)> = Vec::new();
        let mut j = 0;
        for (text, _prio, style) in &secondary {
            if text.is_empty() { continue; }
            if keep[j] {
                kept.push((text.clone(), *style));
            }
            j += 1;
        }
        let mid_w: u16 = kept.iter().map(|(t, _)| unicode_width::UnicodeWidthStr::width(t.as_str()) as u16).sum::<u16>()
            + (kept.len().saturating_sub(1) * 3) as u16;
        // Never let the secondary group push the status past the right edge:
        // drop it entirely and fall back to plain label + status.
        if !kept.is_empty() && mid_w + 2 * GAP > free {
            kept.clear();
        }
        let mut spans: Vec<Span> = vec![Span::styled(left_label,
            Style::default().fg(crate::theme::color(self.theme.title)).add_modifier(Modifier::BOLD))];
        if kept.is_empty() {
            spans.push(Span::raw(" ".repeat(free as usize)));
        } else {
            // Extra columns distributed around the group; a minimum gap on
            // each side so it never butts against the label or the status.
            let extra = free - mid_w - 2 * GAP;
            let left_pad = GAP + extra / 2;
            let right_pad = free - left_pad - mid_w;
            spans.push(Span::raw(" ".repeat(left_pad as usize)));
            for (i, (t, style)) in kept.iter().enumerate() {
                if i > 0 { spans.push(Span::raw("   ".to_string())); }
                spans.push(Span::styled(t.to_string(), *style));
            }
            spans.push(Span::raw(" ".repeat(right_pad as usize)));
        }
        spans.push(Span::styled(status_seg, status_style));
        let line = Line::from(spans);
        f.render_widget(
            Paragraph::new(line)
                .style(Style::default().bg(crate::theme::bg(self.theme.background))),
            area,
        );
    }

    /// The label for the active drill (artist/album display name, or playlist
    /// name). Mirrors the sidebar's drill label.
    pub(super) fn drill_label(&self) -> Option<String> {
        let drill = self.nav.drill.as_ref()?;
        // Catalog view: show the entered artist name rather than the
        // (unfetched) items' artists.
        if let Some(v) = &self.catalog_artist {
            return Some(v.artist.clone());
        }
        let first = self.view.iter().find_map(|r| r.item_idx).and_then(|i| self.view_items().get(i));
        let label = match drill {
            Drill::Artist(a) => first.map(|it| it.artist.trim().to_string()).unwrap_or_else(|| a.clone()),
            Drill::Album(a) => first.map(|it| it.album.trim().to_string()).unwrap_or_else(|| a.clone()),
            Drill::Playlist(id) => self.playlists.iter().find(|p| p.id == *id).map(|p| p.name.clone()).unwrap_or_else(|| id.clone()),
        };
        Some(label)
    }

    pub(super) fn sort_label(&self) -> String {
        match self.nav.section {
            Section::Songs => self.nav.song_sort.label().to_string(),
            Section::Artists => self.nav.artists_sort.label().to_string(),
            Section::Albums => self.nav.albums_sort.label().to_string(),
            Section::Playlists | Section::Queue => "queue".to_string(),
            Section::Favorites => self.nav.song_sort.label().to_string(),
        }
    }

    pub(super) fn draw_main(&mut self, f: &mut Frame, area: Rect) {
        // Hand layout: compact mode shows list only; otherwise a sidebar
        // (sections) followed by the list, then the art/details column.
        let compact = area.width < 64;
        let mut c = if compact { Collapsed::default() } else { self.collapsed };
        // Full lyrics mode: the list column becomes the lyrics pane.
        if self.lyrics_view() == crate::app::LyricsMode::Full {
            c = Collapsed { library: false, ..c };
        }
        let sidebar_w = if compact || c.sidebar { 0 } else { 26u16.min(area.width.saturating_sub(40)) };
        let rest = area.width.saturating_sub(sidebar_w);
        let right_w = if compact || c.now_playing { 0 } else if c.library { rest } else { rest / 3 };
        let list_w = rest.saturating_sub(right_w);

        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Length(sidebar_w),
                Constraint::Length(list_w),
                Constraint::Length(right_w),
            ])
            .split(area);
        if sidebar_w > 0 { self.draw_sidebar(f, cols[0]); }
        if list_w > 0 {
            if self.lyrics_view() == crate::app::LyricsMode::Full {
                self.draw_lyrics_full(f, cols[1]);
            } else {
                self.draw_list(f, cols[1]);
            }
        } else { self.panes.list = Rect::default(); }
        if right_w > 0 { self.draw_right(f, cols[2]); } else if !compact { self.kitty_want = None; self.aurora_want = None; }
        self.panes.list = cols[1];
        self.panes.sidebar = cols[0];
        self.panes.right = cols[2];
    }

    pub(super) fn draw_sidebar(&mut self, f: &mut Frame, area: Rect) {
        let mut lines: Vec<Line> = Vec::new();
        let inner_w = area.width.saturating_sub(2);
        let inner_w4 = area.width.saturating_sub(4);
        let sidebar_rows = self.sidebar_visible_rows();
        for row in &sidebar_rows {
            use crate::nav::SidebarCursor;
            match row {
                SidebarCursor::Library => {
                    let active = self.sidebar_cursor == *row;
                    let marker = if active { "▶" } else { "·" };
                    let tag = self.library_loaded_tag();
                    let text = if tag.is_empty() { "library".to_string() } else { format!("library  {}", tag) };
                    let style = if active {
                        Style::default().fg(crate::theme::color(self.theme.panel_fg)).add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(crate::theme::color(self.theme.dim))
                    };
                    let text_w = truncate_to_width(&text, inner_w4);
                    let marker_style = if active {
                        Style::default().fg(crate::theme::color(self.theme.hover)).add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(crate::theme::color(self.theme.outline_dim))
                    };
                    let mut spans = vec![Span::styled(format!("{} ", marker), marker_style)];
                    spans.push(Span::styled(text_w, style));
                    if self.library_expanded {
                        spans.push(Span::styled(" ▾", Style::default().fg(crate::theme::color(self.theme.outline_dim))));
                    } else {
                        spans.push(Span::styled(" ▸", Style::default().fg(crate::theme::color(self.theme.outline_dim))));
                    }
                    lines.push(Line::from(spans));
                }
                SidebarCursor::LibraryChild(id) => {
                    let active = self.sidebar_cursor == *row;
                    let unavailable = self.apple_unavailable && *id == crate::source_set::SourceId::Apple;
                    let marker = if active { "▶" } else { "·" };
                    let stored = self.library_sources.contains(*id);
                    let box_mark = if stored { "▪" } else { "▫" };
                    let enabled = stored && !unavailable;
                    let text = format!("  {} {} {}", box_mark, id.label(), compact(self.source_count(*id)));
                    let style = if active {
                        Style::default().fg(crate::theme::color(self.theme.panel_fg)).add_modifier(Modifier::BOLD)
                    } else if enabled {
                        Style::default().fg(crate::theme::color(self.theme.panel_fg))
                    } else {
                        Style::default().fg(crate::theme::color(self.theme.dim))
                    };
                    let text_w = truncate_to_width(&text, inner_w4);
                    let marker_style = if active {
                        Style::default().fg(crate::theme::color(self.theme.hover)).add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(crate::theme::color(self.theme.outline_dim))
                    };
                    let mut spans = vec![Span::styled(format!("{} ", marker), marker_style)];
                    spans.push(Span::styled(text_w, style));
                    lines.push(Line::from(spans));
                }
                SidebarCursor::PlaylistChild(id) => {
                    let active = self.sidebar_cursor == *row;
                    let (name, count) = self.playlists.iter()
                        .find(|p| &p.id == id)
                        .map(|p| (p.name.as_str(), p.count))
                        .unwrap_or(("?", 0));
                    let text = format!("  {} ({})", name, count);
                    let style = if active {
                        Style::default().fg(crate::theme::color(self.theme.panel_fg)).add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(crate::theme::color(self.theme.panel_fg))
                    };
                    let text_w = truncate_to_width(&text, inner_w4);
                    let marker = if active { "▶" } else { "·" };
                    let marker_style = if active {
                        Style::default().fg(crate::theme::color(self.theme.hover)).add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(crate::theme::color(self.theme.outline_dim))
                    };
                    let mut spans = vec![Span::styled(format!("{} ", marker), marker_style)];
                    spans.push(Span::styled(text_w, style));
                    lines.push(Line::from(spans));
                }
                SidebarCursor::Section(section) => {
                    let active = self.nav.search.is_empty() && self.nav.section == *section && matches!(self.sidebar_cursor, crate::nav::SidebarCursor::Section(s) if s == *section);
                    let (label, count) = match section {
                        Section::Songs => (section.label(), self.filtered_count()),
                        Section::Artists => (section.label(), self.cached_artist_count),
                        Section::Albums => (section.label(), self.cached_album_count),
                        Section::Playlists => (section.label(), self.visible_playlists_count()),
                        Section::Queue => (section.label(), self.queue_count()),
                        Section::Favorites => (section.label(), self.favorites_count()),
                    };
                    let marker = if active { "▶" } else { "·" };
                    let count_str = if count < 100_000 { count.to_string() } else { compact(count) };
                    let text = format!("{}   {}", label, count_str);
                    let style = if active {
                        Style::default().fg(crate::theme::color(self.theme.panel_fg)).add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(crate::theme::color(self.theme.dim))
                    };
                    let text_w = truncate_to_width(&text, inner_w4);
                    let marker_style = if active {
                        Style::default().fg(crate::theme::color(self.theme.hover)).add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(crate::theme::color(self.theme.outline_dim))
                    };
                    let mut spans = vec![Span::styled(format!("{} ", marker), marker_style)];
                    spans.push(Span::styled(text_w, style));
                    if *section == Section::Playlists {
                        let mark = if self.playlists_expanded { " ▾" } else { " ▸" };
                        spans.push(Span::styled(mark.to_string(), Style::default().fg(crate::theme::color(self.theme.outline_dim))));
                    }
                    lines.push(Line::from(spans));
                }
            }
        }
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            truncate_to_width(&format!(" sort: {}", self.sort_label()), inner_w),
            Style::default().fg(crate::theme::color(self.theme.panel_fg)),
        )));
        if let Some(q) = &self.queue {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                truncate_to_width(&format!(" queue: {}", q.label()), inner_w),
                Style::default().fg(crate::theme::color(self.theme.hover)),
            )));
        }
        if self.nav.drill.is_some() {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                truncate_to_width("drill:", inner_w),
                Style::default().fg(crate::theme::color(self.theme.dim)),
            )));
            if let Some(label) = self.drill_label() {
                lines.push(Line::from(Span::styled(truncate_to_width(&label, inner_w), Style::default().fg(crate::theme::color(self.theme.bright)))));
            }
        }
        if !self.nav.search.is_empty() {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                truncate_to_width(&format!("/{}", self.nav.search), inner_w),
                Style::default().fg(crate::theme::color(self.theme.accent)).add_modifier(Modifier::BOLD),
            )));
        }
        let (border, focused) = self.pane_chrome(Pane::Sidebar);
        let widget = Paragraph::new(lines)
            .block(Block::default().borders(Borders::ALL).title(self.hot_title(Some('1'), "browse", "", focused)).border_style(border))
            .style(Style::default().bg(crate::theme::bg(self.theme.background)));
        f.render_widget(widget, area);
    }

    /// Number of playlists that are visible (not hidden by the source
    /// filter). Local playlists always count.
    pub(super) fn visible_playlists_count(&self) -> usize {
        self.playlists.iter().filter(|p| self.library_sources.playlist_visible(&p.source_type)).count()
    }

    /// "n/N" tag for the library row — how many ticked libraries have
    /// items in the list, over the total number of libraries.
    pub(super) fn library_loaded_tag(&self) -> String {
        let mut c = self.frame_cache.borrow_mut();
        if let Some(t) = c.loaded_tag.as_ref() { return t.clone(); }
        let mut per_source: std::collections::HashSet<crate::source_set::SourceId> = std::collections::HashSet::new();
        for it in self.items.iter() {
            if let Some(id) = crate::source_set::SourceId::from_source_type(&it.source_type.to_string()) {
                per_source.insert(id);
            }
        }
        let loaded = crate::source_set::SourceId::ALL.iter()
            .filter(|id| self.library_sources.contains(**id))
            .filter(|id| per_source.contains(*id))
            .count();
        let tag = if loaded == 0 { String::new() } else { format!("{}/{}", loaded, crate::source_set::SourceId::ALL.len()) };
        c.loaded_tag = Some(tag.clone());
        tag
    }

    /// Tracks in the library per source, for the library-row children.
    pub(super) fn source_count(&self, id: crate::source_set::SourceId) -> usize {
        let mut memo = self.frame_counts.borrow_mut();
        if let Some(&n) = memo.get(&id) { return n; }
        let n = self.items.iter().filter(|it| {
            crate::source_set::SourceId::from_source_type(&it.source_type.to_string()) == Some(id)
        }).count();
        memo.insert(id, n);
        n
    }

    /// Reset the marquee clock when the selected row, the current track or
    /// the context menu opens/closes. Called at the top of `draw`.
    pub(super) fn ensure_marquee(&mut self) {
        let track = self.current.as_ref().map(|c| c.item.id.as_str());
        let menu_open = matches!(self.overlay, Overlay::Menu { .. });
        let same = self.marquee_key.as_ref().is_some_and(|k| {
            k.0 == self.selected && k.1.as_deref() == track && k.2 == menu_open
        });
        if !same {
            self.marquee_key = Some((self.selected, track.map(str::to_owned), menu_open));
            self.marquee_since = std::time::Instant::now();
        }
    }

    /// Long song title: hold 2s at the start, shift left one column per 250
    /// ms until the end is visible, hold 1s, jump back, repeat. Returns the
    /// visible window and whether it is currently scrolling (so the caller
    /// can request another frame).
    pub(crate) fn marquee_title(&self, text: &str, width: u16) -> (String, bool) {
        let w = width as usize;
        if w == 0 || text.is_empty() { return (String::new(), false); }
        let tw = unicode_width::UnicodeWidthStr::width(text);
        if tw <= w { return (text.to_string(), false); }
        const HOLD_START: f64 = 2.0;
        const HOLD_END: f64 = 1.0;
        const STEP: f64 = 0.25;
        let total = tw - w;
        let scroll_secs = total as f64 * STEP;
        let period = HOLD_START + scroll_secs + HOLD_END;
        let t = self.marquee_since.elapsed().as_secs_f64() % period;
        let (col, scrolling) = if t < HOLD_START {
            (0usize, false)
        } else if t < HOLD_START + scroll_secs {
            (((t - HOLD_START) / STEP).floor() as usize, true)
        } else {
            (total, false)
        };
        // Walk columns to extract [col, col + w). Chars clipped at the
        // left edge are dropped whole (keeps the window simple).
        let mut out = String::new();
        let mut used = 0usize;
        let mut skip = col;
        for ch in text.chars() {
            let cw = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(1);
            if skip >= cw { skip -= cw; continue; }
            if skip > 0 { skip = 0; continue; }
            if used + cw > w { break; }
            out.push(ch);
            used += cw;
        }
        (out, scrolling)
    }

    pub(super) fn draw_list(&mut self, f: &mut Frame, area: Rect) {
        let h = area.height.saturating_sub(2) as usize; // borders
        self.list_height = h;

        // Virtual scroll: render only the stored viewport slice. The
        // cursor moves independently; the viewport scrolls only as far
        // as needed to keep it visible, clamped at both ends of the list.
        self.ensure_selection_visible();
        let rows = &self.view;
        let start = self.list_start.min(rows.len().saturating_sub(h));
        let end = (start + h).min(rows.len());
        self.list_start = start;

        let playing_id = self.current.as_ref().map(|c| c.item.id.clone());
        let queue_pos = self.queue.as_ref().map(|q| q.pos).unwrap_or(0);
        let queue_items: Option<&Vec<MediaItem>> = self.queue.as_ref().map(|q| &q.items);
        let table_cols = TableCols::from_width(area.width.saturating_sub(2));
        let mut lines: Vec<Line> = Vec::new();
        for (offset, row) in rows[start..end].iter().enumerate() {
            let idx_in_view = start + offset;
            let is_selected = idx_in_view == self.selected;

            // The "now playing" marker follows the queue occurrence, never
            // the library id — duplicates stay distinct.
            let playing = match row.queue_idx {
                Some(qi) => self.queue.as_ref().map(|q| qi == q.pos).unwrap_or(false),
                None => row.item_idx.map(|i| {
                    playing_id.as_ref().map(|pid| self.view_items().get(i).map(|it| &it.id == pid).unwrap_or(false)).unwrap_or(false)
                }).unwrap_or(false),
            };
            // Items before pos in the queue are dimmed (history).
            let dimmed = row.queue_idx
                .map(|qi| qi < queue_pos)
                .unwrap_or(false);

            let (text, style): (String, Style) = match row.kind {
                RowKind::Header => {
                    // Album headers in the artist drill toggle collapse on
                    // Enter; mark them with a disclosure triangle. The back
                    // header and other headers stay plain.
                    let in_artist_drill = matches!(self.nav.drill, Some(crate::nav::Drill::Artist(_)));
                    let is_back = row.label.starts_with("◂");
                    let marker = if in_artist_drill && !is_back {
                        if self.nav.collapsed_albums.contains(&row.label) { "▸ " } else { "▾ " }
                    } else {
                        "  "
                    };
                    (
                        format!("{}{}", marker, row.label),
                        Style::default().fg(crate::theme::color(self.theme.panel_fg)).add_modifier(Modifier::BOLD),
                    )
                }
                RowKind::Artist | RowKind::Album | RowKind::Playlist => (
                    format!("  {}  {}", truncate_chars(&row.label, 30), row.detail),
                    Style::default().fg(crate::theme::color(self.theme.bright)),
                ),
                RowKind::Song => {
                    let marker = if playing { "▶" } else { " " };
                    let cols = &table_cols;
                    let item = row.item_idx.and_then(|i| self.view_items().get(i).cloned())
                        .or_else(|| row.queue_idx.and_then(|qi| queue_items.and_then(|qs| qs.get(qi)).cloned()));
                    // In the album drill the title column gets a track-number
                    // gutter: right-aligned number, or 4 blanks for
                    // unnumbered tracks, so the titles stay aligned.
                    let in_album_drill = matches!(self.nav.drill, Some(crate::nav::Drill::Album(_)));
                    let (title_gutter, title_w) = match item.as_ref() {
                        Some(it) if in_album_drill => match it.track_no {
                            Some(n) => {
                                let gutter = format!("{n:>3} ");
                                let gw = gutter.chars().count() as u16;
                                (gutter, cols.title.saturating_sub(gw))
                            }
                            None => ("    ".to_string(), cols.title.saturating_sub(4)),
                        },
                        _ => (String::new(), cols.title),
                    };
                    let (title, artist, album, dur) = match item.as_ref() {
                        Some(it) => {
                            let title = if is_selected && !matches!(self.overlay, Overlay::Menu { .. }) {
                                let (t, scrolling) = self.marquee_title(&it.title, title_w);
                                if scrolling { self.needs_draw = true; }
                                t
                            } else {
                                truncate_to_width(&it.title, title_w)
                            };
                            (format!("{}{}", title_gutter, title), 
                             truncate_to_width(&it.artist, cols.artist),
                             truncate_to_width(&it.album, cols.album),
                             fmt_secs(it.duration_secs as f64))
                        }
                        None => (truncate_chars(&row.label, cols.title as usize), String::new(), String::new(), String::new()),
                    };
                    let heart = item.as_ref()
                        .map(|it| if self.favorites.contains(&it.id) { "♥" } else { " " })
                        .unwrap_or(" ");
                    let gutter = format!("{}{}", marker, heart);
                    let pad = |s: &str, w: u16| -> String {
                        let mut t = s.to_string();
                        let cur = unicode_width::UnicodeWidthStr::width(t.as_str());
                        if cur < w as usize { t.push_str(&" ".repeat(w as usize - cur)); }
                        t
                    };
                    let (mut text, _) = if cols.artist > 0 && cols.album > 0 {
                        (
                            format!("{} {}  {}  {}  {}", gutter, pad(&title, cols.title), pad(&artist, cols.artist), pad(&album, cols.album), dur),
                            (),
                        )
                    } else if cols.artist > 0 {
                        // Narrow layout: no album/duration column — the title
                        // and the artist share the width (artist over length).
                        (
                            format!("{} {}  {}", gutter, pad(&title, cols.title), pad(&artist, cols.artist)),
                            (),
                        )
                    } else {
                        (
                            format!("{} {}", gutter, pad(&title, cols.title)),
                            (),
                        )
                    };
                    // On-row indicators for marked / copied tracks. The
                    // suffix is appended after truncation so it never loses
                    // its slot to a long album/duration tail.
                    if let Some(it) = item {
                        let marked = self.marks.iter().any(|m| m == &it.id);
                        let copied = self.copied.iter().any(|m| m == &it.id);
                        let mut suffix = String::new();
                        if marked { suffix.push('●'); }
                        if copied { suffix.push('◆'); }
                        if !suffix.is_empty() {
                            let avail = area.width.saturating_sub(2)
                                .saturating_sub(2 + suffix.chars().count() as u16);
                            text = truncate_to_width(&text, avail);
                            text = format!("{}  {}", text, suffix);
                        }
                    }
                    (
                        text,
                        if playing {
                            Style::default().fg(crate::theme::color(self.theme.accent)).add_modifier(Modifier::BOLD)
                        } else if dimmed {
                            Style::default().fg(crate::theme::color(self.theme.dim))
                        } else {
                            Style::default().fg(crate::theme::color(self.theme.bright))
                        },
                    )
                }
            };
            let style = if is_selected && crate::nav::row_selectable(row, &self.nav) {
                // Explicit RGB foreground chosen for contrast with the
                // actual highlight background — never an ANSI black, which
                // renders as terminal-dependent unreadable text.
                let fg = crate::theme::color(crate::theme::highlight_fg(self.theme.selected_row_bg));
                Style::default().fg(fg).bg(crate::theme::color(self.theme.selected_row_bg)).add_modifier(Modifier::BOLD)
            } else {
                style
            };
            let row_text = truncate_to_width(&text, area.width.saturating_sub(2));
            lines.push(Line::from(Span::styled(row_text, style)));
        }
        let (word, rest) = match self.drill_label() {
            // Inside an artist/album/playlist: its name and its own track count.
            Some(label) => {
                let n = self.view.iter().filter(|r| r.kind == RowKind::Song).count();
                (truncate_to_width(&label, area.width.saturating_sub(20)), format!(" — {n} tracks"))
            }
            None => ("library".to_string(), match self.nav.section {
                Section::Queue => format!(" — queue, {} tracks", self.queue.as_ref().map(|q| q.items.len()).unwrap_or(0)),
                Section::Playlists => " — playlists".to_string(),
                Section::Favorites => format!(" — {} favorites", self.favorites_count()),
                _ => format!(" — {} tracks", self.items.len()),
            }),
        };
        let (border, focused) = self.pane_chrome(Pane::List);
        let widget = Paragraph::new(lines)
            .block(Block::default().borders(Borders::ALL).title(self.hot_title(Some('2'), &word, &rest, focused)).border_style(border));
        f.render_widget(widget, area);
    }

    /// A themed horizontal rule around the "up next" label, like
    /// "── up next ──", spanning `width` columns.
    pub(super) fn up_next_rule(&self, width: u16) -> Line<'static> {
        let label = "up next";
        let w = width.saturating_sub(1).max(1);
        let label_w = 2 + label.chars().count() as u16 + 1; // " label " spaced
        if w < label_w + 2 {
            return Line::from(Span::styled(label.to_string(), Style::default().fg(crate::theme::color(self.theme.section_header))));
        }
        let dashes = w - label_w;
        let left = dashes / 2;
        let right = dashes - left;
        let dim = Style::default().fg(crate::theme::color(self.theme.border));
        Line::from(vec![
            Span::styled("─".repeat(left as usize), dim),
            Span::styled(format!(" {label} "), Style::default().fg(crate::theme::color(self.theme.section_header))),
            Span::styled("─".repeat(right as usize), dim),
        ])
    }

    /// The queue's Up Next section: `(repeat_one, upcoming)`. In Repeat One
    /// the section signals that the current track will replay — never a
    /// different song. The upcoming list previews the wrap for Repeat All.
    /// Borrowed view of the upcoming queue items (≤64, repeat-one → none).
    pub(super) fn upcoming_refs(&self) -> Vec<&crate::models::MediaItem> {
        let Some(q) = self.queue.as_ref() else { return Vec::new() };
        if q.repeat == crate::queue::RepeatMode::One {
            return Vec::new();
        }
        q.upcoming_refs_skipping_capped(|it| !self.library_sources.contains_item(it), 64)
    }

    /// Number of upcoming rows the reservation should account for (≤6).
    pub(super) fn upcoming_count(&self) -> usize {
        self.upcoming_refs().len()
    }

    pub(super) fn draw_right(&mut self, f: &mut Frame, area: Rect) {
        let (border, focused) = self.pane_chrome(Pane::Right);
        let block = Block::default()
            .borders(Borders::ALL)
            .title(self.hot_title(Some('3'), "now playing", "", focused))
            .border_style(border);
        f.render_widget(block.clone(), area);
        let inner = block.inner(area);
        // Fullscreen Now Playing: the library and sidebar are collapsed,
        // so Now Playing fills the screen (minus the chrome).
        let compact = area.width < 64;
        let fullscreen = !compact
            && self.collapsed.library
            && self.collapsed.sidebar
            && !self.collapsed.now_playing
            && self.lyrics_view() != crate::app::LyricsMode::Full;
        let lyrics_shown = self.lyrics_view() != crate::app::LyricsMode::Off;
        let is_replay = self.queue.as_ref().map(|q| q.repeat) == Some(crate::queue::RepeatMode::One);
        // In fullscreen Now Playing the queue is replaced by the lyrics.
        let has_upcoming = !(fullscreen && lyrics_shown) && (is_replay || self.upcoming_count() > 0);
        // Wide fullscreen with upcoming tracks: two columns — cover and
        // visualizer with centered details on the left, Up Next on the
        // right, a subtle vertical line between them. Otherwise stack
        // vertically (narrow fullscreen falls back to the regular layout).
        let wide_fullscreen = fullscreen && area.width >= 96 && has_upcoming;
        let (left_area, divider_area, right_area) = if wide_fullscreen {
            let right_w = (inner.width / 2).clamp(32, 46);
            let left_w = inner.width.saturating_sub(right_w + 1);
            (
                Rect { x: inner.x, y: inner.y, width: left_w, height: inner.height },
                Some(Rect { x: inner.x + left_w, y: inner.y, width: 1, height: inner.height }),
                Some(Rect { x: inner.x + left_w + 1, y: inner.y, width: right_w, height: inner.height }),
            )
        } else {
            (inner, None, None)
        };
        // The media space is reserved for a given layout whether art is
        // loading, available, or absent: the details below never shift as
        // the art arrives or turns out to be missing.
        let (cw, ch) = self.picker.font_size();
        let info_min: u16 = 5; // title, artist, album, progress, file path
        // Narrow fullscreen reserves room for the up-next heading and as
        // many upcoming rows as fit, so the artwork never crowds the queue.
        let mut reserve = info_min;
        if fullscreen && !wide_fullscreen && has_upcoming {
            // Repeat-one draws one signal row even with an empty upcoming list.
            let rows = if is_replay { 1 } else { self.upcoming_count().min(6) } as u16;
            reserve += 2 + rows;
        }
        let want = (left_area.width as u32 * cw.max(1) as u32 / ch.max(1) as u32) as u16;
        let art_h = if left_area.height >= reserve {
            want.min(left_area.height.saturating_sub(reserve))
        } else {
            want.min(left_area.height.saturating_sub(info_min))
        };
        let art_area = Rect { x: left_area.x, y: left_area.y, width: left_area.width, height: art_h };
        let info_area = Rect { x: left_area.x, y: left_area.y + art_h, width: left_area.width, height: left_area.height.saturating_sub(art_h) };

        // --- art / visualizer / lyrics ---
        let is_playing = self.current.as_ref().map(|c| !c.paused).unwrap_or(false);
        let show_vis = self.show_visualizer
            && self.current.is_some();
        let is_highres = self.visualizer_style == "highres"
            && self.art_backend == ArtBackend::KittyClassic;
        self.ensure_art();
        let cover_available = match self.art_backend {
            ArtBackend::KittyClassic => self.art_image.as_ref()
                .map(|img| img.width() > 0 && img.height() > 0)
                .unwrap_or(false),
            _ => self.art.is_some(),
        };
        // Cover when available; otherwise the visualizer in the media space.
        let show_visualizer = show_vis || !cover_available;
        // Cover art is hidden under an open modal overlay; the context menu is
        // a non-modal list-pane overlay, so it does not hide the cover.
        let overlay_open = self.overlay_hides_art();

        if show_visualizer && is_highres {
            if overlay_open {
                self.aurora_want = None;
                crate::overlay::clear_themed(f, art_area, &self.theme);
            } else {
                self.draw_highres_visualizer(f, art_area, is_playing);
            }
            self.kitty_want = None;
        } else if show_visualizer {
            if overlay_open {
                crate::overlay::clear_themed(f, art_area, &self.theme);
            } else {
                self.draw_visualizer(f, art_area, is_playing);
            }
            self.kitty_want = None;
            self.aurora_want = None;
        } else {
            self.aurora_want = None;
            if self.art_backend == ArtBackend::KittyClassic {
                crate::overlay::clear_themed(f, art_area, &self.theme);
                self.kitty_want = self.art_image.as_ref()
                    .filter(|img| img.width() > 0 && img.height() > 0)
                    .and_then(|img| {
                        if !self.overlay_hides_art() {
                            let (cw, ch) = self.picker.font_size();
                            let iw = img.width() as f64;
                            let ih = img.height() as f64;
                            let scale = (art_area.width as f64 * cw as f64 / iw).min(art_area.height as f64 * ch as f64 / ih);
                            let mut cols = (iw * scale / cw as f64).round().max(1.0) as u16;
                            let mut rows = (ih * scale / ch as f64).round().max(1.0) as u16;
                            cols = cols.min(art_area.width);
                            rows = rows.min(art_area.height);
                            let x = art_area.x + (art_area.width - cols) / 2;
                            let y = art_area.y + (art_area.height - rows) / 2;
                            Some(ratatui::layout::Rect::new(x, y, cols, rows))
                        } else {
                            None
                        }
                    });
            } else {
                self.kitty_want = None;
                if let Some(art) = &mut self.art {
                    f.render_stateful_widget(ratatui_image::StatefulImage::default(), art_area, art);
                }
            }
        }

        // --- details ---
        let mut lines: Vec<Line> = Vec::new();
        let details_w = info_area.width;
        let mut title_scrolling = false;
        if let Some(cur) = &self.current {
            let i = &cur.item;
            let menu_open = matches!(self.overlay, Overlay::Menu { .. });
            let (title, scrolling) = if menu_open {
                (truncate_to_width(&i.title, details_w), false)
            } else {
                self.marquee_title(&i.title, details_w)
            };
            title_scrolling = scrolling;
            let title = truncate_to_width(&title, details_w);
            lines.push(Line::from(Span::styled(title, Style::default().fg(crate::theme::color(self.theme.accent)).add_modifier(Modifier::BOLD))));
            lines.push(Line::from(Span::styled(truncate_to_width(&i.artist, details_w), Style::default().fg(crate::theme::color(self.theme.dim)))));
            lines.push(Line::from(Span::styled(truncate_to_width(&i.album, details_w), Style::default().fg(crate::theme::color(self.theme.dim)))));
            let dur = self.clock.duration();
            if dur > 0.0 {
                let pos = self.clock.estimated_position();
                let icon = if cur.paused { "❚❚" } else { "▶" };
                let fg = if cur.paused { crate::theme::color(self.theme.accent) } else { crate::theme::color(self.theme.playing) };
                lines.push(Line::from(Span::styled(truncate_to_width(&format!("{} {} / {} {}", icon, fmt_secs(pos), fmt_secs(dur), source_label(i.source_type.clone())), details_w), Style::default().fg(fg))));
            } else {
                let icon = if cur.paused { "❚❚" } else { "▶" };
                let fg = if cur.paused { crate::theme::color(self.theme.accent) } else { crate::theme::color(self.theme.playing) };
                lines.push(Line::from(Span::styled(icon, Style::default().fg(fg))));
            }
            if let Some(p) = &i.file_path {
                lines.push(Line::from(Span::styled(truncate_to_width(&p.to_string_lossy(), details_w), Style::default().fg(crate::theme::color(self.theme.panel_fg)))));
            }
            // --- up next (below details; in wide fullscreen the queue
            // lives in the right column instead) ---
            if !wide_fullscreen {
                let upcoming = if is_replay { Vec::new() } else { self.upcoming_refs() };
                // Heading only when it plus at least one row fit; otherwise
                // the queue content takes priority — show it with no heading.
                let room = (info_area.height as usize).saturating_sub(lines.len());
                let dim = Style::default().fg(crate::theme::color(self.theme.dim));
                if has_upcoming && room >= 1 {
                    let show_header = room >= 3;
                    if show_header {
                        lines.push(Line::default());
                        lines.push(self.up_next_rule(details_w));
                    }
                    let capacity = if show_header { room - 2 } else { room };
                    if is_replay {
                        lines.push(Line::from(Span::styled(truncate_to_width("repeat one — replaying", details_w), dim)));
                    } else {
                        for it in upcoming.iter().take(capacity) {
                            lines.push(Line::from(Span::styled(truncate_to_width(&format!("{} · {}", it.title, it.artist), details_w), dim)));
                        }
                    }
                }
            }
        } else {
            lines.push(Line::from(Span::styled(truncate_to_width("nothing playing", details_w), Style::default().fg(crate::theme::color(self.theme.dim)).add_modifier(Modifier::BOLD))));
            if let Some(line) = self.index_top_line() {
                lines.push(Line::from(Span::styled(truncate_to_width(&line, details_w), Style::default().fg(crate::theme::color(self.theme.dim)))));
            } else if let Some(err) = &self.error {
                lines.push(Line::from(Span::styled(truncate_to_width(err, details_w), Style::default().fg(crate::theme::color(self.theme.error)).add_modifier(Modifier::BOLD))));
            } else if !self.status.is_empty() {
                lines.push(Line::from(Span::styled(truncate_to_width(&self.status, details_w), Style::default().fg(crate::theme::color(self.theme.dim)))));
            }
        }
        if title_scrolling { self.needs_draw = true; }
        // The details are centered horizontally within the now-playing
        // pane; the pane chrome and labels are unchanged.
        let info_widget = Paragraph::new(lines).alignment(ratatui::layout::Alignment::Center);
        f.render_widget(info_widget, info_area);

        // --- wide fullscreen right column: Up Next ---
        if let Some(right) = right_area {
            let upcoming = if is_replay { Vec::new() } else { self.upcoming_refs() };
            let mut qlines: Vec<Line> = Vec::new();
            let mut remaining = right.height as usize;
            let show_header = remaining >= 3;
            if show_header {
                qlines.push(Line::default());
                qlines.push(self.up_next_rule(right.width));
                remaining -= 2;
            }
            let dim = Style::default().fg(crate::theme::color(self.theme.dim));
            if is_replay {
                qlines.push(Line::from(Span::styled(
                    truncate_to_width("repeat one — replaying", right.width),
                    dim,
                )));
            } else {
                for it in upcoming.iter().take(remaining) {
                    qlines.push(Line::from(Span::styled(
                        truncate_to_width(&format!("{} · {}", it.title, it.artist), right.width),
                        dim,
                    )));
                }
            }
            f.render_widget(Paragraph::new(qlines), right);
            if let Some(divider) = divider_area {
                let mut divider_lines: Vec<Line> = Vec::new();
                for _ in 0..divider.height {
                    divider_lines.push(Line::from(Span::styled(
                        "│",
                        Style::default().fg(crate::theme::color(self.theme.border)),
                    )));
                }
                f.render_widget(Paragraph::new(divider_lines), divider);
            }
        }
    }


    /// Narrow layout (below 64 columns, at least 14 rows, current track):
    /// top bar, Now Playing above the list (cover + three info lines +
    /// progress), list, hints. The cover is capped near 40% of the terminal
    /// height and is the first thing dropped when space is tight.
    /// Compact mode: the section tab strip. One row showing every section
    /// with the active one highlighted — the compact-mode sidebar. The queue
    /// is always visible and reachable; `1` toggles the strip.
    pub(super) fn draw_tab_strip(&mut self, f: &mut Frame, area: Rect) {
        let mut sections = crate::nav::Section::ALL.to_vec();
        // If the tabs cannot fit, order them starting at the active section
        // so the active tab is always visible.
        let total_w: usize = sections.iter().map(|s| s.label().chars().count() + 2).sum::<usize>()
            + sections.len().saturating_sub(1);
        let active_idx = sections.iter().position(|s| *s == self.nav.section).unwrap_or(0);
        if total_w > area.width as usize {
            sections.rotate_left(active_idx);
        }
        let dim = Style::default().fg(crate::theme::color(self.theme.label_dim));
        let mut spans: Vec<Span> = Vec::new();
        for (i, section) in sections.iter().enumerate() {
            let active = *section == self.nav.section;
            let label = section.label();
            if active {
                let accent = crate::theme::color(self.theme.accent);
                spans.push(Span::styled(
                    format!(" ‹{}› ", label),
                    Style::default()
                        .fg(crate::theme::color(crate::theme::highlight_fg(self.theme.accent)))
                        .bg(accent)
                        .add_modifier(Modifier::BOLD),
                ));
            } else {
                spans.push(Span::styled(format!(" {} ", label), dim));
            }
            if i + 1 < sections.len() {
                spans.push(Span::styled(" ", dim));
            }
        }
        let widget = Paragraph::new(Line::from(spans))
            .style(Style::default().bg(crate::theme::bg(self.theme.background)));
        f.render_widget(widget, area);
        self.panes.sidebar = area;
    }

    pub(super) fn draw_narrow_compact(&mut self, f: &mut Frame, area: Rect) {
        // Fullscreen Now Playing: the library row is collapsed, so the NP
        // block takes the remaining space. The footer always lands at the
        // bottom row and the queue is reached by the tab strip.
        let fullscreen_np = self.collapsed.library;
        let top_h: u16 = 1;
        let tabs_h: u16 = if self.collapsed.sidebar { 0 } else { 1 };
        let hints_h: u16 = 1;
        let info_h: u16 = 4; // title, artist, album/source, progress
        // In fullscreen NP the queue is replaced by the lyrics, so the
        // mini rows are shown only while lyrics are active.
        let lyrics_shown = self.lyrics_view() != crate::app::LyricsMode::Off;
        let mini_h = if fullscreen_np {
            if lyrics_shown && self.mini_rows(area.height) > 0 { 1 } else { 0 }
        } else if self.mini_rows(area.height) > 0 {
            1
        } else {
            0
        };
        // The list needs at least borders + one content row, so the cover
        // is capped three rows below the free space.
        let free = area.height.saturating_sub(top_h + tabs_h + hints_h + info_h + mini_h);
        let cover_h = if fullscreen_np {
            let np_region = area.height.saturating_sub(top_h + tabs_h + hints_h);
            let cap = (np_region as f32 * 0.55).floor() as u16;
            cap.min(np_region.saturating_sub(info_h))
        } else {
            let cap = (area.height as f32 * 0.4).floor() as u16;
            // The list keeps at least borders + two content rows.
            cap.min(free.saturating_sub(4))
        };
        let list_h = if fullscreen_np {
            0
        } else {
            free.saturating_sub(cover_h)
        };
        let layout = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(top_h),
                Constraint::Length(tabs_h),
                Constraint::Length(if fullscreen_np { area.height.saturating_sub(top_h + tabs_h + hints_h) } else { cover_h + info_h }),
                Constraint::Length(list_h),
                Constraint::Length(mini_h),
                Constraint::Length(hints_h),
            ])
            .split(area);
        self.draw_top(f, layout[0]);
        if tabs_h > 0 {
            self.draw_tab_strip(f, layout[1]);
        } else {
            self.panes.sidebar = Rect::default();
        }
        if fullscreen_np {
            // Center the NP block inside the region it owns.
            let region = layout[2];
            let block_h = cover_h + info_h;
            let block_y = region.y + region.height.saturating_sub(block_h) / 2;
            let block = Rect { x: region.x, y: block_y, width: region.width, height: block_h.min(region.height) };
            self.draw_narrow_np(f, block, cover_h);
        } else {
            self.draw_narrow_np(f, layout[2], cover_h);
            self.draw_main(f, layout[3]);
            self.panes.list = layout[3];
        }
        self.panes.right = Rect::default();
        if mini_h > 0 {
            self.draw_mini_lyrics(f, layout[4]);
        }
        if matches!(self.overlay, Overlay::Prompt { .. }) {
            overlay::draw_prompt(f, layout[5], self);
        } else {
            self.draw_hints(f, layout[5]);
        }
        self.panes.hints = layout[5];
        if fullscreen_np {
            self.panes.list = Rect::default();
        }
        match self.overlay {
            Overlay::None => {}
            Overlay::Help { .. } => { let p = overlay::draw_help(f, area, self); self.help_page = p; }
            Overlay::Palette { .. } => overlay::draw_palette(f, area, self),
            Overlay::CatalogSearch { .. } => overlay::draw_catalog_search(f, area, self),
            Overlay::HitMenu { .. } => overlay::draw_hit_menu(f, area, self),
            Overlay::Quit => overlay::draw_quit(f, area, self),
            Overlay::ClearQueueConfirm => overlay::draw_clear_queue_confirm(f, area, self),
            Overlay::AuthGate { .. } => overlay::draw_auth_gate(f, area, self),
                Overlay::AccessibilityPrompt => overlay::draw_accessibility_prompt(f, area, self),
            Overlay::Prompt { .. } => {}
            Overlay::Menu { .. } => overlay::draw_menu(f, area, self),
            Overlay::TrackInfo { .. } => { let p = overlay::draw_track_info(f, area, self); self.info_page = p; }
        }
        self.draw_fade_overlay(f, area);
    }

    /// The media strip of the short layout: the visualizer spanning the
    /// full width (kept at its wide aspect) with a small 1:1 cover in the
    /// middle. When the visualizer is disabled the cover sits on the plain
    /// background.
    pub(super) fn draw_short_media(&mut self, f: &mut Frame, area: Rect) {
        let is_playing = self.current.as_ref().map(|c| !c.paused).unwrap_or(false);
        self.ensure_art();
        let overlay_open = self.overlay_hides_art();
        let cover_available = match self.art_backend {
            ArtBackend::KittyClassic => self.art_image.as_ref()
                .map(|img| img.width() > 0 && img.height() > 0)
                .unwrap_or(false),
            _ => self.art.is_some(),
        };
        if overlay_open {
            crate::overlay::clear_themed(f, area, &self.theme);
            self.kitty_want = None;
            self.aurora_want = None;
            return;
        }
        if self.show_visualizer {
            self.draw_visualizer(f, area, is_playing);
        } else {
            crate::overlay::clear_themed(f, area, &self.theme);
        }
        self.aurora_want = None;
        if cover_available {
            self.place_small_cover(f, area);
        } else {
            self.kitty_want = None;
        }
    }

    /// Short layout (below 14 rows): top bar, a one-row status line with
    /// inline progress (when a track is loaded), a small media strip with
    /// the visualizer full width and a small 1:1 cover over it, the list,
    /// hints. Sacrifices, in order: mini-lyrics, list, media strip size.
    pub(super) fn draw_short_compact(&mut self, f: &mut Frame, area: Rect) {
        let has_current = self.current.is_some();
        let fullscreen_np = self.collapsed.library && has_current;
        let now_playing_hidden = self.collapsed.now_playing;
        let top_h: u16 = 1;
        let tabs_h: u16 = if self.collapsed.sidebar || area.height < 4 { 0 } else { 1 };
        let mut status_h: u16 = if has_current && !now_playing_hidden { 1 } else { 0 };
        // At one row the top bar is all that fits.
        if area.height <= top_h {
            status_h = 0;
        }
        let hints_h: u16 = if area.height >= 3 { 1 } else { 0 };
        // The media strip takes what's left above the footer; the list gets
        // its share below it. Fullscreen Now Playing hides the list and the
        // media strip grows to fill what's left.
        let free = area.height.saturating_sub(top_h + tabs_h + status_h + hints_h);
        let cover_available = match self.art_backend {
            ArtBackend::KittyClassic => self.art_image.as_ref()
                .map(|img| img.width() > 0 && img.height() > 0)
                .unwrap_or(false),
            _ => self.art.is_some(),
        };
        let (mut media_h, list_h);
        if !has_current || now_playing_hidden {
            // No media strip: the list gets everything left.
            media_h = 0;
            list_h = free;
        } else if fullscreen_np {
            // Fullscreen Now Playing: the media strip owns the whole region.
            media_h = free;
            list_h = 0;
        } else if self.show_visualizer || cover_available {
            let need_list: u16 = 3;
            let cap: u16 = 3;
            let room = free.saturating_sub(need_list);
            let mut media = room.min(cap);
            if media < 2 { media = 0; }
            media_h = media;
            let remaining = free.saturating_sub(media_h);
            if remaining < 3 {
                // The list cannot render borders + content: the remainder
                // goes to the media strip instead.
                media_h = media_h.saturating_add(remaining);
                list_h = 0;
            } else {
                list_h = remaining;
            }
        } else {
            // Nothing to draw: the list gets everything.
            media_h = 0;
            list_h = free;
        }
        let layout = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(top_h),
                Constraint::Length(tabs_h),
                Constraint::Length(status_h),
                Constraint::Length(media_h),
                Constraint::Length(list_h),
                Constraint::Length(hints_h),
            ])
            .split(area);
        self.draw_top(f, layout[0]);
        if tabs_h > 0 {
            self.draw_tab_strip(f, layout[1]);
        } else {
            self.panes.sidebar = Rect::default();
        }
        if status_h > 0 {
            self.draw_status_line(f, layout[2]);
        }
        if media_h > 0 {
            self.draw_short_media(f, layout[3]);
        }
        if list_h > 0 {
            self.draw_list(f, layout[4]);
        }
        if hints_h > 0 {
            if matches!(self.overlay, Overlay::Prompt { .. }) {
                overlay::draw_prompt(f, layout[5], self);
            } else {
                self.draw_hints(f, layout[5]);
            }
        }
        self.panes.list = if list_h > 0 { layout[4] } else { Rect::default() };
        self.panes.hints = if hints_h > 0 { layout[5] } else { Rect::default() };
        self.panes.sidebar = if tabs_h > 0 { layout[1] } else { Rect::default() };
        self.panes.right = Rect::default();
        if media_h == 0 {
            self.kitty_want = None;
            self.aurora_want = None;
        }
        match self.overlay {
            Overlay::None => {}
            Overlay::Help { .. } => { let p = overlay::draw_help(f, area, self); self.help_page = p; }
            Overlay::Palette { .. } => overlay::draw_palette(f, area, self),
            Overlay::CatalogSearch { .. } => overlay::draw_catalog_search(f, area, self),
            Overlay::HitMenu { .. } => overlay::draw_hit_menu(f, area, self),
            Overlay::Quit => overlay::draw_quit(f, area, self),
            Overlay::ClearQueueConfirm => overlay::draw_clear_queue_confirm(f, area, self),
            Overlay::AuthGate { .. } => overlay::draw_auth_gate(f, area, self),
                Overlay::AccessibilityPrompt => overlay::draw_accessibility_prompt(f, area, self),
            Overlay::Prompt { .. } => {}
            Overlay::Menu { .. } => overlay::draw_menu(f, area, self),
            Overlay::TrackInfo { .. } => { let p = overlay::draw_track_info(f, area, self); self.info_page = p; }
        }
        self.draw_fade_overlay(f, area);
    }

    /// One row: icon, truncated title, an inline progress bar and the
    /// position/duration. The bar keeps a few cell minimum; the title
    /// gives way first when the row is very tight.
    pub(super) fn draw_status_line(&mut self, f: &mut Frame, area: Rect) {
        use unicode_width::UnicodeWidthStr;
        let Some(cur) = self.current.as_ref() else { return };
        let paused = cur.paused;
        let icon = if paused { "❚❚" } else { "▶" };
        let fg = if paused {
            crate::theme::color(self.theme.accent)
        } else {
            crate::theme::color(self.theme.playing)
        };
        let dur = self.clock.duration();
        let times = if dur > 0.0 {
            format!("{} / {}", fmt_secs(self.clock.estimated_position()), fmt_secs(dur))
        } else {
            String::new()
        };
        let total = area.width as usize;
        let icon_w = UnicodeWidthStr::width(icon);
        let icon_gap = 1;
        let times_w = UnicodeWidthStr::width(times.as_str());
        let times_gap = if times_w > 0 { 1 } else { 0 };
        let bar_min: usize = 2;
        let fixed = icon_w + icon_gap + times_gap + times_w + 1 + bar_min + 1;
        let avail = total.saturating_sub(fixed);
        let title_w = avail.clamp(1, 32);
        let title_text = truncate_to_width(&cur.item.title, title_w as u16);
        let title_w_used = UnicodeWidthStr::width(title_text.as_str());
        let bar_w = total.saturating_sub(icon_w + icon_gap + title_w_used + 1 + times_gap + times_w);
        let ratio = if dur > 0.0 { (self.clock.estimated_position() / dur).clamp(0.0, 1.0) } else { 0.0 };
        let filled_f = bar_w as f64 * ratio;
        let mut spans: Vec<Span> = Vec::new();
        spans.push(Span::styled(icon.to_string(), Style::default().fg(fg)));
        spans.push(Span::raw(" "));
        spans.push(Span::styled(
            title_text,
            Style::default().fg(crate::theme::color(self.theme.dim)),
        ));
        if bar_w > 0 {
            spans.push(Span::raw(" "));
            for idx in 0..bar_w {
                let (cell, fg) = bar_cell(idx, bar_w, filled_f);
                spans.push(Span::styled(cell.to_string(), Style::default().fg(fg)));
            }
        }
        if !times.is_empty() {
            spans.push(Span::raw(" "));
            spans.push(Span::raw(times));
        }
        let line = Line::from(spans);
        f.render_widget(Paragraph::new(line), area);
    }

    /// Kitty placement for the cover, scaled (letterboxed) to fit `area`.
    /// None when the overlay is open or art is missing/empty.
    fn cover_placement(&self, area: Rect) -> Option<ratatui::layout::Rect> {
        if self.overlay_hides_art() { return None; }
        let img = self.art_image.as_ref().filter(|img| img.width() > 0 && img.height() > 0)?;
        let (cw, ch) = self.picker.font_size();
        let iw = img.width() as f64;
        let ih = img.height() as f64;
        let scale = (area.width as f64 * cw as f64 / iw)
            .min(area.height as f64 * ch as f64 / ih);
        let mut cols = (iw * scale / cw as f64).round().max(1.0) as u16;
        let mut rows = (ih * scale / ch as f64).round().max(1.0) as u16;
        cols = cols.min(area.width);
        rows = rows.min(area.height);
        let x = area.x + (area.width - cols) / 2;
        let y = area.y + (area.height - rows) / 2;
        Some(ratatui::layout::Rect::new(x, y, cols, rows))
    }

    /// The "small 1:1 cover over the visualizer" fallback for too-short
    /// media spaces: the cover is a small square centered in `area` (the
    /// visualizer stays full width underneath).
    fn place_small_cover(&mut self, f: &mut Frame, area: Rect) {
        let side = area.height.min(area.width).clamp(1, 4);
        let x = area.x + (area.width - side) / 2;
        let y = area.y + (area.height - side) / 2;
        let cover_area = Rect::new(x, y, side, side);
        if self.art_backend == ArtBackend::KittyClassic {
            self.kitty_want = self.cover_placement(cover_area);
        } else {
            self.kitty_want = None;
            if let Some(art) = &mut self.art {
                f.render_stateful_widget(ratatui_image::StatefulImage::default(), cover_area, art);
            }
        }
    }

    /// Now Playing block for the narrow layout: a width-fitted cover above
    /// three lines of track info and a playback progress line. Missing or
    /// loading art leaves the info and list fully visible below.
    fn draw_narrow_np(&mut self, f: &mut Frame, area: Rect, cover_h: u16) {
        let cover_area = Rect { x: area.x, y: area.y, width: area.width, height: cover_h };
        let info_area = Rect {
            x: area.x,
            y: area.y + cover_h,
            width: area.width,
            height: area.height.saturating_sub(cover_h),
        };
        let is_playing = self.current.as_ref().map(|c| !c.paused).unwrap_or(false);
        if cover_h > 0 {
            self.ensure_art();
            let overlay_open = self.overlay_hides_art();
            let is_highres = self.visualizer_style == "highres"
                && self.art_backend == ArtBackend::KittyClassic;
            let cover_available = match self.art_backend {
                ArtBackend::KittyClassic => self.art_image.as_ref()
                    .map(|img| img.width() > 0 && img.height() > 0)
                    .unwrap_or(false),
                _ => self.art.is_some(),
            };
            // When the window is too short for a meaningful cover, the
            // visualizer keeps its full width and a small 1:1 cover sits
            // on top of it. Otherwise: cover when available, else the
            // visualizer in the media space.
            let cover_too_short = cover_h < 3;
            let show_visualizer = self.show_visualizer || !cover_available
                || (cover_too_short && cover_available);
            if show_visualizer && is_highres {
                if overlay_open {
                    self.aurora_want = None;
                    crate::overlay::clear_themed(f, cover_area, &self.theme);
                } else {
                    self.draw_highres_visualizer(f, cover_area, is_playing);
                }
                self.kitty_want = None;
            } else if show_visualizer {
                if overlay_open {
                    crate::overlay::clear_themed(f, cover_area, &self.theme);
                    self.kitty_want = None;
                    self.aurora_want = None;
                } else {
                    self.draw_visualizer(f, cover_area, is_playing);
                    self.kitty_want = None;
                    self.aurora_want = None;
                    if cover_too_short && cover_available {
                        self.place_small_cover(f, cover_area);
                    }
                }
            } else {
                self.aurora_want = None;
                if self.art_backend == ArtBackend::KittyClassic {
                    crate::overlay::clear_themed(f, cover_area, &self.theme);
                    self.kitty_want = self.cover_placement(cover_area);
                } else {
                    self.kitty_want = None;
                    if let Some(art) = &mut self.art {
                        f.render_stateful_widget(ratatui_image::StatefulImage::default(), cover_area, art);
                    }
                }
            }
        } else {
            self.kitty_want = None;
            self.aurora_want = None;
        }

        // --- info lines: title, artist, album/source, then progress ---
        let details_w = info_area.width;
        if details_w == 0 || info_area.height == 0 { return; }
        let Some(cur) = &self.current else { return; };
        let i = &cur.item;
        let menu_open = matches!(self.overlay, Overlay::Menu { .. });
        let (title, scrolling) = if menu_open {
            (truncate_to_width(&i.title, details_w), false)
        } else {
            self.marquee_title(&i.title, details_w)
        };
        if scrolling { self.needs_draw = true; }
        let title = truncate_to_width(&title, details_w);
        let mut lines: Vec<Line> = Vec::new();
        lines.push(Line::from(Span::styled(
            title,
            Style::default().fg(crate::theme::color(self.theme.accent)).add_modifier(Modifier::BOLD),
        )));
        lines.push(Line::from(Span::styled(
            truncate_to_width(&i.artist, details_w),
            Style::default().fg(crate::theme::color(self.theme.dim)),
        )));
        lines.push(Line::from(Span::styled(
            truncate_to_width(&i.album, details_w),
            Style::default().fg(crate::theme::color(self.theme.dim)),
        )));
        if info_area.height >= 4 {
            let dur = self.clock.duration();
            let pos = self.clock.estimated_position();
            let icon = if cur.paused { "❚❚" } else { "▶" };
            let fg = if cur.paused { crate::theme::color(self.theme.accent) } else { crate::theme::color(self.theme.playing) };
            let times = if dur > 0.0 { format!(" {} / {} {}", fmt_secs(pos), fmt_secs(dur), source_label(i.source_type.clone())) } else { String::new() };
            let times_w = unicode_width::UnicodeWidthStr::width(times.as_str()) as u16;
            let icon_w = unicode_width::UnicodeWidthStr::width(icon) as u16;
            let bar_w = details_w.saturating_sub(icon_w + 1 + times_w);
            let ratio = if dur > 0.0 { (pos / dur).clamp(0.0, 1.0) } else { 0.0 };
            let filled_f = bar_w as f64 * ratio;
            let mut spans: Vec<Span> = Vec::new();
            spans.push(Span::styled(icon.to_string(), Style::default().fg(fg)));
            spans.push(Span::raw(" "));
            for idx in 0..bar_w {
                let (cell, fg) = bar_cell(idx as usize, bar_w.into(), filled_f);
                spans.push(Span::styled(cell.to_string(), Style::default().fg(fg)));
            }
            spans.push(Span::styled(times, Style::default().fg(crate::theme::color(self.theme.dim))));
            lines.push(Line::from(spans));
        }
        let info_widget = Paragraph::new(lines);
        f.render_widget(info_widget, info_area);
    }

    /// The empty-state line for the lyrics pane. The pane never stays
    /// silent: every state says why the lyrics are missing.
    pub(super) fn lyrics_empty_message(&self, item: &MediaItem, fetching: bool) -> String {
        // In-flight fetch.
        if fetching {
            return "fetching lyrics…".to_string();
        }
        // No token stored → the no-token hint (fix 2), Apple Music only.
        if !self.has_apple_token && item.source_type == SourceType::AppleMusic {
            return "no apple lyrics token — : set-apple-token".to_string();
        }
        if item.source_type == SourceType::AppleMusic {
            match item.catalog_id.as_deref() {
                None => {
                    // Never tried (or the pass died): say so, with the counter.
                    return match self.catalog_progress {
                        Some((done, total)) => format!("matching apple catalog ids… ({done}/{total} albums)"),
                        None => "matching apple catalog ids…".to_string(),
                    };
                }
                Some("") => return "no apple catalog match for this song".to_string(),
                Some(_) => {}
            }
        }
        // Per-item status from the last fetch.
        if let Some(line) = self.lyrics_status.get(&item.id) {
            return line.clone();
        }
        "no lyrics for this song".to_string()
    }

    /// Full lyrics mode in the list column: a scrollable view of the lyrics.
    /// The current line is emphasized; the pane auto-centers on it until the
    /// user scrolls (j/k or wheel), then stays where they put it. A scrollbar
    /// on the right edge marks the viewport position (plain lyrics start at
    /// the top and don't auto-center).
    fn draw_lyrics_full(&mut self, f: &mut Frame, area: Rect) {
        let (border, focused) = self.pane_chrome(Pane::List);
        let block = Block::default()
            .borders(Borders::ALL)
            .title(self.hot_title(None, "lyrics", "", focused))
            .border_style(border);
        f.render_widget(block.clone(), area);
        let inner = block.inner(area);
        if inner.width == 0 || inner.height == 0 { return; }

        let Some(cur) = self.current.as_ref() else {
            let rect = Rect { x: inner.x, y: inner.y + inner.height / 2, width: inner.width, height: 1 };
            let para = Paragraph::new("nothing playing")
                .style(Style::default().fg(crate::theme::color(self.theme.dim)))
                .alignment(ratatui::layout::Alignment::Center);
            f.render_widget(para, rect);
            return;
        };
        if self.lyrics.is_none() {
            let msg = self.lyrics_empty_message(&cur.item, self.lyrics_rx.is_some());
            let msg = truncate_to_width(&msg, inner.width);
            let para = Paragraph::new(msg)
                .style(Style::default().fg(crate::theme::color(self.theme.dim)))
                .alignment(ratatui::layout::Alignment::Center);
            let rect = Rect { x: inner.x, y: inner.y + inner.height / 2, width: inner.width, height: 1 };
            f.render_widget(para, rect);
            return;
        }
        let Some(lyrics) = self.lyrics.as_ref() else { return; };
        let win = inner.height as usize;
        // Reserve one column for the scrollbar when the content overflows.
        let worst_w = inner.width.saturating_sub(1).max(1);
        let total_worst = match lyrics {
            Lyrics::Plain(text) => wrapped_line_count(text, worst_w),
            Lyrics::Synced(_) | Lyrics::Words(_) => {
                lyrics.timed_lines().iter().map(|(_, t)| wrapped_line_count(t, worst_w)).sum()
            }
        };
        let bar_needed = total_worst > win;
        let text_w = if bar_needed { inner.width.saturating_sub(1) } else { inner.width };
        let text_area = Rect { x: inner.x, y: inner.y, width: text_w, height: inner.height };
        let total = match lyrics {
            Lyrics::Plain(text) => wrapped_line_count(text, text_w),
            Lyrics::Synced(_) | Lyrics::Words(_) => {
                lyrics.timed_lines().iter().map(|(_, t)| wrapped_line_count(t, text_w)).sum()
            }
        };
        let max_scroll = total.saturating_sub(win);
        self.lyrics_scroll_max = max_scroll as u16;

        let mut scroll = self.lyrics_scroll as usize;
        let mut out_lines: Vec<Line<'_>> = Vec::new();
        let lines: Vec<(f64, String)> = match lyrics {
            Lyrics::Plain(_) => Vec::new(),
            _ => lyrics.timed_lines(),
        };
        if !matches!(lyrics, Lyrics::Plain(_)) && lines.is_empty() { return; }
        match lyrics {
            Lyrics::Synced(_) | Lyrics::Words(_) => {
                let pos = self.clock.estimated_position();
                let idx = crate::lyrics::current_line(&lines, pos).unwrap_or(0);
                if !self.lyrics_manual_scroll {
                    scroll = idx.saturating_sub(win / 2);
                }
                scroll = scroll.min(max_scroll);
                self.lyrics_scroll = scroll as u16;
                for (i, (_, text)) in lines.iter().enumerate() {
                    if i == idx {
                        let line = self.letter_spaced_line(self.lyric_spans(lyrics, idx, pos));
                        out_lines.push(self.truncate_line(line, text_w as usize));
                    } else {
                        let style = Style::default().fg(crate::theme::color(self.theme.dim));
                        out_lines.push(Line::from(Span::styled(text, style)));
                    }
                }
            }
            Lyrics::Plain(text) => {
                scroll = scroll.min(max_scroll);
                self.lyrics_scroll = scroll as u16;
                out_lines = text.lines()
                    .map(|l| Line::from(Span::styled(l, Style::default().fg(crate::theme::color(self.theme.dim)))))
                    .collect();
            }
        }
        let para = Paragraph::new(out_lines)
            .wrap(ratatui::widgets::Wrap { trim: false })
            .scroll((scroll as u16, 0));
        f.render_widget(para, text_area);

        // Scrollbar: shows the viewport position within the lyrics.
        if bar_needed {
            let bar_area = Rect { x: inner.x + inner.width - 1, y: inner.y, width: 1, height: inner.height };
            let bar = ratatui::widgets::Scrollbar::new(ratatui::widgets::ScrollbarOrientation::VerticalRight)
                .begin_symbol(None)
                .end_symbol(None)
                .track_symbol(Some("│"))
                .thumb_symbol("█")
                .track_style(Style::default().fg(crate::theme::color(self.theme.dim)))
                .thumb_style(Style::default().fg(crate::theme::color(self.theme.accent)));
            let mut state = ratatui::widgets::ScrollbarState::new(total)
                .position(scroll)
                .viewport_content_length(win.min(total));
            f.render_stateful_widget(bar, bar_area, &mut state);
        }
    }

    /// Letter-space a line (for the full-screen current line): one space between
    /// every grapheme cluster, and bold on every span.
    pub(super) fn letter_spaced_line(&self, line: Line<'static>) -> Line<'static> {
        let mut spans = Vec::new();
        let mut first = true;
        for s in line.spans {
            let mut out = String::new();
            for g in s.content.as_ref().graphemes(true) {
                if !first {
                    out.push(' ');
                }
                out.push_str(g);
                first = false;
            }
            if out.is_empty() {
                continue;
            }
            spans.push(Span::styled(out, s.style.add_modifier(Modifier::BOLD)));
        }
        Line::from(spans)
    }

    /// The lyrics mode to draw: the user's mode while the playing song has
    /// lyrics (or they are still loading), else Off.
    pub fn lyrics_view(&self) -> crate::app::LyricsMode {
        // Detached between songs: no lyrics known yet, so the pane falls
        // back to the library/whatever was selected instead of showing a
        // fetching placeholder. The user's mode (Mini/Full) is remembered
        // and re-attaches as soon as a lyrics result lands.
        if self.lyrics_detached { return crate::app::LyricsMode::Off; }
        if self.lyrics.is_none() && self.lyrics_rx.is_none() { crate::app::LyricsMode::Off } else { self.lyrics_mode }
    }

    /// Rows added above the bottom bar for mini-mode lyrics (0 when off).
    fn mini_rows(&self, area_h: u16) -> u16 {
        if self.lyrics_view() != crate::app::LyricsMode::Mini || self.current.is_none() {
            return 0;
        }
        let timed = self.lyrics.as_ref().map(|l| !l.timed_lines().is_empty()).unwrap_or(false);
        if timed && area_h >= 24 { 2 } else { 1 }
    }

    /// One line for the current lyrics line (mini mode). Words brighten
    /// with the clock; plain synced lines stay bold accent.
    pub(super) fn lyric_spans(&self, lyrics: &Lyrics, idx: usize, pos: f64) -> Line<'static> {
        match lyrics {
            Lyrics::Words(lines) => {
                let Some(wl) = lines.get(idx) else { return Line::from(Span::styled(String::new(), Style::default())) };
                if wl.line_only {
                    // Line-only timing: sweep the fill across the line by
                    // grapheme (no splitting combining kana, no added spaces).
                    // The sweep finishes at 85% of the interval and holds
                    // complete for the remaining 15%, then the line stays
                    // current until the next original start. With no valid
                    // endpoint, keep the unpadded begin→end sweep.
                    let w = &wl.words[0];
                    let graphemes: Vec<&str> = w.text.as_str().graphemes(true).collect();
                    let n = graphemes.len();
                    let sung = match crate::lyrics::line_only_sung(lines, idx, pos) {
                        Some((sung, _)) => sung,
                        None => {
                            let span = (w.end - w.begin).max(f64::EPSILON);
                            let f = ((pos - w.begin) / span).clamp(0.0, 1.0);
                            (f * n as f64).round() as usize
                        }
                    };
                    let mut spans = Vec::new();
                    if sung > 0 {
                        // Sung graphemes hold the bright accent (karaoke).
                        let text: String = graphemes[..sung].join("");
                        spans.push(Span::styled(text, Style::default().fg(crate::theme::color(self.theme.bright))));
                    }
                    if sung < n {
                        // Unsung remainder stays dim.
                        let text: String = graphemes[sung..].join("");
                        spans.push(Span::styled(text, Style::default().fg(crate::theme::color(self.theme.dim))));
                    }
                    return Line::from(spans);
                }
                let mut spans = Vec::new();
                for w in &wl.words {
                    let level = crate::lyrics::word_level(pos, w.begin, w.end);
                    let fg = crate::theme::mix(self.theme.dim, self.theme.bright, level);
                    spans.push(Span::styled(w.text.clone(), Style::default().fg(fg)));
                }
                Line::from(spans)
            }
            Lyrics::Synced(lines) => {
                let text = lines.get(idx).map(|(_, t)| t.clone()).unwrap_or_default();
                Line::from(Span::styled(text, Style::default().fg(crate::theme::color(self.theme.accent)).add_modifier(Modifier::BOLD)))
            }
            Lyrics::Plain(_) => Line::from(Span::styled(String::new(), Style::default())),
        }
    }

    /// Truncate a Line's spans so the whole line fits `max_w` columns.
    fn truncate_line(&self, line: Line<'static>, max_w: usize) -> Line<'static> {
        let mut used = 0usize;
        let mut spans: Vec<Span> = Vec::new();
        for span in line.spans {
            if used >= max_w { break; }
            let sw = unicode_width::UnicodeWidthStr::width(span.content.as_ref());
            if used + sw > max_w {
                let remaining = max_w.saturating_sub(used);
                if remaining > 0 {
                    spans.push(Span::styled(truncate_to_width(span.content.as_ref(), remaining as u16), span.style));
                }
                break;
            }
            used += sw;
            spans.push(span);
        }
        Line::from(spans)
    }

    fn draw_mini_lyrics(&mut self, f: &mut Frame, area: Rect) {
        if area.width == 0 || area.height == 0 { return; }
        let Some(cur) = self.current.as_ref() else { return };
        let timed = self.lyrics.as_ref().map(|l| !l.timed_lines().is_empty()).unwrap_or(false);
        let mut rows: Vec<Line<'static>> = Vec::new();
        if timed {
            let lyrics = self.lyrics.as_ref().unwrap().clone();
            let lines = lyrics.timed_lines();
            let pos = self.clock.estimated_position();
            let idx = crate::lyrics::current_line(&lines, pos);
            match idx {
                Some(i) => {
                    // Row 0 = current line. Pushed first so the current line
                    // can sit at the bottom of the mini area.
                    rows.push(self.lyric_spans(&lyrics, i, pos));
                    if i + 1 < lines.len() {
                        let next = lines[i + 1].1.clone();
                        rows.push(
                            Line::from(Span::styled(next, Style::default().fg(crate::theme::color(self.theme.dim)))));
                    }
                }
                None => {
                    // Before the first line: the first line in dim.
                    let first = lines[0].1.clone();
                    rows.push(Line::from(Span::styled(first, Style::default().fg(crate::theme::color(self.theme.dim)))));
                }
            }
        } else if matches!(self.lyrics, Some(Lyrics::Plain(_))) {
            let line = "untimed lyrics — y for full view".to_string();
            rows.push(Line::from(Span::styled(line, Style::default().fg(crate::theme::color(self.theme.dim)))));
        } else {
            let msg = self.lyrics_empty_message(&cur.item, self.lyrics_rx.is_some());
            rows.push(Line::from(Span::styled(msg, Style::default().fg(crate::theme::color(self.theme.dim)))));
        }
        // Bottom-anchor (the current line sits directly above the bar), keep
        // only as many rows as fit, each centered and truncated.
        let n = rows.len().min(area.height as usize);
        for (i, row) in rows[..n].iter().enumerate() {
            // Invert the push order so the current line (pushed first) is the
            // lowest row — row 0 of the mini area, directly above the bar.
            let y = area.y + area.height - 1 - i as u16;
            if y < area.y { break; }
            let row = self.truncate_line(row.clone(), area.width as usize);
            let para = Paragraph::new(vec![row]).alignment(ratatui::layout::Alignment::Center);
            let rect = Rect { x: area.x, y, width: area.width, height: 1 };
            f.render_widget(para, rect);
        }
    }

    pub(super) fn draw_bottom_gauge(&mut self, f: &mut Frame, area: Rect) {
        let pos = self.clock.estimated_position();
        let dur = self.clock.duration();
        let ratio = if dur > 0.0 { (pos / dur).clamp(0.0, 1.0) } else { 0.0 };
        // bordered outer box; the bar row is the last inner row, with mini
        // mode lyrics stacked above it.
        let outer = Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(crate::theme::color(self.theme.border)));
        let inner = outer.inner(area);
        f.render_widget(outer, area);

        if inner.height > 1 {
            let mini_area = Rect { x: inner.x, y: inner.y, width: inner.width, height: inner.height - 1 };
            self.draw_mini_lyrics(f, mini_area);
        }

        // inner content: bar followed by the times; bar takes remaining width
        let bar_y = inner.y + inner.height.saturating_sub(1);
        let times = format!(" {} / {}", fmt_secs(pos), fmt_secs(dur));
        let tw = unicode_width::UnicodeWidthStr::width(times.as_str());
        let bar_w = (inner.width as usize).saturating_sub(tw);
        let filled_f = bar_w as f64 * ratio;

        // Gradient fill: cells are coloured by their position along the
        // bar, violet → cyan → green through the filled portion.
        let mut spans: Vec<Span> = Vec::new();
        for i in 0..bar_w {
            let (cell, fg) = bar_cell(i, bar_w, filled_f);
            spans.push(Span::styled(cell.to_string(), Style::default().fg(fg)));
        }
        spans.push(Span::styled(times, Style::default().fg(crate::theme::color(self.theme.dim))));
        let line = Line::from(spans);
        let line_area = Rect { x: inner.x, y: bar_y, width: inner.width, height: 1 };
        f.render_widget(Paragraph::new(line), line_area);
    }

    pub(super) fn draw_hints(&mut self, f: &mut Frame, area: Rect) {
        // Catalog artist view: honest hints — rows are catalog tracks, not
        // library files, so Enter adds the track to the library (not play).
        if self.catalog_artist.is_some() {
            let row_kind = self.view.get(self.selected).map(|r| r.kind);
            let select_hint = match row_kind {
                Some(crate::nav::RowKind::Header) => "enter collapse",
                Some(crate::nav::RowKind::Song) => "enter add",
                _ => "enter",
            };
            let row_is_back = self.view.get(self.selected).map(|r| r.label.starts_with("◂")).unwrap_or(false);
            let select_hint = if row_is_back { "enter back" } else { select_hint };
            let line = Line::from(vec![
                Span::styled(" esc back  ".to_string(), Style::default().fg(crate::theme::color(self.theme.accent))),
                Span::styled(select_hint.to_string(), Style::default().fg(crate::theme::color(self.theme.accent))),
                Span::styled(" · ↑↓ move".to_string(), Style::default().fg(crate::theme::color(self.theme.label_dim))),
            ]);
            f.render_widget(
                Paragraph::new(line).style(Style::default().bg(crate::theme::bg(self.theme.background))),
                area,
            );
            return;
        }
        // Hit menu open: only the menu's own keys — the idle list hints
        // would mislead about what Enter does.
        if matches!(self.overlay, Overlay::HitMenu { .. }) {
            let move_keys: Vec<String> = [Action::MoveUp, Action::MoveDown]
                .iter()
                .filter_map(|a| crate::action::key_labels(&self.keymap, *a).first().cloned())
                .collect();
            let move_lbl = move_keys.join("/");
            let line = Line::from(vec![
                Span::styled(format!(" {move_lbl} move  "), Style::default().fg(crate::theme::color(self.theme.accent))),
                Span::styled("enter select  ".to_string(), Style::default().fg(crate::theme::color(self.theme.accent))),
                Span::styled("esc close".to_string(), Style::default().fg(crate::theme::color(self.theme.label_dim))),
            ]);
            f.render_widget(
                Paragraph::new(line).style(Style::default().bg(crate::theme::bg(self.theme.background))),
                area,
            );
            return;
        }
        // Prompt bar — always visible. Enter applies, Esc clears, / toggles.
        if self.search_mode || !self.nav.search.is_empty() {
            let query = if self.search_mode {
                format!("/{}▍", self.nav.search)
            } else {
                format!("/{}", self.nav.search)
            };
            let prompt = Line::from(Span::styled(
                truncate_to_width(&query, area.width),
                Style::default().fg(crate::theme::color(self.theme.playing)),
            ));
            f.render_widget(
                Paragraph::new(prompt).style(Style::default().bg(crate::theme::bg(self.theme.background))),
                area,
            );
            return;
        }
        // Idle: built from the keymap so it always matches real bindings.
        let actions = [
            Action::Play,
            Action::Search,
            Action::TogglePause,
            Action::Next,
            Action::Prev,
            Action::ToggleFavorite,
            Action::Mark,
            Action::CopyTracks,
            Action::CycleSort,
            Action::ToggleShuffle,
            Action::ToggleVisualizer,
            Action::Help,
            Action::Quit,
        ];
        let mut parts: Vec<String> = Vec::new();
        if self.nav.drill.is_some() {
            // Context hint: Enter collapses/expands an album in the artist drill.
            if let Some(row) = self.view.get(self.selected) {
                if row.kind == crate::nav::RowKind::Header && !row.label.starts_with("◂") {
                    parts.push("enter collapse".to_string());
                }
            }
        }
        let mut help_idx: Option<usize> = None;
        for a in actions {
            let labels = crate::action::key_labels(&self.keymap, a);
            if let Some(label) = labels.first() {
                let label = label.clone();
                if a == Action::Help { help_idx = Some(parts.len()); }
                let short: &str = match a {
                    Action::Play => "play",
                    Action::Search => "search",
                    Action::TogglePause => "pause",
                    Action::Next => "next",
                    Action::Prev => "prev",
                    Action::ToggleFavorite => "favorite",
                    Action::Mark => if self.selection.is_some() { "finish" } else { "select" },
                    Action::CopyTracks => "copy",
                    Action::CycleSort => "sort",
                    Action::ToggleShuffle => "shuffle",
                    Action::ToggleVisualizer => if self.show_visualizer { "art" } else { "visuals" },
                    Action::Help => "help",
                    Action::Quit => "quit",
                    _ => a.label(),
                };
                parts.push(format!("{} {}", label, short));
            }
        }
        // Leave a couple of spaces of margin so the centred line always has
        // real padding.
        let parts = fit_hints(parts, help_idx, " · ", area.width.saturating_sub(4) as usize);
        let hint_text = parts.join(" · ");
        // Centre the hints as a group.
        let line_w = unicode_width::UnicodeWidthStr::width(hint_text.as_str()) as u16;
        let pad = area.width.saturating_sub(line_w) as usize;
        let mut spans: Vec<Span> = Vec::new();
        if pad > 0 { spans.push(Span::raw(" ".repeat(pad / 2))); }
        spans.push(Span::styled(hint_text, Style::default().fg(crate::theme::color(self.theme.dim))));
        f.render_widget(Paragraph::new(Line::from(spans)), area);
    }

}
