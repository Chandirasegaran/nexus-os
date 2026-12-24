//! The frozen screens, and cutting the chosen part out of them.
//!
//! Places are in the desktop's logical coordinates; each screen's picture has
//! its own number of pixels for one of those.

use image::RgbaImage;
use nexus_portal::{
    Target,
    capture::{Client, Event, Result},
};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Area {
    pub fn between(a: (f64, f64), b: (f64, f64)) -> Self {
        Self {
            x: a.0.min(b.0),
            y: a.1.min(b.1),
            w: (a.0 - b.0).abs(),
            h: (a.1 - b.1).abs(),
        }
    }

    pub fn contains(&self, p: (f64, f64)) -> bool {
        p.0 >= self.x && p.1 >= self.y && p.0 < self.x + self.w && p.1 < self.y + self.h
    }

    pub fn overlap(&self, o: &Area) -> Option<Area> {
        let x = self.x.max(o.x);
        let y = self.y.max(o.y);
        let w = (self.x + self.w).min(o.x + o.w) - x;
        let h = (self.y + self.h).min(o.y + o.h) - y;
        (w > 0.0 && h > 0.0).then_some(Area { x, y, w, h })
    }

    /// Kept inside `o`, keeping its size where it can.
    pub fn inside(&self, o: &Area) -> Area {
        let w = self.w.clamp(1.0, o.w);
        let h = self.h.clamp(1.0, o.h);
        Area {
            x: self.x.clamp(o.x, o.x + o.w - w),
            y: self.y.clamp(o.y, o.y + o.h - h),
            w,
            h,
        }
    }
}

/// One screen as it was.
pub struct Shot {
    pub name: String,
    pub area: Area,
    pub width: u32,
    pub height: u32,
    /// Four bytes a pixel, blue first, as the compositor writes them.
    pub bgrx: Vec<u8>,
}

impl Shot {
    pub fn scale(&self) -> f64 {
        f64::from(self.width) / self.area.w
    }

    /// The pixels of this screen that `area` covers: x, y, width, height.
    pub fn pixels(&self, area: &Area) -> Option<(u32, u32, u32, u32)> {
        let o = self.area.overlap(area)?;
        let (sx, sy) = (self.scale(), f64::from(self.height) / self.area.h);
        let px = |v: f64, s: f64, max: u32| ((v * s).round() as u32).min(max);
        let x0 = px(o.x - self.area.x, sx, self.width);
        let y0 = px(o.y - self.area.y, sy, self.height);
        let x1 = px(o.x + o.w - self.area.x, sx, self.width);
        let y1 = px(o.y + o.h - self.area.y, sy, self.height);
        (x1 > x0 && y1 > y0).then(|| (x0, y0, x1 - x0, y1 - y0))
    }

    /// Red, green and blue of one pixel.
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 3] {
        let i = (y.min(self.height - 1) * self.width + x.min(self.width - 1)) as usize * 4;
        [self.bgrx[i + 2], self.bgrx[i + 1], self.bgrx[i]]
    }
}

fn covered<'a>(shots: &'a [Shot], area: &Area) -> Vec<&'a Shot> {
    shots
        .iter()
        .filter(|s| area.overlap(&s.area).is_some())
        .collect()
}

/// How many pixels a picture of `area` has: those of the sharpest screen in it.
pub fn size(shots: &[Shot], area: &Area) -> (u32, u32) {
    match covered(shots, area)[..] {
        // One screen: exactly its own pixels.
        [s] => s.pixels(area).map_or((0, 0), |p| (p.2, p.3)),
        ref hit => {
            let k = hit.iter().map(|s| s.scale()).fold(1.0, f64::max);
            ((area.w * k).round() as u32, (area.h * k).round() as u32)
        }
    }
}

/// The picture of `area`. What no screen covers stays clear.
pub fn cut(shots: &[Shot], area: &Area) -> Option<RgbaImage> {
    let (w, h) = size(shots, area);
    if w == 0 || h == 0 {
        return None;
    }
    let mut out = RgbaImage::new(w, h);
    let hit = covered(shots, area);
    if let [s] = hit[..] {
        let (x0, y0, _, _) = s.pixels(area)?;
        for (y, row) in out.chunks_exact_mut(w as usize * 4).enumerate() {
            let at = ((y0 as usize + y) * s.width as usize + x0 as usize) * 4;
            let from = s.bgrx.get(at..at + w as usize * 4)?;
            let pairs = row.as_chunks_mut::<4>().0.iter_mut();
            for (to, p) in pairs.zip(from.as_chunks::<4>().0) {
                *to = [p[2], p[1], p[0], 255];
            }
        }
        return Some(out);
    }
    let k = f64::from(w) / area.w;
    for (x, y, px) in out.enumerate_pixels_mut() {
        let at = (
            area.x + (f64::from(x) + 0.5) / k,
            area.y + (f64::from(y) + 0.5) / k,
        );
        if let Some(s) = hit.iter().find(|s| s.area.contains(at)) {
            let sx = ((at.0 - s.area.x) * s.scale()) as u32;
            let sy = ((at.1 - s.area.y) * f64::from(s.height) / s.area.h) as u32;
            let [r, g, b] = s.pixel(sx, sy);
            px.0 = [r, g, b, 255];
        }
    }
    Some(out)
}

/// Clear what lies outside the drawn shape. `points` are in the picture's own
/// pixels.
pub fn mask(picture: &mut RgbaImage, points: &[(f32, f32)]) {
    let (w, h) = picture.dimensions();
    let Some(mut mask) = tiny_skia::Mask::new(w, h) else {
        return;
    };
    let mut path = tiny_skia::PathBuilder::new();
    for (i, p) in points.iter().enumerate() {
        if i == 0 {
            path.move_to(p.0, p.1);
        } else {
            path.line_to(p.0, p.1);
        }
    }
    path.close();
    let Some(path) = path.finish() else { return };
    mask.fill_path(
        &path,
        tiny_skia::FillRule::Winding,
        true,
        tiny_skia::Transform::identity(),
    );
    for (px, m) in picture.pixels_mut().zip(mask.data()) {
        if *m == 0 {
            px.0 = [0; 4];
        } else {
            px.0[3] = *m;
        }
    }
}

/// Every screen as it is now. The streams stay open, so that the caller can
/// hear when capture ends (the screen locks).
pub fn freeze(client: &mut Client, pointer: bool) -> Result<Vec<Shot>> {
    let outputs = match nexus_ipc::Client::connect()?.request(&nexus_ipc::Request::Outputs)? {
        nexus_ipc::Reply::Outputs { outputs } => outputs,
        _ => return Err("no screens".into()),
    };
    let mut wanted = Vec::new();
    for o in outputs.into_iter().filter(|o| o.shows_desktop()) {
        let stream = client.open(
            &Target::Screen {
                name: o.name.clone(),
            },
            pointer,
        )?;
        client.request(stream);
        wanted.push((stream, o));
    }
    let mut ready = 0;
    while ready < wanted.len() {
        for event in client.wait(None)? {
            match event {
                Event::Ready(_) => ready += 1,
                Event::Stopped(_) => return Err("the screen cannot be captured now".into()),
                _ => {}
            }
        }
    }
    wanted
        .into_iter()
        .map(|(stream, o)| {
            let (w, h, data) = client.picture(stream).ok_or("no picture")?;
            Ok(Shot {
                name: o.name,
                area: Area {
                    x: o.rect.x.into(),
                    y: o.rect.y.into(),
                    w: o.rect.w.into(),
                    h: o.rect.h.into(),
                },
                width: w as u32,
                height: h as u32,
                bgrx: data.to_vec(),
            })
        })
        .collect()
}

/// The windows on show, the one on top first.
pub fn windows() -> Vec<nexus_ipc::WindowInfo> {
    let Ok(mut c) = nexus_ipc::Client::connect() else {
        return Vec::new();
    };
    let active: Vec<(String, usize)> = match c.request(&nexus_ipc::Request::Outputs) {
        Ok(nexus_ipc::Reply::Outputs { outputs }) => outputs
            .into_iter()
            .map(|o| (o.name, o.active_workspace))
            .collect(),
        _ => Vec::new(),
    };
    match c.request(&nexus_ipc::Request::Windows) {
        Ok(nexus_ipc::Reply::Windows { windows }) => windows
            .into_iter()
            .rev()
            .filter(|w| {
                !w.minimized
                    && active
                        .iter()
                        .any(|a| a.0 == w.output && a.1 == w.workspace)
            })
            .collect(),
        _ => Vec::new(),
    }
}

pub fn png(picture: &RgbaImage) -> Result<Vec<u8>> {
    use image::{ImageEncoder, codecs::png};
    let mut out = Vec::new();
    png::PngEncoder::new_with_quality(
        &mut out,
        png::CompressionType::Fast,
        png::FilterType::Adaptive,
    )
    .write_image(
        picture.as_raw(),
        picture.width(),
        picture.height(),
        image::ExtendedColorType::Rgba8,
    )?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A screen whose every pixel says where it is.
    fn shot(name: &str, x: f64, width: u32, height: u32, scale: f64) -> Shot {
        let bgrx = (0..height)
            .flat_map(|y| {
                (0..width).flat_map(move |x| [(x % 251) as u8, (y % 241) as u8, (x / 251) as u8, 0])
            })
            .collect();
        Shot {
            name: name.into(),
            area: Area {
                x,
                y: 0.0,
                w: f64::from(width) / scale,
                h: f64::from(height) / scale,
            },
            width,
            height,
            bgrx,
        }
    }

    fn at(x: u32, y: u32) -> [u8; 4] {
        [(x / 251) as u8, (y % 241) as u8, (x % 251) as u8, 255]
    }

    #[test]
    fn exact_pixels_at_every_scale() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let s = shot("a", 0.0, 2880, 1800, scale);
            let area = Area {
                x: 80.0,
                y: 40.0,
                w: 200.0,
                h: 120.0,
            };
            let p = cut(std::slice::from_ref(&s), &area).unwrap();
            assert_eq!(p.width(), (200.0 * scale) as u32, "{scale}");
            assert_eq!(p.height(), (120.0 * scale) as u32);
            let (x0, y0) = ((80.0 * scale) as u32, (40.0 * scale) as u32);
            assert_eq!(p.get_pixel(0, 0).0, at(x0, y0), "{scale}");
            assert_eq!(
                p.get_pixel(p.width() - 1, p.height() - 1).0,
                at(x0 + p.width() - 1, y0 + p.height() - 1)
            );
            let all = cut(std::slice::from_ref(&s), &s.area).unwrap();
            assert_eq!((all.width(), all.height()), (2880, 1800));
        }
    }

    #[test]
    fn across_two_screens_of_different_scales() {
        let shots = [shot("a", 0.0, 200, 100, 1.0), shot("b", 200.0, 400, 200, 2.0)];
        let area = Area {
            x: 150.0,
            y: 0.0,
            w: 100.0,
            h: 50.0,
        };
        let p = cut(&shots, &area).unwrap();
        assert_eq!((p.width(), p.height()), (200, 100));
        // Left half: the first screen, each pixel twice. Right: the second's own.
        assert_eq!(p.get_pixel(0, 0).0, at(150, 0));
        assert_eq!(p.get_pixel(1, 1).0, at(150, 0));
        assert_eq!(p.get_pixel(100, 0).0, at(0, 0));
        assert_eq!(p.get_pixel(199, 99).0, at(99, 99));
    }

    #[test]
    fn freehand_clears_outside() {
        let mut p = RgbaImage::from_pixel(10, 10, image::Rgba([1, 2, 3, 255]));
        mask(&mut p, &[(0.0, 0.0), (10.0, 0.0), (0.0, 10.0)]);
        assert_eq!(p.get_pixel(1, 1).0, [1, 2, 3, 255]);
        assert_eq!(p.get_pixel(9, 9).0, [0, 0, 0, 0]);
    }
}
