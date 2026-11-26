use anyhow::{Context, Result};
use image::{DynamicImage, GenericImageView};

/// Half-block cell: fg color for top pixel, bg for bottom pixel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub fg: (u8, u8, u8),
    pub bg: (u8, u8, u8),
}

/// Rendered artwork as rows of half-block cells.
/// 1 character row = 2 vertical pixels.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HalfBlockGrid {
    pub rows: Vec<Vec<Cell>>,
    pub cols: u32,
}

/// Downsample the image to `cols x rows*2` pixels while preserving aspect
/// ratio (letterboxed, centered), then map each cell to an upper-half-block
/// with fg = top pixel, bg = bottom pixel.
pub fn render(img: &DynamicImage, cols: u32, rows: u32) -> HalfBlockGrid {
    let cols = cols.max(1);
    let rows = rows.max(1);
    let (iw, ih) = img.dimensions();
    let blank = HalfBlockGrid {
        cols,
        rows: vec![vec![Cell { fg: (0,0,0), bg: (0,0,0) }; cols as usize]; rows as usize],
    };
    if iw == 0 || ih == 0 { return blank; }

    let box_w = cols as f64;
    let box_h = (rows * 2) as f64;
    let aspect = iw as f64 / ih as f64;
    let box_aspect = box_w / box_h;
    let (sw, sh) = if aspect > box_aspect {
        (box_w, box_w / aspect)
    } else {
        (box_h * aspect, box_h)
    };
    let sw = sw.max(1.0) as u32;
    let sh = sh.max(1.0) as u32;

    let resized = img.resize(sw, sh, image::imageops::FilterType::Triangle);
    let (w, h) = resized.dimensions();
    let x_off = (cols as f64 - w as f64) / 2.0;
    let y_off = (rows as f64 * 2.0 - h as f64) / 2.0;

    let mut grid_rows = Vec::with_capacity(rows as usize);
    for r in 0..rows {
        let mut row = Vec::with_capacity(cols as usize);
        for x in 0..cols {
            let mut fg = (0u8, 0u8, 0u8);
            let mut bg = (0u8, 0u8, 0u8);
            let px = x as f64 - x_off;
            if px >= 0.0 && px < w as f64 {
                let py_top = (r * 2) as f64 - y_off;
                let py_bot = (r * 2 + 1) as f64 - y_off;
                let sx = px.min(w.saturating_sub(1) as f64) as u32;
                if py_top >= 0.0 && py_top < h as f64 {
                    let p = resized.get_pixel(sx, py_top.min(h.saturating_sub(1) as f64) as u32);
                    fg = (p[0], p[1], p[2]);
                }
                if py_bot >= 0.0 && py_bot < h as f64 {
                    let p = resized.get_pixel(sx, py_bot.min(h.saturating_sub(1) as f64) as u32);
                    bg = (p[0], p[1], p[2]);
                }
            }
            row.push(Cell { fg, bg });
        }
        grid_rows.push(row);
    }
    HalfBlockGrid { rows: grid_rows, cols }
}

/// Load and render artwork from a file path.
pub fn render_from_file(path: &std::path::Path, cols: u32, rows: u32) -> Result<HalfBlockGrid> {
    let img = image::open(path).with_context(|| format!("opening art {}", path.display()))?;
    Ok(render(&img, cols, rows))
}

/// Background-thread friendly render: returns the grid via channel.
pub fn spawn_render(
    path: std::path::PathBuf, cols: u32, rows: u32,
) -> std::sync::mpsc::Receiver<Result<HalfBlockGrid>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let res = render_from_file(&path, cols, rows);
        let _ = tx.send(res);
    });
    rx
}

/// Placeholder grid (no art): subtle checkerboard + centered label.
pub fn placeholder_grid(cols: u32, rows: u32) -> HalfBlockGrid {
    let mut grid_rows = Vec::with_capacity(rows as usize);
    for r in 0..rows {
        let mut row = Vec::with_capacity(cols as usize);
        for x in 0..cols {
            let shade = if (r + x) % 2 == 0 { (22u8, 22u8, 26u8) } else { (26u8, 26u8, 32u8) };
            row.push(Cell { fg: shade, bg: shade });
        }
        grid_rows.push(row);
    }
    HalfBlockGrid { rows: grid_rows, cols }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    #[test]
    fn aspect_preserved_portrait_image_not_stretched() {
        // 200x400 (1:2 aspect) image into a wide box (40 cols x 10 rows)
        let img = RgbImage::from_fn(200, 400, |x, y| {
            Rgb([(x * 255 / 200) as u8, (y * 255 / 400) as u8, 128])
        });
        let grid = render(&DynamicImage::ImageRgb8(img), 40, 10);
        assert_eq!(grid.cols, 40);
        assert_eq!(grid.rows.len(), 10);
        // Non-empty art must not fill the box edge-to-edge horizontally:
        // a 1:2 image in a wide box is letterboxed => some columns stay black.
        let black_cols = (0..40).filter(|&x| grid.rows.iter().all(|r| r[x].fg == (0, 0, 0) && r[x].bg == (0, 0, 0))).count();
        assert!(black_cols > 0, "expected letterbox bars, saw none");
    }

    #[test]
    fn aspect_preserved_landscape_image_letterboxed() {
        let img = RgbImage::from_fn(400, 100, |x, y| Rgb([(x * 255 / 400) as u8, (y * 255 / 100) as u8, 200]));
        let grid = render(&DynamicImage::ImageRgb8(img), 40, 10);
        // Landscape image into a tall box → some rows stay black.
        let black_rows = (0..10).filter(|&r| grid.rows[r].iter().all(|c| c.fg == (0, 0, 0) && c.bg == (0, 0, 0))).count();
        assert!(black_rows > 0, "expected letterbox rows, saw none");
    }

    #[test]
    fn zero_size_image_yields_blank_grid() {
        let img = RgbImage::from_fn(0, 0, |_, _| Rgb([255, 255, 255]));
        let grid = render(&DynamicImage::ImageRgb8(img), 5, 2);
        assert_eq!(grid.rows.len(), 2);
        assert!(grid.rows.iter().all(|row| row.iter().all(|c| *c == Cell { fg: (0,0,0), bg: (0,0,0) })));
    }
}
