//! The 2014-2021 Roblox arrow, drawn as a smooth shape at any size. The
//! game and this menu both use it. Rendering the outline from geometry,
//! instead of scaling the original 17x24 pixel art, keeps its edges clean at
//! fractional display scales.

/// The arrow's outline with the tip at the origin, in pixels at 1x: a long
/// left edge, a 45 degree right edge and a notched base.
const SHAPE: [(f32, f32); 4] = [(0.0, 0.0), (17.0, 17.0), (8.0, 17.0), (0.0, 25.0)];
/// Width of the contrasting edge at 1x.
const EDGE: f32 = 1.15;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CursorStyle {
    #[default]
    Black,
    White,
}

impl CursorStyle {
    pub fn other(self) -> Self {
        match self {
            Self::Black => Self::White,
            Self::White => Self::Black,
        }
    }

    /// (fill, edge) grey levels.
    fn colors(self) -> (f32, f32) {
        match self {
            Self::Black => (30.0, 255.0),
            Self::White => (236.0, 140.0),
        }
    }
}

/// Draws the arrow into a `size` x `size` RGBA image with its tip at `tip`,
/// scaled by `scale`.
pub fn arrow_image(style: CursorStyle, size: u32, tip: (f32, f32), scale: f32) -> image::RgbaImage {
    let polygon: Vec<(f32, f32)> = SHAPE
        .iter()
        .map(|(x, y)| (tip.0 + x * scale, tip.1 + y * scale))
        .collect();
    let edge = (EDGE * scale).max(1.0);
    let (fill_level, edge_level) = style.colors();
    let mut image = image::RgbaImage::new(size, size);
    const SAMPLES: u32 = 6;
    let total = (SAMPLES * SAMPLES) as f32;
    for py in 0..size {
        for px in 0..size {
            let (mut fill, mut rim) = (0.0f32, 0.0f32);
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let x = px as f32 + (sx as f32 + 0.5) / SAMPLES as f32;
                    let y = py as f32 + (sy as f32 + 0.5) / SAMPLES as f32;
                    if !point_in_polygon(x, y, &polygon) {
                        continue;
                    }
                    if distance_to_edges(x, y, &polygon) > edge {
                        fill += 1.0;
                    } else {
                        rim += 1.0;
                    }
                }
            }
            let coverage = (fill + rim) / total;
            if coverage <= 0.0 {
                continue;
            }
            let level = (fill * fill_level + rim * edge_level) / (fill + rim);
            let value = level.round().clamp(0.0, 255.0) as u8;
            image.put_pixel(
                px,
                py,
                image::Rgba([value, value, value, (coverage * 255.0).round() as u8]),
            );
        }
    }
    image
}

/// The 64x64 image Roblox expects, tip at the centre (Roblox centres cursor
/// images on the pointer).
pub fn roblox_cursor_png(style: CursorStyle) -> Result<Vec<u8>, String> {
    let image = arrow_image(style, 64, (32.0, 32.0), 1.0);
    let mut bytes = Vec::new();
    image
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .map_err(|error| format!("could not encode the cursor: {error}"))?;
    Ok(bytes)
}

fn point_in_polygon(x: f32, y: f32, polygon: &[(f32, f32)]) -> bool {
    let mut inside = false;
    let mut j = polygon.len() - 1;
    for i in 0..polygon.len() {
        let (xi, yi) = polygon[i];
        let (xj, yj) = polygon[j];
        if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn distance_to_edges(x: f32, y: f32, polygon: &[(f32, f32)]) -> f32 {
    let mut best = f32::MAX;
    for i in 0..polygon.len() {
        let (ax, ay) = polygon[i];
        let (bx, by) = polygon[(i + 1) % polygon.len()];
        let (dx, dy) = (bx - ax, by - ay);
        let length = dx * dx + dy * dy;
        let t = if length > 0.0 {
            (((x - ax) * dx + (y - ay) * dy) / length).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let (cx, cy) = (ax + t * dx - x, ay + t * dy - y);
        best = best.min((cx * cx + cy * cy).sqrt());
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roblox_cursor_has_its_tip_at_the_centre() {
        let bytes = roblox_cursor_png(CursorStyle::Black).unwrap();
        let image = image::load_from_memory(&bytes).unwrap().to_rgba8();
        assert_eq!(image.dimensions(), (64, 64));
        assert!(image.get_pixel(33, 34)[3] > 200, "tip is drawn");
        assert_eq!(image.get_pixel(30, 30)[3], 0);
        assert_eq!(image.get_pixel(5, 5)[3], 0);
    }

    #[test]
    fn styles_swap_fill_and_edge() {
        let black = arrow_image(CursorStyle::Black, 64, (32.0, 32.0), 1.0);
        let white = arrow_image(CursorStyle::White, 64, (32.0, 32.0), 1.0);
        // Well inside the arrow.
        assert!(black.get_pixel(36, 44)[0] < 60);
        assert!(white.get_pixel(36, 44)[0] > 200);
        // On the left edge.
        assert!(black.get_pixel(32, 44)[0] > 200);
        assert!(white.get_pixel(32, 44)[0] < 180);
    }

    #[test]
    fn edges_are_smooth() {
        let image = arrow_image(CursorStyle::Black, 64, (32.0, 32.0), 1.0);
        let partial = image
            .pixels()
            .filter(|pixel| pixel[3] > 0 && pixel[3] < 255)
            .count();
        assert!(partial > 10, "anti-aliased pixels: {partial}");
    }
}
