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

/// Downsample the image to `cols` x `rows*2` pixels, then map each cell
/// to an upper-half-block with fg = top pixel, bg = bottom pixel.
pub fn render(img: &DynamicImage, cols: u32, rows: u32) -> HalfBlockGrid {
    let target_h = (rows * 2).max(1);
    let resized = img.resize(
        cols.max(1), target_h,
        image::imageops::FilterType::Triangle,
    );
    let (w, h) = resized.dimensions();
    let mut grid_rows = Vec::with_capacity(rows as usize);
    for r in 0..rows {
        let y_top = (r * 2).min(h.saturating_sub(1));
        let y_bot = (r * 2 + 1).min(h.saturating_sub(1));
        let mut row = Vec::with_capacity(cols as usize);
        for x in 0..cols {
            let p_top = resized.get_pixel(x.min(w.saturating_sub(1)), y_top);
            let p_bot = resized.get_pixel(x.min(w.saturating_sub(1)), y_bot);
            row.push(Cell {
                fg: (p_top[0], p_top[1], p_top[2]),
                bg: (p_bot[0], p_bot[1], p_bot[2]),
            });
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
