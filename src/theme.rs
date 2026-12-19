//! Theme: every hard-coded RGB value in the UI lives here.
//!
//! Colors are stored as `(u8, u8, u8)` triples so the whole theme is
//! deterministic and serializable. `Color` is constructed at the draw site
//! via `crate::theme::color(self.theme.FIELD)`.

use ratatui::style::Color;

/// Named palette for the UI. Keep in sync with docs/colours.md if present.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Theme {
    // Solid background for the whole UI (top bar, panels, search).
    // None = the terminal's own background.
    pub background: Option<(u8, u8, u8)>,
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
            background: None,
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
            ("background".into(), hex_opt(self.background)),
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

/// WCAG relative luminance of an RGB triple (ITU-R BT.601 with sRGB linearise).
pub fn relative_luminance((r, g, b): (u8, u8, u8)) -> f64 {
    fn lin(v: u8) -> f64 {
        let c = v as f64 / 255.0;
        if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    }
    0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
}

/// WCAG contrast ratio between two RGB triples (1.0 = identical).
pub fn contrast_ratio(a: (u8, u8, u8), b: (u8, u8, u8)) -> f64 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = (la.max(lb), la.min(lb));
    (hi + 0.05) / (lo + 0.05)
}

/// Foreground used on a selected (highlighted) row: the near-black or
/// near-white that contrasts best with `bg`. Never an ANSI color — the
/// explicit RGB foreground stays readable no matter what the terminal's
/// own black/white palette looks like.
pub fn highlight_fg(bg: (u8, u8, u8)) -> (u8, u8, u8) {
    const NEAR_BLACK: (u8, u8, u8) = (0x1a, 0x1a, 0x1e);
    const NEAR_WHITE: (u8, u8, u8) = (0xf2, 0xf2, 0xf5);
    if contrast_ratio(NEAR_WHITE, bg) >= contrast_ratio(NEAR_BLACK, bg) {
        NEAR_WHITE
    } else {
        NEAR_BLACK
    }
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

/// Aurora-style gradient used for the progress bar: violet → cyan → green,
/// matching the aurora curtain palette (top of the curtain to the bottom).
pub fn aurora_gradient(x: f32) -> Color {
    const VIOLET: (u8, u8, u8) = (152, 92, 224);
    const CYAN: (u8, u8, u8) = (70, 214, 200);
    const GREEN: (u8, u8, u8) = (74, 236, 138);
    let x = x.clamp(0.0, 1.0);
    if x < 0.5 {
        mix(VIOLET, CYAN, x * 2.0)
    } else {
        mix(CYAN, GREEN, (x - 0.5) * 2.0)
    }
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

/// Input for building a preset from a handful of semantic colours.
/// The remaining fields are derived (section headers, labels, overlay
/// variants, meter ramp, hint text) so each palette only spells out what
/// makes it distinctive.
struct Mk {
    bg: Option<(u8, u8, u8)>,
    fg: (u8, u8, u8),
    bright: (u8, u8, u8),
    dim: (u8, u8, u8),
    muted: (u8, u8, u8),
    border: (u8, u8, u8),
    accent: (u8, u8, u8),
    playing: (u8, u8, u8),
    error: (u8, u8, u8),
    title: (u8, u8, u8),
    hover: (u8, u8, u8),
    paused: (u8, u8, u8),
    selected_row_bg: (u8, u8, u8),
    white: (u8, u8, u8),
    outline_dim: (u8, u8, u8),
    meter_mid: (u8, u8, u8),
}

/// Derive the full theme from the semantic inputs — hues that aren't
/// worth spelling out in each palette (section headers, label dimming,
/// overlay variants, hint text) mirror the fg/accent/dim values.
fn mk(m: Mk) -> Theme {
    Theme {
        background: m.bg,
        border: m.border,
        panel_fg: m.fg,
        bright: m.bright,
        dim: m.dim,
        muted: m.muted,
        accent: m.accent,
        playing: m.playing,
        error: m.error,
        title: m.title,
        section_header: m.fg,
        label_dim: m.dim,
        hover: m.hover,
        outline_dim: m.outline_dim,
        selected_row_bg: m.selected_row_bg,
        white: m.white,
        paused: m.paused,
        visualizer_bg: None,
        meter_low: m.playing,
        meter_mid: m.meter_mid,
        meter_high: m.error,
        search_hint: m.muted,
        art_bg: None,
        overlay_border: m.border,
        overlay_key: m.fg,
        overlay_selected: m.accent,
        overlay_unselected: m.dim,
        overlay_desc: m.muted,
        overlay_playing: m.playing,
        overlay_outline: m.outline_dim,
    }
}

/// Built-in presets, listed after the `default` one. User files in
/// `~/.config/aurora/themes/` share this namespace and win over a preset of
/// the same name. Every preset also ships a `<name>_transparent` variant —
/// identical colours with the background removed, so the terminal's own
/// shows through.
pub fn presets() -> Vec<(String, Theme)> {
    let t = Theme::default();
    let mut default_t = t.clone();
    default_t.background = Some((0x10, 0x10, 0x14));
    let mut nord_t = t.clone();
    nord_t.background = Some((0x2e, 0x34, 0x40));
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
    gruvbox.background = Some((0x28, 0x28, 0x28));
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
    tokyo.background = Some((0x1a, 0x1b, 0x26));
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
    matcha.background = Some((0x10, 0x1a, 0x16));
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

    let base: Vec<(&'static str, Theme)> = vec![
        ("default", default_t),
        ("nord", nord_t),
        ("gruvbox-dark", gruvbox),
        ("tokyo-night", tokyo),
        ("matcha-dark-sea", matcha),
        ("dracula", mk(Mk {
            bg: Some((0x28, 0x2a, 0x36)), fg: (0xf8, 0xf8, 0xf2), bright: (0xff, 0xff, 0xff),
            dim: (0x62, 0x72, 0xa4), muted: (0x62, 0x72, 0xa4), border: (0x44, 0x47, 0x5a),
            accent: (0xbd, 0x93, 0xf9), playing: (0x50, 0xfa, 0x7b), error: (0xff, 0x55, 0x55),
            title: (0x8b, 0xe9, 0xfd), hover: (0x8b, 0xe9, 0xfd), paused: (0xff, 0xb8, 0x6c),
            selected_row_bg: (0xf1, 0xfa, 0x8c), white: (0xff, 0xff, 0xff),
            outline_dim: (0x44, 0x47, 0x5a), meter_mid: (0xf1, 0xfa, 0x8c),
        })),
        ("solarized-dark", mk(Mk {
            bg: Some((0x00, 0x2b, 0x36)), fg: (0x83, 0x94, 0x96), bright: (0xee, 0xee, 0xe8),
            dim: (0x58, 0x6e, 0x75), muted: (0x58, 0x6e, 0x75), border: (0x07, 0x36, 0x42),
            accent: (0xb5, 0x89, 0x00), playing: (0x85, 0x99, 0x00), error: (0xdc, 0x32, 0x2f),
            title: (0x2a, 0xa1, 0x98), hover: (0x2a, 0xa1, 0x98), paused: (0xcb, 0x4b, 0x16),
            selected_row_bg: (0xb5, 0x89, 0x00), white: (0xee, 0xe8, 0xd5),
            outline_dim: (0x07, 0x36, 0x42), meter_mid: (0xb5, 0x89, 0x00),
        })),
        ("catppuccin-mocha", mk(Mk {
            bg: Some((0x1e, 0x1e, 0x2e)), fg: (0xcd, 0xd6, 0xf4), bright: (0xf5, 0xf5, 0xfa),
            dim: (0xa6, 0xad, 0xc8), muted: (0x6c, 0x70, 0x86), border: (0x45, 0x47, 0x5a),
            accent: (0xf9, 0xe2, 0xaf), playing: (0xa6, 0xe3, 0xa1), error: (0xf3, 0x8b, 0xa8),
            title: (0x89, 0xb4, 0xfa), hover: (0x94, 0xe2, 0xd5), paused: (0xfa, 0xb3, 0x87),
            selected_row_bg: (0xf9, 0xe2, 0xaf), white: (0xf5, 0xf5, 0xfa),
            outline_dim: (0x31, 0x32, 0x44), meter_mid: (0xf9, 0xe2, 0xaf),
        })),
        ("one-dark", mk(Mk {
            bg: Some((0x28, 0x2c, 0x34)), fg: (0xab, 0xb2, 0xbf), bright: (0xff, 0xff, 0xff),
            dim: (0x5c, 0x63, 0x70), muted: (0x5c, 0x63, 0x70), border: (0x3e, 0x44, 0x51),
            accent: (0xe5, 0xc0, 0x7b), playing: (0x98, 0xc3, 0x79), error: (0xe0, 0x6c, 0x75),
            title: (0x61, 0xaf, 0xef), hover: (0x56, 0xb6, 0xc2), paused: (0xd1, 0x9a, 0x66),
            selected_row_bg: (0xe5, 0xc0, 0x7b), white: (0xff, 0xff, 0xff),
            outline_dim: (0x2c, 0x31, 0x3a), meter_mid: (0xe5, 0xc0, 0x7b),
        })),
        ("kanagawa", mk(Mk {
            bg: Some((0x1f, 0x1f, 0x28)), fg: (0xdc, 0xd7, 0xba), bright: (0xdc, 0xd7, 0xba),
            dim: (0x8f, 0x8f, 0x83), muted: (0x6a, 0x6a, 0x78), border: (0x2d, 0x2d, 0x3a),
            accent: (0x7f, 0xb4, 0xca), playing: (0x98, 0xbb, 0x6c), error: (0xe4, 0x68, 0x76),
            title: (0x7e, 0x9c, 0xd8), hover: (0x7f, 0xb4, 0xca), paused: (0xff, 0xa0, 0x66),
            selected_row_bg: (0x7f, 0xb4, 0xca), white: (0xdc, 0xd7, 0xba),
            outline_dim: (0x2d, 0x2d, 0x3a), meter_mid: (0xe6, 0xc3, 0x84),
        })),
        ("everforest-dark", mk(Mk {
            bg: Some((0x2d, 0x35, 0x3b)), fg: (0xd3, 0xc6, 0xaa), bright: (0xe0, 0xd9, 0xc8),
            dim: (0x85, 0x92, 0x89), muted: (0x7a, 0x84, 0x78), border: (0x42, 0x4a, 0x52),
            accent: (0xdb, 0xbc, 0x7f), playing: (0xa7, 0xc0, 0x80), error: (0xe6, 0x7e, 0x80),
            title: (0x83, 0xc1, 0x92), hover: (0x83, 0xc1, 0x92), paused: (0xe6, 0x98, 0x75),
            selected_row_bg: (0xa7, 0xc0, 0x80), white: (0xd3, 0xc6, 0xaa),
            outline_dim: (0x3c, 0x47, 0x50), meter_mid: (0xdb, 0xbc, 0x7f),
        })),
        // btop-style Aurora presets, not official upstream themes: the RGB
        // tables below differ from btop's built-in Default and TTY tables.
        ("btop", mk(Mk {
            bg: Some((0x16, 0x18, 0x1d)), fg: (0xc9, 0xcd, 0xd3), bright: (0xf5, 0xf6, 0xf8),
            dim: (0x7c, 0x80, 0x89), muted: (0x54, 0x57, 0x5f), border: (0x2c, 0x2f, 0x36),
            accent: (0x4f, 0xd8, 0xc4), playing: (0x6e, 0xe8, 0x7f), error: (0xff, 0x6b, 0x6b),
            title: (0x4f, 0xd8, 0xc4), hover: (0x4f, 0xd8, 0xc4), paused: (0xf2, 0xc9, 0x4c),
            selected_row_bg: (0xf2, 0xc9, 0x4c), white: (0xf5, 0xf6, 0xf8),
            outline_dim: (0x23, 0x25, 0x2b), meter_mid: (0xf2, 0xc9, 0x4c),
        })),
        // btop-style Aurora preset, not an official upstream theme: the RGB
        // table below differs from btop's built-in Default and TTY tables.
        ("btop-highcontrast", mk(Mk {
            bg: Some((0x00, 0x00, 0x00)), fg: (0xff, 0xff, 0xff), bright: (0xff, 0xff, 0xff),
            dim: (0xb3, 0xb3, 0xb3), muted: (0x80, 0x80, 0x80), border: (0xe5, 0xe5, 0xe5),
            accent: (0x00, 0xff, 0xff), playing: (0x00, 0xff, 0x00), error: (0xff, 0x00, 0x00),
            title: (0x00, 0xff, 0xff), hover: (0x00, 0xff, 0xff), paused: (0xff, 0xff, 0x00),
            selected_row_bg: (0x00, 0xff, 0xff), white: (0xff, 0xff, 0xff),
            outline_dim: (0x33, 0x33, 0x33), meter_mid: (0xff, 0xff, 0x00),
        })),
        ("github-light", mk(Mk {
            bg: Some((0xff, 0xff, 0xff)), fg: (0x24, 0x29, 0x2f), bright: (0x0d, 0x11, 0x17),
            dim: (0x57, 0x60, 0x6a), muted: (0x6e, 0x77, 0x81), border: (0xd0, 0xd7, 0xde),
            accent: (0x09, 0x69, 0xda), playing: (0x1a, 0x7f, 0x37), error: (0xcf, 0x22, 0x2e),
            title: (0x82, 0x50, 0xdf), hover: (0x09, 0x69, 0xda), paused: (0x9a, 0x67, 0x00),
            selected_row_bg: (0xb1, 0xd4, 0xff), white: (0x0d, 0x11, 0x17),
            outline_dim: (0xd0, 0xd7, 0xde), meter_mid: (0x9a, 0x67, 0x00),
        })),
        ("solarized-light", mk(Mk {
            bg: Some((0xfd, 0xf6, 0xe3)), fg: (0x65, 0x7b, 0x83), bright: (0x07, 0x36, 0x42),
            dim: (0x93, 0xa1, 0xa1), muted: (0x93, 0xa1, 0xa1), border: (0xdd, 0xd6, 0xc3),
            accent: (0xb5, 0x89, 0x00), playing: (0x85, 0x99, 0x00), error: (0xdc, 0x32, 0x2f),
            title: (0x26, 0x8b, 0xd2), hover: (0x26, 0x8b, 0xd2), paused: (0xcb, 0x4b, 0x16),
            selected_row_bg: (0xb5, 0x89, 0x00), white: (0x07, 0x36, 0x42),
            outline_dim: (0xdd, 0xd6, 0xc3), meter_mid: (0xb5, 0x89, 0x00),
        })),
        ("one-light", mk(Mk {
            bg: Some((0xfa, 0xfa, 0xfa)), fg: (0x38, 0x3a, 0x42), bright: (0x18, 0x18, 0x22),
            dim: (0x89, 0x89, 0x92), muted: (0xa0, 0xa1, 0xa7), border: (0xe6, 0xe6, 0xe8),
            accent: (0x40, 0x78, 0xf2), playing: (0x50, 0xa1, 0x4f), error: (0xe4, 0x56, 0x49),
            title: (0x40, 0x78, 0xf2), hover: (0x40, 0x78, 0xf2), paused: (0x98, 0x68, 0x01),
            selected_row_bg: (0xd3, 0xdf, 0xff), white: (0x18, 0x18, 0x22),
            outline_dim: (0xe6, 0xe6, 0xe8), meter_mid: (0x98, 0x68, 0x01),
        })),
        ("gruvbox-light", mk(Mk {
            bg: Some((0xfb, 0xf1, 0xc7)), fg: (0x3c, 0x38, 0x36), bright: (0x1d, 0x20, 0x21),
            dim: (0x7c, 0x6f, 0x64), muted: (0x7c, 0x72, 0x65), border: (0xbd, 0xae, 0x93),
            accent: (0xb5, 0x76, 0x14), playing: (0x79, 0x74, 0x0e), error: (0xcc, 0x24, 0x1d),
            title: (0x07, 0x66, 0x78), hover: (0x07, 0x66, 0x78), paused: (0x9d, 0x5a, 0x00),
            selected_row_bg: (0xfa, 0xbc, 0x2f), white: (0x1d, 0x20, 0x21),
            outline_dim: (0xbd, 0xae, 0x93), meter_mid: (0xb5, 0x76, 0x14),
        })),
        ("catppuccin-latte", mk(Mk {
            bg: Some((0xef, 0xf1, 0xf5)), fg: (0x4c, 0x4f, 0x69), bright: (0x20, 0x21, 0x2e),
            dim: (0x5c, 0x5f, 0x77), muted: (0x8c, 0x8f, 0xa3), border: (0xcc, 0xd0, 0xda),
            accent: (0x1e, 0x66, 0xf5), playing: (0x40, 0xa0, 0x2b), error: (0xd2, 0x0f, 0x39),
            title: (0x1e, 0x66, 0xf5), hover: (0x1e, 0x66, 0xf5), paused: (0xdf, 0x8e, 0x1d),
            selected_row_bg: (0xcd, 0xd6, 0xf4), white: (0x20, 0x21, 0x2e),
            outline_dim: (0xcc, 0xd0, 0xda), meter_mid: (0xdf, 0x8e, 0x1d),
        })),
    ];

    // Each theme also ships a `<name>_transparent` variant — identical
    // colours with the background removed, so the terminal's own shows
    // through.
    let mut out: Vec<(String, Theme)> = Vec::new();
    for (name, theme) in base {
        out.push((name.to_string(), theme.clone()));
        let mut transparent = theme;
        transparent.background = None;
        out.push((format!("{name}_transparent"), transparent));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_theme_has_expected_values() {
        let t = Theme::default();
        assert_eq!(t.background, None);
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
            "background","border","panel_fg","bright","dim","muted",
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
    fn every_theme_ships_a_transparent_twin() {
        let all = presets();
        let bases: Vec<&String> = all.iter().map(|(n, _)| n).collect();
        for (name, theme) in &all {
            if let Some(base) = name.strip_suffix("_transparent") {
                // Transparent variant: no background, everything else identical.
                let twin = all.iter().find(|(n, _)| n == base);
                assert!(twin.is_some(), "no base preset for {}", name);
                let mut expected = twin.unwrap().1.clone();
                expected.background = None;
                assert_eq!(theme, &expected, "transparent variant of {} must match its base", base);
            } else {
                // Base preset: solid background.
                assert!(theme.background.is_some(), "base preset '{}' has no background", name);
            }
        }
        // 18 base themes + 18 transparent twins, each named exactly once.
        assert_eq!(bases.len(), 36, "expected 18 base themes + 18 transparent twins");
    }

    #[test]
    fn gradient_endpoints_hit_low_and_high() {
        let t = Theme::default();
        assert_eq!(gradient(&t, 0.0), Color::Rgb(80, 230, 160));
        assert_eq!(gradient(&t, 1.0), Color::Rgb(255, 150, 150));
    }

    #[test]
    fn highlight_fg_picks_the_better_contrast() {
        let dark_bg = (0x10u8, 0x10, 0x12);
        let light_bg = (0xf5u8, 0xf5, 0xf5);
        assert_eq!(highlight_fg(dark_bg), (0xf2, 0xf2, 0xf5), "near-black bg -> near-white fg");
        assert_eq!(highlight_fg(light_bg), (0x1a, 0x1a, 0x1e), "near-white bg -> near-black fg");
        assert!(contrast_ratio(highlight_fg(dark_bg), dark_bg) >= 4.5);
        assert!(contrast_ratio(highlight_fg(light_bg), light_bg) >= 4.5);
    }

    #[test]
    fn highlight_fg_on_orange_is_near_black() {
        // The reported low-contrast screenshot: orange highlight, must not
        // render near-white (ratio ~2.3) — pick the darker foreground.
        let bg = (254u8, 128, 25);
        let fg = highlight_fg(bg);
        assert_eq!(fg, (0x1a, 0x1a, 0x1e));
        assert!(contrast_ratio(fg, bg) >= 4.5, "contrast: {}", contrast_ratio(fg, bg));
    }

    #[test]
    fn every_preset_highlight_has_readable_fg() {
        for (name, theme) in presets() {
            let fg = highlight_fg(theme.selected_row_bg);
            let ratio = contrast_ratio(fg, theme.selected_row_bg);
            assert!(ratio >= 4.5, "preset '{name}' highlight unreadable: fg={fg:?} ratio={ratio:.2}");
        }
    }
}
