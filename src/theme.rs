//! Theme: every hard-coded RGB value in the UI lives here.
//!
//! Colors are stored as `(u8, u8, u8)` triples so the whole theme is
//! deterministic and serializable. `Color` is constructed at the draw
//! site via `theme.to_color(field)`.

use ratatui::style::Color;

/// Named palette for the UI. Keep in sync with docs/colours.md if present.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Theme {
    // Core surfaces + borders
    pub panel_bg: (u8, u8, u8),   // 22, 22, 28 (panel bg)
    pub top_bg: (u8, u8, u8),     // 14, 14, 20 (header)
    pub search_bg: (u8, u8, u8),  // 14, 22, 18 (prompt bar)
    pub border: (u8, u8, u8),     // 60, 60, 70

    // Text
    pub panel_fg: (u8, u8, u8),   // 230, 230, 240
    pub bright: (u8, u8, u8),     // 200, 220, 255 (white-blue)
    pub dim: (u8, u8, u8),        // 150, 150, 160 (recurring gray)
    pub muted: (u8, u8, u8),      // 110, 110, 120 (borders too)

    // Accents
    pub accent: (u8, u8, u8),     // 255, 235, 180 (gold)
    pub playing: (u8, u8, u8),    // 80, 230, 160 (green)
    pub error: (u8, u8, u8),      // 255, 150, 150
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            panel_bg: (22, 22, 28),
            top_bg: (14, 14, 20),
            search_bg: (14, 22, 18),
            border: (60, 60, 70),
            panel_fg: (230, 230, 240),
            bright: (200, 220, 255),
            dim: (150, 150, 160),
            muted: (110, 110, 120),
            accent: (255, 235, 180),
            playing: (80, 230, 160),
            error: (255, 150, 150),
        }
    }
}

impl Theme {
    /// Hex string like "#3c3c46". Used in tests and future TOML loading.
    pub fn to_hex(&self) -> [(String, String); 11] {
        [
            ("panel_bg".into(), hex(self.panel_bg)),
            ("top_bg".into(), hex(self.top_bg)),
            ("search_bg".into(), hex(self.search_bg)),
            ("border".into(), hex(self.border)),
            ("panel_fg".into(), hex(self.panel_fg)),
            ("bright".into(), hex(self.bright)),
            ("dim".into(), hex(self.dim)),
            ("muted".into(), hex(self.muted)),
            ("accent".into(), hex(self.accent)),
            ("playing".into(), hex(self.playing)),
            ("error".into(), hex(self.error)),
        ]
    }
}

fn hex(c: (u8, u8, u8)) -> String {
    format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2)
}

/// Convert a `(u8, u8, u8)` theme triple to a ratatui `Color::Rgb`.
pub fn color(c: (u8, u8, u8)) -> Color {
    Color::Rgb(c.0, c.1, c.2)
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
        assert_eq!(t.panel_bg, (22, 22, 28));
        assert_eq!(t.border, (60, 60, 70));
        assert_eq!(t.playing, (80, 230, 160));
        assert_eq!(t.accent, (255, 235, 180));
    }

    #[test]
    fn to_hex_produces_two_digit_hex() {
        let t = Theme::default();
        for (_name, hex) in t.to_hex() {
            assert!(hex.starts_with('#'));
            assert_eq!(hex.len(), 7);
            assert!(hex[1..].chars().all(|c| c.is_ascii_hexdigit()));
        }
    }

    #[test]
    fn to_color_matches_triple() {
        let t = Theme::default();
        assert_eq!(color(t.playing), Color::Rgb(80, 230, 160));
    }
}
