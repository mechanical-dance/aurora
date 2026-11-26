use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    /// Directories scanned for local audio files.
    pub local_dirs: Vec<PathBuf>,
    /// Apple Music source toggle + track cap (perf guard).
    pub index_apple_music: bool,
    pub apple_music_limit: usize,
    /// Local SQLite path (default ~/.local/share/hybrid-tui/hybrid.db)
    pub db_path: PathBuf,
    /// Artwork cache dir (default ~/.cache/hybrid-tui/art)
    pub art_cache_dir: PathBuf,
    /// Seconds between hard resync of the predictive clock.
    pub sync_interval_secs: u64,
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
            apple_music_limit: 500,
            db_path: h.join(".local/share/hybrid-tui/hybrid.db"),
            art_cache_dir: h.join(".cache/hybrid-tui/art"),
            sync_interval_secs: 12,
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
    #[serde(default)] apple_music_limit: Option<usize>,
    #[serde(default)] db_path: Option<PathBuf>,
    #[serde(default)] art_cache_dir: Option<PathBuf>,
    #[serde(default)] sync_interval_secs: Option<u64>,
}

impl Partial {
    fn apply(self, cfg: &mut Config) {
        if let Some(v) = self.local_dirs { cfg.local_dirs = v; }
        if let Some(v) = self.index_apple_music { cfg.index_apple_music = v; }
        if let Some(v) = self.apple_music_limit { cfg.apple_music_limit = v; }
        if let Some(v) = self.db_path { cfg.db_path = v; }
        if let Some(v) = self.art_cache_dir { cfg.art_cache_dir = v; }
        if let Some(v) = self.sync_interval_secs { cfg.sync_interval_secs = v; }
    }
}
