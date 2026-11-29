//! Real-art rendering + terminal detection.

use anyhow::{Context, Result};
use image::{DynamicImage, GenericImageView};

/// Crushed artwork grid: one cell per character column/row, full █ blocks,
/// nearest-neighbor downsample, quantized palette (color banding).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CrushedGrid {
    /// One row per block row; each cell is a single (r,g,b) color.
    pub rows: Vec<Vec<(u8, u8, u8)>>,
    pub cols: u32,
}

/// Number of color levels per channel. 8 levels -> chunky banding.
const LEVELS: u8 = 8;

fn quantize(c: (u8, u8, u8)) -> (u8, u8, u8) {
    let q = |v: u8| -> u8 {
        let step = 255 / (LEVELS as u16 - 1); // 36
        let idx = (v as u16 / step).min((LEVELS - 1) as u16);
        (idx * step) as u8
    };
    (q(c.0), q(c.1), q(c.2))
}

/// Downsample the image to at most `cols x rows` pixels (nearest-neighbor,
/// letterboxed, centered) and quantize each pixel. Output is `cols x rows`.
pub fn render(img: &DynamicImage, cols: u32, rows: u32) -> CrushedGrid {
    let cols = cols.max(1);
    let rows = rows.max(1);
    let blank = CrushedGrid {
        cols,
        rows: vec![vec![(0, 0, 0); cols as usize]; rows as usize],
    };
    let (iw, ih) = img.dimensions();
    if iw == 0 || ih == 0 {
        return blank;
    }

    let aspect = iw as f64 / ih as f64;
    let box_aspect = cols as f64 / rows as f64;
    let (sw, sh) = if aspect > box_aspect {
        (cols, (cols as f64 / aspect).round().max(1.0) as u32)
    } else {
        ((rows as f64 * aspect).round().max(1.0) as u32, rows)
    };
    let sw = sw.min(cols);
    let sh = sh.min(rows);

    let resized = img.resize(sw, sh, image::imageops::FilterType::Nearest);
    let (w, h) = resized.dimensions();

    let x_off = (cols as f64 - w as f64) / 2.0;
    let y_off = (rows as f64 - h as f64) / 2.0;

    let mut grid_rows = Vec::with_capacity(rows as usize);
    for y in 0..rows {
        let mut row = Vec::with_capacity(cols as usize);
        for x in 0..cols {
            let px = x as f64 - x_off;
            let py = y as f64 - y_off;
            let color = if px >= 0.0 && px < w as f64 && py >= 0.0 && py < h as f64 {
                let sx = px.min(w.saturating_sub(1) as f64) as u32;
                let sy = py.min(h.saturating_sub(1) as f64) as u32;
                let p = resized.get_pixel(sx, sy);
                quantize((p[0], p[1], p[2]))
            } else {
                (0, 0, 0)
            };
            row.push(color);
        }
        grid_rows.push(row);
    }
    CrushedGrid { rows: grid_rows, cols }
}

/// Load a file and render it.
pub fn render_from_file(path: &std::path::Path, cols: u32, rows: u32) -> Result<CrushedGrid> {
    let img = image::open(path).with_context(|| format!("opening {}", path.display()))?;
    Ok(render(&img, cols, rows))
}

/// Spawn a background render; returns the receiver for the grid.
pub fn spawn_render(
    path: std::path::PathBuf,
    cols: u32,
    rows: u32,
) -> std::sync::mpsc::Receiver<Result<CrushedGrid>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let result = render_from_file(&path, cols, rows);
        let _ = tx.send(result);
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, ImageBuffer, Rgb, RgbImage};

    #[test]
    fn detected_terminal_returns_known_or_fallback() {
        let d = super::detected_terminal();
        assert!(matches!(d, "ghostty" | "kitty" | "iterm2" | "terminal"));
    }

    fn tiny(w: u32, h: u32, color: (u8, u8, u8)) -> DynamicImage {
        let img = ImageBuffer::from_fn(w, h, |_x, _y| Rgb([color.0, color.1, color.2]));
        DynamicImage::ImageRgb8(img)
    }

    #[test]
    fn nearest_neighbor_holds_constant_colors() {
        let img = tiny(8, 8, (200, 100, 40));
        let grid = render(&img, 4, 4);
        assert_eq!(grid.cols, 4);
        assert_eq!(grid.rows.len(), 4);
        for row in &grid.rows {
            for c in row {
                assert_eq!(c, &quantize((200, 100, 40)));
            }
        }
    }

    #[test]
    fn zero_size_image_yields_blank_grid() {
        let img = DynamicImage::ImageRgb8(RgbImage::new(0, 0));
        let grid = render(&img, 4, 4);
        assert_eq!(grid.rows.len(), 4);
        for row in &grid.rows {
            for c in row { assert_eq!(c, &(0, 0, 0)); }
        }
    }

    #[test]
    fn letterboxing_leaves_bars() {
        // Wide image in a tall-ish box: should letterbox top/bottom.
        let img = tiny(64, 16, (10, 20, 30));
        let grid = render(&img, 20, 10);
        // top row should be black (letterbox), bottom row black too.
        let top = grid.rows[0].first().unwrap();
        let bottom = grid.rows.last().unwrap().first().unwrap();
        assert_eq!(top, &(0, 0, 0));
        assert_eq!(bottom, &(0, 0, 0));
        // a middle row should be the quantized color
        let mid = grid.rows[5][10];
        assert_eq!(mid, quantize((10, 20, 30)));
    }

    #[test]
    fn quantization_bands_channels() {
        // Colors along a blue ramp should collapse to quantized values.
        let a = quantize((0, 0, 0));
        let b = quantize((0, 0, 32));
        let c = quantize((0, 0, 255));
        assert_eq!(a, (0, 0, 0));
        assert_eq!(b, quantize((0, 0, 32)));
        assert_eq!(c, (0, 0, 252));
        // quantization is monotonic: bigger input -> never smaller output
        assert!(quantize((0, 0, 200)).2 >= quantize((0, 0, 32)).2);
    }
}

/// Terminal family detected from TERM / TERM_PROGRAM. Used to surface the
/// real-art-support line and any future kitty/ghostty/iterm2 image path.
/// Falls back to "terminal" (half-block renderer today; always works).
pub fn detected_terminal() -> &'static str {
    let term = std::env::var("TERM").unwrap_or_default().to_lowercase();
    let tp = std::env::var("TERM_PROGRAM").unwrap_or_default().to_lowercase();
    let hay = format!("{term} {tp}");
    if hay.contains("ghostty") {
        "ghostty"
    } else if hay.contains("kitty") {
        "kitty"
    } else if hay.contains("iterm") {
        "iterm2"
    } else {
        "terminal"
    }
}
