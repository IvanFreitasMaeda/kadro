//! Reads QR codes in captures, in pure Rust (rqrr), so it works the same on
//! macOS, Windows and Linux with nothing to install and nothing leaving the computer.

use image::RgbaImage;
use serde::Serialize;

/// A QR code found in an image: its content and its bounding box, in pixels of
/// the image that was read.
#[derive(Debug, Clone, Serialize)]
pub struct Code {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Finds and decodes the QR codes in `img`, top to bottom. Light-on-dark codes
/// (common in dark themes) are read too.
pub fn read(img: &RgbaImage) -> Vec<Code> {
    if img.width() < 21 || img.height() < 21 {
        return Vec::new();
    }
    let luma = to_luma(img);
    let mut codes = decode(img.width() as usize, img.height() as usize, &luma, false);
    if codes.is_empty() {
        codes = decode(img.width() as usize, img.height() as usize, &luma, true);
    }
    codes.sort_by(|a, b| (a.y, a.x).partial_cmp(&(b.y, b.x)).unwrap());
    codes
}

/// Grey levels, with transparent pixels as white (the quiet zone of a code).
fn to_luma(img: &RgbaImage) -> Vec<u8> {
    img.pixels()
        .map(|p| {
            let [r, g, b, a] = p.0;
            let y = (r as u32 * 77 + g as u32 * 150 + b as u32 * 29) >> 8;
            let a = a as u32;
            ((y * a + 255 * (255 - a)) / 255) as u8
        })
        .collect()
}

fn decode(w: usize, h: usize, luma: &[u8], invert: bool) -> Vec<Code> {
    let mut prepared = rqrr::PreparedImage::prepare_from_greyscale(w, h, |x, y| {
        let v = luma[y * w + x];
        if invert {
            255 - v
        } else {
            v
        }
    });
    let mut out: Vec<Code> = Vec::new();
    for grid in prepared.detect_grids() {
        let Ok((_, text)) = grid.decode() else {
            continue;
        };
        let xs = grid.bounds.map(|p| p.x as f32);
        let ys = grid.bounds.map(|p| p.y as f32);
        let x = xs.iter().copied().fold(f32::MAX, f32::min).max(0.0);
        let y = ys.iter().copied().fold(f32::MAX, f32::min).max(0.0);
        let x2 = xs.iter().copied().fold(f32::MIN, f32::max).min(w as f32);
        let y2 = ys.iter().copied().fold(f32::MIN, f32::max).min(h as f32);
        // The same code can be found twice (e.g. through different finder triples).
        if out
            .iter()
            .any(|c| c.text == text && (c.x - x).abs() < 4.0 && (c.y - y).abs() < 4.0)
        {
            continue;
        }
        out.push(Code {
            text,
            x,
            y,
            w: x2 - x,
            h: y2 - y,
        });
    }
    out
}

/// Whether `text` is a web link that may be opened in the browser. Other schemes
/// (file:, custom app links, scripts) are only ever copied.
pub fn is_web_link(text: &str) -> bool {
    let t = text.trim();
    let lower = t.get(..8).unwrap_or(t).to_ascii_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://"))
        && !t.chars().any(|c| c.is_whitespace() || c.is_control())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_links() {
        assert!(is_web_link("https://example.com/a?b=c"));
        assert!(is_web_link("HTTP://EXAMPLE.COM"));
        assert!(!is_web_link("javascript:alert(1)"));
        assert!(!is_web_link("file:///etc/passwd"));
        assert!(!is_web_link("https://a b"));
        assert!(!is_web_link("WIFI:S:net;T:WPA;P:x;;"));
    }

    fn load(png: &[u8]) -> RgbaImage {
        image::load_from_memory_with_format(png, image::ImageFormat::Png)
            .unwrap()
            .to_rgba8()
    }

    #[test]
    fn reads_a_link() {
        let codes = read(&load(include_bytes!("../tests/fixtures/qr-light.png")));
        assert_eq!(codes.len(), 1);
        assert_eq!(codes[0].text, "https://github.com/IvanFreitasMaeda/kadro");
        // The box covers the code (pasted at 20,20: 4 px quiet-zone modules, then 29 modules of 4 px).
        assert!(codes[0].x >= 30.0 && codes[0].x <= 40.0, "{:?}", codes[0]);
        assert!(codes[0].w >= 112.0 && codes[0].w <= 124.0, "{:?}", codes[0]);
    }

    #[test]
    fn reads_light_on_dark() {
        let codes = read(&load(include_bytes!("../tests/fixtures/qr-dark.png")));
        assert_eq!(codes.len(), 1);
        assert_eq!(codes[0].text, "WIFI:S:Casa;T:WPA;P:segredo;;");
    }

    #[test]
    fn tiny_image_has_no_codes() {
        assert!(read(&RgbaImage::new(10, 10)).is_empty());
    }
}
