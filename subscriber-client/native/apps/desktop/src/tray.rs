//! The tray icon: the desktop equivalent of the extension's toolbar badge.
//!
//! It is the Stargrain sparkle (the four-point star of the extension's icon, with its small
//! companion star), drawn in the colour of the latest result's impact grade, using the extension's
//! badge colours (A dark green, B green, C yellow, D and E orange, F red), and grey until there is a
//! result. macOS and Linux also show the code itself next to it; every platform shows it in the
//! tooltip.

use tauri::image::Image;

const SIZE: u32 = 32;
/// Samples per pixel along each axis, for smooth edges.
const SUPERSAMPLE: u32 = 4;

fn parse_hex(color: &str) -> [u8; 3] {
    let c = color.trim_start_matches('#');
    let byte = |i: usize| u8::from_str_radix(c.get(i..i + 2).unwrap_or("55"), 16).unwrap_or(0x55);
    [byte(0), byte(2), byte(4)]
}

/// Whether a point (in 0..1 icon coordinates) is inside a four-point star centred at (cx, cy) with
/// half-width r. The star is a superellipse |x|^½ + |y|^½ <= 1: four points with concave sides.
fn in_star(x: f32, y: f32, cx: f32, cy: f32, r: f32) -> bool {
    let (dx, dy) = (((x - cx) / r).abs(), ((y - cy) / r).abs());
    dx.sqrt() + dy.sqrt() <= 1.0
}

/// Coverage (0..1) of the sparkle at pixel (px, py), supersampled.
fn coverage(px: u32, py: u32) -> f32 {
    let mut hits = 0;
    for sy in 0..SUPERSAMPLE {
        for sx in 0..SUPERSAMPLE {
            let x = (px as f32 + (sx as f32 + 0.5) / SUPERSAMPLE as f32) / SIZE as f32;
            let y = (py as f32 + (sy as f32 + 0.5) / SUPERSAMPLE as f32) / SIZE as f32;
            // The main star, a little left of and below centre, and the small one at top right.
            if in_star(x, y, 0.43, 0.56, 0.42) || in_star(x, y, 0.80, 0.20, 0.17) {
                hits += 1;
            }
        }
    }
    hits as f32 / (SUPERSAMPLE * SUPERSAMPLE) as f32
}

/// The sparkle in `color` on a transparent square.
pub fn sparkle(color: &str) -> Image<'static> {
    let [r, g, b] = parse_hex(color);
    let mut rgba = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let a = coverage(x, y);
            rgba.extend_from_slice(&[r, g, b, (a * 255.0).round() as u8]);
        }
    }
    Image::new_owned(rgba, SIZE, SIZE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(img: &Image<'_>, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * SIZE + x) * 4) as usize;
        img.rgba()[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn sparkle_is_coloured_with_transparent_corners() {
        let img = sparkle("#4AE87A");
        assert_eq!(px(&img, 0, 0)[3], 0, "top-left corner is transparent");
        assert_eq!(
            px(&img, SIZE - 1, SIZE - 1)[3],
            0,
            "bottom-right corner is transparent"
        );
        assert_eq!(
            px(&img, 13, 17),
            [0x4A, 0xE8, 0x7A, 255],
            "the main star's centre is the grade colour"
        );
        assert_eq!(px(&img, 25, 6)[3], 255, "the small star is drawn");
        // Between the star's points (its concave side) is empty.
        assert_eq!(px(&img, 4, 6)[3], 0);
    }

    /// Writes the icon in each grade colour as raw RGBA, for a preview (not run by default).
    #[test]
    #[ignore]
    fn write_preview() {
        let dir = std::env::var("STARGRAIN_ICON_PREVIEW")
            .expect("set STARGRAIN_ICON_PREVIEW to a folder");
        for (name, c) in [
            ("none", "#8aa397"),
            ("A", "#1f9d55"),
            ("B", "#4AE87A"),
            ("C", "#c9b200"),
            ("D", "#e08a00"),
            ("E", "#d35400"),
            ("F", "#c0392b"),
        ] {
            std::fs::write(format!("{dir}/{name}.rgba"), sparkle(c).rgba()).unwrap();
        }
    }
}
