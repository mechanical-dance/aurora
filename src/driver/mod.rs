use anyhow::Result;

pub mod apple;
pub mod local;

/// Abstraction over the two playback backends.
/// The orchestrator talks only to this trait.
#[allow(dead_code)]
pub trait Driver {
    fn name(&self) -> &'static str;
    fn load_and_play(&mut self, item: &crate::models::MediaItem) -> Result<()>;
    fn pause(&mut self) -> Result<()>;
    fn resume(&mut self) -> Result<()>;
    fn stop(&mut self) -> Result<()>;
    fn next(&mut self) -> Result<()>;
    fn previous(&mut self) -> Result<()>;
    fn seek(&mut self, secs: f64) -> Result<()>;
    fn duration(&mut self) -> Result<f64>;
    fn position(&mut self) -> Result<f64>;
    fn is_paused(&mut self) -> Result<bool>;
    fn current_path(&self) -> Option<&std::path::PathBuf>;
}
