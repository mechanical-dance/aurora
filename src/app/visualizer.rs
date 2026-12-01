//! Visualizer: evolving aurora curtains in the art pane.
use super::*;

/// Pure pixel grid: brightness in 0..=1 for each (x, y) half-block pixel.
/// t is the animation clock. Curtains are layered vertical bands (slow sines
/// over x) with per-layer phase/speed/amp, brightness falling off toward the
/// top, so it is a pure function of (cols, prows, t).
pub(super) fn aurora_grid(cols: usize, prows: usize, t: f64) -> Vec<f32> {
    let mut out = Vec::with_capacity(cols * prows);
    if cols == 0 || prows == 0 { return out; }
    for y in 0..prows {
        let height_fade = 1.0 - (y as f64 / prows.max(1) as f64) * 0.75;
        for x in 0..cols {
            let mut intensity = 0.0f64;
            for layer in 0..4i32 {
                let speed = 0.16 + layer as f64 * 0.11;
                let phase = t * speed + layer as f64 * 1.9;
                let freq = 0.16 + layer as f64 * 0.015;
                let amp = cols as f64 * 0.07;
                let center = cols as f64 * (0.20 + layer as f64 * 0.20) + amp * (y as f64 * freq + phase).sin();
                let d = x as f64 - center;
                let sigma = 2.2 + layer as f64 * 0.9;
                intensity += (-(d * d) / (2.0 * sigma * sigma)).exp();
            }
            let v = (intensity * height_fade).clamp(0.0, 1.0);
            out.push(v as f32);
        }
    }
    out
}

impl App {
    /// Evolving aurora curtains in the art pane: layered vertical bands whose
    /// x-position drifts with slow sines, brightness falling off with height,
    /// colors from `gradient` shifted slowly over time. Frozen and dim while paused.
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
        let grid = aurora_grid(cols, prows, t);
        // Colour from the gradient, shifted slowly over time.
        let grad_shift = (t * 0.01).rem_euclid(1.0);

        let rgb = |c: (u8, u8, u8)| Color::Rgb(c.0, c.1, c.2);
        let bg = bg_opt.map(|(r, g, b)| Color::Rgb(r, g, b));

        let mut lines: Vec<Line> = Vec::new();
        for y in 0..rows {
            let mut spans: Vec<Span> = Vec::with_capacity(cols);
            for x in 0..cols {
                let py_top = 2 * y;
                let py_bot = 2 * y + 1;
                let top = {
                    let v = grid[py_top * cols + x] as f64;
                    pixel_color(v, py_top, prows, grad_shift, dim, &self.theme)
                };
                let bottom = {
                    let v = grid[py_bot * cols + x] as f64;
                    pixel_color(v, py_bot, prows, grad_shift, dim, &self.theme)
                };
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

/// Color for one pixel: gradient shifted slowly over time, brightness by the
/// grid value and the dim factor. None = empty sky.
fn pixel_color(v: f64, py: usize, prows: usize, grad_shift: f64, dim: f64, theme: &crate::theme::Theme) -> Option<(u8, u8, u8)> {
    if v <= 0.08 { return None; }
    let row_ratio = ((py as f32 / prows.max(1) as f32) + grad_shift as f32).rem_euclid(1.0);
    let grad = crate::theme::gradient(theme, row_ratio);
    let (gr, gg, gb) = match grad {
        ratatui::style::Color::Rgb(r, g, b) => (r, g, b),
        _ => (0, 0, 0),
    };
    let norm = (v * dim * 1.4).min(1.4);
    let cr = (gr as f64 * norm).min(255.0) as u8;
    let cg = (gg as f64 * norm).min(255.0) as u8;
    let cb = (gb as f64 * norm).min(255.0) as u8;
    Some((cr, cg, cb))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aurora_grid_has_cols_prows_entries_in_range() {
        let g = aurora_grid(32, 24, 1.0);
        assert_eq!(g.len(), 32 * 24);
        assert!(g.iter().all(|v| *v >= 0.0 && *v <= 1.0));
    }

    #[test]
    fn aurora_grid_differs_between_times() {
        let a = aurora_grid(32, 24, 0.0);
        let b = aurora_grid(32, 24, 5.0);
        assert_ne!(a, b, "t=0 and t=5 should produce different grids");
        assert!(a.iter().zip(b.iter()).any(|(x, y)| (x - y).abs() > 1e-3));
    }

    #[test]
    fn aurora_grid_never_panics_on_extreme_sizes() {
        for (cols, prows) in [(1usize, 1usize), (3, 2), (200, 60)] {
            let g = aurora_grid(cols, prows, 0.7);
            assert_eq!(g.len(), cols * prows);
        }
    }
}
