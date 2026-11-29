use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::collections::HashMap;
use crate::action::{self, Action, KeyCombo, Keymap};

#[derive(Debug, Clone)]
pub struct Config {
    pub keymap: Keymap,
    pub warnings: Vec<String>,
    /// Directories scanned for local audio files.
    pub local_dirs: Vec<PathBuf>,
    /// Apple Music source toggle.
    pub index_apple_music: bool,
    /// Local SQLite path (default ~/.local/share/aurora/aurora.db)
    pub db_path: PathBuf,
    /// Artwork cache dir (default ~/.cache/aurora/art)
    pub art_cache_dir: PathBuf,
    /// Timestamped error log path (default ~/.local/share/aurora/error.log)
    pub log_path: PathBuf,
    pub telemetry_path: PathBuf,
}

fn home() -> PathBuf {
    std::env::var("HOME").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("."))
}

impl Default for Config {
    fn default() -> Self {
        let h = home();
        Config {
            local_dirs: vec![h.join("Music")],
            index_apple_music: true,
            db_path: h.join(".local/share/aurora/aurora.db"),
            art_cache_dir: h.join(".cache/aurora/art"),
            log_path: h.join(".local/share/aurora/error.log"),
            telemetry_path: h.join(".local/share/aurora/telemetry.log"),
            keymap: action::default_keymap(),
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
        Ok(cfg)
    }
}

/// Empty-ish struct for JSON overrides; each field optional.
#[derive(Debug, Default, Deserialize)]
struct Partial {
    #[serde(default)] local_dirs: Option<Vec<PathBuf>>,
    #[serde(default)] index_apple_music: Option<bool>,
    #[serde(default)] db_path: Option<PathBuf>,
    #[serde(default)] art_cache_dir: Option<PathBuf>,
    #[serde(default)] log_path: Option<PathBuf>,
    #[serde(default)] telemetry_path: Option<PathBuf>,
}

impl Partial {
    fn apply(self, cfg: &mut Config) {
        if let Some(v) = self.local_dirs { cfg.local_dirs = v; }
        if let Some(v) = self.index_apple_music { cfg.index_apple_music = v; }
        if let Some(v) = self.db_path { cfg.db_path = v; }
        if let Some(v) = self.art_cache_dir { cfg.art_cache_dir = v; }
        if let Some(v) = self.log_path { cfg.log_path = v; }
        if let Some(v) = self.telemetry_path { cfg.telemetry_path = v; }
    }
}

/// TOML overrides: plain fields plus a `[keys]` table of action -> [keys].
#[derive(Debug, Default, Deserialize)]
struct PartialToml {
    #[serde(default)] local_dirs: Option<Vec<PathBuf>>,
    #[serde(default)] index_apple_music: Option<bool>,
    #[serde(default)] db_path: Option<PathBuf>,
    #[serde(default)] art_cache_dir: Option<PathBuf>,
    #[serde(default)] log_path: Option<PathBuf>,
    #[serde(default)] telemetry_path: Option<PathBuf>,
    #[serde(default)] keys: Option<HashMap<String, Vec<String>>>,
}

impl PartialToml {
    fn apply(self, cfg: &mut Config) -> Result<()> {
        if let Some(v) = self.local_dirs { cfg.local_dirs = v; }
        if let Some(v) = self.index_apple_music { cfg.index_apple_music = v; }
        if let Some(v) = self.db_path { cfg.db_path = v; }
        if let Some(v) = self.art_cache_dir { cfg.art_cache_dir = v; }
        if let Some(v) = self.log_path { cfg.log_path = v; }
        if let Some(v) = self.telemetry_path { cfg.telemetry_path = v; }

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
