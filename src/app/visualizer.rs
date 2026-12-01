//! Visualizer: aurora curtains in the art pane — vertical bands of green
//! light that sway slowly, fading to violet at the top, over a dark navy sky
//! with twinkling stars. The curtains are bright green at the bottom (the
//! classic aurora colour) and cool violet at the top. Frozen and dim
//! while paused.
use super::*;

/// Dark night-sky colour behind the curtains (overridden by `visualizer_bg`).
const SKY: (u8, u8, u8) = (7, 11, 26);
/// Bright aurora green at the bottom of a curtain.
const GREEN: (u8, u8, u8) = (74, 236, 138);
/// Cool violet at the top of a curtain.
const VIOLET: (u8, u8, u8) = (152, 92, 224);
/// Extra bright core mixed into the middle of a curtain.
const CORE: (u8, u8, u8) = (120, 255, 170);

fn mix_rgb(a: (u8, u8, u8), b: (u8, u8, u8), t: f64) -> (u8, u8, u8) {
    let t = t.clamp(0.0, 1.0);
    (
        (a.0 as f64 + (b.0 as f64 - a.0 as f64) * t).round() as u8,
        (a.1 as f64 + (b.1 as f64 - a.1 as f64) * t).round() as u8,
        (a.2 as f64 + (b.2 as f64 - a.2 as f64) * t).round() as u8,
    )
}

/// Pure brightness grid (0..=1) per half-block pixel, (cols, prows).
/// `t` is the animation clock. Four vertical curtain bands per column, each a
/// gaussian in x whose centre drifts slowly with the clock, its edge wobbling
/// more toward the top, and brightness falling off toward the top row —
/// so the whole thing is a pure function of (cols, prows, t).
pub(super) fn aurora_grid(cols: usize, prows: usize, t: f64) -> Vec<f32> {
    let mut out = Vec::with_capacity(cols * prows);
    if cols == 0 || prows == 0 { return out; }
    for y in 0..prows {
        // Bright at the bottom, fainter toward the top.
        let height_fade = (y as f64 / prows as f64).powf(1.35);
        for x in 0..cols {
            let mut intensity = 0.0f64;
            for layer in 0..4i32 {
                let li = layer as f64;
                let speed = 0.13 + li * 0.09;
                let drift = (t * speed * 0.6 + li * 1.9).sin() * cols as f64 * 0.14;
                // Curtain edge sways more as you go up.
                let wobble = (y as f64 * 0.22 + t * 0.45 + li * 2.0).sin() * cols as f64 * 0.045;
                let center = cols as f64 * (0.18 + li * 0.21) + drift + wobble;
                let d = x as f64 - center;
                let sigma = cols as f64 * (0.045 + li * 0.012) + 1.6;
                intensity += (-(d * d) / (2.0 * sigma * sigma)).exp();
            }
            // Vertical rays inside the curtains — thin bright streaks.
            let ray = (x as f64 * 0.85 + t * 0.7).sin() * 0.5 + 0.5;
            intensity *= 0.72 + 0.28 * ray;
            let v = (intensity * height_fade).clamp(0.0, 1.0);
            out.push(v as f32);
        }
    }
    out
}

/// Deterministic star in one half-block pixel: a small hash of the pixel's
/// position (< ~3% of cells hold a star) plus a gentle twinkle. None for
/// empty sky. Independent of the curtain grid — stars come from the hash.
pub(super) fn star_color(x: usize, y: usize, t: f64) -> Option<(u8, u8, u8)> {
    let h = ((x as u64).wrapping_mul(0x9E3779B97F4A7C15)
        ^ (y as u64).wrapping_mul(0xC2B2AE3D27D4EB4F))
        .wrapping_mul(0x85EBCA6B);
    let h = h ^ (h >> 29);
    if !h.is_multiple_of(32) { return None; }
    let phase = (h >> 9) as f64;
    let twinkle = (t * (0.6 + (h & 7) as f64 * 0.35) + phase).sin().abs();
    let b = 0.35 + 0.65 * twinkle; // twinkle between 0.35 and 1.0
    Some(((190.0 * b) as u8, (210.0 * b) as u8, (255.0 * b) as u8))
}

impl App {
    /// Aurora curtains in the art pane: four layered vertical bands of green
    /// light fading to violet at the top, over a dark navy sky with twinkling
    /// stars. Frozen and dim while paused.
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

        let inner = area;
        f.render_widget(ratatui::widgets::Clear, inner);

        let prows = rows * 2;
        let grid = aurora_grid(cols, prows, t);

        let rgb = |c: (u8, u8, u8)| Color::Rgb(c.0, c.1, c.2);
        let bg = self.theme.visualizer_bg.or(Some(SKY)).map(rgb);

        let mut lines: Vec<Line> = Vec::new();
        for y in 0..rows {
            let mut spans: Vec<Span> = Vec::with_capacity(cols);
            for x in 0..cols {
                let py_top = 2 * y;
                let py_bot = 2 * y + 1;
                let top = pixel_color(grid[py_top * cols + x] as f64, py_top, prows, x, t, dim);
                let bottom = pixel_color(grid[py_bot * cols + x] as f64, py_bot, prows, x, t, dim);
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

/// Color for one half-block pixel. Curtains: coloured haze of green toward
/// the bottom, violet toward the top, mixed with the sky. Elsewhere: a star
/// if one lives here. None = dark empty sky (the bg fills it).
fn pixel_color(v: f64, py: usize, prows: usize, x: usize, t: f64, dim: f64) -> Option<(u8, u8, u8)> {
    let v = v * dim;
    if v > 0.06 {
        let h_from_bottom = py as f64 / prows.max(1) as f64; // 0 at top, 1 at bottom
        let col = mix_rgb(VIOLET, GREEN, h_from_bottom.powf(0.85));
        // Core of the curtain gets brighter and whiter.
        let col = mix_rgb(col, CORE, v.min(1.0) * 0.45);
        return Some(mix_rgb(SKY, col, v.min(1.0)));
    }
    star_color(x, py, t)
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
    fn aurora_grid_bright_at_bottom_dimmer_at_top() {
        let g = aurora_grid(32, 24, 1.0);
        let avg = |rows: std::ops::Range<usize>| {
            let mut sum = 0.0;
            for y in rows.clone() {
                for x in 0..32 {
                    sum += g[y * 32 + x] as f64;
                }
            }
            sum / (rows.len() * 32) as f64
        };
        let bottom = avg(16..24);
        let top = avg(0..8);
        assert!(bottom > top, "bottom rows ({bottom}) should be brighter than top rows ({top})");
    }

    #[test]
    fn aurora_grid_never_panics_on_extreme_sizes() {
        for (cols, prows) in [(1usize, 1usize), (3, 2), (200, 60)] {
            let g = aurora_grid(cols, prows, 0.7);
            assert_eq!(g.len(), cols * prows);
        }
    }

    #[test]
    fn star_color_is_deterministic() {
        let a = star_color(10, 7, 1.3);
        let b = star_color(10, 7, 1.3);
        assert_eq!(a, b);
    }

    #[test]
    fn star_color_holds_about_3_percent_of_cells() {
        let mut stars = 0;
        let total = 32 * 24;
        for y in 0..24 {
            for x in 0..32 {
                if star_color(x, y, 0.5).is_some() { stars += 1; }
            }
        }
        let rate = stars as f64 / total as f64;
        assert!(rate > 0.01 && rate < 0.08, "expected ~3% stars, got {rate} ({stars}/{total})");
    }

    #[test]
    fn star_color_is_blue_white() {
        for y in 0..24 {
            for x in 0..32 {
                if let Some((r, g, b)) = star_color(x, y, 0.5) {
                    assert!(b >= g && g >= r, "stars should be blue-white: ({r},{g},{b})");
                    assert!(b > 0, "stars should be bright");
                }
            }
        }
    }
}
