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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Overlay {
    None,
    Help { scroll: usize },
    /// Command palette state (kept for D1; unused until then).
    Palette { query: String, selected: usize },
    /// Yes/no confirmation before tearing the app down.
    Quit,
    /// One-line text prompt (e.g. "save queue as: <text>▍").
    Prompt { label: String, text: String, on_enter: PromptAction },
}

/// Actions the prompt overlay can run on Enter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptAction {
    SaveQueue,
    /// Masked prompt — the token is never rendered.
    SetAppleToken,
}

impl Overlay {
    pub fn is_open(&self) -> bool {
        !matches!(self, Overlay::None)
    }
}

/// Mode keys shown in the help overlay as extra groups.
const MODE_KEYS: &[(&str, &[(&str, &str)])] = &[
    ("search box", &[("enter /", "keep the search"), ("esc", "clear the search"), ("backspace", "delete a character")]),
    ("palette", &[("type", "filter actions"), ("up down", "select"), ("enter", "run"), ("esc", "close")]),
    ("text prompt", &[("enter", "save"), ("esc", "cancel"), ("backspace", "delete a character")]),
    ("quit dialog", &[("y enter", "quit"), ("other keys", "stay")]),
    ("help", &[("j k up down", "scroll"), ("pageup pagedown", "scroll a page"), ("esc ?", "close")]),
];

/// Build the help lines grouped by [`Action::group`].
pub fn help_lines(app: &App) -> Vec<(String, String)> {
    let mut groups: Vec<(&'static str, Vec<(String, String)>)> = Vec::new();
    for a in crate::action::ALL {
        let g = a.group();
        if !groups.iter().any(|(name, _)| *name == g) {
            groups.push((g, Vec::new()));
        }
        let keys: String = crate::action::key_labels(&app.keymap, *a).join(" ");
        // Palette-only actions have no key binding: show them as `: <name>`
        // so the help doesn't render a keyless row. `:` itself is listed
        // first as the command palette.
        let (keys, desc) = if keys.is_empty() {
            (format!(": {}", a.name()), a.describe().to_string())
        } else if *a == crate::action::Action::Palette {
            (keys, "command palette (all actions)".to_string())
        } else {
            (keys, a.describe().to_string())
        };
        groups.iter_mut().find(|(name, _)| *name == g).unwrap().1.push((keys, desc));
    }
    let mut out: Vec<(String, String)> = Vec::new();
    for (g, mut actions) in groups {
        out.push(("".to_string(), g.to_string()));
        actions.sort_by(|a, b| a.1.cmp(&b.1));
        out.extend(actions);
    }
    for (name, mode_rows) in MODE_KEYS {
        out.push(("".to_string(), name.to_string()));
        for (k, d) in *mode_rows {
            out.push((k.to_string(), d.to_string()));
        }
    }
    out
}

/// Draw the help overlay (the whole screen minus a 2-column / 1-row margin, laid out in columns). Returns the page size in lines, which input uses to clamp scrolling.
pub fn draw_help(f: &mut Frame, area: Rect, app: &App) -> usize {
    let box_area = Rect::new(
        area.x + 2,
        area.y + 1,
        area.width.saturating_sub(4),
        area.height.saturating_sub(2),
    );

    f.render_widget(Clear, box_area);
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
    let body_h = inner.height as usize;
    let lines = help_lines(app);
    let total = lines.len();

    let key_w = lines.iter()
        .filter(|(k, _)| !k.is_empty() && !k.starts_with(':'))
        .map(|(k, _)| UnicodeWidthStr::width(k.as_str()))
        .max().unwrap_or(0).min(18);
    let ncols = (inner.width as usize / 44).max(1);
    let col_w = (inner.width as usize / ncols).max(1);
    let page = ncols * body_h;

    let mut scroll = 0usize;
    if let Overlay::Help { scroll: s } = &app.overlay {
        scroll = *s;
    }
    scroll = scroll.min(total.saturating_sub(page));

    for n in 0..ncols {
        let start = scroll + n * body_h;
        if start >= total { break; }
        let col_x = inner.x + (n * col_w) as u16;
        if col_x >= inner.x + inner.width { break; }
        let col_width = if n + 1 >= ncols {
            inner.width.saturating_sub((n * col_w) as u16)
        } else {
            col_w as u16
        };
        let mut col_lines: Vec<Line> = Vec::new();
        for (keys, desc) in lines.iter().enumerate().skip(start).take(body_h).map(|(_, item)| item) {
            if keys.is_empty() {
                col_lines.push(Line::from(Span::styled(
                    truncate_to_width(&format!("  {}", desc), col_width as usize),
                    Style::default().fg(crate::theme::color(app.theme.overlay_playing)).add_modifier(ratatui::style::Modifier::BOLD),
                )));
            } else {
                let keys_str = format!("  {:<w$} ", keys, w = key_w);
                let avail = col_width.saturating_sub(UnicodeWidthStr::width(keys_str.as_str()) as u16) as usize;
                let desc_trunc = truncate_to_width(desc, avail);
                col_lines.push(Line::from(vec![
                    Span::styled(keys_str, Style::default().fg(crate::theme::color(app.theme.overlay_key))),
                    Span::styled(desc_trunc, Style::default().fg(crate::theme::color(app.theme.dim))),
                ]));
            }
        }
        let para = Paragraph::new(col_lines);
        f.render_widget(para, Rect::new(col_x, inner.y, col_width, body_h as u16));
    }

    // Footer
    let more = scroll < total.saturating_sub(page);
    let footer_y = box_area.y + box_area.height.saturating_sub(1);
    let footer_text = if more {
        "↓ more (j/k) · esc close"
    } else {
        "esc close"
    };
    let footer = Line::from(Span::styled(
        truncate_to_width(footer_text, box_area.width as usize),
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
        let hay = format!("{} {}", a.name(), a.describe());
        if let Some(score) = p.score(nucleo_matcher::Utf32Str::new(&hay, &mut buf), &mut m) {
            out.push((*a, score));
        }
    }
    out.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.name().cmp(b.0.name())));
    out.truncate(max_rows);
    out
}

/// Draw the command palette (box above the hints line).
pub fn draw_palette(f: &mut Frame, area: Rect, app: &App) {
    let rows = palette_matches(app, match &app.overlay {
        Overlay::Palette { query, .. } => query,
        _ => "",
    }, 10);
    if rows.is_empty() {
        return;
    }
    let selected = match &app.overlay {
        Overlay::Palette { selected, .. } => *selected,
        _ => 0,
    };
    let box_width = area.width.saturating_sub(4).min(60);
    let box_height = (rows.len() + 2) as u16;
    let box_area = Rect::new(area.x + 2, area.y + area.height.saturating_sub(box_height + 1), box_width, box_height.min(area.height.saturating_sub(1)));
    f.render_widget(Clear, box_area);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(crate::theme::color(app.theme.overlay_border)))
        .title(Line::styled(" :  ", Style::default().fg(crate::theme::color(app.theme.section_header))));
    f.render_widget(block, box_area);

    let inner = Rect::new(box_area.x + 1, box_area.y + 1, box_area.width.saturating_sub(2), box_area.height.saturating_sub(2));
    let mut lines: Vec<Line> = Vec::new();
    for (i, (a, _)) in rows.iter().enumerate() {
        let keys: String = crate::action::key_labels(&app.keymap, *a).join(" ");
        let selected = i == selected;
        let fg = if selected { crate::theme::color(app.theme.overlay_selected) } else { crate::theme::color(app.theme.overlay_unselected) };
        lines.push(Line::from(vec![
            Span::styled(format!("{:<16}", a.name()), Style::default().fg(fg).add_modifier(ratatui::style::Modifier::BOLD)),
            Span::styled(format!("  {:<22}", a.describe()), Style::default().fg(crate::theme::color(app.theme.overlay_desc))),
            Span::styled(format!("  {}", keys), Style::default().fg(crate::theme::color(app.theme.search_hint))),
        ]));
    }
    let inner_h = inner.height as usize;
    let offset = selected.saturating_sub(inner_h.saturating_sub(1));
    let take = inner_h.saturating_sub(1); // reserve bottom row for the prompt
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

/// Draw the quit confirmation dialog (centered, dim backdrop).
pub fn draw_quit(f: &mut Frame, area: Rect, app: &App) {
    let w = area.width.saturating_sub(20).max(30);
    let h = 7;
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 3;
    let box_area = Rect::new(x, y, w, h);

    f.render_widget(Clear, box_area);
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
                .bg(crate::theme::bg(app.theme.search_bg))
                .add_modifier(ratatui::style::Modifier::BOLD),
        ),
        Span::styled(
            text_part,
            Style::default()
                .fg(crate::theme::color(app.theme.panel_fg))
                .bg(crate::theme::bg(app.theme.search_bg))
                .add_modifier(ratatui::style::Modifier::BOLD),
        ),
    ];
    let prompt = Line::from(spans);
    let row = Rect::new(area.x, area.y, area.width, 1);
    f.render_widget(
        Paragraph::new(prompt).style(Style::default().bg(crate::theme::bg(app.theme.search_bg))),
        row,
    );
}
