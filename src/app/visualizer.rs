//! Visualizer: animated ribbons in the art pane.
use super::*;
use std::collections::HashSet;

impl App {
    /// Animated aurora ribbons in the art pane: a living gradient sweep with
    /// faint twinkling stars. Frozen and dim while paused.
    pub(super) fn draw_visualizer(&self, f: &mut Frame, area: Rect, playing: bool) {
        let cols = area.width as usize;
        let rows = area.height as usize;
        if cols == 0 || rows == 0 { return; }

        let t = if playing {
            self.anim_start.elapsed().as_secs_f64() * 1.4
        } else {
            1.8 // frozen phase
        };
        let dim: f64 = if playing { 1.0 } else { 0.45 };

        let bg_opt = self.theme.visualizer_bg;
        let inner = area;
        f.render_widget(ratatui::widgets::Clear, inner);

        let prows = rows * 2;
        let stars: HashSet<(usize, usize)> = {
            let mut v = HashSet::new();
            let n = (cols * prows / 12).max(1);
            for i in 0..n as u64 {
                let seed = i.wrapping_mul(2_654_435_761).wrapping_add(123_456_789);
                let xx = (seed % cols as u64) as usize;
                let yy = ((seed / 7) % prows as u64) as usize;
                v.insert((xx, yy));
            }
            v
        };

        let rgb = |c: (u8, u8, u8)| Color::Rgb(c.0, c.1, c.2);
        let bg = bg_opt.map(|(r, g, b)| Color::Rgb(r, g, b));

        let mut lines: Vec<Line> = Vec::new();
        for y in 0..rows {
            let mut spans: Vec<Span> = Vec::with_capacity(cols);
            for x in 0..cols {
                let top = aurora_pixel(x, 2 * y, prows, t, dim, stars.contains(&(x, 2 * y)), &self.theme);
                let bottom = aurora_pixel(x, 2 * y + 1, prows, t, dim, stars.contains(&(x, 2 * y + 1)), &self.theme);
                let span = match (top, bottom) {
                    (None, None) => match bg {
                        Some(g) => Span::styled(" ", Style::default().bg(g)),
                        None => Span::raw(" "),
                    },
                    (Some(a), None) => match bg {
                        Some(g) => Span::styled("▀", Style::default().fg(rgb(a)).bg(g)),
                        None => Span::styled("▀", Style::default().fg(rgb(a))),
                    },
                    (None, Some(b)) => match bg {
                        Some(g) => Span::styled("▄", Style::default().fg(rgb(b)).bg(g)),
                        None => Span::styled("▄", Style::default().fg(rgb(b))),
                    },
                    (Some(a), Some(b)) => Span::styled("▀", Style::default().fg(rgb(a)).bg(rgb(b))),
                };
                spans.push(span);
            }
            lines.push(Line::from(spans));
        }
        let inner_widget = Paragraph::new(lines);
        f.render_widget(inner_widget, inner);
    }
}

/// Aurora color at column x, half-row py; None = empty sky.
fn aurora_pixel(x: usize, py: usize, prows: usize, t: f64, dim: f64, star: bool, theme: &crate::theme::Theme) -> Option<(u8, u8, u8)> {
    // aurora ribbons: 3 bands
    let mut intensity = 0.0f64;
    for band in 0..3i32 {
        let phase = t * (0.5 + band as f64 * 0.33) + band as f64 * 1.7;
        let amp = prows as f64 * (0.18 + band as f64 * 0.12);
        let freq = 0.16 + band as f64 * 0.05;
        let center = prows as f64 / 2.0 + (band as f64 - 1.0) * 4.0;
        let wave = center - amp * (x as f64 * freq + phase).sin();
        let d = (py as f64 - wave).abs();
        let sigma = (1.6 + band as f64 * 0.8) * 2.0;
        intensity += (-(d * d) / (2.0 * sigma * sigma)).exp();
    }
    if intensity > 0.08 {
        // Colour by pixel row height: rows at the bottom run low → mid →
        // high up the pane.
        let row_ratio = py as f32 / prows.max(1) as f32;
        let grad = crate::theme::gradient(theme, row_ratio);
        let (gr, gg, gb) = match grad {
            ratatui::style::Color::Rgb(r, g, b) => (r, g, b),
            _ => (0, 0, 0),
        };
        let norm = (intensity.min(1.4) / 1.4) * dim;
        let cr = (gr as f64 * norm * 1.4).min(255.0) as u8;
        let cg = (gg as f64 * norm * 1.4).min(255.0) as u8;
        let cb = (gb as f64 * norm * 1.4).min(255.0) as u8;
        return Some((cr, cg, cb));
    }
    if star {
        let tw = (t * 0.7 + x as f64 * 0.3 + py as f64 * 0.075).sin().abs();
        let bright = (35.0 + tw * 75.0) * dim;
        let r = bright.min(255.0) as u8;
        let g = (bright * 1.1).min(255.0) as u8;
        let b = (bright * 1.4).min(255.0) as u8;
        return Some((r, g, b));
    }
    None
}
