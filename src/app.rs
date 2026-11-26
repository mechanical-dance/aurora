use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};

use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Gauge, Paragraph},
    Frame,
};

use crate::art::{placeholder_grid, spawn_render, HalfBlockGrid};
use crate::db::Db;
use crate::driver::{apple::AppleDriver, local::MpvDriver, Driver};
use crate::indexer;
use crate::models::{MediaItem, SourceType};
use crate::orchestrator::PredictiveClock;

/// One-shot message from the background indexer.
pub enum IndexMsg {
    Status(String),
    Done(Vec<MediaItem>, HashSet<PathBuf>),
    Failed(String),
}

/// One-shot message from the background sync thread.
pub enum SyncMsg {
    Done(f64, f64, bool),
    Failed(String),
}

#[derive(Clone)]
pub(crate) struct CurrentPlay {
    item: MediaItem,
    paused: bool,
}

pub struct App {
    pub db: Db,
    pub items: Vec<MediaItem>,
    pub filter: String,
    pub filter_mode: bool,
    pub selected: usize,
    pub current: Option<CurrentPlay>,
    pub clock: PredictiveClock,
    pub mpv: MpvDriver,
    pub apple: AppleDriver,
    pub art_grid: Option<HalfBlockGrid>,
    pub art_rx: Option<Receiver<anyhow::Result<HalfBlockGrid>>>,
    pub art_key: Option<String>,
    pub sync_rx: Option<Receiver<SyncMsg>>,
    pub sync_in_flight: bool,
    pub index_rx: Option<Receiver<IndexMsg>>,
    pub index_status: String,
    pub status: String,
    pub quit: bool,
    pub index_config: Option<(Vec<PathBuf>, bool, usize, PathBuf)>,
}

impl App {
    pub fn new(
        db: Db,
        items: Vec<MediaItem>,
        sync_interval_secs: u64,
    ) -> App {
        App {
            db,
            items,
            filter: String::new(),
            filter_mode: false,
            selected: 0,
            current: None,
            clock: PredictiveClock::new(sync_interval_secs),
            mpv: MpvDriver::new(),
            apple: AppleDriver::new(),
            art_grid: None,
            art_rx: None,
            art_key: None,
            sync_rx: None,
            sync_in_flight: false,
            index_rx: None,
            index_status: String::new(),
            status: String::new(),
            index_config: None,
            quit: false,
        }
    }

    // ---------- indexer ----------

    pub fn start_index(&mut self, dirs: Vec<PathBuf>, apple: bool, apple_limit: usize, cache_dir: PathBuf) {
        if self.index_rx.is_some() {
            self.index_status = "indexing…".to_string();
            return;
        }
        let (tx, rx) = channel();
        let (status_tx, status_rx) = channel();
        self.sync_rx = None;
        self.sync_in_flight = false;
        self.index_rx = Some(rx);
        self.index_status = "indexing…".to_string();
        std::thread::spawn(move || {
            let tx2 = tx.clone();
            std::thread::spawn(move || {
                while let Ok(s) = status_rx.recv() {
                    let _ = tx2.send(IndexMsg::Status(s));
                }
            });
            let msg = match indexer::run_index(dirs, apple, apple_limit, cache_dir, Some(status_tx)) {
                Ok((items, live)) => IndexMsg::Done(items, live),
                Err(e) => IndexMsg::Failed(e.to_string()),
            };
            let _ = tx.send(msg);
        });
    }

    fn handle_index_msg(&mut self, msg: IndexMsg) {
        match msg {
            IndexMsg::Status(s) => { self.index_status = s; return; }
            IndexMsg::Done(items, live_paths) => {
                if let Err(e) = self.apply_index(items, live_paths) {
                    self.index_status = format!("index apply failed: {}", e);
                    return;
                }
                self.index_status = format!("indexed {} items", self.items.len());
                self.status = self.index_status.clone();
                self.refresh_list();
            }
            IndexMsg::Failed(e) => {
                self.index_status = format!("index failed: {}", e);
                self.status = self.index_status.clone();
            }
        }
    }

    fn apply_index(&mut self, items: Vec<MediaItem>, live_paths: HashSet<PathBuf>) -> anyhow::Result<()> {
        // Drop stale local files (paths that vanished since last index)
        self.db.remove_stale_local(&live_paths)?;
        for item in &items {
            self.db.upsert_media(item)?;
        }
        Ok(())
    }

    fn refresh_list(&mut self) {
        self.items = self.db.list(&self.filter).unwrap_or_default();
        if self.selected >= self.items.len() {
            self.selected = self.items.len().saturating_sub(1);
        }
    }

    // ---------- playback ----------

    fn driver_for(&mut self, source: SourceType) -> &mut dyn Driver {
        match source {
            SourceType::AppleMusic => &mut self.apple,
            SourceType::Local => &mut self.mpv,
        }
    }

    fn play_item(&mut self, item: &MediaItem) {
        self.status = format!("loading {}", item.title);
        let source = item.source_type.clone();
        let result = self.driver_for(source).load_and_play(item);
        match result {
            Ok(()) => {
                // Initial sync: best-effort; errors are non-fatal.
                let mut pos = 0.0;
                let mut dur = item.duration_secs as f64;
                if let Ok(p) = self.driver_for(item.source_type.clone()).position() { pos = p; }
                if let Ok(d) = self.driver_for(item.source_type.clone()).duration() {
                    if d > 0.0 { dur = d; }
                }
                self.clock.on_load(pos, dur);
                self.current = Some(CurrentPlay { item: item.clone(), paused: false });
                self.status = format!("playing: {}", item.title);
            }
            Err(e) => {
                self.status = format!("play failed: {}", e);
                // Retain the clock but mark stopped so UI can still show.
                self.current = None;
                self.art_rx = None;
                self.art_grid = None;
                self.art_key = None;
            }
        }
    }

    pub fn play_selected(&mut self) {
        if let Some(item) = self.items.get(self.selected).cloned() {
            self.play_item(&item);
        } else {
            self.status = "no items to play".to_string();
        }
    }

    pub fn toggle_pause(&mut self) {
        let (source, paused) = match &self.current {
            Some(c) => (c.item.source_type.clone(), c.paused),
            None => { self.status = "nothing playing".to_string(); return; }
        };
        if paused {
            if let Err(e) = self.driver_for(source.clone()).resume() {
                self.status = format!("resume failed: {}", e);
                return;
            }
            if let Some(c) = self.current.as_mut() { c.paused = false; }
            self.clock.set_running(true);
            self.status = "resumed".to_string();
        } else {
            if let Err(e) = self.driver_for(source.clone()).pause() {
                self.status = format!("pause failed: {}", e);
                return;
            }
            if let Some(c) = self.current.as_mut() { c.paused = true; }
            self.clock.set_running(false);
            self.status = "paused".to_string();
        }
    }

    pub fn next_item(&mut self) {
        if self.items.is_empty() { return; }
        self.selected = (self.selected + 1) % self.items.len();
        if let Some(item) = self.items.get(self.selected).cloned() {
            self.play_item(&item);
        }
    }

    pub fn prev_item(&mut self) {
        if self.items.is_empty() { return; }
        self.selected = (self.selected + self.items.len() - 1) % self.items.len();
        if let Some(item) = self.items.get(self.selected).cloned() {
            self.play_item(&item);
        }
    }

    /// Jump relative to estimated position.
    pub fn seek_delta(&mut self, delta: f64) {
        let (source, dur) = match &self.current {
            Some(c) => (c.item.source_type.clone(), self.clock.duration()),
            None => { self.status = "nothing playing".to_string(); return; }
        };
        let pos = (self.clock.estimated_position() + delta)
            .max(0.0)
            .min(dur.max(1.0));
        if let Err(e) = self.driver_for(source.clone()).seek(pos) {
            self.status = format!("seek failed: {}", e);
            return;
        }
        self.clock.hard_sync(pos, dur);
    }

    // ---------- sync ----------

    /// If the predictive clock needs a hard sync, start one.
    pub fn maybe_sync(&mut self) {
        if !self.clock.needs_sync() { return; }
        if self.sync_in_flight { return; }
        let Some(cur) = self.current.clone() else { return; };
        self.sync_in_flight = true;
        match cur.item.source_type {
            SourceType::AppleMusic => {
                // Slow path: run osascript on a background thread.
                let (tx, rx) = channel();
                self.sync_rx = Some(rx);
                std::thread::spawn(move || {
                    let r = apple_sync_query();
                    let msg = match r {
                        Ok((p, d, st)) => SyncMsg::Done(p, d, st),
                        Err(e) => SyncMsg::Failed(e),
                    };
                    let _ = tx.send(msg);
                });
            }
            SourceType::Local => {
                // Fast local path (mpv reads via stdin/stdout immediately).
                self.sync_in_flight = false;
                match self.mpv.position().and_then(|p| {
                    let d = self.mpv.duration().unwrap_or(0.0);
                    Ok((p, d))
                }) {
                    Ok((p, d)) => {
                        let paused = self.mpv.is_paused().unwrap_or(cur.paused);
                        self.clock.hard_sync(p, d);
                        if let Some(c) = self.current.as_mut() { c.paused = paused; }
                    }
                    Err(_) => { /* keep predicated clock */ }
                }
            }
        }
    }

    fn poll_sync(&mut self) {
        if let Some(rx) = self.sync_rx.as_ref() {
            if let Ok(msg) = rx.try_recv() {
                match msg {
                    SyncMsg::Done(p, d, paused) => {
                        self.clock.hard_sync(p, d);
                        if let Some(cur) = self.current.as_mut() {
                            cur.paused = paused;
                            self.clock.set_running(!paused);
                        }
                        self.sync_in_flight = false;
                    }
                    SyncMsg::Failed(e) => {
                        if !e.is_empty() { self.status = format!("sync failed: {}", e); }
                    }
                }
                self.sync_rx = None;
                self.sync_in_flight = false;
            }
        }
    }

    // ---------- shared messages ----------

    pub fn poll_messages(&mut self) {
        // indexer: drain all pending messages so status stays fresh
        if let Some(rx) = self.index_rx.as_ref() {
            loop {
                match rx.try_recv() {
                    Ok(IndexMsg::Status(s)) => { self.index_status = s; }
                    Ok(msg) => {
                        self.index_rx = None;
                        self.handle_index_msg(msg);
                        break;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(_) => { self.index_rx = None; break; }
                }
            }
        }
        // art renderer
        if let Some(rx) = self.art_rx.as_ref() {
            if let Ok(res) = rx.try_recv() {
                self.art_rx = None;
                match res {
                    Ok(grid) => self.art_grid = Some(grid),
                    Err(_) => { /* keep previous art */ }
                }
            }
        }
        self.poll_sync();
    }

    // ---------- art pipeline ----------

    /// Ensure the artwork for the current selection is rendering.
    pub fn ensure_art(&mut self, cols: u32, rows: u32) {
        let art_path = self.current.as_ref()
            .and_then(|c| c.item.art_path.clone());
        let key = format!(
            "{}|{}|{}",
            art_path.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| "_none_".into()),
            cols, rows
        );
        if self.art_key.as_deref() == Some(key.as_str()) { return; }
        self.art_key = Some(key);
        match art_path {
            Some(p) => {
                self.art_rx = Some(spawn_render(p, cols, rows));
            }
            None => {
                self.art_rx = None;
                self.art_grid = Some(placeholder_grid(cols, rows));
            }
        }
    }

    // ---------- drawing ----------

    pub fn draw(&mut self, f: &mut Frame, _size_note: &str) {
        let area = f.area();

        let top = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(1),
                Constraint::Min(1),
                Constraint::Length(2),
            ])
            .split(area);

        self.draw_top(f, top[0]);
        self.draw_main(f, top[1]);
        self.draw_bottom(f, top[2]);
    }

    fn draw_top(&mut self, f: &mut Frame, area: Rect) {
        let status = if self.current.is_some() { " PLAYING" } else { " IDLE" };
        let text = format!(
            " hybrid-tui   {} items ({} art)   {}   [{}]{}",
            self.items.len(),
            self.db.count_art().unwrap_or(0),
            if self.index_status.is_empty() { "—" } else { &self.index_status },
            self.filter_display(), status
        );
        let line = Line::from(Span::styled(text, Style::default().fg(Color::Rgb(220, 220, 230)).add_modifier(Modifier::BOLD)));
        f.render_widget(Paragraph::new(line).block(Block::default().borders(Borders::BOTTOM).border_style(Style::default().fg(Color::Rgb(70, 70, 80)))), area);
    }

    fn filter_display(&self) -> String {
        if self.filter_mode {
            format!("/{}_", self.filter)
        } else if self.filter.is_empty() {
            "/".to_string()
        } else {
            format!("/{}", self.filter)
        }
    }

    fn draw_main(&mut self, f: &mut Frame, area: Rect) {
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Percentage(42),
                Constraint::Percentage(58),
            ])
            .split(area);

        self.draw_list(f, cols[0]);
        self.draw_right(f, cols[1]);
    }

    fn draw_list(&mut self, f: &mut Frame, area: Rect) {
        let total = self.items.len();
        let h = area.height.saturating_sub(2) as usize; // border
        // scroll to keep selected visible
        let mut start = if self.selected >= h { self.selected - h + 1 } else { 0 };
        start = start.min(total.saturating_sub(h));

        let playing_idx = self.current.as_ref()
            .map(|c| self.items.iter().position(|it| it.id == c.item.id))
            .flatten();
        let mut lines: Vec<Line> = Vec::new();
        for (i, item) in self.items[start.min(total)..].iter().enumerate() {
            let idx = start + i;
            let marker = if Some(idx) == playing_idx { marker_playing() } else { marker_none() };
            let label = format!(
                " {}{:<36} {}",
                marker,
                truncate_chars(&item.title, 36),
                truncate_chars(&item.artist, 18),
            );
            let style = if idx == self.selected {
                Style::default().fg(Color::Black).bg(Color::Rgb(80, 170, 255)).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::Rgb(200, 200, 205))
            };
            lines.push(Line::from(Span::styled(label, style)));
        }
        let title = format!(" library ({}) ", total);
        let widget = Paragraph::new(lines)
            .block(Block::default().borders(Borders::ALL).title(title).border_style(Style::default().fg(Color::Rgb(60, 60, 70))));
        f.render_widget(widget, area);
    }

    fn draw_right(&mut self, f: &mut Frame, area: Rect) {
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Percentage(55),
                Constraint::Percentage(45),
            ])
            .split(area);

        // --- art ---
        let art_area = rows[0];
        let cols = art_area.width.saturating_sub(2).saturating_sub(2) as u32; // borders
        let rows_count = art_area.height.saturating_sub(2).saturating_sub(1) as u32;
        self.ensure_art(cols, rows_count);

        let mut art_lines: Vec<Line> = Vec::new();
        if let Some(grid) = &self.art_grid {
            let clip = rows_count as usize;
            for (r, row) in grid.rows.iter().take(clip).enumerate() {
                let _ = r;
                let mut spans: Vec<Span> = Vec::with_capacity(row.len());
                for cell in row {
                    let fg = Color::Rgb(cell.fg.0, cell.fg.1, cell.fg.2);
                    let bg = Color::Rgb(cell.bg.0, cell.bg.1, cell.bg.2);
                    let mut style = Style::default().fg(fg).bg(bg);
                    if cell.fg == (0, 0, 0) && cell.bg == (0, 0, 0) {
                        style = style.add_modifier(Modifier::DIM);
                    }
                    spans.push(Span::styled("▀", style));
                }
                art_lines.push(Line::from(spans));
            }
            if grid.rows.is_empty() {
                art_lines.push(Line::from(Span::styled("(no art)", Style::default().fg(Color::Rgb(140, 140, 140)))));
            }
        } else {
            art_lines.push(Line::from(Span::styled(" (loading art…)", Style::default().fg(Color::Rgb(140, 140, 140)))));
        }

        let art_title = self.current.as_ref()
            .and_then(|c| c.item.art_path.as_ref())
            .map(|p| p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default())
            .unwrap_or_else(|| "no artwork".to_string());
        let art_widget = Paragraph::new(art_lines)
            .block(Block::default().borders(Borders::ALL).title(format!(" art ▸ {} ", art_title)).border_style(Style::default().fg(Color::Rgb(60, 60, 70))));
        f.render_widget(art_widget, art_area);

        // --- details ---
        let mut lines: Vec<Line> = Vec::new();
        if let Some(cur) = &self.current {
            let i = &cur.item;
            lines.push(Line::from(Span::styled(truncate_chars(&i.title, 60), Style::default().fg(Color::Rgb(255, 235, 180)).add_modifier(Modifier::BOLD))));
            lines.push(Line::from(Span::styled(format!("{}", i.artist), Style::default().fg(Color::Rgb(190, 190, 200)))));
            lines.push(Line::from(Span::styled(format!("{} · {}", i.album, source_label(i.source_type.clone())), Style::default().fg(Color::Rgb(150, 150, 160)))));
            lines.push(Line::default());
            let dur = self.clock.duration();
            if dur > 0.0 {
                let pos = self.clock.estimated_position();
                lines.push(Line::from(Span::styled(format!("⏱  {} / {}", fmt_secs(pos), fmt_secs(dur)), Style::default().fg(Color::Rgb(170, 220, 170)))));
            } else {
                lines.push(Line::default());
            }
            if let Some(p) = &i.file_path {
                lines.push(Line::from(Span::styled(p.to_string_lossy().into_owned(), Style::default().fg(Color::Rgb(110, 110, 120)))));
            }
            lines.push(Line::default());
            lines.push(Line::from(Span::styled(
                if cur.paused { "state: paused" } else { "state: playing" },
                Style::default().add_modifier(Modifier::BOLD).fg(Color::Rgb(255, 255, 255)),
            )));
        } else {
            lines.push(Line::from(Span::styled("Nothing loaded.", Style::default().fg(Color::Rgb(180, 180, 190)).add_modifier(Modifier::BOLD))));
            lines.push(Line::default());
            lines.push(Line::from(Span::styled(truncate_chars(&self.status, 60), Style::default().fg(Color::Rgb(150, 150, 160)))));
        }
        let details_widget = Paragraph::new(lines)
            .block(Block::default().borders(Borders::ALL).title(" details ").border_style(Style::default().fg(Color::Rgb(60, 60, 70))));
        f.render_widget(details_widget, rows[1]);

        // --- placeholder for selected row highlight text ---
        let _ = f.area();
    }

    fn draw_bottom(&mut self, f: &mut Frame, area: Rect) {
        let pos = self.clock.estimated_position();
        let dur = self.clock.duration();
        let ratio = if dur > 0.0 { (pos / dur).clamp(0.0, 1.0) } else { 0.0 };

        let top = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Length(1)])
            .split(area);

        let bar = Gauge::default()
            .ratio(ratio)
            .style(Style::default().fg(Color::Rgb(80, 220, 160)))
            .label(if dur > 0.0 { format!(" {} / {}", fmt_secs(pos), fmt_secs(dur)) } else { "  0:00".to_string() })
            .block(Block::default().borders(Borders::ALL).border_style(Style::default().fg(Color::Rgb(60, 60, 70))));
        f.render_widget(bar, top[0]);

        let hints = Line::from(Span::styled(
            " ↑/↓ select · ENTER play · SPACE pause · ←/→ seek 10s · N next · P prev · / filter · I re-index · R refresh · Q quit",
            Style::default().fg(Color::Rgb(120, 120, 130)),
        ));
        f.render_widget(Paragraph::new(hints), top[1]);
    }

    // ---------- input ----------

    pub fn handle_key(&mut self, key: crossterm::event::KeyEvent) {
        match key.code {
            crossterm::event::KeyCode::Char('c') if key.modifiers.contains(crossterm::event::KeyModifiers::CONTROL) => { self.quit = true; return; }
            _ => {}
        }

        if self.filter_mode {
            match key.code {
                crossterm::event::KeyCode::Esc => { self.filter_mode = false; self.filter = String::new(); self.refresh_list(); }
                crossterm::event::KeyCode::Enter => { self.filter_mode = false; }
                crossterm::event::KeyCode::Backspace => { self.filter.pop(); self.refresh_list(); }
                crossterm::event::KeyCode::Char(c) => { self.filter.push(c); self.refresh_list(); }
                _ => {}
            }
            return;
        }

        match key.code {
            crossterm::event::KeyCode::Char('q') => self.quit = true,
            crossterm::event::KeyCode::Char('c') => self.quit = true,
            crossterm::event::KeyCode::Down | crossterm::event::KeyCode::Char('j') => {
                if self.selected < self.items.len().saturating_sub(1) { self.selected += 1; }
            }
            crossterm::event::KeyCode::Up | crossterm::event::KeyCode::Char('k') => {
                if self.selected > 0 { self.selected -= 1; }
            }
            crossterm::event::KeyCode::Char('i') | crossterm::event::KeyCode::Char('I') => {
                if let Some((dirs, apple, limit, cache)) = self.index_config.clone() {
                    self.start_index(dirs, apple, limit, cache);
                } else {
                    self.status = "no index configuration".to_string();
                }
            }
            crossterm::event::KeyCode::Char('r') => {
                self.status = "refreshing library".to_string();
                self.refresh_list();
            }
            crossterm::event::KeyCode::Enter => self.play_selected(),
            crossterm::event::KeyCode::Char(' ') => self.toggle_pause(),
            crossterm::event::KeyCode::Char('n') | crossterm::event::KeyCode::Char('N') => self.next_item(),
            crossterm::event::KeyCode::Char('b') | crossterm::event::KeyCode::Char('p') => self.prev_item(),
            crossterm::event::KeyCode::Left => self.seek_delta(-10.0),
            crossterm::event::KeyCode::Right => self.seek_delta(10.0),
            crossterm::event::KeyCode::Char('/') => { self.filter_mode = true; }
            _ => {}
        }
    }
}

fn marker_playing() -> &'static str { "▶" }
fn marker_none() -> &'static str { " " }

fn source_label(s: SourceType) -> &'static str {
    match s {
        SourceType::AppleMusic => "apple_music",
        SourceType::Local => "local",
    }
}

fn fmt_secs(s: f64) -> String {
    let s = s.max(0.0) as u64;
    let m = s / 60;
    let sec = s % 60;
    format!("{}:{:02}", m, sec)
}

fn truncate_chars(s: &str, max: usize) -> String {
    let mut chars = s.chars();
    let taken: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() {
        let mut cut: String = taken.chars().take(max.saturating_sub(1)).collect();
        cut.push('…');
        cut
    } else { taken }
}

/// Background osascript query for Apple Music state (no shared driver state).
fn apple_sync_query() -> Result<(f64, f64, bool), String> {
    let script = "tell application \"Music\"
        set p to player position
        set d to duration of current track
        set st to player state
        return (p as text) & \"|||\" & (d as text) & \"|||\" & (st as text)
      end tell";
    let out = std::process::Command::new("osascript")
        .args(["-e", script])
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).to_string());
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let parts: Vec<&str> = text.split("|||").collect();
    if parts.len() < 3 { return Err("unexpected apple query output".to_string()); }
    let p: f64 = parts[0].parse().map_err(|_| "parse pos".to_string())?;
    let d: f64 = parts[1].parse().map_err(|_| "parse dur".to_string())?;
    let paused = parts[2] != "playing";
    Ok((p, d, paused))
}
