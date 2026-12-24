//! The prototype's drawn wallpapers, and picture files, as pixels.

use nexus_config::Fit;
pub use tiny_skia::Pixmap;
use tiny_skia::{Color, LineCap, Paint, Path, PathBuilder, Stroke, Transform};

const FILTER: image::imageops::FilterType = image::imageops::FilterType::Triangle;

const CONFLUENCE: &str = "M-200 140C420 120 620 640 1700 560M-200 900C300 940 760 700 1700 560";
const DELTA: &str = "M760 -160C760 260 220 420 -160 1000M760 -160C740 300 640 600 800 1100M760 -160C780 240 1180 420 1660 880";
const PASSAGE: &str =
    "M-160 700C240 700 300 250 620 250S1000 700 1640 330M620 250C700 40 900 -40 1100 -160";

/// Name, path, and the background with the seven bands over it.
pub const WALLS: [(&str, &str, [u32; 8]); 4] = [
    (
        "confluence",
        CONFLUENCE,
        [
            0xD5E4DF, 0xBBD5CB, 0x97BFAF, 0x6A9F8C, 0x417A68, 0x24574A, 0x153A30, 0xF4C430,
        ],
    ),
    (
        "delta",
        DELTA,
        [
            0xF4DCC8, 0xF0C2A4, 0xE39E80, 0xC97567, 0x9C4F58, 0x6A3349, 0x3D2036, 0xFFD9A0,
        ],
    ),
    (
        "passage",
        PASSAGE,
        [
            0xDDE6F1, 0xC2D2E6, 0x9DB5D4, 0x728FBA, 0x4C6A9B, 0x304A77, 0x1B2D50, 0xF2F6FB,
        ],
    ),
    (
        "night-water",
        CONFLUENCE,
        [
            0x0B1915, 0x0F241E, 0x143129, 0x1A4035, 0x225345, 0x2D6A58, 0x3B8570, 0xF4C430,
        ],
    ),
];

const WIDTHS: [f32; 7] = [640.0, 510.0, 390.0, 280.0, 184.0, 100.0, 10.0];

/// The `M`, `C` and `S` commands the drawings use, absolute only.
fn parse(d: &str) -> Option<Path> {
    let mut pb = PathBuilder::new();
    let mut command = ' ';
    let mut numbers = Vec::new();
    let (mut at, mut last) = ((0.0, 0.0), (0.0, 0.0));
    let spaced: String = d
        .chars()
        .flat_map(|c| {
            if c.is_ascii_alphabetic() {
                vec![' ', c, ' ']
            } else {
                vec![c]
            }
        })
        .collect();
    for word in spaced.split_whitespace() {
        if let Some(c) = word.chars().next().filter(char::is_ascii_alphabetic) {
            command = c;
            numbers.clear();
            continue;
        }
        numbers.push(word.parse::<f32>().ok()?);
        let n = &numbers;
        match (command, n.len()) {
            ('M', 2) => {
                pb.move_to(n[0], n[1]);
                at = (n[0], n[1]);
                last = at;
            }
            ('C', 6) => {
                pb.cubic_to(n[0], n[1], n[2], n[3], n[4], n[5]);
                last = (n[2], n[3]);
                at = (n[4], n[5]);
            }
            // The first control point mirrors the last one.
            ('S', 4) => {
                pb.cubic_to(
                    2.0 * at.0 - last.0,
                    2.0 * at.1 - last.1,
                    n[0],
                    n[1],
                    n[2],
                    n[3],
                );
                last = (n[0], n[1]);
                at = (n[2], n[3]);
            }
            _ => continue,
        }
        numbers.clear();
    }
    pb.finish()
}

fn color(hex: u32) -> Color {
    Color::from_rgba8((hex >> 16) as u8, (hex >> 8) as u8, hex as u8, 255)
}

/// A built-in wallpaper covering `w` by `h`, cropped about the middle.
pub fn draw(name: &str, w: u32, h: u32) -> Option<Pixmap> {
    let (_, d, colors) = WALLS.iter().find(|wall| wall.0 == name)?;
    let path = parse(d)?;
    let mut pixmap = Pixmap::new(w, h)?;
    pixmap.fill(color(colors[0]));
    let scale = (w as f32 / 1440.0).max(h as f32 / 900.0);
    let transform = Transform::from_translate(
        (w as f32 - 1440.0 * scale) / 2.0,
        (h as f32 - 900.0 * scale) / 2.0,
    )
    .pre_scale(scale, scale);
    for (i, width) in WIDTHS.iter().enumerate() {
        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        paint.set_color(color(colors[i + 1]));
        let stroke = Stroke {
            width: *width,
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &paint, &stroke, transform, None);
    }
    Some(pixmap)
}

/// A picture file on `w` by `h`, laid as `fit` says.
pub fn picture(path: &std::path::Path, w: u32, h: u32, fit: Fit) -> Result<Pixmap, String> {
    let mut reader = image::ImageReader::open(path)
        .and_then(image::ImageReader::with_guessed_format)
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(256 << 20);
    reader.limits(limits);
    let image = reader.decode().map_err(|e| e.to_string())?;
    let laid = match fit {
        Fit::Fill => image.resize_to_fill(w, h, FILTER),
        Fit::Fit => image.resize(w, h, FILTER),
        Fit::Stretch => image.resize_exact(w, h, FILTER),
        // Its own size; what hangs over is cut evenly.
        Fit::Center => {
            let (cw, ch) = (image.width().min(w), image.height().min(h));
            image.crop_imm((image.width() - cw) / 2, (image.height() - ch) / 2, cw, ch)
        }
    }
    .into_rgb8();
    let mut pixmap = Pixmap::new(w, h).ok_or("too large")?;
    pixmap.fill(color(0x0F1412));
    let left = w.saturating_sub(laid.width()) / 2;
    let top = h.saturating_sub(laid.height()) / 2;
    let data = pixmap.data_mut();
    for (x, y, p) in laid.enumerate_pixels() {
        let (x, y) = (x + left, y + top);
        if x < w && y < h {
            let at = (y as usize * w as usize + x as usize) * 4;
            data[at..at + 4].copy_from_slice(&[p[0], p[1], p[2], 255]);
        }
    }
    Ok(pixmap)
}

/// The wallpaper `choice` names; the default, and why, if it cannot be had.
pub fn render(choice: &str, w: u32, h: u32, fit: Fit) -> (Option<Pixmap>, Option<String>) {
    if let Some(p) = draw(choice, w, h) {
        return (Some(p), None);
    }
    match picture(std::path::Path::new(choice), w, h, fit) {
        Ok(p) => (Some(p), None),
        Err(err) => (
            draw(WALLS[0].0, w, h),
            Some(format!("cannot use the wallpaper {choice}: {err}")),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_wall_draws_and_a_bad_file_falls_back() {
        for (name, d, _) in WALLS {
            assert!(parse(d).is_some(), "{name}");
            assert!(draw(name, 144, 90).is_some(), "{name}");
        }
        let p = draw("confluence", 1280, 800).unwrap();
        for (x, y) in [(0, 0), (1279, 0), (1279, 400), (0, 799), (2, 400)] {
            let c = p.pixel(x, y).unwrap();
            println!(
                "confluence {x},{y}: #{:02X}{:02X}{:02X}",
                c.red(),
                c.green(),
                c.blue()
            );
        }
        let (pixels, why) = render("/no/such.png", 10, 10, Fit::Fill);
        assert!(pixels.is_some() && why.is_some());
    }
}
