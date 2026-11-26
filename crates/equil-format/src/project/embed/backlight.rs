//! Scaling the backlight PNG to the sizes the launcher shows it at.

use std::io::Cursor;

use image::imageops::{FilterType, resize};
use image::{ImageBuffer, ImageFormat, Rgba, RgbaImage};

/// Below this many pixels on a side the largest size is scaled up.
pub const MIN_SIDE: u32 = 400;

pub fn decode(bytes: &[u8]) -> Result<RgbaImage, String> {
    image::load_from_memory_with_format(bytes, ImageFormat::Png)
        .map(|image| image.into_rgba8())
        .map_err(|e| e.to_string())
}

pub fn encode(image: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut out = Cursor::new(Vec::new());
    image
        .write_to(&mut out, ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

/// `src` stretched to `side` x `side` with Lanczos3. The filter runs on
/// premultiplied alpha so the colour of transparent pixels does not bleed
/// into the edge.
pub fn scale(src: &RgbaImage, side: u32) -> RgbaImage {
    let (width, height) = src.dimensions();
    let premultiplied = ImageBuffer::<Rgba<f32>, Vec<f32>>::from_fn(width, height, |x, y| {
        let [r, g, b, a] = src.get_pixel(x, y).0.map(|c| f32::from(c) / 255.0);
        Rgba([r * a, g * a, b * a, a])
    });
    let scaled = resize(&premultiplied, side, side, FilterType::Lanczos3);
    RgbaImage::from_fn(side, side, |x, y| {
        let [r, g, b, a] = scaled.get_pixel(x, y).0;
        // The filter overshoots; keep the values a valid premultiplied colour.
        let a = a.clamp(0.0, 1.0);
        if a <= 0.0 {
            return Rgba([0, 0, 0, 0]);
        }
        let straight = |c: f32| to_byte((c.clamp(0.0, a)) / a);
        Rgba([straight(r), straight(g), straight(b), to_byte(a)])
    })
}

fn to_byte(unit: f32) -> u8 {
    // Clamped to 0..=1 first, so the cast stays in range.
    (unit.clamp(0.0, 1.0) * 255.0).round() as u8
}
