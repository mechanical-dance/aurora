//! Art loading + rendering (ratatui-image handles the actual drawing).

use anyhow::{Context, Result};
use image::DynamicImage;

/// Spawn a background load; the receiver yields the decoded image.
pub fn spawn_load(
    path: std::path::PathBuf,
) -> std::sync::mpsc::Receiver<Result<DynamicImage>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let result = (|| -> Result<DynamicImage> {
            let img = image::ImageReader::open(&path)
                .with_context(|| format!("opening {}", path.display()))?
                .with_guessed_format()
                .with_context(|| format!("guessing format of {}", path.display()))?
                .decode()
                .with_context(|| format!("decoding {}", path.display()))?;
            Ok(img)
        })();
        let _ = tx.send(result);
    });
    rx
}
