//! The tray icon: the desktop equivalent of the extension's toolbar badge.
//!
//! The icon is a dot in the grade's color (the extension's badge colors). macOS also shows the
//! code next to it in the menu bar; every platform shows it in the tooltip.

use tauri::image::Image;

const SIZE: u32 = 32;

fn parse_hex(color: &str) -> [u8; 3] {
    let c = color.trim_start_matches('#');
    let byte = |i: usize| u8::from_str_radix(c.get(i..i + 2).unwrap_or("55"), 16).unwrap_or(0x55);
    [byte(0), byte(2), byte(4)]
}

/// A filled dot with a dark rim, antialiased, on a transparent square.
pub fn dot(color: &str) -> Image<'static> {
    let [r, g, b] = parse_hex(color);
    let mut rgba = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    let c = (SIZE as f32 - 1.0) / 2.0;
    let radius = SIZE as f32 / 2.0 - 2.0;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let d = ((x as f32 - c).powi(2) + (y as f32 - c).powi(2)).sqrt();
            let alpha = (radius + 0.5 - d).clamp(0.0, 1.0);
            // A 2 px rim in a darker shade keeps the dot visible on light and dark bars.
            let rim = d > radius - 2.0;
            let shade = |v: u8| if rim { (f32::from(v) * 0.6) as u8 } else { v };
            rgba.extend_from_slice(&[shade(r), shade(g), shade(b), (alpha * 255.0) as u8]);
        }
    }
    Image::new_owned(rgba, SIZE, SIZE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dot_is_colored_and_transparent_at_the_corners() {
        let img = dot("#4AE87A");
        let px = |x: u32, y: u32| {
            let i = ((y * SIZE + x) * 4) as usize;
            img.rgba()[i..i + 4].to_vec()
        };
        assert_eq!(px(0, 0)[3], 0, "corner is transparent");
        assert_eq!(
            px(16, 16),
            vec![0x4A, 0xE8, 0x7A, 255],
            "center is the grade color"
        );
    }
}
