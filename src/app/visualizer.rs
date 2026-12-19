//! Visualizer: aurora curtains in the art pane — vertical bands of swaying
//! light over a dark navy sky with twinkling stars. The curtains are violet
//! at the top, teal through the middle and bright green at the bottom, with
//! magenta streaks drifting slowly across the width. Frozen and dim
//! while paused.
use super::*;

/// Dark night-sky colour behind the curtains (overridden by `visualizer_bg`).
const SKY: (u8, u8, u8) = (7, 11, 26);
/// Bright aurora green at the bottom of a curtain.
const GREEN: (u8, u8, u8) = (74, 236, 138);
/// Cool violet at the top of a curtain.
const VIOLET: (u8, u8, u8) = (152, 92, 224);
/// Magenta streaks drifting slowly across the width.
const MAGENTA: (u8, u8, u8) = (226, 96, 240);
/// Warm yellow-green accent glowing through the green base.
const LIME: (u8, u8, u8) = (190, 240, 110);
/// Deep blue accent for the mid-sky band.
const DEEP_BLUE: (u8, u8, u8) = (70, 110, 255);
/// Aqua-cyan as a second low-intensity accent.
const AQUA: (u8, u8, u8) = (80, 235, 220);
/// Extra bright core mixed into the middle of a curtain.
const CORE: (u8, u8, u8) = (170, 255, 200);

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
fn seed_offset(seed: u64) -> f64 {
    // Per-session phase offset in radians, decoupled from the clock.
    ((seed.wrapping_mul(0x9E3779B97F4A7C15)) >> 16) as f64 * 0.001
}

pub(super) fn aurora_grid(cols: usize, prows: usize, t: f64, seed: u64) -> Vec<f32> {
    let s = seed_offset(seed);
    let mut out = Vec::with_capacity(cols * prows);
    if cols == 0 || prows == 0 { return out; }
    for y in 0..prows {
        for x in 0..cols {
            // Each column gets a different curtain top that drifts slowly,
            // so curtains don't share one straight max height.
            let top_y = prows as f64
                * (0.06 + 0.30 * (0.5 + 0.5 * (x as f64 * 0.09 + t * 0.13 + s * 0.31).sin())
                    + 0.14 * (x as f64 * 0.23 - t * 0.19 + s * 0.17).sin().abs());
            // Orientation: band normal angle sweeps 0 (vertical) -> 90°
            // (horizontal) -> back, so the field morphs through diagonals and
            // arcs along the way. Circular rings appear near the diagonal.
            let angle = (0.17 + 0.66 * (0.5 + 0.5 * (t * 0.045 - 0.7 + s * 0.23).sin())) * std::f64::consts::FRAC_PI_2;
            let vert_w = (1.0 - angle / (std::f64::consts::FRAC_PI_2)).clamp(0.0, 1.0);
            let height_fade = ((y as f64 - top_y) / (prows as f64 - top_y).max(1.0))
                .clamp(0.0, 1.0)
                .powf(1.35);
            let height_fade = height_fade * vert_w + (1.0 - vert_w);
            let mut intensity = 0.0f64;
            let norm = (cols as f64).max(prows as f64);
            // Bands breathe: thickness shrinks and expands over a slow cycle.
            let breathe = 0.75 + 0.35 * (t * 0.21 + s * 0.11).sin();
            for layer in 0..4i32 {
                let li = layer as f64;
                let th_i = angle + (li - 1.5) * 0.08;
                let ct_i = th_i.cos();
                let st_i = th_i.sin();
                let u_i = x as f64 * ct_i + y as f64 * st_i;
                let v_i = (-(x as f64)) * st_i + y as f64 * ct_i;
                let speed = 0.13 + li * 0.09;
                let drift = (t * speed * 0.6 + li * 1.9 + s * 0.37).sin() * norm * 0.14;
                let sweep = (t * (0.05 + li * 0.02) + li * 1.1 + s * 0.13).sin() * norm * 0.10;
                // Bands bow along their length; bowing is small near-vertical
                // (columns) and strong near-horizontal (veil arcs).
                let curvature = (0.15 + (t * 0.05 + li * 2.3 + s * 0.41).sin().abs() * 1.0) * angle.min(std::f64::consts::FRAC_PI_2) / std::f64::consts::FRAC_PI_2;
                let v_center = norm * 0.5;
                let center = norm * (0.10 + li * 0.30) + drift + sweep
                    + curvature * (v_i - v_center).powi(2) / norm;
                let d = u_i - center;
                let sigma = norm * (0.085 + li * 0.018) * breathe + 2.4 * (1.0 + (1.0 - angle / (std::f64::consts::FRAC_PI_2 * 0.9)).clamp(0.0, 1.0) * 1.5);
                intensity += (-(d * d) / (2.0 * sigma * sigma)).exp();
            }
            // Circular ring bursts near the diagonal, drifting over time.
            let ring_w = 0.38 * (angle * 2.0 / std::f64::consts::FRAC_PI_2).sin().clamp(0.0, 1.0);
            if ring_w > 0.02 {
                let cxr = cols as f64 * (0.5 + 0.30 * (t * 0.06 + s * 0.31).sin());
                let cyr = prows as f64 * (0.42 + 0.30 * (t * 0.08 + s * 0.19).cos());
                let r_ring = norm * (0.30 + 0.12 * (t * 0.11 + s * 0.13).sin());
                let dist = ((x as f64 - cxr).powi(2) + (y as f64 - cyr).powi(2)).sqrt();
                let sigma_ring = norm * 0.10;
                let band = (-((dist - r_ring) * (dist - r_ring)) / (2.0 * sigma_ring * sigma_ring)).exp();
                intensity += band * ring_w;
            }
            // Horizontal wavefronts sweeping across the field.
            let wavefront = (x as f64 * 0.045 - t * 1.05 + s * 0.17).sin() * 0.5 + 0.5;
            // Vertical rays inside the curtains — thin bright streaks.
            let ray = (x as f64 * 0.55 + y as f64 * 0.55 + t * 0.7 + s * 0.21).sin() * 0.5 + 0.5;
            intensity *= (0.72 + 0.28 * ray) * (0.82 + 0.30 * wavefront);
            let v = (intensity * height_fade).clamp(0.0, 1.0);
            out.push(v as f32);
        }
    }
    out
}

/// Deterministic star in one half-block pixel: a small hash of the pixel's
/// position (< ~3% of cells hold a star) plus a gentle twinkle. None for
/// empty sky. Independent of the curtain grid — stars come from the hash.
pub(super) fn star_color(x: usize, y: usize, t: f64, seed: u64) -> Option<(u8, u8, u8)> {
    let s = seed_offset(seed);
    let h = ((x as u64).wrapping_mul(0x9E3779B97F4A7C15)
        ^ (y as u64).wrapping_mul(0xC2B2AE3D27D4EB4F))
        .wrapping_mul(0x85EBCA6B);
    let h = h ^ (h >> 29) ^ (seed as u64).wrapping_mul(0x9E3779B97F4A7C15);
    if !h.is_multiple_of(32) { return None; }
    let phase = (h >> 9) as f64;
    let twinkle = (t * (0.6 + (h & 7) as f64 * 0.35) + phase + s).sin().abs();
    let b = 0.35 + 0.65 * twinkle; // twinkle between 0.35 and 1.0
    Some(((190.0 * b) as u8, (210.0 * b) as u8, (255.0 * b) as u8))
}

impl App {
    /// Visualizer dispatch on `visualizer_style`: the original ribbon
    /// visualizer ("waves", pre-rework) or the aurora curtains ("aurora",
    /// the current default). "highres" is handled by the kitty graphics
    /// path in draw.rs, not here.
    pub(super) fn draw_visualizer(&mut self, f: &mut Frame, area: Rect, playing: bool) {
        match self.visualizer_style.as_str() {
            "waves" => self.draw_waves(f, area, playing),
            _ => self.draw_aurora(f, area, playing),
        }
    }

    /// Aurora curtains in the art pane: four layered vertical bands over a
    /// dark navy sky with twinkling stars. Frozen and dim while paused.
    fn draw_aurora(&mut self, f: &mut Frame, area: Rect, playing: bool) {
        let cols = area.width as usize;
        let rows = area.height as usize;
        if cols == 0 || rows == 0 { return; }

        let t = if playing {
            self.anim_start.elapsed().as_secs_f64() * 1.4
        } else {
            1.8 // frozen phase
        };
        let dim: f64 = if playing { 1.0 } else { 0.45 };

        let tick = (t * 20.0) as u64;
        let hit = self.vis_cache.as_ref().is_some_and(|(c, r, p, tk, _)| *c == cols && *r == rows && *p == playing && *tk == tick);
        let lines = if hit {
            self.vis_cache.as_ref().unwrap().4.clone()
        } else {
            let lines = self.build_aurora_lines(area, t, dim, cols, rows);
            self.vis_cache = Some((cols, rows, playing, tick, lines.clone()));
            lines
        };
        f.render_widget(ratatui::widgets::Clear, area);
        f.render_widget(ratatui::widgets::Paragraph::new(lines), area);
    }

    /// Build the half-block aurora lines (cache-miss path for draw_aurora).
    fn build_aurora_lines(&self, _area: Rect, t: f64, dim: f64, cols: usize, rows: usize) -> Vec<Line<'static>> {
        let prows = rows * 2;
        let grid = aurora_grid(cols, prows, t, self.aurora_seed);

        let rgb = |c: (u8, u8, u8)| Color::Rgb(c.0, c.1, c.2);
        let bg = self.theme.visualizer_bg.or(Some(SKY)).map(rgb);

        let mut lines: Vec<Line> = Vec::new();
        for y in 0..rows {
            let mut spans: Vec<Span> = Vec::with_capacity(cols);
            for x in 0..cols {
                let py_top = 2 * y;
                let py_bot = 2 * y + 1;
                let top = pixel_color(grid[py_top * cols + x] as f64, py_top, prows, x, t, dim, self.aurora_seed);
                let bottom = pixel_color(grid[py_bot * cols + x] as f64, py_bot, prows, x, t, dim, self.aurora_seed);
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
        lines
    }

    /// The original ribbon visualizer (pre-rework): three sweeping bands of
    /// theme-gradient light with faint twinkling stars. Frozen and dim
    /// while paused.
    fn draw_waves(&mut self, f: &mut Frame, area: Rect, playing: bool) {
        let cols = area.width as usize;
        let rows = area.height as usize;
        if cols == 0 || rows == 0 { return; }

        let t = if playing {
            self.anim_start.elapsed().as_secs_f64() * 1.4
        } else {
            1.8 // frozen phase
        };
        let dim: f64 = if playing { 1.0 } else { 0.45 };

        let tick = (t * 20.0) as u64;
        let hit = self.vis_cache.as_ref().is_some_and(|(c, r, p, tk, _)| *c == cols && *r == rows && *p == playing && *tk == tick);
        let lines = if hit {
            self.vis_cache.as_ref().unwrap().4.clone()
        } else {
            let lines = self.build_waves_lines(t, dim, cols, rows);
            self.vis_cache = Some((cols, rows, playing, tick, lines.clone()));
            lines
        };

        let inner = area;
        let mut themed_theme = self.theme.clone();
        themed_theme.background = self.theme.visualizer_bg.or(self.theme.background);
        crate::overlay::clear_themed(f, inner, &themed_theme);
        f.render_widget(Paragraph::new(lines), inner);
    }

    /// Build the waves lines (cache-miss path for draw_waves).
    fn build_waves_lines(&self, t: f64, dim: f64, cols: usize, rows: usize) -> Vec<Line<'static>> {
        let bg_opt = self.theme.visualizer_bg;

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
        lines
    }

    /// High-resolution aurora: render a real-pixel image of the aurora into
    /// the art pane (kitty graphics backend only). Sets `aurora_image` /
    /// `aurora_want` / `aurora_dirty`; flush_kitty transmits it.
    ///
    /// Re-renders at most every 130 ms while playing (the animation should
    /// track the heartbeat throttle), or immediately on size change.
    pub(super) fn draw_highres_visualizer(&mut self, f: &mut Frame, area: Rect, playing: bool) {
        crate::overlay::clear_themed(f, area, &self.theme);
        let (cw, ch) = self.picker.font_size();
        let pw = (area.width as usize).saturating_mul(cw.max(1) as usize).max(1);
        let ph = (area.height as usize).saturating_mul(ch.max(1) as usize).max(1);
        // Cap the render size so its longest side is at most 420 px — kitty
        // scales the placement to the c=/r= cell rect anyway, so a larger
        // image is pure wasted work (render + PNG encode + base64).
        let max_side = pw.max(ph);
        let (rw, rh) = if max_side > 420 {
            let scale = 420.0 / max_side as f64;
            (
                (pw as f64 * scale).round().max(1.0) as usize,
                (ph as f64 * scale).round().max(1.0) as usize,
            )
        } else {
            (pw, ph)
        };
        let size_key = format!("{rw}x{rh}");
        let size_changed = self.aurora_sent_key.as_deref() != Some(size_key.as_str());
        let playing_changed = self.aurora_last_playing != Some(playing);
        let cadence_due = self.aurora_last_render
            .map(|ts| ts.elapsed() >= std::time::Duration::from_millis(130))
            .unwrap_or(true);
        if size_changed || playing_changed || (playing && cadence_due) {
            let t = if playing {
                self.anim_start.elapsed().as_secs_f64() * 1.4
            } else {
                1.8
            };
            // Paused = frozen frame, dimmed (like the half-block styles).
            let dim = if playing { 1.0 } else { 0.45 };
            self.aurora_image = Some(render_aurora_image(rw, rh, t, dim, self.aurora_seed));
            self.aurora_last_render = Some(std::time::Instant::now());
            self.aurora_last_playing = Some(playing);
            self.aurora_dirty = true;
        }
        self.aurora_want = Some(area);
    }
}

/// Aurora color at column x, half-row py; None = empty sky. (Waves style.)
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

/// Render the aurora at pixel resolution (the "highres" style, shown via
/// kitty graphics). Pure function of (width, height, t).
///
/// Same curtain math as `aurora_grid`, scaled to pixels: four gaussian
/// bands drifting in x, a height gradient strongest at the bottom,
/// magenta streaks drifting across width, core glow, and ~3% twinkle stars.
/// `dim` scales the curtain intensity toward the sky (1.0 = full, 0.45 =
/// paused); stars stay bright so the frame does not black out when paused.
pub(super) fn render_aurora_image(w: usize, h: usize, t: f64, dim: f64, seed: u64) -> image::DynamicImage {
    let s = seed_offset(seed);
    let mut img = image::RgbaImage::new(w.max(1) as u32, h.max(1) as u32);
    if w == 0 || h == 0 { return image::DynamicImage::ImageRgba8(img); }
    for y in 0..h {
        for x in 0..w {
            let top_frac = 0.06
                + 0.30 * (0.5 + 0.5 * (x as f64 * 0.0022 + t * 0.13).sin())
                + 0.14 * (x as f64 * 0.0056 - t * 0.19).sin().abs();
            let angle = (0.17 + 0.66 * (0.5 + 0.5 * (t * 0.045 - 0.7 + s * 0.23).sin())) * std::f64::consts::FRAC_PI_2;
            let vert_w = (1.0 - angle / std::f64::consts::FRAC_PI_2).clamp(0.0, 1.0);
            let height_fade = ((y as f64 / h as f64) - top_frac)
                / (1.0 - top_frac).max(0.05);
            let height_fade = height_fade.clamp(0.0, 1.0).powf(1.35);
            let height_fade = height_fade * vert_w + (1.0 - vert_w);
            let mut intensity = 0.0f64;
            let norm = (w as f64).max(h as f64);
            let breathe = 0.75 + 0.35 * (t * 0.21 + s * 0.11).sin();
            for layer in 0..4i32 {
                let li = layer as f64;
                let th_i = angle + (li - 1.5) * 0.08;
                let ct_i = th_i.cos();
                let st_i = th_i.sin();
                let u_i = x as f64 * ct_i + y as f64 * st_i;
                let v_i = (-(x as f64)) * st_i + y as f64 * ct_i;
                let speed = 0.13 + li * 0.09;
                let drift = (t * speed * 0.6 + li * 1.9 + s * 0.37).sin() * norm * 0.14;
                let sweep = (t * (0.05 + li * 0.02) + li * 1.1 + s * 0.13).sin() * norm * 0.10;
                let curvature = (0.15 + (t * 0.05 + li * 2.3 + s * 0.41).sin().abs() * 1.0) * angle.min(std::f64::consts::FRAC_PI_2) / std::f64::consts::FRAC_PI_2;
                let v_center = norm * 0.5;
                let center = norm * (0.10 + li * 0.30) + drift + sweep
                    + curvature * (v_i - v_center).powi(2) / norm;
                let d = u_i - center;
                // Sigma scales with image size so curtains look the same at
                // any resolution.
                let sigma = norm * (0.085 + li * 0.018) * breathe + 2.4 * (norm / 50.0) * (1.0 + (1.0 - angle / (std::f64::consts::FRAC_PI_2 * 0.9)).clamp(0.0, 1.0) * 1.5);
                intensity += (-(d * d) / (2.0 * sigma * sigma)).exp();
            }
            // Circular ring bursts near the diagonal.
            let ring_w = 0.38 * (angle * 2.0 / std::f64::consts::FRAC_PI_2).sin().clamp(0.0, 1.0);
            if ring_w > 0.02 {
                let cxr = w as f64 * (0.5 + 0.30 * (t * 0.06 + s * 0.31).sin());
                let cyr = h as f64 * (0.42 + 0.30 * (t * 0.08 + s * 0.19).cos());
                let r_ring = norm * (0.30 + 0.12 * (t * 0.11 + s * 0.13).sin());
                let dist = ((x as f64 - cxr).powi(2) + (y as f64 - cyr).powi(2)).sqrt();
                let sigma_ring = norm * 0.10;
                let band = (-((dist - r_ring) * (dist - r_ring)) / (2.0 * sigma_ring * sigma_ring)).exp();
                intensity += band * ring_w;
            }
            let wavefront = (x as f64 * 0.012 - t * 1.05 + s * 0.17).sin() * 0.5 + 0.5;
            let ray = (x as f64 * 0.045 + y as f64 * 0.035 + t * 0.7 + s * 0.21).sin() * 0.5 + 0.5;
            intensity *= (0.72 + 0.28 * ray) * (0.82 + 0.30 * wavefront);
            let v = (intensity * height_fade).clamp(0.0, 1.0) * dim;
            let col = if v > 0.05 {
                let h_ratio = y as f64 / h.max(1) as f64;
                // violet -> teal -> green base by height
                let base = if h_ratio < 0.5 {
                    mix_rgb(VIOLET, DEEP_BLUE, h_ratio * 2.0)
                } else if h_ratio < 0.75 {
                    mix_rgb(DEEP_BLUE, AQUA, (h_ratio - 0.5) * 4.0)
                } else {
                    mix_rgb(AQUA, GREEN, (h_ratio - 0.75) * 4.0)
                };
                let wave = (x as f64 * 0.012 + t * 0.22 + s * 0.27).sin().abs();
                // Rotating accent sweeping horizontally — cyan/magenta/violet.
                let accent = (x as f64 * 0.004 - t * 0.31 + s * 0.11).sin() * 0.5 + 0.5;
                let accent_col = if accent > 0.66 { MAGENTA } else if accent > 0.33 { AQUA } else { VIOLET };
                let mut c = mix_rgb(base, MAGENTA, wave * 0.26 * (1.0 - h_ratio * 0.5));
                c = mix_rgb(c, accent_col, accent * 0.42);
                // Subtle lime only at the very bottom of the curtain.
                let lime = h_ratio * h_ratio * 0.35;
                c = mix_rgb(c, LIME, lime * (0.4 + 0.6 * wave) * 0.35);
                c = mix_rgb(c, CORE, v.min(1.0) * 0.40);
                mix_rgb(SKY, c, v.min(1.0))
            } else {
                star_pixel(x, y, t, seed).unwrap_or(SKY)
            };
            img.put_pixel(x as u32, y as u32, image::Rgba([col.0, col.1, col.2, 255]));
        }
    }
    image::DynamicImage::ImageRgba8(img)
}

/// Star color at pixel (x, y); None = not a star location. Same twinkle as
/// the half-block style, computed at pixel scale.
fn star_pixel(x: usize, y: usize, t: f64, seed: u64) -> Option<(u8, u8, u8)> {
    let s = seed_offset(seed);
    let bx = x / 3;
    let by = y / 3;
    let hash = (bx as u64).wrapping_mul(1_103_515_245)
        .wrapping_add((by as u64).wrapping_mul(2_364_713_761))
        ^ (seed as u64).wrapping_mul(0x9E3779B97F4A7C15);
    if !hash.is_multiple_of(32) {
        return None;
    }
    let tw = (t * 0.7 + x as f64 * 0.3 + y as f64 * 0.075 + s).sin().abs();
    let bright = 35.0 + tw * 75.0;
    let r = bright.min(255.0) as u8;
    let g = (bright * 1.1).min(255.0) as u8;
    let b = (bright * 1.4).min(255.0) as u8;
    Some((r, g, b))
}

// Color for one half-block pixel. Curtains: violet up top, teal through the
/// middle, green at the bottom, with magenta streaks drifting across the
/// width, mixed with the sky. Elsewhere: a star if one lives here.
/// None = dark empty sky (the bg fills it).
fn pixel_color(v: f64, py: usize, prows: usize, x: usize, t: f64, dim: f64, seed: u64) -> Option<(u8, u8, u8)> {
    let s = seed_offset(seed);
    let v = v * dim;
    if v > 0.06 {
        let h = py as f64 / prows.max(1) as f64; // 0 at top, 1 at bottom
        // Base gradient: violet -> teal -> green, bright at the bottom.
        let base = if h < 0.5 {
            mix_rgb(VIOLET, DEEP_BLUE, h * 2.0)
        } else if h < 0.75 {
            mix_rgb(DEEP_BLUE, AQUA, (h - 0.5) * 4.0)
        } else {
            mix_rgb(AQUA, GREEN, (h - 0.75) * 4.0)
        };
        // Cyan-magenta-lime accent wave sweeping horizontally (stronger near the top).
        let wave = (x as f64 * 0.09 + t * 0.22 + s * 0.27).sin().abs();
        let accent = (x as f64 * 0.031 - t * 0.31 + s * 0.11).sin() * 0.5 + 0.5;
        let accent_col = if accent > 0.66 { MAGENTA } else if accent > 0.33 { AQUA } else { VIOLET };
        let col = mix_rgb(base, MAGENTA, wave * 0.26 * (1.0 - h * 0.5));
        let col = mix_rgb(col, accent_col, accent * 0.42);
        // Subtle lime only at the very bottom of the curtain.
        let lime = h * h * 0.35;
        let col = mix_rgb(col, LIME, lime * (0.4 + 0.6 * wave) * 0.35);
        // Core of the curtain gets brighter and whiter.
        let col = mix_rgb(col, CORE, v.min(1.0) * 0.40);
        return Some(mix_rgb(SKY, col, v.min(1.0)));
    }
    star_color(x, py, t, seed)
}

#[cfg(test)]
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aurora_grid_has_cols_prows_entries_in_range() {
        let g = aurora_grid(32, 24, 1.0, 0);
        assert_eq!(g.len(), 32 * 24);
        assert!(g.iter().all(|v| *v >= 0.0 && *v <= 1.0));
    }

    #[test]
    fn aurora_grid_differs_by_seed() {
        let a = aurora_grid(32, 24, 1.0, 0);
        let b = aurora_grid(32, 24, 1.0, 12345);
        assert_ne!(a, b, "different seeds should produce different grids");
    }

    fn aurora_grid_differs_between_times() {
        let a = aurora_grid(32, 24, 0.0, 0);
        let b = aurora_grid(32, 24, 5.0, 0);
        assert_ne!(a, b, "t=0 and t=5 should produce different grids");
        assert!(a.iter().zip(b.iter()).any(|(x, y)| (x - y).abs() > 1e-3));
    }

    #[test]
    fn aurora_grid_bright_at_bottom_dimmer_at_top() {
        let g = aurora_grid(32, 24, 1.0, 0);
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
            let g = aurora_grid(cols, prows, 0.7, 0);
            assert_eq!(g.len(), cols * prows);
        }
    }

    #[test]
    fn star_color_is_deterministic() {
        let a = star_color(10, 7, 1.3, 0);
        let b = star_color(10, 7, 1.3, 0);
        assert_eq!(a, b);
    }

    #[test]
    fn star_color_holds_about_3_percent_of_cells() {
        let mut stars = 0;
        let total = 32 * 24;
        for y in 0..24 {
            for x in 0..32 {
                if star_color(x, y, 0.5, 0).is_some() { stars += 1; }
            }
        }
        let rate = stars as f64 / total as f64;
        assert!(rate > 0.01 && rate < 0.08, "expected ~3% stars, got {rate} ({stars}/{total})");
    }

    #[test]
    fn render_aurora_image_shape_and_pixels() {
        use image::GenericImageView;
        let img = render_aurora_image(48, 24, 1.0, 1.0, 0);
        assert_eq!((img.width(), img.height()), (48, 24));
        // aurora content somewhere in the lower half (not pure sky)
        let mut bright = 0u32;
        for y in 16..24 {
            for x in 0..48 {
                let px = img.get_pixel(x, y);
                if px.0[1] > 60 { bright += 1; }
            }
        }
        assert!(bright > 0, "expected green-ish curtain pixels in the lower half");
    }

    #[test]
    fn render_aurora_image_differs_between_times() {
        let a = render_aurora_image(32, 16, 0.0, 1.0, 0);
        let b = render_aurora_image(32, 16, 3.0, 1.0, 0);
        assert_ne!(a.as_bytes(), b.as_bytes());
    }

    #[test]
    fn render_aurora_image_empty_size_ok() {
        let img = render_aurora_image(0, 0, 0.0, 1.0, 0);
        assert_eq!((img.width(), img.height()), (1, 1));
    }

    #[test]
    fn star_pixel_is_deterministic() {
        let a = star_pixel(9, 9, 1.2, 0);
        let b = star_pixel(9, 9, 1.2, 0);
        assert_eq!(a, b);
    }

    #[test]
    fn star_color_is_blue_white() {
        for y in 0..24 {
            for x in 0..32 {
                if let Some((r, g, b)) = star_color(x, y, 0.5, 0) {
                    assert!(b >= g && g >= r, "stars should be blue-white: ({r},{g},{b})");
                    assert!(b > 0, "stars should be bright");
                }
            }
        }
    }
}
