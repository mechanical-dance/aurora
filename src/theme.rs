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
    pub meter_low: (u8, u8, u8),       // 80, 230, 160
    pub meter_mid: (u8, u8, u8),       // 255, 220, 120
    pub meter_high: (u8, u8, u8),      // 255, 150, 150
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
            meter_low: (80, 230, 160),
            meter_mid: (255, 220, 120),
            meter_high: (255, 150, 150),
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
            ("meter_low".into(), hex(self.meter_low)),
            ("meter_mid".into(), hex(self.meter_mid)),
            ("meter_high".into(), hex(self.meter_high)),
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

/// Linear gradient across the three meter colors: low (x=0) → mid (x=0.5)
/// → high (x=1).
pub fn gradient(t: &Theme, x: f32) -> Color {
    let x = x.clamp(0.0, 1.0);
    if x < 0.5 {
        mix(t.meter_low, t.meter_mid, x * 2.0)
    } else {
        mix(t.meter_mid, t.meter_high, (x - 0.5) * 2.0)
    }
}

/// Built-in presets, listed after the `default` one. User files in
/// `~/.config/aurora/themes/` share this namespace and win over a preset of
/// the same name.
pub fn presets() -> Vec<(&'static str, Theme)> {
    let t = Theme::default();
    let mut nord_t = t.clone();
    nord_t.border = (94, 129, 172);
    nord_t.panel_fg = (216, 222, 233);
    nord_t.bright = (236, 239, 244);
    nord_t.dim = (136, 146, 168);
    nord_t.muted = (110, 119, 142);
    nord_t.accent = (235, 203, 139);
    nord_t.playing = (163, 190, 140);
    nord_t.error = (191, 97, 106);
    nord_t.title = (129, 161, 193);
    nord_t.section_header = (216, 222, 233);
    nord_t.label_dim = (136, 146, 168);
    nord_t.hover = (143, 188, 187);
    nord_t.outline_dim = (75, 85, 104);
    nord_t.selected_row_bg = (136, 192, 208);
    nord_t.white = (236, 239, 244);
    nord_t.paused = (234, 168, 119);
    nord_t.search_hint = (136, 146, 168);
    nord_t.meter_low = (163, 190, 140);
    nord_t.meter_mid = (235, 203, 139);
    nord_t.meter_high = (191, 97, 106);
    nord_t.overlay_border = (94, 129, 172);
    nord_t.overlay_key = (216, 222, 233);
    nord_t.overlay_selected = (235, 203, 139);
    nord_t.overlay_unselected = (136, 146, 168);
    nord_t.overlay_desc = (140, 150, 175);
    nord_t.overlay_playing = (163, 190, 140);
    nord_t.overlay_outline = (94, 104, 122);

    let mut gruvbox = t.clone();
    gruvbox.border = (102, 92, 84);
    gruvbox.panel_fg = (235, 219, 178);
    gruvbox.bright = (251, 241, 199);
    gruvbox.dim = (146, 131, 116);
    gruvbox.muted = (102, 92, 84);
    gruvbox.accent = (250, 189, 47);
    gruvbox.playing = (184, 187, 38);
    gruvbox.error = (251, 73, 52);
    gruvbox.title = (131, 165, 152);
    gruvbox.section_header = (235, 219, 178);
    gruvbox.label_dim = (146, 131, 116);
    gruvbox.hover = (131, 165, 152);
    gruvbox.outline_dim = (80, 73, 65);
    gruvbox.selected_row_bg = (254, 128, 25);
    gruvbox.white = (251, 241, 199);
    gruvbox.paused = (250, 189, 47);
    gruvbox.search_hint = (146, 131, 116);
    gruvbox.meter_low = (184, 187, 38);
    gruvbox.meter_mid = (250, 189, 47);
    gruvbox.meter_high = (251, 73, 52);
    gruvbox.overlay_border = (102, 92, 84);
    gruvbox.overlay_key = (235, 219, 178);
    gruvbox.overlay_selected = (250, 189, 47);
    gruvbox.overlay_unselected = (146, 131, 116);
    gruvbox.overlay_desc = (168, 153, 132);
    gruvbox.overlay_playing = (184, 187, 38);
    gruvbox.overlay_outline = (102, 92, 84);

    let mut tokyo = t.clone();
    tokyo.border = (86, 95, 137);
    tokyo.panel_fg = (192, 202, 245);
    tokyo.bright = (220, 222, 245);
    tokyo.dim = (125, 133, 180);
    tokyo.muted = (90, 97, 134);
    tokyo.accent = (224, 175, 104);
    tokyo.playing = (158, 206, 106);
    tokyo.error = (247, 118, 142);
    tokyo.title = (122, 162, 247);
    tokyo.section_header = (192, 202, 245);
    tokyo.label_dim = (125, 133, 180);
    tokyo.hover = (86, 224, 230);
    tokyo.outline_dim = (54, 61, 100);
    tokyo.selected_row_bg = (122, 162, 247);
    tokyo.white = (192, 202, 245);
    tokyo.paused = (255, 158, 100);
    tokyo.search_hint = (90, 97, 134);
    tokyo.meter_low = (158, 206, 106);
    tokyo.meter_mid = (224, 175, 104);
    tokyo.meter_high = (247, 118, 142);
    tokyo.overlay_border = (86, 95, 137);
    tokyo.overlay_key = (192, 202, 245);
    tokyo.overlay_selected = (224, 175, 104);
    tokyo.overlay_unselected = (125, 133, 180);
    tokyo.overlay_desc = (90, 97, 134);
    tokyo.overlay_playing = (158, 206, 106);
    tokyo.overlay_outline = (54, 61, 100);

    let mut matcha = t.clone();
    matcha.border = (120, 150, 130);
    matcha.panel_fg = (200, 235, 210);
    matcha.bright = (225, 245, 230);
    matcha.dim = (130, 165, 140);
    matcha.muted = (95, 120, 105);
    matcha.accent = (240, 220, 150);
    matcha.playing = (140, 230, 170);
    matcha.error = (240, 140, 140);
    matcha.title = (160, 220, 200);
    matcha.section_header = (215, 240, 225);
    matcha.label_dim = (130, 165, 140);
    matcha.hover = (150, 220, 200);
    matcha.outline_dim = (70, 95, 80);
    matcha.selected_row_bg = (110, 190, 140);
    matcha.white = (240, 250, 245);
    matcha.paused = (240, 210, 150);
    matcha.search_hint = (70, 110, 90);
    matcha.meter_low = (140, 230, 170);
    matcha.meter_mid = (240, 220, 150);
    matcha.meter_high = (240, 140, 140);
    matcha.overlay_border = (120, 150, 130);
    matcha.overlay_key = (215, 240, 225);
    matcha.overlay_selected = (240, 220, 150);
    matcha.overlay_unselected = (130, 165, 140);
    matcha.overlay_desc = (100, 130, 110);
    matcha.overlay_playing = (140, 230, 170);
    matcha.overlay_outline = (70, 95, 80);

    vec![
        ("default", Theme::default()),
        ("nord", nord_t),
        ("gruvbox-dark", gruvbox),
        ("tokyo-night", tokyo),
        ("matcha-dark-sea", matcha),
    ]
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

    #[test]
    fn default_theme_has_meter_fields() {
        let t = Theme::default();
        assert_eq!(t.meter_low, (80, 230, 160));
        assert_eq!(t.meter_mid, (255, 220, 120));
        assert_eq!(t.meter_high, (255, 150, 150));
    }

    #[test]
    fn presets_have_same_to_hex_keys_as_default() {
        let default_keys: Vec<String> = Theme::default().to_hex().into_iter().map(|(k, _)| k).collect();
        for (name, theme) in presets() {
            let keys: Vec<String> = theme.to_hex().into_iter().map(|(k, _)| k).collect();
            assert_eq!(keys, default_keys, "preset '{name}' has different to_hex keys");
        }
    }

    #[test]
    fn gradient_endpoints_hit_low_and_high() {
        let t = Theme::default();
        assert_eq!(gradient(&t, 0.0), Color::Rgb(80, 230, 160));
        assert_eq!(gradient(&t, 1.0), Color::Rgb(255, 150, 150));
    }
}
