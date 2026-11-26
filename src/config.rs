use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    /// Directories scanned for local audio files.
    pub local_dirs: Vec<PathBuf>,
    /// Apple Music source toggle.
    pub index_apple_music: bool,
    /// Local SQLite path (default ~/.local/share/hybrid-tui/hybrid.db)
    pub db_path: PathBuf,
    /// Artwork cache dir (default ~/.cache/hybrid-tui/art)
    pub art_cache_dir: PathBuf,
    /// Seconds between hard resync of the predictive clock.
    pub sync_interval_secs: u64,
    /// Timestamped error log path (default ~/.local/share/hybrid-tui/error.log)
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
            db_path: h.join(".local/share/hybrid-tui/hybrid.db"),
            art_cache_dir: h.join(".cache/hybrid-tui/art"),
            sync_interval_secs: 12,
            log_path: h.join(".local/share/hybrid-tui/error.log"),
            telemetry_path: h.join(".local/share/hybrid-tui/telemetry.log"),
        }
    }
}

impl Config {
    pub fn load() -> Result<Config> {
        let h = home();
        let config_path = h.join(".config/hybrid-tui/config.json");
        let mut cfg = Config::default();
        if config_path.exists() {
            let text = std::fs::read_to_string(&config_path)
                .with_context(|| format!("reading {}", config_path.display()))?;
            let over: Partial = serde_json::from_str(&text)
                .with_context(|| format!("parsing {}", config_path.display()))?;
            over.apply(&mut cfg);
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
    #[serde(default)] sync_interval_secs: Option<u64>,
    #[serde(default)] log_path: Option<PathBuf>,
    #[serde(default)] telemetry_path: Option<PathBuf>,
}

impl Partial {
    fn apply(self, cfg: &mut Config) {
        if let Some(v) = self.local_dirs { cfg.local_dirs = v; }
        if let Some(v) = self.index_apple_music { cfg.index_apple_music = v; }
        if let Some(v) = self.db_path { cfg.db_path = v; }
        if let Some(v) = self.art_cache_dir { cfg.art_cache_dir = v; }
        if let Some(v) = self.sync_interval_secs { cfg.sync_interval_secs = v; }
        if let Some(v) = self.log_path { cfg.log_path = v; }
        if let Some(v) = self.telemetry_path { cfg.telemetry_path = v; }
    }
}
