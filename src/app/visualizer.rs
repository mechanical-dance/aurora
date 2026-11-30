//! Visualizer: animated ribbons in the art pane.
use super::*;

impl App {
    /// Animated aurora ribbons in the art pane: a living gradient sweep with
    /// faint twinkling stars. Frozen and dim while paused.
    pub(super) fn draw_visualizer(&self, f: &mut Frame, area: Rect, playing: bool) {
        let cols = area.width.saturating_sub(2) as usize;
        let rows = area.height.saturating_sub(2) as usize;
        if cols == 0 || rows == 0 { return; }

        let t = if playing {
            self.anim_start.elapsed().as_secs_f64() * 1.4
        } else {
            1.8 // frozen phase
        };
        let dim: f64 = if playing { 1.0 } else { 0.45 };

        let outer = Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(crate::theme::color(self.theme.border)));
        f.render_widget(outer, area);

        let bg = crate::theme::color(self.theme.visualizer_bg);
        let inner = Rect {
            x: area.x + 1,
            y: area.y + 1,
            width: area.width.saturating_sub(2),
            height: area.height.saturating_sub(2),
        };
        f.render_widget(ratatui::widgets::Clear, inner);

        let stars: Vec<(usize, usize, u64)> = {
            let mut v = Vec::new();
            let n = (cols * rows / 6).max(1);
            for i in 0..n as u64 {
                let seed = i.wrapping_mul(2_654_435_761).wrapping_add(123_456_789);
                let xx = (seed % cols as u64) as usize;
                let yy = ((seed / 7) % rows as u64) as usize;
                v.push((xx, yy, seed));
            }
            v
        };

        let mut lines: Vec<Line> = Vec::new();
        for y in 0..rows {
            let mut spans: Vec<Span> = Vec::with_capacity(cols);
            for x in 0..cols {
                let mut r = 0u8; let mut g = 0u8; let mut b = 0u8;
                let mut bg_override = bg;

                for &(sx, sy, _seed) in stars.iter() {
                    if sx == x && sy == y {
                        let tw = (t * 0.7 + x as f64 * 0.3 + y as f64 * 0.15).sin().abs();
                        let bright = (35.0 + tw * 75.0) * dim;
                        r = bright.min(255.0) as u8;
                        g = (bright * 1.1).min(255.0) as u8;
                        b = (bright * 1.4).min(255.0) as u8;
                        break;
                    }
                }

                // aurora ribbons: 3 bands
                let mut intensity = 0.0f64;
                let mut rr = 0.0f64; let mut gg = 0.0f64; let mut bb = 0.0f64;
                for band in 0..3i32 {
                    let phase = t * (0.5 + band as f64 * 0.33) + band as f64 * 1.7;
                    let amp = rows as f64 * (0.18 + band as f64 * 0.12);
                    let freq = 0.16 + band as f64 * 0.05;
                    let center = rows as f64 / 2.0 + (band as f64 - 1.0) * 2.0;
                    let wave = center - amp * (x as f64 * freq + phase).sin();
                    let d = (y as f64 - wave).abs();
                    let sigma = 1.6 + band as f64 * 0.8;
                    let i = (-(d * d) / (2.0 * sigma * sigma)).exp();
                    let color = match band {
                        0 => (60.0, 255.0, 130.0),
                        1 => (90.0, 180.0, 255.0),
                        _ => (220.0, 120.0, 255.0),
                    };
                    intensity += i;
                    rr += color.0 * i;
                    gg += color.1 * i;
                    bb += color.2 * i;
                }
                if intensity > 0.08 {
                    let inv = 1.0 / intensity.max(0.0001);
                    let norm = (intensity.min(1.4) / 1.4) * dim;
                    let cr = (rr * inv * norm * 1.4).min(255.0) as u8;
                    let cg = (gg * inv * norm * 1.4).min(255.0) as u8;
                    let cb = (bb * inv * norm * 1.4).min(255.0) as u8;
                    r = cr; g = cg; b = cb;
                    bg_override = Color::Rgb((cr / 4).max(1), (cg / 4).max(1), (cb / 3).max(1));
                }

                spans.push(Span::styled("█", Style::default().fg(Color::Rgb(r, g, b)).bg(bg_override)));
            }
            lines.push(Line::from(spans));
        }
        let inner_widget = Paragraph::new(lines);
        f.render_widget(inner_widget, inner);

        // overlay a small mode chip in the top border
        let mode = if playing { " aurora ▶ " } else { " aurora ❚❚ " };
        let title_area = Rect {
            x: area.x + 1,
            y: area.y,
            width: area.width.saturating_sub(2),
            height: 1,
        };
        let title = Paragraph::new(Line::from(Span::styled(
            mode,
            Style::default().fg(crate::theme::color(self.theme.playing)).add_modifier(Modifier::BOLD),
        )))
        .style(Style::default().bg(bg));
        f.render_widget(title, title_area);
    }

}
