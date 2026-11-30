use anyhow::{Context, Result};
use serde::Deserialize;
use std::path::PathBuf;
use std::collections::HashMap;
use crate::action::{self, Keymap};

#[derive(Debug, Clone)]
pub struct Config {
    pub keymap: Keymap,
    pub theme: crate::theme::Theme,
    pub warnings: Vec<String>,
    /// Directories scanned for local audio files.
    pub local_dirs: Vec<PathBuf>,
    /// Directories excluded from the local scan. Also skipped: any path
    /// with a `Samples` segment.
    pub exclude_dirs: Vec<PathBuf>,
    /// Apple Music source toggle.
    pub index_apple_music: bool,
    /// Local SQLite path (default ~/.local/share/aurora/aurora.db)
    pub db_path: PathBuf,
    /// Artwork cache dir (default ~/.cache/aurora/art)
    pub art_cache_dir: PathBuf,
    /// Timestamped error log path (default ~/.local/share/aurora/error.log)
    pub log_path: PathBuf,
    pub telemetry_path: PathBuf,
    /// Art protocol: "auto" | "kitty-classic" | "halfblocks" | "ratatui".
    /// Unknown values warn and fall back to "auto".
    pub art_protocol: String,
    /// Lock the UI after this many seconds without input (0 = off).
    pub auto_lock_secs: u64,
}

fn home() -> PathBuf {
    std::env::var("HOME").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("."))
}

impl Default for Config {
    fn default() -> Self {
        let h = home();
        Config {
            local_dirs: vec![h.join("Music")],
            exclude_dirs: Vec::new(),
            index_apple_music: true,
            db_path: h.join(".local/share/aurora/aurora.db"),
            art_cache_dir: h.join(".cache/aurora/art"),
            log_path: h.join(".local/share/aurora/error.log"),
            telemetry_path: h.join(".local/share/aurora/telemetry.log"),
            art_protocol: "auto".to_string(),
            auto_lock_secs: 0,
            keymap: action::default_keymap(),
            theme: crate::theme::Theme::default(),
            warnings: Vec::new(),
        }
    }
}

impl Config {
    pub fn load() -> Result<Config> {
        let h = home();
        let toml_path = h.join(".config/aurora/config.toml");
        let json_path = h.join(".config/aurora/config.json");
        let mut cfg = Config::default();
        if toml_path.exists() {
            let attempt = (|| -> Result<PartialToml> {
                let text = std::fs::read_to_string(&toml_path)
                    .with_context(|| format!("reading {}", toml_path.display()))?;
                let over: PartialToml = toml::from_str(&text)
                    .with_context(|| format!("parsing {}", toml_path.display()))?;
                Ok(over)
            })();
            match attempt {
                Ok(over) => {
                    if let Err(e) = over.apply(&mut cfg) {
                        cfg.warnings.push(format!("config: {e}"));
                    }
                }
                Err(e) => cfg.warnings.push(format!("config: {e}")),
            }
        } else if json_path.exists() {
            let attempt = (|| -> Result<Partial> {
                let text = std::fs::read_to_string(&json_path)
                    .with_context(|| format!("reading {}", json_path.display()))?;
                let over: Partial = serde_json::from_str(&text)
                    .with_context(|| format!("parsing {}", json_path.display()))?;
                Ok(over)
            })();
            match attempt {
                Ok(over) => over.apply(&mut cfg),
                Err(e) => cfg.warnings.push(format!("config: {e}")),
            }
        }
        cfg.local_dirs = cfg.local_dirs.into_iter().map(expand_home).collect();
        cfg.exclude_dirs = cfg.exclude_dirs.into_iter().map(expand_home).collect();
        Ok(cfg)
    }
}

/// Expand a leading `~/` (or a bare `~`) to the home directory.
fn expand_home(path: PathBuf) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix("~/") {
        return home().join(rest);
    }
    if s == "~" {
        return home();
    }
    path
}

/// Empty-ish struct for JSON overrides; each field optional.
#[derive(Debug, Default, Deserialize)]
struct Partial {
    #[serde(default)] local_dirs: Option<Vec<PathBuf>>,
    #[serde(default)] exclude_dirs: Option<Vec<PathBuf>>,
    #[serde(default)] index_apple_music: Option<bool>,
    #[serde(default)] db_path: Option<PathBuf>,
    #[serde(default)] art_cache_dir: Option<PathBuf>,
    #[serde(default)] log_path: Option<PathBuf>,
    #[serde(default)] telemetry_path: Option<PathBuf>,
    #[serde(default)] art_protocol: Option<String>,
    #[serde(default)] auto_lock_secs: Option<u64>,
}

impl Partial {
    fn apply(self, cfg: &mut Config) {
        if let Some(v) = self.local_dirs { cfg.local_dirs = v; }
        if let Some(v) = self.exclude_dirs { cfg.exclude_dirs = v; }
        if let Some(v) = self.index_apple_music { cfg.index_apple_music = v; }
        if let Some(v) = self.db_path { cfg.db_path = v; }
        if let Some(v) = self.art_cache_dir { cfg.art_cache_dir = v; }
        if let Some(v) = self.log_path { cfg.log_path = v; }
        if let Some(v) = self.telemetry_path { cfg.telemetry_path = v; }
        if let Some(v) = self.art_protocol {
            if matches!(v.as_str(), "auto" | "kitty-classic" | "halfblocks" | "ratatui") {
                cfg.art_protocol = v;
            } else {
                cfg.warnings.push(format!("unknown art_protocol '{}' — using 'auto'", v));
            }
        }
        if let Some(v) = self.auto_lock_secs { cfg.auto_lock_secs = v; }
    }
}

/// TOML overrides: plain fields plus a `[keys]` table of action -> [keys].
#[derive(Debug, Default, Deserialize)]
struct PartialToml {
    #[serde(default)] local_dirs: Option<Vec<PathBuf>>,
    #[serde(default)] exclude_dirs: Option<Vec<PathBuf>>,
    #[serde(default)] index_apple_music: Option<bool>,
    #[serde(default)] db_path: Option<PathBuf>,
    #[serde(default)] art_cache_dir: Option<PathBuf>,
    #[serde(default)] log_path: Option<PathBuf>,
    #[serde(default)] telemetry_path: Option<PathBuf>,
    #[serde(default)] art_protocol: Option<String>,
    #[serde(default)] auto_lock_secs: Option<u64>,
    #[serde(default)] keys: Option<HashMap<String, Vec<String>>>,
    #[serde(default)] theme: Option<PartialTheme>,
}

/// `[theme]` overrides. Every field optional, values `"#rrggbb"`.
#[derive(Debug, Default, Deserialize)]
struct PartialTheme {
    #[serde(default)] panel_bg: Option<String>,
    #[serde(default)] top_bg: Option<String>,
    #[serde(default)] search_bg: Option<String>,
    #[serde(default)] border: Option<String>,
    #[serde(default)] panel_fg: Option<String>,
    #[serde(default)] bright: Option<String>,
    #[serde(default)] dim: Option<String>,
    #[serde(default)] muted: Option<String>,
    #[serde(default)] accent: Option<String>,
    #[serde(default)] playing: Option<String>,
    #[serde(default)] error: Option<String>,
    #[serde(default)] title: Option<String>,
    #[serde(default)] section_header: Option<String>,
    #[serde(default)] label_dim: Option<String>,
    #[serde(default)] hover: Option<String>,
    #[serde(default)] outline_dim: Option<String>,
    #[serde(default)] selected_row_bg: Option<String>,
    #[serde(default)] white: Option<String>,
    #[serde(default)] paused: Option<String>,
    #[serde(default)] visualizer_bg: Option<String>,
    #[serde(default)] search_hint: Option<String>,
    #[serde(default)] art_bg: Option<String>,
    #[serde(default)] overlay_border: Option<String>,
    #[serde(default)] overlay_key: Option<String>,
    #[serde(default)] overlay_selected: Option<String>,
    #[serde(default)] overlay_unselected: Option<String>,
    #[serde(default)] overlay_desc: Option<String>,
    #[serde(default)] overlay_playing: Option<String>,
    #[serde(default)] overlay_outline: Option<String>,
    #[serde(flatten)]
    extra: HashMap<String, toml::Value>,
}

fn parse_hex(s: &str) -> Option<(u8, u8, u8)> {
    let t = s.trim().strip_prefix('#').unwrap_or(s.trim());
    if t.len() != 6 { return None; }
    let v = u32::from_str_radix(t, 16).ok()?;
    Some(((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

impl PartialToml {
    fn apply(self, cfg: &mut Config) -> Result<()> {
        if let Some(v) = self.local_dirs { cfg.local_dirs = v; }
        if let Some(v) = self.exclude_dirs { cfg.exclude_dirs = v; }
        if let Some(v) = self.index_apple_music { cfg.index_apple_music = v; }
        if let Some(v) = self.db_path { cfg.db_path = v; }
        if let Some(v) = self.art_cache_dir { cfg.art_cache_dir = v; }
        if let Some(v) = self.log_path { cfg.log_path = v; }
        if let Some(v) = self.telemetry_path { cfg.telemetry_path = v; }
        if let Some(v) = self.art_protocol {
            if matches!(v.as_str(), "auto" | "kitty-classic" | "halfblocks" | "ratatui") {
                cfg.art_protocol = v;
            } else {
                cfg.warnings.push(format!("unknown art_protocol '{}' — using 'auto'", v));
            }
        }

        if let Some(v) = self.auto_lock_secs { cfg.auto_lock_secs = v; }

        if let Some(t) = self.theme {
            apply_theme(cfg, &t);
        }
        if let Some(keys) = self.keys {
            for (name, key_strs) in keys {
                // Find the action by name
                let action = action::ALL.iter().copied().find(|a| a.name() == name);
                let action = match action {
                    Some(a) => a,
                    None => {
                        cfg.warnings.push(format!("unknown action '{}'", name));
                        continue;
                    }
                };
                // Remove this action's existing combos
                cfg.keymap.retain(|_, v| *v != action);
                for key_str in key_strs {
                    match action::parse_key(&key_str) {
                        Some(combo) => { cfg.keymap.insert(combo, action); }
                        None => cfg.warnings.push(format!("unknown key '{}' for action '{}'", key_str, name)),
                    }
                }
            }
        }
        Ok(())
    }
}

fn apply_theme(cfg: &mut Config, t: &PartialTheme) {
    fn parse_bg(s: &str) -> Option<Option<(u8, u8, u8)>> {
        if s.trim().eq_ignore_ascii_case("default") { return Some(None); }
        parse_hex(s).map(Some)
    }
    // bg fields accept "default" or "#rrggbb"; handle them before the
    // `tgt` borrow below (two closures can't both borrow cfg).
    type BgSlot = fn(&mut crate::theme::Theme, Option<(u8, u8, u8)>);
    let bgs: [(&str, &Option<String>, BgSlot); 5] = [
        ("panel_bg", &t.panel_bg, |th, c| th.panel_bg = c),
        ("top_bg", &t.top_bg, |th, c| th.top_bg = c),
        ("search_bg", &t.search_bg, |th, c| th.search_bg = c),
        ("visualizer_bg", &t.visualizer_bg, |th, c| th.visualizer_bg = c),
        ("art_bg", &t.art_bg, |th, c| th.art_bg = c),
    ];
    for (name, v, slot) in bgs {
        if let Some(s) = v {
            match parse_bg(s) {
                Some(c) => slot(&mut cfg.theme, c),
                None => cfg.warnings.push(format!("theme.{}: bad color '{}' (use \"default\" or \"#rrggbb\")", name, s)),
            }
        }
    }
    let tgt = &mut cfg.theme;
    let mut assign = |name: &str, v: &Option<String>, slot: fn(&mut crate::theme::Theme, (u8, u8, u8))| {
        if let Some(s) = v {
            match parse_hex(s) {
                Some(rgb) => slot(tgt, rgb),
                None => cfg.warnings.push(format!("theme.{}: bad hex '{}'", name, s)),
            }
        }
    };
    assign("border", &t.border, |th, c| th.border = c);
    assign("panel_fg", &t.panel_fg, |th, c| th.panel_fg = c);
    assign("bright", &t.bright, |th, c| th.bright = c);
    assign("dim", &t.dim, |th, c| th.dim = c);
    assign("muted", &t.muted, |th, c| th.muted = c);
    assign("accent", &t.accent, |th, c| th.accent = c);
    assign("playing", &t.playing, |th, c| th.playing = c);
    assign("error", &t.error, |th, c| th.error = c);
    assign("title", &t.title, |th, c| th.title = c);
    assign("section_header", &t.section_header, |th, c| th.section_header = c);
    assign("label_dim", &t.label_dim, |th, c| th.label_dim = c);
    assign("hover", &t.hover, |th, c| th.hover = c);
    assign("outline_dim", &t.outline_dim, |th, c| th.outline_dim = c);
    assign("selected_row_bg", &t.selected_row_bg, |th, c| th.selected_row_bg = c);
    assign("white", &t.white, |th, c| th.white = c);
    assign("paused", &t.paused, |th, c| th.paused = c);
    assign("search_hint", &t.search_hint, |th, c| th.search_hint = c);
    assign("overlay_border", &t.overlay_border, |th, c| th.overlay_border = c);
    assign("overlay_key", &t.overlay_key, |th, c| th.overlay_key = c);
    assign("overlay_selected", &t.overlay_selected, |th, c| th.overlay_selected = c);
    assign("overlay_unselected", &t.overlay_unselected, |th, c| th.overlay_unselected = c);
    assign("overlay_desc", &t.overlay_desc, |th, c| th.overlay_desc = c);
    assign("overlay_playing", &t.overlay_playing, |th, c| th.overlay_playing = c);
    assign("overlay_outline", &t.overlay_outline, |th, c| th.overlay_outline = c);
    for name in t.extra.keys() {
        cfg.warnings.push(format!("unknown theme field '{}'", name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_override_parses_hex() {
        let toml_str = "[theme]\naccent = \"#aabbcc\"\n";
        let over: PartialToml = toml::from_str(toml_str).unwrap();
        let mut cfg = Config::default();
        over.apply(&mut cfg).unwrap();
        assert_eq!(cfg.theme.accent, (0xaa, 0xbb, 0xcc));
    }

    #[test]
    fn theme_bg_fields_accept_default_and_hex() {
        let toml_str = "[theme]\ntop_bg = \"default\"\npanel_bg = \"#112233\"\n";
        let over: PartialToml = toml::from_str(toml_str).unwrap();
        let mut cfg = Config::default();
        over.apply(&mut cfg).unwrap();
        assert_eq!(cfg.theme.top_bg, None);
        assert_eq!(cfg.theme.panel_bg, Some((0x11, 0x22, 0x33)));
        assert!(cfg.warnings.is_empty(), "{:?}", cfg.warnings);
    }

    #[test]
    fn theme_bad_hex_and_unknown_field_warn_but_do_not_crash() {
        let toml_str = "[theme]\nborder = \"not-hex\"\nbogus = \"#000000\"\n";
        let over: PartialToml = toml::from_str(toml_str).unwrap();
        let mut cfg = Config::default();
        over.apply(&mut cfg).unwrap();
        let w = cfg.warnings;
        assert!(w.iter().any(|s| s.contains("border")), "{:?}", w);
        assert!(w.iter().any(|s| s.contains("bogus")), "{:?}", w);
        // Bad hex must not clobber the default.
        assert_eq!(cfg.theme.border, crate::theme::Theme::default().border);
    }
}

#[cfg(test)]
mod art_protocol_tests {
    use super::*;

    #[test]
    fn art_protocol_known_values_accepted() {
        let toml_str = "art_protocol = \"kitty-classic\"\n";
        let over: PartialToml = toml::from_str(toml_str).unwrap();
        let mut cfg = Config::default();
        over.apply(&mut cfg).unwrap();
        assert_eq!(cfg.art_protocol, "kitty-classic");
    }

    #[test]
    fn art_protocol_unknown_warns_and_falls_back() {
        let toml_str = "art_protocol = \"bogus\"\n";
        let over: PartialToml = toml::from_str(toml_str).unwrap();
        let mut cfg = Config::default();
        over.apply(&mut cfg).unwrap();
        assert_eq!(cfg.art_protocol, "auto");
        assert!(cfg.warnings.iter().any(|w| w.contains("unknown art_protocol")));
    }
}
