//! The app icon, drawn in code so there is no binary asset to keep in sync: a tiny treemap.

use std::path::Path;

/// Straight-alpha RGBA pixels of the icon at `size` x `size`.
pub fn rgba(size: u32) -> Vec<u8> {
    const SAMPLES: u32 = 4;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let mut sum = [0.0f32; 4];
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let u = (x as f32 + (sx as f32 + 0.5) / SAMPLES as f32) / size as f32;
                    let v = (y as f32 + (sy as f32 + 0.5) / SAMPLES as f32) / size as f32;
                    let [r, g, b, a] = sample(u, v);
                    // Average premultiplied so edge pixels do not pick up a dark fringe.
                    sum = [sum[0] + r * a, sum[1] + g * a, sum[2] + b * a, sum[3] + a];
                }
            }
            let n = (SAMPLES * SAMPLES) as f32;
            let a = sum[3] / n;
            for c in &sum[..3] {
                out.push(if a > 0.0 { (c / n / a * 255.0).round() as u8 } else { 0 });
            }
            out.push((a * 255.0).round() as u8);
        }
    }
    out
}

/// Whether a point is inside the rounded rectangle `x0..x1` by `y0..y1`.
fn in_rounded(u: f32, v: f32, [x0, y0, x1, y1]: [f32; 4], radius: f32) -> bool {
    let (cx, cy, hx, hy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0, (x1 - x0) / 2.0, (y1 - y0) / 2.0);
    let (dx, dy) = ((u - cx).abs() - (hx - radius), (v - cy).abs() - (hy - radius));
    dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius <= 0.0
}

/// Colour at a point of the unit square: a dark rounded tile holding five blocks.
fn sample(u: f32, v: f32) -> [f32; 4] {
    if !in_rounded(u, v, [0.04, 0.04, 0.96, 0.96], 0.2) {
        return [0.0; 4];
    }
    let rgb = |hex: u32| [((hex >> 16) & 255) as f32 / 255.0, ((hex >> 8) & 255) as f32 / 255.0, (hex & 255) as f32 / 255.0, 1.0];
    let blocks: [([f32; 4], u32); 5] = [
        ([0.13, 0.13, 0.53, 0.87], 0x338ced),
        ([0.57, 0.13, 0.87, 0.50], 0xe76624),
        ([0.57, 0.54, 0.87, 0.71], 0x00a888),
        ([0.57, 0.75, 0.70, 0.87], 0x8c8c8c),
        ([0.74, 0.75, 0.87, 0.87], 0x626262),
    ];
    for (rect, colour) in blocks {
        if in_rounded(u, v, rect, 0.035) {
            return rgb(colour);
        }
    }
    rgb(0x191919)
}

/// Write a Windows .ico holding the icon at the sizes Explorer and the taskbar ask for.
pub fn write_ico(path: &Path) -> Result<(), String> {
    use image::ImageEncoder;
    let sizes = [256u32, 64, 48, 32, 16];
    let mut images = Vec::new();
    for size in sizes {
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png).write_image(&rgba(size), size, size, image::ExtendedColorType::Rgba8).map_err(|e| e.to_string())?;
        images.push(png);
    }
    let mut ico = vec![0, 0, 1, 0, sizes.len() as u8, 0];
    let mut offset = 6 + 16 * sizes.len();
    for (size, png) in sizes.iter().zip(&images) {
        let side = if *size >= 256 { 0 } else { *size as u8 }; // 0 means 256
        ico.extend_from_slice(&[side, side, 0, 0, 1, 0, 32, 0]);
        ico.extend_from_slice(&(png.len() as u32).to_le_bytes());
        ico.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += png.len();
    }
    for png in &images {
        ico.extend_from_slice(png);
    }
    std::fs::write(path, ico).map_err(|e| e.to_string())
}
