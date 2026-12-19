use anyhow::{Context, Result};
use serde::Deserialize;
use std::path::PathBuf;
use std::collections::HashMap;
use crate::action::{self, Keymap};

#[derive(Debug, Clone)]
pub struct Config {
    pub keymap: Keymap,
    pub theme: crate::theme::Theme,
    /// Raw `[theme]` overrides, re-applied on the chosen preset at startup.
    pub theme_overrides: PartialTheme,
    pub warnings: Vec<String>,
    /// Directories scanned for local audio files.
    pub local_dirs: Vec<PathBuf>,
    /// Directories excluded from the local scan. Also skipped: any path
    /// with a `Samples` segment.
    pub exclude_dirs: Vec<PathBuf>,
    /// Apple Music source toggle.
    pub index_apple_music: bool,
    /// YouTube Music source toggle.
    pub index_youtube_music: bool,
    /// YouTube Music auth specification — a JSON string with auth headers
    /// (same shape as ytmusicapi's `auth` argument) or an absolute path to
    /// a JSON file with them. When unset the YouTube Music index job is
    /// skipped.
    pub ytm_auth: Option<String>,
    /// Raw `ytm_auth` string from the config file (before keychain
    /// resolution) — so a rotated jar can be persisted back to the same
    /// store it came from.
    pub ytm_auth_raw: Option<String>,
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
    /// Visualizer style: "highres" | "aurora" | "waves".
    /// Unknown values warn and fall back to "highres".
    pub visualizer: String,
    /// Configured jump-to-letter modifier (`None` disables the jump).
    /// Parsed from `[keys] jump-to-letter = ["alt"]` (a modifier-only spec).
    pub jump_modifier: Option<crate::action::JumpModifier>,
    /// Whether Aurora may restart Music.app automatically (rung 3 of the
    /// control ladder). `[apple] reclaim = "auto" | "manual"` (default
    /// auto). Unknown values warn and fall back to "auto".
    pub reclaim_auto: bool,
    /// System media-key tap (F7/F8/F9 and similar). `[media_keys] enabled = true|false`
    /// (default true on macOS). On failure the tap is skipped and Aurora
    /// runs with the plain keybind path; the status line says why.
    pub media_keys_enabled: bool,
    /// Whether the radio auto-advance tops the queue up with songs from
    /// YouTube Music's `next` endpoint when the queue runs out (default
    /// false — the queue ends at the end and no songs are fetched). Set
    /// `radio_autoplay = true` to opt in.
    pub radio_autoplay: bool,
    /// Port for the local /metrics HTTP server (default 9464). Bound to
    /// 127.0.0.1 only; scraped by vmagent. 0 = ephemeral.
    pub metrics_port: u16,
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
            index_youtube_music: true,
            ytm_auth: None,
            ytm_auth_raw: None,
            db_path: h.join(".local/share/aurora/aurora.db"),
            art_cache_dir: h.join(".cache/aurora/art"),
            log_path: h.join(".local/share/aurora/error.log"),
            telemetry_path: h.join(".local/share/aurora/telemetry.log"),
            art_protocol: "auto".to_string(),
            auto_lock_secs: 0,
            visualizer: "highres".to_string(),
            jump_modifier: Some(crate::action::JumpModifier::default()),
            reclaim_auto: true,
            media_keys_enabled: true,
            radio_autoplay: false,
            metrics_port: 9464,
            keymap: action::default_keymap(),
            theme: crate::theme::Theme::default(),
            theme_overrides: PartialTheme::default(),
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
        let raw = cfg.ytm_auth.clone()
            .map(|spec| expand_home(PathBuf::from(&spec)).to_string_lossy().into_owned())
            .filter(|s| !s.is_empty());
        cfg.ytm_auth_raw = raw.clone();
        cfg.ytm_auth = raw
            .map(|spec| match_keychain_spec(&spec).unwrap_or(spec));
        Ok(cfg)
    }
}

/// If `spec` is a keychain reference (`keychain` or `keychain:<account>`),
/// resolve it to the stored secret. Unusable references (missing entry)
/// resolve to the empty string so the caller falls back to the
/// missing-auth path (the gate/probe fires).
fn match_keychain_spec(spec: &str) -> Option<String> {
    let rest = spec.strip_prefix("keychain")?;
    if !rest.is_empty() && !rest.starts_with(':') {
        return None;
    }
    let account = rest.strip_prefix(':').unwrap_or("ytm-auth");
    let out = std::process::Command::new("security")
        .args(["find-generic-password", "-s", "aurora", "-a", account, "-w"])
        .output()
        .ok()?;
    if !out.status.success() {
        return Some(String::new()); // force the missing path
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Some(s)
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
    #[serde(default)] index_youtube_music: Option<bool>,
    #[serde(default)] ytm_auth: Option<String>,
    #[serde(default)] db_path: Option<PathBuf>,
    #[serde(default)] art_cache_dir: Option<PathBuf>,
    #[serde(default)] log_path: Option<PathBuf>,
    #[serde(default)] telemetry_path: Option<PathBuf>,
    #[serde(default)] art_protocol: Option<String>,
    #[serde(default)] auto_lock_secs: Option<u64>,
    #[serde(default)] visualizer: Option<String>,
    #[serde(default)] radio_autoplay: Option<bool>,
    #[serde(default)] media_keys_enabled: Option<bool>,
    #[serde(default)] metrics_port: Option<u16>,
}

impl Partial {
    fn apply(self, cfg: &mut Config) {
        if let Some(v) = self.local_dirs { cfg.local_dirs = v; }
        if let Some(v) = self.exclude_dirs { cfg.exclude_dirs = v; }
        if let Some(v) = self.index_apple_music { cfg.index_apple_music = v; }
        if let Some(v) = self.index_youtube_music { cfg.index_youtube_music = v; }
        if let Some(v) = self.ytm_auth { cfg.ytm_auth = Some(v); }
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
        if let Some(v) = self.visualizer {
            if matches!(v.as_str(), "highres" | "aurora" | "waves") {
                cfg.visualizer = v;
            } else {
                cfg.warnings.push(format!("unknown visualizer '{}' — using 'highres'", v));
            }
        }
        if let Some(v) = self.radio_autoplay { cfg.radio_autoplay = v; }
        if let Some(v) = self.media_keys_enabled { cfg.media_keys_enabled = v; }
        if let Some(v) = self.metrics_port { cfg.metrics_port = v; }
    }
}

/// TOML overrides: plain fields plus a `[keys]` table of action -> [keys].
#[derive(Debug, Default, Deserialize)]
struct PartialToml {
    #[serde(default)] local_dirs: Option<Vec<PathBuf>>,
    #[serde(default)] exclude_dirs: Option<Vec<PathBuf>>,
    #[serde(default)] index_apple_music: Option<bool>,
    #[serde(default)] index_youtube_music: Option<bool>,
    #[serde(default)] ytm_auth: Option<String>,
    #[serde(default)] db_path: Option<PathBuf>,
    #[serde(default)] art_cache_dir: Option<PathBuf>,
    #[serde(default)] log_path: Option<PathBuf>,
    #[serde(default)] telemetry_path: Option<PathBuf>,
    #[serde(default)] art_protocol: Option<String>,
    #[serde(default)] auto_lock_secs: Option<u64>,
    #[serde(default)] visualizer: Option<String>,
    #[serde(default)] radio_autoplay: Option<bool>,
    #[serde(default)] keys: Option<HashMap<String, Vec<String>>>,
    #[serde(default)] theme: Option<PartialTheme>,
    #[serde(default)] apple: Option<PartialApple>,
    #[serde(default)] media_keys: Option<PartialMediaKeys>,
    #[serde(default)] telemetry: Option<PartialTelemetry>,
}

/// `[telemetry]` table: metrics HTTP endpoint.
#[derive(Debug, Default, Deserialize)]
struct PartialTelemetry {
    #[serde(default)] metrics_port: Option<u16>,
}

/// `[apple]` table: rung-3 reclaim behavior.
#[derive(Debug, Default, Deserialize)]
struct PartialApple {
    #[serde(default)] reclaim: Option<String>,
}

/// `[media_keys]` table: system media-key tap.
#[derive(Debug, Default, Deserialize)]
struct PartialMediaKeys {
    #[serde(default)] enabled: Option<bool>,
}

/// `[theme]` overrides. Every field optional, values `"#rrggbb"`.
#[derive(Debug, Default, Clone, Deserialize)]
pub struct PartialTheme {
    #[serde(default)] background: Option<String>,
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
    #[serde(default)] meter_low: Option<String>,
    #[serde(default)] meter_mid: Option<String>,
    #[serde(default)] meter_high: Option<String>,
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
        if let Some(v) = self.index_youtube_music { cfg.index_youtube_music = v; }
        if let Some(v) = self.ytm_auth { cfg.ytm_auth = Some(v); }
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
        if let Some(v) = self.visualizer {
            if matches!(v.as_str(), "highres" | "aurora" | "waves") {
                cfg.visualizer = v;
            } else {
                cfg.warnings.push(format!("unknown visualizer '{}' — using 'highres'", v));
            }
        }
        if let Some(v) = self.radio_autoplay { cfg.radio_autoplay = v; }

        if let Some(apple) = self.apple {
            if let Some(v) = apple.reclaim {
                let v = v.trim().to_ascii_lowercase();
                match v.as_str() {
                    "auto" => cfg.reclaim_auto = true,
                    "manual" => cfg.reclaim_auto = false,
                    other => {
                        cfg.warnings.push(format!("unknown [apple] reclaim '{}' — using 'auto'", other));
                        cfg.reclaim_auto = true;
                    }
                }
            }
        }
        if let Some(mk) = self.media_keys {
            if let Some(v) = mk.enabled { cfg.media_keys_enabled = v; }
        }
        if let Some(t) = self.telemetry.as_ref() {
            if let Some(v) = t.metrics_port { cfg.metrics_port = v; }
        }
        if let Some(t) = self.theme {
            apply_theme(cfg, &t);
            cfg.theme_overrides = t;
        }
        if let Some(keys) = self.keys {
            // Deterministic order (action name), so which binding wins on a
            // collision is stable even though the TOML table is a HashMap.
            let mut keys: Vec<(String, Vec<String>)> = keys.into_iter().collect();
            keys.sort_by(|a, b| a.0.cmp(&b.0));
            for (name, key_strs) in keys {
                // Aliases accepted (exact name, normalized spelling, or the
                // short aliases in `action::action_by_name`).
                let action = match action::action_by_name(&name) {
                    Some(a) => a,
                    None => {
                        cfg.warnings.push(format!("unknown action '{}'", name));
                        continue;
                    }
                };
                if action == action::Action::JumpToLetter {
                    // Modifier-only spec: the first spec is used, any extra
                    // specs are ignored with a warning. `[]` unbinds the jump.
                    if key_strs.is_empty() {
                        cfg.jump_modifier = None;
                        continue;
                    }
                    let spec = key_strs[0].trim();
                    match action::parse_jump_modifier(spec) {
                        Some(jm) => cfg.jump_modifier = Some(jm),
                        None => {
                            cfg.warnings.push(format!(
                                "unknown jump modifier '{}' for action 'jump-to-letter' (use 'alt', 'ctrl+alt', 'meta', ...)", spec));
                        }
                    }
                    for extra in &key_strs[1..] {
                        if !extra.trim().is_empty() {
                            cfg.warnings.push(format!(
                                "jump-to-letter: only the first spec is used (ignored {:?})", extra));
                        }
                    }
                    continue;
                }
                // Remove this action's existing combos — with an empty list
                // this unbinds the action entirely.
                cfg.keymap.retain(|_, v| *v != action);
                for key_str in key_strs {
                    let key_str = key_str.trim();
                    if key_str.is_empty() { continue; }
                    match action::parse_key(key_str) {
                        Some(combo) => {
                            // Same-context collision: report both actions
                            // instead of silently choosing a winner.
                            // Actions are applied alphabetically, so the
                            // alphabetically last one wins.
                            if let Some(existing) = cfg.keymap.get(&combo) {
                                if *existing != action {
                                    cfg.warnings.push(format!(
                                        "key '{}' bound to both '{}' and '{}' ('{}' wins)",
                                        action::key_label(&combo), action.name(), existing.name(), action.name()));
                                }
                            }
                            cfg.keymap.insert(combo, action);
                        }
                        None => cfg.warnings.push(format!("unknown key '{}' for action '{}'", key_str, action.name())),
                    }
                }
            }
        }
        Ok(())
    }
}

fn apply_theme(cfg: &mut Config, t: &PartialTheme) {
    apply_theme_to(&mut cfg.theme, t, &mut cfg.warnings);
}

/// Apply a `[theme]` override table to a standalone theme (used by both the
/// config loader and user theme files). Bad values push warnings.
fn apply_theme_to(theme: &mut crate::theme::Theme, t: &PartialTheme, warnings: &mut Vec<String>) {
    fn parse_bg(s: &str) -> Option<Option<(u8, u8, u8)>> {
        if s.trim().eq_ignore_ascii_case("default") { return Some(None); }
        parse_hex(s).map(Some)
    }
    // bg fields accept "default" or "#rrggbb"; handle them before the
    // `tgt` borrow below (two closures can't both borrow cfg).
    type BgSlot = fn(&mut crate::theme::Theme, Option<(u8, u8, u8)>);
    let bgs: [(&str, &Option<String>, BgSlot); 3] = [
        ("background", &t.background, |th, c| th.background = c),
        ("visualizer_bg", &t.visualizer_bg, |th, c| th.visualizer_bg = c),
        ("art_bg", &t.art_bg, |th, c| th.art_bg = c),
    ];
    for (name, v, slot) in bgs {
        if let Some(s) = v {
            match parse_bg(s) {
                Some(c) => slot(theme, c),
                None => warnings.push(format!("theme.{}: bad color '{}' (use \"default\" or \"#rrggbb\")", name, s)),
            }
        }
    }
    let tgt = theme;
    let mut assign = |name: &str, v: &Option<String>, slot: fn(&mut crate::theme::Theme, (u8, u8, u8))| {
        if let Some(s) = v {
            match parse_hex(s) {
                Some(rgb) => slot(tgt, rgb),
                None => warnings.push(format!("theme.{}: bad hex '{}'", name, s)),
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
    assign("meter_low", &t.meter_low, |th, c| th.meter_low = c);
    assign("meter_mid", &t.meter_mid, |th, c| th.meter_mid = c);
    assign("meter_high", &t.meter_high, |th, c| th.meter_high = c);
    assign("search_hint", &t.search_hint, |th, c| th.search_hint = c);
    assign("overlay_border", &t.overlay_border, |th, c| th.overlay_border = c);
    assign("overlay_key", &t.overlay_key, |th, c| th.overlay_key = c);
    assign("overlay_selected", &t.overlay_selected, |th, c| th.overlay_selected = c);
    assign("overlay_unselected", &t.overlay_unselected, |th, c| th.overlay_unselected = c);
    assign("overlay_desc", &t.overlay_desc, |th, c| th.overlay_desc = c);
    assign("overlay_playing", &t.overlay_playing, |th, c| th.overlay_playing = c);
    assign("overlay_outline", &t.overlay_outline, |th, c| th.overlay_outline = c);
    for name in t.extra.keys() {
        warnings.push(format!("unknown theme field '{}'", name));
    }
}

/// Apply config `[theme]` overrides to a standalone theme (used by the
/// runtime theme picker). Unknown/bad values are ignored (warnings dropped).
pub fn apply_overrides(theme: &mut crate::theme::Theme, overrides: &PartialTheme) {
    apply_theme_to(theme, overrides, &mut Vec::new());
}

/// `~/.config/aurora/themes` — the user theme directory.
pub fn theme_dir() -> PathBuf {
    home().join(".config").join("aurora").join("themes")
}

/// Load a user theme file: start from the default theme and apply the
/// `[theme]` overrides inside it.
pub fn load_theme_file(path: &std::path::Path) -> anyhow::Result<crate::theme::Theme> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("reading {}", path.display()))?;
    let t: PartialTheme = toml::from_str(&text)
        .with_context(|| format!("parsing {}", path.display()))?;
    let mut theme = crate::theme::Theme::default();
    let mut warnings = Vec::new();
    apply_theme_to(&mut theme, &t, &mut warnings);
    Ok(theme)
}

/// File stems (sorted, deduped) of the `.toml` files directly in `dir`.
pub fn list_themes(dir: &std::path::Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|it| it.flatten()
            .filter_map(|e| {
                let p = e.path();
                if p.extension().and_then(|x| x.to_str()) == Some("toml") {
                    p.file_stem().and_then(|s| s.to_str()).map(|s| s.to_string())
                } else {
                    None
                }
            })
            .collect())
        .unwrap_or_default();
    v.sort();
    v.dedup();
    v
}

/// Resolve one theme by name: a user file in the themes dir wins over a
/// preset of the same name. Presets are used otherwise; `None` means the
/// name is unknown (caller falls back to the default, no error).
pub fn theme_by_name(name: &str) -> Option<crate::theme::Theme> {
    let user_path = theme_dir().join(format!("{name}.toml"));
    if user_path.exists() {
        if let Ok(t) = load_theme_file(&user_path) {
            return Some(t);
        }
    }
    crate::theme::presets()
        .into_iter()
        .find(|(n, _)| n.as_str() == name)
        .map(|(_, t)| t)
}

/// Display names offered by the palette: presets plus user file stems,
/// sorted, user files winning over a preset of the same name (a single
/// name in the list means the user file wins).
pub fn available_theme_names() -> Vec<String> {
    let mut v: Vec<String> = crate::theme::presets().into_iter().map(|(n, _)| n).collect();
    for name in list_themes(&theme_dir()) {
        if !v.contains(&name) {
            v.push(name);
        }
    }
    v.sort();
    v
}

/// Resolve the startup theme: the stored choice (meta `theme`) as a preset
/// or user file, with config `[theme]` keys applied last. Unknown/empty
/// names fall back to the default theme, no error.
/// Returns (theme, name) — the resolved name (e.g. "default") when the
/// stored name is unknown.
pub fn resolve_theme(cfg: &Config, stored: Option<&str>) -> (crate::theme::Theme, String) {
    let raw = stored.unwrap_or("default").trim().to_string();
    let name = if raw.is_empty() { "default".to_string() } else { raw };
    let found = theme_by_name(&name);
    let resolved_name = if found.is_some() { name.clone() } else { "default".to_string() };
    let mut theme = found.unwrap_or_default();
    apply_theme_to(&mut theme, &cfg.theme_overrides, &mut Vec::new());
    (theme, resolved_name)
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
        let toml_str = "[theme]\nbackground = \"default\"\nvisualizer_bg = \"#112233\"\n";
        let over: PartialToml = toml::from_str(toml_str).unwrap();
        let mut cfg = Config::default();
        over.apply(&mut cfg).unwrap();
        assert_eq!(cfg.theme.background, None);
        assert_eq!(cfg.theme.visualizer_bg, Some((0x11, 0x22, 0x33)));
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
mod media_keys_tests {
    use super::*;

    #[test]
    fn media_keys_enabled_parses_true_and_false() {
        let toml_str = "[media_keys]\nenabled = false\n";
        let over: PartialToml = toml::from_str(toml_str).unwrap();
        let mut cfg = Config::default();
        over.apply(&mut cfg).unwrap();
        assert!(!cfg.media_keys_enabled);

        let toml_str = "[media_keys]\nenabled = true\n";
        let over: PartialToml = toml::from_str(toml_str).unwrap();
        let mut cfg = Config::default();
        over.apply(&mut cfg).unwrap();
        assert!(cfg.media_keys_enabled);
    }

    #[test]
    fn media_keys_defaults_to_enabled_when_table_absent() {
        let toml_str = "local_dirs = [\"~/Music\"]\n";
        let over: PartialToml = toml::from_str(toml_str).unwrap();
        let mut cfg = Config::default();
        over.apply(&mut cfg).unwrap();
        assert!(cfg.media_keys_enabled);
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

#[cfg(test)]
mod visualizer_tests {
    use super::*;

    #[test]
    fn visualizer_known_values_accepted() {
        for v in ["highres", "aurora", "waves"] {
            let toml_str = format!("visualizer = \"{}\"\n", v);
            let over: PartialToml = toml::from_str(&toml_str).unwrap();
            let mut cfg = Config::default();
            over.apply(&mut cfg).unwrap();
            assert_eq!(cfg.visualizer, v, "expected {v}");
            assert!(cfg.warnings.is_empty(), "{:?}", cfg.warnings);
        }
    }

    #[test]
    fn visualizer_unknown_warns_and_falls_back_to_highres() {
        let toml_str = "visualizer = \"bogus\"\n";
        let over: PartialToml = toml::from_str(toml_str).unwrap();
        let mut cfg = Config::default();
        over.apply(&mut cfg).unwrap();
        assert_eq!(cfg.visualizer, "highres");
        assert!(cfg.warnings.iter().any(|w| w.contains("unknown visualizer")));
    }

    #[test]
    fn visualizer_default_is_highres() {
        let cfg = Config::default();
        assert_eq!(cfg.visualizer, "highres");
    }
}

#[cfg(test)]
mod theme_file_tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "aurora-theme-test-{}-{}", std::process::id(), tag));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn load_theme_file_applies_overrides_from_default() {
        let dir = temp_dir("load");
        let path = dir.join("test-theme.toml");
        std::fs::write(&path, "border = \"#112233\"\nbackground = \"#112233\"\n").unwrap();
        let theme = load_theme_file(&path).unwrap();
        assert_eq!(theme.border, (0x11, 0x22, 0x33));
        assert_eq!(theme.background, Some((0x11, 0x22, 0x33)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn list_themes_returns_sorted_file_stems() {
        let dir = temp_dir("list");
        std::fs::write(dir.join("zeta.toml"), "border = \"#112233\"\n").unwrap();
        std::fs::write(dir.join("alpha.toml"), "border = \"#112233\"\n").unwrap();
        std::fs::write(dir.join("ignored.txt"), "border = \"#112233\"\n").unwrap();
        let names = list_themes(&dir);
        assert_eq!(names, vec!["alpha".to_string(), "zeta".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod keys_tests {
    use super::*;
    use crate::action::{Action, key_labels, parse_key};

    fn apply_keys(toml_str: &str) -> Config {
        let over: PartialToml = toml::from_str(toml_str).unwrap();
        let mut cfg = Config::default();
        over.apply(&mut cfg).unwrap();
        cfg
    }

    #[test]
    fn keys_aliases_and_shorthands_resolve() {
        let cfg = apply_keys("[keys]\n\"up\" = [\"space\"]\n\"pause\" = [\"shift+space\"]\n");
        assert_eq!(key_labels(&cfg.keymap, Action::MoveUp), vec!["space".to_string()]);
        assert_eq!(key_labels(&cfg.keymap, Action::TogglePause), vec!["shift+space".to_string()]);
        assert!(cfg.warnings.is_empty(), "{:?}", cfg.warnings);
    }

    #[test]
    fn keys_empty_list_unbinds_action() {
        let cfg = apply_keys("[keys]\n\"quit\" = []\n");
        assert!(key_labels(&cfg.keymap, Action::Quit).is_empty(), "quit should be unbound");
        // unbinding one action must not drop others
        assert!(!key_labels(&cfg.keymap, Action::MoveDown).is_empty());
        assert!(!cfg.warnings.iter().any(|w| w.contains("quit")), "unbinding is not a warning: {:?}", cfg.warnings);
    }

    #[test]
    fn keys_collision_reports_both_actions() {
        let toml_str = "[keys]\n\"move-up\" = [\"q\"]\n\"toggle-pause\" = [\"q\"]\n";
        let cfg = apply_keys(toml_str);
        let combo = parse_key("q").unwrap();
        // Alphabetically-last action wins; both names appear in the warning.
        assert_eq!(cfg.keymap.get(&combo), Some(&Action::TogglePause));
        let w = cfg.warnings.iter().find(|w| w.contains("move-up") && w.contains("toggle-pause"));
        assert!(w.is_some(), "warning should name both actions: {:?}", cfg.warnings);
    }

    #[test]
    fn keys_ctrl_alt_shift_combination_accepted() {
        let cfg = apply_keys("[keys]\n\"next\" = [\"alt+f5\", \"shift+ctrl+enter\"]\n");
        let mut labels: Vec<String> = key_labels(&cfg.keymap, Action::Next);
        labels.sort();
        assert_eq!(labels, vec!["alt+f5".to_string(), "ctrl+shift+enter".to_string()]);
    }

    #[test]
    fn keys_unknown_action_warns_and_continues() {
        let cfg = apply_keys("[keys]\n\"not-an-action\" = [\"q\"]\n\"quit\" = [\"escape\"]\n");
        assert!(cfg.warnings.iter().any(|w| w.contains("not-an-action")));
        // the remap that follows still applies
        assert!(!key_labels(&cfg.keymap, Action::Quit).is_empty());
    }

    fn jm_describe(jm: crate::action::JumpModifier) -> String {
        jm.describe()
    }

    #[test]
    fn jump_modifier_defaults_to_alt() {
        let cfg = apply_keys("[keys]\n");
        assert_eq!(cfg.jump_modifier.unwrap().describe(), "alt");
    }

    #[test]
    fn jump_modifier_modifier_only_specs_parse() {
        assert_eq!(jm_describe(crate::action::parse_jump_modifier("alt").unwrap()), "alt");
        assert_eq!(jm_describe(crate::action::parse_jump_modifier("ctrl").unwrap()), "ctrl");
        assert_eq!(jm_describe(crate::action::parse_jump_modifier("meta").unwrap()), "alt");
        assert_eq!(jm_describe(crate::action::parse_jump_modifier("option").unwrap()), "alt");
        assert_eq!(jm_describe(crate::action::parse_jump_modifier("shift").unwrap()), "shift");
        assert_eq!(jm_describe(crate::action::parse_jump_modifier("ctrl+alt").unwrap()), "ctrl+alt");
        assert_eq!(jm_describe(crate::action::parse_jump_modifier("alt+shift").unwrap()), "shift+alt");
        assert_eq!(jm_describe(crate::action::parse_jump_modifier("shift+ctrl").unwrap()), "ctrl+shift");
        assert_eq!(jm_describe(crate::action::parse_jump_modifier("meta+alt").unwrap()), "alt");
    }

    #[test]
    fn jump_modifier_rejects_letter_bearing_and_empty_specs() {
        assert!(crate::action::parse_jump_modifier("alt+a").is_none());
        assert!(crate::action::parse_jump_modifier("f5").is_none());
        assert!(crate::action::parse_jump_modifier("f5+alt").is_none());
        assert!(crate::action::parse_jump_modifier("").is_none());
        assert!(crate::action::parse_jump_modifier("   ").is_none());
        assert!(crate::action::parse_jump_modifier("garbage").is_none());
    }

    #[test]
    fn jump_modifier_replaces_default() {
        let cfg = apply_keys("[keys]\n\"jump-to-letter\" = [\"ctrl\"]\n");
        assert_eq!(cfg.jump_modifier.unwrap().describe(), "ctrl");
        assert!(cfg.warnings.is_empty(), "{:?}", cfg.warnings);
    }

    #[test]
    fn jump_modifier_empty_list_disables_jump() {
        let cfg = apply_keys("[keys]\n\"jump-to-letter\" = []\n");
        assert!(cfg.jump_modifier.is_none());
    }

    #[test]
    fn jump_modifier_unknown_spec_warns_and_keeps_default() {
        let cfg = apply_keys("[keys]\n\"jump-to-letter\" = [\"f5\"]\n");
        assert_eq!(cfg.jump_modifier.unwrap().describe(), "alt");
        assert!(cfg.warnings.iter().any(|w| w.contains("unknown jump modifier")), "{:?}", cfg.warnings);
    }

    #[test]
    fn jump_modifier_multiple_specs_warns_and_uses_first() {
        let cfg = apply_keys("[keys]\n\"jump-to-letter\" = [\"ctrl\", \"alt\"]\n");
        assert_eq!(cfg.jump_modifier.unwrap().describe(), "ctrl");
        assert!(cfg.warnings.iter().any(|w| w.contains("only the first spec")), "{:?}", cfg.warnings);
    }

    #[test]
    fn jump_modifier_resolves_alias_name() {
        let cfg = apply_keys("[keys]\n\"jump\" = [\"shift\"]\n");
        assert_eq!(cfg.jump_modifier.unwrap().describe(), "shift");
    }
}

/// Persist one boolean setting to the user's config.toml, preserving every
/// other key (and any unknown sections). Returns an error if the file is
/// not parseable TOML.
pub fn save_bool(key: &str, value: bool) -> Result<()> {
    let path = home().join(".config/aurora/config.toml");
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let mut doc: toml::Value = if text.trim().is_empty() {
        toml::Value::Table(toml::map::Map::new())
    } else {
        toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?
    };
    let root = doc
        .as_table_mut()
        .context("config.toml root is not a table")?;
    match key {
        "index_apple_music" | "index_youtube_music" | "radio_autoplay" => {
            root.insert(key.to_string(), toml::Value::Boolean(value));
        }
        "media_keys_enabled" => {
            let t = root.entry("media_keys").or_insert_with(|| toml::Value::Table(toml::map::Map::new()));
            let t = t.as_table_mut().context("[media_keys] is not a table")?;
            t.insert("enabled".to_string(), toml::Value::Boolean(value));
        }
        "reclaim_auto" => {
            let t = root.entry("apple").or_insert_with(|| toml::Value::Table(toml::map::Map::new()));
            let t = t.as_table_mut().context("[apple] is not a table")?;
            t.insert("reclaim".to_string(), toml::Value::String(if value { "auto" } else { "manual" }.to_string()));
        }
        _ => anyhow::bail!("unknown setting: {key}"),
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&path, toml::to_string_pretty(&doc)?)
        .with_context(|| format!("writing {}", path.display()))
}
