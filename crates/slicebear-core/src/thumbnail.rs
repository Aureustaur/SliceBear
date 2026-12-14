//! Embedded PNG thumbnails for the G-code header.
//!
//! Mainsail, Fluidd and KlipperScreen read the PrusaSlicer comment block:
//!
//! ```text
//! ; thumbnail begin 32x32 <base64 length>
//! ; <base64 rows>
//! ; thumbnail end
//! ```
//!
//! The number after `WxH` is the number of base64 characters, not the PNG bytes.
//! The picture is an isometric render of the planned toolpaths with the same feature
//! colours as the desktop preview.

use image::{imageops, ImageEncoder, Rgb, RgbImage};

use crate::planner::{PlannedLayer, PlannedPath, Role};

const SMALL: u32 = 32;
const FLUIDD: u32 = 48;
const LARGE: u32 = 300;
/// Render above both output sizes, then filter down. This keeps thin walls visible at
/// 32 px and gives the 300 px image smooth edges.
const CANVAS: u32 = 600;
const BASE64_LINE: usize = 78;
const BASE64_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

#[derive(Debug, Clone)]
pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    pub base64: String,
}

/// The sizes Mainsail, Fluidd and KlipperScreen use: 32 for file lists, 48 for Fluidd
/// and 300 for the print preview.
pub fn blocks(layers: &[PlannedLayer]) -> Vec<Thumbnail> {
    let canvas = render(layers, CANVAS);
    [SMALL, FLUIDD, LARGE]
        .into_iter()
        .filter_map(|size| {
            let image = if size == CANVAS {
                canvas.clone()
            } else {
                imageops::resize(&canvas, size, size, imageops::FilterType::Lanczos3)
            };
            let png = encode_png(&image)?;
            Some(Thumbnail {
                width: size,
                height: size,
                base64: encode_base64(&png),
            })
        })
        .collect()
}

/// Append the comment blocks to the G-code header. Call this before the first move.
pub fn append_gcode(out: &mut String, layers: &[PlannedLayer]) {
    for thumbnail in blocks(layers) {
        out.push_str(&format!(
            "; thumbnail begin {}x{} {}\n",
            thumbnail.width,
            thumbnail.height,
            thumbnail.base64.len()
        ));
        for chunk in thumbnail.base64.as_bytes().chunks(BASE64_LINE) {
            out.push_str("; ");
            if let Ok(text) = std::str::from_utf8(chunk) {
                out.push_str(text);
            }
            out.push('\n');
        }
        out.push_str("; thumbnail end\n");
    }
}

fn encode_png(image: &RgbImage) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new(&mut bytes);
    encoder
        .write_image(
            image.as_raw(),
            image.width(),
            image.height(),
            image::ExtendedColorType::Rgb8,
        )
        .ok()?;
    Some(bytes)
}

fn encode_base64(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        out.push(BASE64_ALPHABET[(b0 >> 2) as usize] as char);
        out.push(BASE64_ALPHABET[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(BASE64_ALPHABET[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(BASE64_ALPHABET[(b2 & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn render(layers: &[PlannedLayer], size: u32) -> RgbImage {
    let mut image = RgbImage::new(size, size);
    for y in 0..size {
        let t = y as f32 / size.saturating_sub(1).max(1) as f32;
        let color = Rgb([
            (15.0 + 8.0 * t) as u8,
            (17.0 + 9.0 * t) as u8,
            (22.0 + 10.0 * t) as u8,
        ]);
        for x in 0..size {
            image.put_pixel(x, y, color);
        }
    }

    let Some((min_x, min_y, max_x, max_y)) = footprint(layers) else {
        return image;
    };
    let pad = ((max_x - min_x).max(max_y - min_y) * 0.04).max(1.0);
    let floor = [
        (min_x - pad, min_y - pad),
        (max_x + pad, min_y - pad),
        (max_x + pad, max_y + pad),
        (min_x - pad, max_y + pad),
    ];

    let mut min_sx = f64::INFINITY;
    let mut max_sx = f64::NEG_INFINITY;
    let mut min_sy = f64::INFINITY;
    let mut max_sy = f64::NEG_INFINITY;
    let mut include = |x: f64, y: f64, z: f64| {
        let (sx, sy) = iso(x, y, z);
        min_sx = min_sx.min(sx);
        max_sx = max_sx.max(sx);
        min_sy = min_sy.min(sy);
        max_sy = max_sy.max(sy);
    };
    for layer in layers {
        for path in &layer.paths {
            for point in &path.points {
                include(point[0], point[1], layer.z);
            }
        }
    }
    for (x, y) in floor {
        include(x, y, 0.0);
    }

    let margin = (size as f64 * 0.07).max(1.0);
    let scale = (size as f64 - 2.0 * margin) / (max_sx - min_sx).max(max_sy - min_sy).max(1e-6);
    let offset_x = size as f64 * 0.5 - (min_sx + max_sx) * 0.5 * scale;
    let offset_y = size as f64 * 0.5 - (min_sy + max_sy) * 0.5 * scale;
    let project = |x: f64, y: f64, z: f64| {
        let (sx, sy) = iso(x, y, z);
        (
            (sx * scale + offset_x).round() as i32,
            (sy * scale + offset_y).round() as i32,
        )
    };

    let floor_px = floor.map(|(x, y)| project(x, y, 0.0));
    fill_polygon(&mut image, &floor_px, Rgb([27, 30, 37]));
    for index in 0..floor_px.len() {
        let a = floor_px[index];
        let b = floor_px[(index + 1) % floor_px.len()];
        draw_line(&mut image, a.0, a.1, b.0, b.1, Rgb([47, 52, 63]), 0);
    }

    // Infill and support first, then walls. Upper layers paint over lower layers, so the
    // result reads as a solid object from above.
    for layer in layers {
        for role in [
            Role::Support,
            Role::SupportInterface,
            Role::Skirt,
            Role::Brim,
            Role::SparseInfill,
            Role::SolidInfill,
            Role::Ironing,
            Role::InnerPerimeter,
            Role::OuterPerimeter,
        ] {
            let (color, radius) = role_style(role);
            for path in layer.paths.iter().filter(|path| path.role == role) {
                draw_path(&mut image, &project, layer.z, path, color, radius);
            }
        }
    }

    image
}

fn iso(x: f64, y: f64, z: f64) -> (f64, f64) {
    const COS_30: f64 = 0.866_025_403_784_438_6;
    ((x - y) * COS_30, (x + y) * 0.5 - z)
}

fn footprint(layers: &[PlannedLayer]) -> Option<(f64, f64, f64, f64)> {
    let mut bounds: Option<(f64, f64, f64, f64)> = None;
    for layer in layers {
        for path in &layer.paths {
            for point in &path.points {
                let current = bounds.get_or_insert((point[0], point[1], point[0], point[1]));
                current.0 = current.0.min(point[0]);
                current.1 = current.1.min(point[1]);
                current.2 = current.2.max(point[0]);
                current.3 = current.3.max(point[1]);
            }
        }
    }
    bounds
}

fn role_style(role: Role) -> (Rgb<u8>, i32) {
    match role {
        Role::OuterPerimeter => (Rgb([255, 152, 56]), 1),
        Role::InnerPerimeter => (Rgb([245, 208, 92]), 1),
        Role::SolidInfill => (Rgb([198, 122, 224]), 0),
        Role::SparseInfill => (Rgb([218, 94, 80]), 0),
        Role::Ironing => (Rgb([116, 205, 232]), 0),
        Role::Support => (Rgb([116, 220, 140]), 0),
        Role::SupportInterface => (Rgb([160, 240, 134]), 0),
        Role::Skirt | Role::Brim => (Rgb([94, 174, 168]), 0),
    }
}

fn draw_path(
    image: &mut RgbImage,
    project: &impl Fn(f64, f64, f64) -> (i32, i32),
    z: f64,
    path: &PlannedPath,
    color: Rgb<u8>,
    radius: i32,
) {
    if path.points.len() < 2 {
        return;
    }
    for pair in path.points.windows(2) {
        let a = project(pair[0][0], pair[0][1], z);
        let b = project(pair[1][0], pair[1][1], z);
        draw_line(image, a.0, a.1, b.0, b.1, color, radius);
    }
    if path.closed {
        let first = path.points[0];
        let last = *path.points.last().unwrap();
        let a = project(last[0], last[1], z);
        let b = project(first[0], first[1], z);
        draw_line(image, a.0, a.1, b.0, b.1, color, radius);
    }
}

fn draw_line(
    image: &mut RgbImage,
    mut x0: i32,
    mut y0: i32,
    x1: i32,
    y1: i32,
    color: Rgb<u8>,
    radius: i32,
) {
    let dx = (x1 - x0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let dy = -(y1 - y0).abs();
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut error = dx + dy;
    loop {
        paint(image, x0, y0, color, radius);
        if x0 == x1 && y0 == y1 {
            break;
        }
        let doubled = 2 * error;
        if doubled >= dy {
            error += dy;
            x0 += sx;
        }
        if doubled <= dx {
            error += dx;
            y0 += sy;
        }
    }
}

fn paint(image: &mut RgbImage, x: i32, y: i32, color: Rgb<u8>, radius: i32) {
    if radius <= 0 {
        if x >= 0 && y >= 0 && (x as u32) < image.width() && (y as u32) < image.height() {
            image.put_pixel(x as u32, y as u32, color);
        }
        return;
    }
    for dy in -radius..=radius {
        for dx in -radius..=radius {
            if dx * dx + dy * dy > radius * radius + radius {
                continue;
            }
            let px = x + dx;
            let py = y + dy;
            if px >= 0 && py >= 0 && (px as u32) < image.width() && (py as u32) < image.height() {
                image.put_pixel(px as u32, py as u32, color);
            }
        }
    }
}

fn fill_polygon(image: &mut RgbImage, points: &[(i32, i32)], color: Rgb<u8>) {
    if points.len() < 3 {
        return;
    }
    let min_y = points.iter().map(|point| point.1).min().unwrap().max(0);
    let max_y = points
        .iter()
        .map(|point| point.1)
        .max()
        .unwrap()
        .min(image.height() as i32 - 1);
    for y in min_y..=max_y {
        let mut crossings = Vec::new();
        for index in 0..points.len() {
            let a = points[index];
            let b = points[(index + 1) % points.len()];
            if (a.1 <= y && b.1 > y) || (b.1 <= y && a.1 > y) {
                let t = (y - a.1) as f64 / (b.1 - a.1) as f64;
                crossings.push(a.0 as f64 + (b.0 - a.0) as f64 * t);
            }
        }
        crossings.sort_by(f64::total_cmp);
        for pair in crossings.as_chunks::<2>().0 {
            let start = (pair[0].round() as i32).max(0);
            let end = (pair[1].round() as i32).min(image.width() as i32 - 1);
            for x in start..=end {
                image.put_pixel(x as u32, y as u32, color);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(half: f64, role: Role) -> PlannedPath {
        let mut path = PlannedPath::infill(
            vec![[-half, -half], [half, -half], [half, half], [-half, half]],
            role,
            0.45,
        );
        path.closed = true;
        path
    }

    fn sample_layers() -> Vec<PlannedLayer> {
        let mut layers = Vec::new();
        for (index, z) in [0.2, 0.4, 0.6].into_iter().enumerate() {
            let mut solid =
                PlannedPath::infill(vec![[-7.0, -7.0], [7.0, 7.0]], Role::SolidInfill, 0.45);
            solid.points.push([-7.0, 7.0]);
            layers.push(PlannedLayer {
                index,
                z,
                thickness_mm: 0.2,
                paths: vec![
                    square(10.0, Role::OuterPerimeter),
                    square(9.0, Role::InnerPerimeter),
                    solid,
                ],
                walls: Vec::new(),
                print_index: index,
                safe_travel_z_mm: None,
                auto_infill_summary: None,
            });
        }
        layers
    }

    fn decode_base64(text: &str) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        let mut buffer = 0u32;
        let mut bits = 0u32;
        for byte in text.bytes() {
            let value = match byte {
                b'A'..=b'Z' => byte - b'A',
                b'a'..=b'z' => byte - b'a' + 26,
                b'0'..=b'9' => byte - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                b'=' => break,
                _ => return None,
            };
            buffer = (buffer << 6) | value as u32;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((buffer >> bits) as u8);
            }
        }
        Some(out)
    }

    #[test]
    fn base64_matches_known_values() {
        assert_eq!(encode_base64(b""), "");
        assert_eq!(encode_base64(b"f"), "Zg==");
        assert_eq!(encode_base64(b"fo"), "Zm8=");
        assert_eq!(encode_base64(b"foo"), "Zm9v");
        assert_eq!(encode_base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn thumbnails_are_pngs_at_the_client_sizes() {
        let thumbnails = blocks(&sample_layers());
        assert_eq!(thumbnails.len(), 3);
        assert_eq!((thumbnails[0].width, thumbnails[0].height), (32, 32));
        assert_eq!((thumbnails[1].width, thumbnails[1].height), (48, 48));
        assert_eq!((thumbnails[2].width, thumbnails[2].height), (300, 300));
        for thumbnail in thumbnails {
            let png = decode_base64(&thumbnail.base64).unwrap();
            assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
            let image = image::load_from_memory(&png).unwrap();
            assert_eq!(
                (image.width(), image.height()),
                (thumbnail.width, thumbnail.height)
            );
        }
    }

    #[test]
    fn gcode_block_size_is_the_base64_length() {
        let mut gcode = String::new();
        append_gcode(&mut gcode, &sample_layers());
        assert!(gcode.starts_with("; thumbnail begin 32x32 "));
        assert_eq!(gcode.matches("; thumbnail begin ").count(), 3);
        assert_eq!(gcode.matches("; thumbnail end").count(), 3);

        let mut lines = gcode.lines();
        let begin = lines.next().unwrap();
        let declared: usize = begin.rsplit(' ').next().unwrap().parse().unwrap();
        let mut data = String::new();
        for line in lines {
            if line == "; thumbnail end" {
                break;
            }
            data.push_str(line.strip_prefix("; ").unwrap());
        }
        assert_eq!(data.len(), declared);
        assert_eq!(&decode_base64(&data).unwrap()[..8], b"\x89PNG\r\n\x1a\n");
    }
}
