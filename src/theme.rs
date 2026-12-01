//! Theme: every hard-coded RGB value in the UI lives here.
//!
//! Colors are stored as `(u8, u8, u8)` triples so the whole theme is
//! deterministic and serializable. `Color` is constructed at the draw site
//! via `crate::theme::color(self.theme.FIELD)`.

use ratatui::style::Color;

/// Named palette for the UI. Keep in sync with docs/colours.md if present.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Theme {
    // Core surfaces + borders
    pub panel_bg: Option<(u8, u8, u8)>,   // None = terminal default
    pub top_bg: Option<(u8, u8, u8)>,   // None = terminal default
    pub search_bg: Option<(u8, u8, u8)>,  // None = terminal default
    pub border: (u8, u8, u8),     // 60, 60, 70

    // Text
    pub panel_fg: (u8, u8, u8),   // 230, 230, 240
    pub bright: (u8, u8, u8),     // 200, 220, 255
    pub dim: (u8, u8, u8),        // 150, 150, 160
    pub muted: (u8, u8, u8),      // 110, 110, 120

    // Accents
    pub accent: (u8, u8, u8),     // 255, 235, 180 (gold)
    pub playing: (u8, u8, u8),    // 80, 230, 160 (green)
    pub error: (u8, u8, u8),      // 255, 150, 150

    // Named extras — restored from the pre-theme values so nothing changes
    pub title: (u8, u8, u8),           // 140, 200, 255
    pub section_header: (u8, u8, u8),  // 200, 210, 230
    pub label_dim: (u8, u8, u8),       // 150, 150, 165
    pub hover: (u8, u8, u8),           // 80, 200, 255
    pub outline_dim: (u8, u8, u8),     // 100, 100, 112
    pub selected_row_bg: (u8, u8, u8), // 80, 170, 255
    pub white: (u8, u8, u8),           // 255, 255, 255
    pub paused: (u8, u8, u8),          // 255, 200, 100
    pub visualizer_bg: Option<(u8, u8, u8)>,   // None = terminal default
    pub search_hint: (u8, u8, u8),     // 90, 110, 100
    pub art_bg: Option<(u8, u8, u8)>,          // None = terminal default

    // Overlay (help/palette) extras
    pub overlay_border: (u8, u8, u8),  // 90, 120, 110
    pub overlay_key: (u8, u8, u8),     // 200, 220, 200
    pub overlay_selected: (u8, u8, u8),// 255, 220, 120
    pub overlay_unselected: (u8, u8, u8), // 180, 190, 180
    pub overlay_desc: (u8, u8, u8),    // 130, 140, 130
    pub overlay_playing: (u8, u8, u8), // 90, 220, 160
    pub overlay_outline: (u8, u8, u8), // 90, 90, 100
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            panel_bg: None,
            top_bg: None,
            search_bg: None,
            border: (100, 120, 130),
            panel_fg: (230, 230, 240),
            bright: (200, 220, 255),
            dim: (150, 150, 160),
            muted: (110, 110, 120),
            accent: (255, 235, 180),
            playing: (80, 230, 160),
            error: (255, 150, 150),
            title: (140, 200, 255),
            section_header: (200, 210, 230),
            label_dim: (150, 150, 165),
            hover: (80, 200, 255),
            outline_dim: (100, 100, 112),
            selected_row_bg: (80, 170, 255),
            white: (255, 255, 255),
            paused: (255, 200, 100),
            visualizer_bg: None,
            search_hint: (90, 110, 100),
            art_bg: None,
            overlay_border: (90, 120, 110),
            overlay_key: (200, 220, 200),
            overlay_selected: (255, 220, 120),
            overlay_unselected: (180, 190, 180),
            overlay_desc: (130, 140, 130),
            overlay_playing: (90, 220, 160),
            overlay_outline: (90, 90, 100),
        }
    }
}

impl Theme {
    /// "name" → "#rrggbb". Used by `--print-config` and tests.
    pub fn to_hex(&self) -> Vec<(String, String)> {
        vec![
            ("panel_bg".into(), hex_opt(self.panel_bg)),
            ("top_bg".into(), hex_opt(self.top_bg)),
            ("search_bg".into(), hex_opt(self.search_bg)),
            ("border".into(), hex(self.border)),
            ("panel_fg".into(), hex(self.panel_fg)),
            ("bright".into(), hex(self.bright)),
            ("dim".into(), hex(self.dim)),
            ("muted".into(), hex(self.muted)),
            ("accent".into(), hex(self.accent)),
            ("playing".into(), hex(self.playing)),
            ("error".into(), hex(self.error)),
            ("title".into(), hex(self.title)),
            ("section_header".into(), hex(self.section_header)),
            ("label_dim".into(), hex(self.label_dim)),
            ("hover".into(), hex(self.hover)),
            ("outline_dim".into(), hex(self.outline_dim)),
            ("selected_row_bg".into(), hex(self.selected_row_bg)),
            ("white".into(), hex(self.white)),
            ("paused".into(), hex(self.paused)),
            ("visualizer_bg".into(), hex_opt(self.visualizer_bg)),
            ("search_hint".into(), hex(self.search_hint)),
            ("art_bg".into(), hex_opt(self.art_bg)),
            ("overlay_border".into(), hex(self.overlay_border)),
            ("overlay_key".into(), hex(self.overlay_key)),
            ("overlay_selected".into(), hex(self.overlay_selected)),
            ("overlay_unselected".into(), hex(self.overlay_unselected)),
            ("overlay_desc".into(), hex(self.overlay_desc)),
            ("overlay_playing".into(), hex(self.overlay_playing)),
            ("overlay_outline".into(), hex(self.overlay_outline)),
        ]
    }
}

fn hex(c: (u8, u8, u8)) -> String {
    format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2)
}

fn hex_opt(c: Option<(u8, u8, u8)>) -> String {
    c.map(hex).unwrap_or_else(|| "default".to_string())
}

/// Convert a `(u8, u8, u8)` theme triple to a ratatui `Color::Rgb`.
pub fn color(c: (u8, u8, u8)) -> Color {
    Color::Rgb(c.0, c.1, c.2)
}

/// Linear interpolation between two RGB triples. `t` is clamped to 0..=1.
pub fn mix(a: (u8,u8,u8), b: (u8,u8,u8), t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    let c = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color::Rgb(c(a.0, b.0), c(a.1, b.1), c(a.2, b.2))
}

/// Background: None = the terminal's own background.
pub fn bg(c: Option<(u8, u8, u8)>) -> Color {
    c.map(color).unwrap_or(Color::Reset)
}

/// Convenience: every field has a Color-typed accessor.
pub fn default_theme() -> Theme {
    Theme::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_theme_has_expected_values() {
        let t = Theme::default();
        assert_eq!(t.panel_bg, None);
        assert_eq!(t.top_bg, None);
        assert_eq!(t.border, (100, 120, 130));
        assert_eq!(t.playing, (80, 230, 160));
        assert_eq!(t.accent, (255, 235, 180));
        assert_eq!(t.title, (140, 200, 255));
        assert_eq!(t.paused, (255, 200, 100));
    }

    #[test]
    fn to_hex_produces_two_digit_hex() {
        let t = Theme::default();
        for (_name, hex) in t.to_hex() {
            if hex == "default" { continue; }
            assert!(hex.starts_with('#'));
            assert_eq!(hex.len(), 7);
            assert!(hex[1..].chars().all(|c| c.is_ascii_hexdigit()));
        }
    }

    #[test]
    fn to_hex_covers_every_field() {
        let t = Theme::default();
        let pairs = t.to_hex();
        let names: Vec<&str> = pairs.iter().map(|(n, _)| n.as_str()).collect();
        for f in [
            "panel_bg","top_bg","search_bg","border","panel_fg","bright","dim","muted",
            "accent","playing","error","title","section_header","label_dim","hover",
            "outline_dim","selected_row_bg","white","paused","visualizer_bg","search_hint",
            "art_bg","overlay_border","overlay_key","overlay_selected","overlay_unselected",
            "overlay_desc","overlay_playing","overlay_outline",
        ] {
            assert!(names.contains(&f), "missing {}", f);
        }
    }

    #[test]
    fn mix_interpolates_endpoints() {
        let a = (10u8, 20u8, 30u8);
        let b = (200u8, 150u8, 60u8);
        assert_eq!(mix(a, b, 0.0), Color::Rgb(10, 20, 30));
        assert_eq!(mix(a, b, 1.0), Color::Rgb(200, 150, 60));
    }

    #[test]
    fn to_color_matches_triple() {
        let t = Theme::default();
        assert_eq!(color(t.playing), Color::Rgb(80, 230, 160));
    }
}
