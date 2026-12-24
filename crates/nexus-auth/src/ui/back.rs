//! The wallpaper, sharp for the cover and blurred for the password, and the
//! user's picture.

use iced::widget::image;
use nexus_config::Fit;
use nexus_ui::wall;

/// Small enough that blurring it costs nothing; drawn stretched and smoothed.
const BLUR: (usize, usize) = (192, 120);

pub(super) fn wallpaper(choice: &str) -> (image::Handle, image::Handle) {
    // Large enough for a 2880 pixel wide panel.
    let (w, h) = (2880, 1800);
    match wall::render(choice, w, h, Fit::Fill).0 {
        Some(p) => {
            let soft = blurred(p.data(), w as usize, h as usize);
            (
                image::Handle::from_rgba(w, h, p.take()),
                image::Handle::from_rgba(BLUR.0 as u32, BLUR.1 as u32, soft),
            )
        }
        None => {
            let plain = image::Handle::from_rgba(1, 1, vec![0x15, 0x3A, 0x30, 0xFF]);
            (plain.clone(), plain)
        }
    }
}

/// `pixels` (RGBA, `w` by `h`) shrunk to [`BLUR`] and box blurred three times,
/// which comes close to a Gaussian.
fn blurred(pixels: &[u8], w: usize, h: usize) -> Vec<u8> {
    let (bw, bh) = BLUR;
    let (sx, sy) = ((w / bw).max(1), (h / bh).max(1));
    let mut small = vec![0u8; bw * bh * 4];
    for y in 0..bh {
        for x in 0..bw {
            let mut sum = [0u32; 4];
            for dy in 0..sy {
                let at = ((y * h / bh + dy).min(h - 1) * w + x * w / bw) * 4;
                for p in pixels[at..(at + sx * 4).min(pixels.len())].as_chunks::<4>().0 {
                    for c in 0..4 {
                        sum[c] += u32::from(p[c]);
                    }
                }
            }
            for c in 0..4 {
                small[(y * bw + x) * 4 + c] = (sum[c] / (sx * sy) as u32).min(255) as u8;
            }
        }
    }
    let mut other = small.clone();
    for _ in 0..3 {
        pass(&small, &mut other, bw, bh, 1, 0);
        pass(&other, &mut small, bw, bh, 0, 1);
    }
    small
}

fn pass(from: &[u8], to: &mut [u8], w: usize, h: usize, dx: isize, dy: isize) {
    const R: isize = 2;
    for y in 0..h as isize {
        for x in 0..w as isize {
            let mut sum = [0u32; 4];
            for i in -R..=R {
                let px = (x + i * dx).clamp(0, w as isize - 1) as usize;
                let py = (y + i * dy).clamp(0, h as isize - 1) as usize;
                for c in 0..4 {
                    sum[c] += u32::from(from[(py * w + px) * 4 + c]);
                }
            }
            for c in 0..4 {
                to[(y as usize * w + x as usize) * 4 + c] = (sum[c] / (2 * R as u32 + 1)) as u8;
            }
        }
    }
}

/// The picture at `path`, cut to a circle.
pub(super) fn face(path: &std::path::Path) -> Option<image::Handle> {
    const SIZE: u32 = 192;
    let mut pixels = wall::picture(path, SIZE, SIZE, Fit::Fill).ok()?.take();
    let r = SIZE as f32 / 2.0;
    for (i, p) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = ((i as u32 % SIZE) as f32 + 0.5, (i as u32 / SIZE) as f32 + 0.5);
        let inside = (r - ((x - r).hypot(y - r))).clamp(0.0, 1.0);
        p[3] = (inside * 255.0) as u8;
    }
    Some(image::Handle::from_rgba(SIZE, SIZE, pixels))
}
