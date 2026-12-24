//! The changes Edit makes, on pixels alone: straighten and turn, crop, light,
//! contrast and warmth. The preview and the saved file use the same code.

use image::RgbaImage;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Edit {
    /// Quarter turns clockwise.
    pub turn: u8,
    /// Degrees, clockwise, -15 to 15.
    pub straight: f32,
    /// x, y, width, height as parts of the turned and straightened picture.
    pub crop: [f32; 4],
    /// -100 to 100.
    pub light: f32,
    pub contrast: f32,
    pub warmth: f32,
}

impl Default for Edit {
    fn default() -> Self {
        Self {
            turn: 0,
            straight: 0.0,
            crop: [0.0, 0.0, 1.0, 1.0],
            light: 0.0,
            contrast: 0.0,
            warmth: 0.0,
        }
    }
}

pub fn turned(img: RgbaImage, turn: u8) -> RgbaImage {
    match turn % 4 {
        1 => image::imageops::rotate90(&img),
        2 => image::imageops::rotate180(&img),
        3 => image::imageops::rotate270(&img),
        _ => img,
    }
}

/// The largest upright rectangle of the same shape that fits inside a `w` by
/// `h` picture turned by `degrees`, as a part of its sides.
pub fn inside(w: f32, h: f32, degrees: f32) -> f32 {
    let (s, c) = degrees.abs().to_radians().sin_cos();
    (w / (w * c + h * s)).min(h / (w * s + h * c))
}

fn straighten(img: &RgbaImage, degrees: f32) -> RgbaImage {
    let (w, h) = img.dimensions();
    let k = inside(w as f32, h as f32, degrees);
    let (nw, nh) = (
        ((w as f32 * k) as u32).max(1),
        ((h as f32 * k) as u32).max(1),
    );
    let (s, c) = degrees.to_radians().sin_cos();
    RgbaImage::from_fn(nw, nh, |x, y| {
        let (dx, dy) = (
            x as f32 + 0.5 - nw as f32 / 2.0,
            y as f32 + 0.5 - nh as f32 / 2.0,
        );
        let sx = (c * dx + s * dy + w as f32 / 2.0 - 0.5).clamp(0.0, (w - 1) as f32);
        let sy = (-s * dx + c * dy + h as f32 / 2.0 - 0.5).clamp(0.0, (h - 1) as f32);
        let (x0, y0) = (sx as u32, sy as u32);
        let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
        let (fx, fy) = (sx - x0 as f32, sy - y0 as f32);
        let mut out = [0u8; 4];
        for (i, o) in out.iter_mut().enumerate() {
            let p = |x, y| f32::from(img.get_pixel(x, y).0[i]);
            let top = p(x0, y0) * (1.0 - fx) + p(x1, y0) * fx;
            let low = p(x0, y1) * (1.0 - fx) + p(x1, y1) * fx;
            *o = (top * (1.0 - fy) + low * fy).round() as u8;
        }
        image::Rgba(out)
    })
}

/// Light, contrast and warmth, in place.
fn tone(img: &mut RgbaImage, light: f32, contrast: f32, warmth: f32) {
    if light == 0.0 && contrast == 0.0 && warmth == 0.0 {
        return;
    }
    // Light bends the middle tones; black and white stay.
    let gamma = 2f32.powf(-light / 100.0);
    let steep = 2f32.powf(contrast / 100.0);
    let table = |warm: f32| -> [u8; 256] {
        std::array::from_fn(|v| {
            let v = (v as f32 / 255.0).powf(gamma);
            let v = (v - 0.5) * steep + 0.5;
            ((v * (1.0 + warm)).clamp(0.0, 1.0) * 255.0).round() as u8
        })
    };
    let warm = warmth / 100.0 * 0.2;
    let (r, g, b) = (table(warm), table(0.0), table(-warm));
    for p in img.pixels_mut() {
        p.0 = [
            r[p.0[0] as usize],
            g[p.0[1] as usize],
            b[p.0[2] as usize],
            p.0[3],
        ];
    }
}

/// Everything but the crop: what the crop rectangle is drawn over.
pub fn before_crop(img: RgbaImage, e: &Edit) -> RgbaImage {
    let mut img = turned(img, e.turn);
    if e.straight.abs() > 0.05 {
        img = straighten(&img, e.straight);
    }
    tone(&mut img, e.light, e.contrast, e.warmth);
    img
}

pub fn apply(img: RgbaImage, e: &Edit) -> RgbaImage {
    let img = before_crop(img, e);
    let (w, h) = img.dimensions();
    let [x, y, cw, ch] = e.crop;
    let x = ((x * w as f32).round() as u32).min(w - 1);
    let y = ((y * h as f32).round() as u32).min(h - 1);
    let cw = ((cw * w as f32).round() as u32).clamp(1, w - x);
    let ch = ((ch * h as f32).round() as u32).clamp(1, h - y);
    if (x, y, cw, ch) == (0, 0, w, h) {
        img
    } else {
        image::imageops::crop_imm(&img, x, y, cw, ch).to_image()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turn_crop_tone_and_straighten() {
        let img = RgbaImage::from_fn(40, 20, |x, _| {
            image::Rgba(if x < 20 {
                [200, 0, 0, 255]
            } else {
                [0, 0, 200, 255]
            })
        });
        let e = Edit {
            turn: 1,
            crop: [0.0, 0.5, 1.0, 0.5],
            ..Edit::default()
        };
        let out = apply(img.clone(), &e);
        assert_eq!(out.dimensions(), (20, 20));
        assert_eq!(out.get_pixel(5, 5).0, [0, 0, 200, 255]);
        let lit = apply(
            RgbaImage::from_pixel(2, 2, image::Rgba([100, 100, 100, 255])),
            &Edit {
                light: 50.0,
                warmth: 50.0,
                ..Edit::default()
            },
        );
        let p = lit.get_pixel(0, 0).0;
        assert!(p[0] > p[1] && p[1] > p[2] && p[1] > 100);
        assert!((inside(40.0, 20.0, 0.0) - 1.0).abs() < 1e-5);
        let s = apply(
            img,
            &Edit {
                straight: 10.0,
                ..Edit::default()
            },
        );
        assert!(s.width() < 40 && s.height() < 20);
    }
}
