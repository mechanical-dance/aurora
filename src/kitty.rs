//! Kitty graphics escape sequences for the art pane (Kitty-classic protocol).
//!
//! Kitty graphics is sent out-of-band after each `terminal.draw`, so the
//! on-screen buffer never carries it. Animation is not supported; the art
//! pane stays static between tracks.

use image::DynamicImage;
use ratatui::layout::Rect;

/// Kitty image id reserved for the art pane.
pub const ID: u32 = 7;
/// Kitty image id reserved for the animated aurora (visualizer).
pub const ID_AURORA: u32 = 8;

/// Chunk size for the base64 payload sent in a single kitty escape.
const CHUNK: usize = 4096;

/// Transmit an image to the terminal, returning the escape-sequence string.
/// The image is downscaled so its longest side is at most 600 px before
/// PNG-encoding — larger than a terminal cell anyway.
pub fn transmit_id(img: &DynamicImage, id: u32) -> String {
    let mut img = img.clone();
    let (w, h) = (img.width(), img.height());
    let max = w.max(h);
    if max > 600 {
        let scale = 600.0 / max as f64;
        let new_w = ((w as f64) * scale).round().max(1.0) as u32;
        let new_h = ((h as f64) * scale).round().max(1.0) as u32;
        img = img.resize(new_w, new_h, image::imageops::FilterType::Triangle);
    }
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("PNG encode");
    let b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &png);
    let mut out = String::new();
    let mut first = true;
    let mut i = 0;
    while i < b64.len() {
        let end = (i + CHUNK).min(b64.len());
        let m = if end >= b64.len() { "0" } else { "1" };
        if first {
            out.push_str(&format!("\x1b_Ga=t,f=100,i={id},q=2,m={m};{chunk}\x1b\\", chunk = &b64[i..end]));
            first = false;
        } else {
            out.push_str(&format!("\x1b_Gm={m};{chunk}\x1b\\", chunk = &b64[i..end]));
        }
        i = end;
    }
    out
}

/// Transmit the art image (id 7). See [`transmit_id`].
pub fn transmit(img: &DynamicImage) -> String {
    transmit_id(img, ID)
}

/// Place an image at (x, y) — 1-based cell coordinates, width/height in cells.
pub fn place_id(r: Rect, id: u32) -> String {
    format!(
        "\x1b7\x1b[{};{}H\x1b_Ga=p,i={id},p=1,c={},r={},C=1,q=2\x1b\\\x1b8",
        r.y + 1,
        r.x + 1,
        r.width,
        r.height
    )
}

/// Place the art image (id 7). See [`place_id`].
pub fn place(r: Rect) -> String {
    place_id(r, ID)
}

/// Hide a placed image (keeps the transmitted data).
pub fn hide_id(id: u32) -> String {
    format!("\x1b_Ga=d,d=i,i={id},q=2\x1b\\")
}

/// Hide the art image (id 7). See [`hide_id`].
pub fn hide() -> String {
    hide_id(ID)
}

/// Free a transmitted image (and hide it).
pub fn free_id(id: u32) -> String {
    format!("\x1b_Ga=d,d=I,i={id},q=2\x1b\\")
}

/// Free the art image (id 7). See [`free_id`].
pub fn free() -> String {
    free_id(ID)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_image() -> DynamicImage {
        let img = image::RgbaImage::new(10, 10);
        image::DynamicImage::ImageRgba8(img)
    }

    #[test]
    fn transmit_single_chunk_shape() {
        let s = transmit(&dummy_image());
        assert!(s.starts_with("\x1b_Ga=t,f=100,i=7,q=2,m=0;"), "got: {:?}", &s[..60]);
        assert!(s.ends_with("\x1b\\"), "got: {:?}", &s[s.len().saturating_sub(5)..]);
    }

    #[test]
    fn transmit_aurora_uses_id_8() {
        let s = transmit_id(&dummy_image(), ID_AURORA);
        assert!(s.starts_with("\x1b_Ga=t,f=100,i=8,q=2,m=0;"), "got: {:?}", &s[..60]);
    }

    #[test]
    fn place_format() {
        let r = Rect::new(2, 3, 10, 20);
        assert_eq!(
            place(r),
            "\x1b7\x1b[4;3H\x1b_Ga=p,i=7,p=1,c=10,r=20,C=1,q=2\x1b\\\x1b8"
        );
    }

    #[test]
    fn place_aurora_uses_id_8() {
        let r = Rect::new(1, 2, 3, 4);
        assert_eq!(
            place_id(r, ID_AURORA),
            "\x1b7\x1b[3;2H\x1b_Ga=p,i=8,p=1,c=3,r=4,C=1,q=2\x1b\\\x1b8"
        );
    }

    #[test]
    fn hide_and_free() {
        assert_eq!(hide(), "\x1b_Ga=d,d=i,i=7,q=2\x1b\\");
        assert_eq!(free(), "\x1b_Ga=d,d=I,i=7,q=2\x1b\\");
        assert_eq!(hide_id(ID_AURORA), "\x1b_Ga=d,d=i,i=8,q=2\x1b\\");
        assert_eq!(free_id(ID_AURORA), "\x1b_Ga=d,d=I,i=8,q=2\x1b\\");
    }
}
