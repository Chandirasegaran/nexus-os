//! The pointer image: the client's surface, or a shape from the xcursor theme.
//!
//! An animated shape (the busy circle) is a list of pictures with their own
//! delays. Which one shows follows from the time alone; the next frame is asked
//! for only after one with such a shape was drawn, so nothing is drawn for a
//! pointer that nobody sees.

use crate::render::decor::upload;
use smithay::{
    backend::{allocator::Fourcc, renderer::element::memory::MemoryRenderBuffer},
    input::pointer::{CursorIcon, CursorImageStatus},
    utils::{Logical, Physical, Point, Size, Transform as Turn},
};
use std::{collections::HashMap, time::Duration};
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};

/// The theme when nothing says otherwise: the one we ship, and the one GTK and
/// Firefox take on their own.
const THEME: &str = "Adwaita";
/// With "Less motion" the busy circle turns this many times slower.
const CALM: u64 = 3;

/// The arrow as X11 takes it: premultiplied BGRA bytes.
pub struct XImage {
    pub pixels: Vec<u8>,
    pub size: (u16, u16),
    pub hotspot: (u16, u16),
}

/// One picture to draw now.
pub struct Image {
    pub buffer: MemoryRenderBuffer,
    /// In the screen's own pixels, as is the picture.
    pub hotspot: Point<i32, Physical>,
    /// What of the picture to draw, and how large: see `placed`.
    pub src: Size<f64, Logical>,
    pub size: Size<i32, Logical>,
    /// When the next picture is due; `None` for a still shape.
    pub next: Option<Duration>,
}

struct Frame {
    buffer: MemoryRenderBuffer,
    size: (u32, u32),
    hotspot: (u32, u32),
    /// Milliseconds.
    delay: u64,
}

struct Shape {
    frames: Vec<Frame>,
    /// Screen pixels for one pixel of the picture: 1, unless the theme has no
    /// size near the one wanted.
    zoom: f64,
}

impl Shape {
    /// The picture `ms` after the start, and how long it still stays.
    fn at(&self, ms: u64, slow: u64) -> (&Frame, Option<u64>) {
        let total: u64 = self.frames.iter().map(|f| f.delay * slow).sum();
        if self.frames.len() > 1 {
            let mut left = ms % total;
            for f in &self.frames {
                if left < f.delay * slow {
                    return (f, Some(f.delay * slow - left));
                }
                left -= f.delay * slow;
            }
        }
        (&self.frames[0], None)
    }
}

pub struct Cursor {
    /// What the focused client asked for.
    pub status: CursorImageStatus,
    /// A timer for the next picture of an animated shape is running.
    pub waiting: bool,
    /// Our own shape, over borders and title bars.
    over: Option<CursorIcon>,
    name: String,
    theme: xcursor::CursorTheme,
    /// In logical pixels.
    size: u32,
    calm: bool,
    cache: HashMap<(CursorIcon, u32), Shape>,
}

fn chosen_size(chosen: Option<u32>) -> u32 {
    chosen
        .or_else(|| std::env::var("XCURSOR_SIZE").ok()?.parse().ok())
        .unwrap_or(24)
        .clamp(8, 128)
}

impl Cursor {
    /// `chosen` is the size from Settings, `calm` is "Less motion".
    pub fn load(chosen: Option<u32>, calm: bool) -> Self {
        let name = std::env::var("XCURSOR_THEME")
            .ok()
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| THEME.into());
        Self {
            status: CursorImageStatus::default_named(),
            waiting: false,
            over: None,
            theme: xcursor::CursorTheme::load(&name),
            name,
            size: chosen_size(chosen),
            calm,
            cache: HashMap::new(),
        }
    }

    /// Take over changed settings, keeping what is shown. True for a new size.
    pub fn configure(&mut self, chosen: Option<u32>, calm: bool) -> bool {
        self.calm = calm;
        let size = chosen_size(chosen);
        if size == self.size {
            return false;
        }
        self.size = size;
        self.cache.clear();
        true
    }

    /// What tells the programs we start to use the same pointer as we do.
    pub fn environment(&self) -> [(&'static str, String); 2] {
        [
            ("XCURSOR_THEME", self.name.clone()),
            ("XCURSOR_SIZE", self.size.to_string()),
        ]
    }

    pub fn set_override(&mut self, icon: Option<CursorIcon>) {
        self.over = icon;
    }

    pub fn current(&self) -> CursorImageStatus {
        match self.over {
            Some(icon) => CursorImageStatus::Named(icon),
            None => self.status.clone(),
        }
    }

    /// The picture of `icon` at `now`, for a screen of the given scale.
    pub fn image(&mut self, icon: CursorIcon, scale: f64, now: Duration) -> Option<Image> {
        let wanted = (f64::from(self.size) * scale).round() as u32;
        if !self.cache.contains_key(&(icon, wanted)) {
            let shape = self.theme_shape(icon, wanted).or_else(|| {
                tracing::warn!(icon = icon.name(), "no theme picture for the pointer");
                fallback(wanted)
            })?;
            self.cache.insert((icon, wanted), shape);
        }
        let shape = self.cache.get(&(icon, wanted))?;
        let slow = if self.calm { CALM } else { 1 };
        let (frame, next) = shape.at(now.as_millis() as u64, slow);
        let to = |v: u32| (f64::from(v) * shape.zoom).round() as i32;
        let (w, width) = placed(frame.size.0, shape.zoom, scale);
        let (h, height) = placed(frame.size.1, shape.zoom, scale);
        Some(Image {
            buffer: frame.buffer.clone(),
            hotspot: (to(frame.hotspot.0), to(frame.hotspot.1)).into(),
            src: (w, h).into(),
            size: (width, height).into(),
            next: next.map(Duration::from_millis),
        })
    }

    /// The first picture of the theme's arrow, for the X11 root window.
    pub fn x11(&self) -> Option<XImage> {
        let images = self.theme_images(CursorIcon::Default)?;
        let best = images.into_iter().min_by_key(|i| i.size.abs_diff(self.size))?;
        Some(XImage {
            size: (best.width as u16, best.height as u16),
            hotspot: (best.xhot as u16, best.yhot as u16),
            pixels: best.pixels_rgba,
        })
    }

    fn theme_images(&self, icon: CursorIcon) -> Option<Vec<xcursor::parser::Image>> {
        let path = names(icon)
            .into_iter()
            .find_map(|name| self.theme.load_icon(name))?;
        xcursor::parser::parse_xcursor(&std::fs::read(path).ok()?)
    }

    fn theme_shape(&self, icon: CursorIcon, wanted: u32) -> Option<Shape> {
        let shape = decode(&self.theme_images(icon)?, wanted)?;
        tracing::debug!(
            icon = icon.name(),
            wanted,
            pictures = shape.frames.len(),
            "pointer shape loaded"
        );
        Some(shape)
    }
}

/// How to draw `pixels` of a picture on a screen of `scale`: how much of it to
/// take, and the size in logical pixels.
///
/// Smithay takes sizes in whole logical pixels, and without a source it would
/// cut the picture to that size. So the source is named. At zoom 1 it is as
/// large as what comes out on the screen (at times a clear pixel more than the
/// picture), so that pixels stay 1:1, which a cursor plane needs.
fn placed(pixels: u32, zoom: f64, scale: f64) -> (f64, i32) {
    let wanted = (f64::from(pixels) * zoom).round();
    let logical = ((wanted - 0.5) / scale).ceil();
    let src = if zoom == 1.0 {
        (logical * scale).round()
    } else {
        f64::from(pixels)
    };
    (src, logical as i32)
}

/// All pictures of the size nearest to `wanted`, in the order of the file.
fn decode(images: &[xcursor::parser::Image], wanted: u32) -> Option<Shape> {
    let nominal = images.iter().map(|i| i.size).min_by_key(|s| s.abs_diff(wanted))?;
    let frames: Vec<Frame> = images
        .iter()
        .filter(|i| i.size == nominal && i.width > 0 && i.height > 0)
        .filter_map(|i| {
            let len = (i.width as usize).checked_mul(i.height as usize)? * 4;
            // The file holds premultiplied ARGB words, so BGRA bytes: what
            // `Argb8888` means, and what a cursor plane takes as it is. (The
            // crate calls these bytes `pixels_rgba`.)
            let buffer = MemoryRenderBuffer::from_slice(
                i.pixels_rgba.get(..len)?,
                Fourcc::Argb8888,
                (i.width as i32, i.height as i32),
                1,
                Turn::Normal,
                None,
            );
            Some(Frame {
                buffer,
                size: (i.width, i.height),
                hotspot: (i.xhot, i.yhot),
                delay: u64::from(i.delay.max(10)),
            })
        })
        .collect();
    let ratio = f64::from(wanted) / f64::from(nominal.max(1));
    // Sharp beats exact: a size close enough is drawn pixel for pixel.
    let zoom = if (0.75..=1.34).contains(&ratio) { 1.0 } else { ratio };
    (!frames.is_empty()).then_some(Shape { frames, zoom })
}

/// What stands in for a shape that a theme lacks, nearest first.
fn stand_ins(icon: CursorIcon) -> &'static [CursorIcon] {
    use CursorIcon as C;
    match icon {
        C::Progress => &[C::Wait],
        C::Wait => &[C::Progress],
        C::Cell => &[C::Crosshair],
        C::VerticalText => &[C::Text],
        C::NoDrop => &[C::NotAllowed],
        C::NotAllowed => &[C::NoDrop],
        C::Grab => &[C::Pointer],
        C::Grabbing => &[C::Grab, C::Pointer],
        C::Move => &[C::AllResize, C::AllScroll],
        C::AllResize => &[C::AllScroll],
        C::AllScroll => &[C::AllResize, C::Move],
        C::EResize | C::WResize => &[C::EwResize, C::ColResize],
        C::NResize | C::SResize => &[C::NsResize, C::RowResize],
        C::NeResize | C::SwResize => &[C::NeswResize],
        C::NwResize | C::SeResize => &[C::NwseResize],
        C::EwResize => &[C::ColResize, C::EResize],
        C::NsResize => &[C::RowResize, C::NResize],
        C::NeswResize => &[C::NeResize],
        C::NwseResize => &[C::NwResize],
        C::ColResize => &[C::EwResize],
        C::RowResize => &[C::NsResize],
        _ => &[],
    }
}

/// Every file name to try for a shape: its own, the old X11 ones, those of its
/// stand-ins, and the arrow of the theme at the end.
fn names(icon: CursorIcon) -> Vec<&'static str> {
    use CursorIcon as C;
    let mut out: Vec<&'static str> = Vec::new();
    let mut add = |name| {
        if !out.contains(&name) {
            out.push(name);
        }
    };
    for i in std::iter::once(&icon).chain(stand_ins(icon)) {
        add(i.name());
        i.alt_names().iter().for_each(|n| add(n));
    }
    // X11's four arrows, which the list of old names gives to "grab" only.
    if matches!(icon, C::Move | C::AllScroll | C::AllResize) {
        add("fleur");
    }
    add(C::Default.name());
    C::Default.alt_names().iter().for_each(|n| add(n));
    out
}

/// An arrow of our own, for systems without a cursor theme.
fn fallback(wanted: u32) -> Option<Shape> {
    let mut pm = Pixmap::new(24, 24)?;
    let mut pb = PathBuilder::new();
    pb.move_to(2.0, 2.0);
    for (x, y) in [
        (2.0, 19.0),
        (7.0, 15.0),
        (10.0, 22.0),
        (13.5, 20.5),
        (10.5, 14.0),
        (17.0, 14.0),
    ] {
        pb.line_to(x, y);
    }
    pb.close();
    let path = pb.finish()?;
    let mut paint = Paint::default();
    paint.set_color_rgba8(20, 38, 31, 255);
    pm.fill_path(
        &path,
        &paint,
        FillRule::Winding,
        Transform::identity(),
        None,
    );
    paint.set_color_rgba8(251, 252, 250, 255);
    let stroke = Stroke {
        width: 1.5,
        ..Default::default()
    };
    pm.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    Some(Shape {
        frames: vec![Frame {
            buffer: upload(&pm, 1),
            size: (24, 24),
            hotspot: (2, 2),
            delay: 0,
        }],
        zoom: f64::from(wanted) / 24.0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An Xcursor file with pictures of (size, delay, hotspot).
    fn file(pictures: &[(u32, u32, u32)]) -> Vec<u8> {
        let word = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
        let mut out = b"Xcur".to_vec();
        for v in [16, 0x1_0000, pictures.len() as u32] {
            word(&mut out, v);
        }
        let mut at = 16 + 12 * pictures.len() as u32;
        for (size, ..) in pictures {
            for v in [0xfffd_0002, *size, at] {
                word(&mut out, v);
            }
            at += 36 + size * size * 4;
        }
        for &(size, delay, hot) in pictures {
            for v in [36, 0xfffd_0002, size, 1, size, size, hot, hot, delay] {
                word(&mut out, v);
            }
            out.resize(out.len() + (size * size * 4) as usize, 0xff);
        }
        out
    }

    fn shape(pictures: &[(u32, u32, u32)], wanted: u32) -> Shape {
        let images = xcursor::parser::parse_xcursor(&file(pictures)).unwrap();
        decode(&images, wanted).unwrap()
    }

    #[test]
    fn an_animated_file_gives_all_pictures_and_delays() {
        let pictures = [(24, 30, 1), (48, 30, 2), (24, 50, 3), (48, 50, 4), (24, 20, 5)];
        let s = shape(&pictures, 24);
        let got: Vec<_> = s.frames.iter().map(|f| (f.delay, f.hotspot.0)).collect();
        assert_eq!(got, [(30, 1), (50, 3), (20, 5)]);
        assert_eq!(s.zoom, 1.0);
        assert_eq!(shape(&pictures, 48).frames.len(), 2);
    }

    #[test]
    fn the_picture_follows_the_time() {
        let s = shape(&[(24, 30, 1), (24, 50, 2), (24, 20, 3)], 24);
        let at = |ms, slow| {
            let (f, next) = s.at(ms, slow);
            (f.hotspot.0, next.unwrap())
        };
        assert_eq!(at(0, 1), (1, 30));
        assert_eq!(at(29, 1), (1, 1));
        assert_eq!(at(30, 1), (2, 50));
        assert_eq!(at(99, 1), (3, 1));
        assert_eq!(at(100, 1), (1, 30));
        // A month later.
        assert_eq!(at(2_592_000_000 + 85, 1), (3, 15));
        // Less motion: the same pictures, a third as fast.
        assert_eq!(at(89, 3), (1, 1));
        assert_eq!(at(90, 3), (2, 150));
    }

    #[test]
    fn a_still_shape_asks_for_no_frames() {
        let s = shape(&[(24, 50, 1), (32, 50, 2)], 24);
        assert_eq!(s.at(12_345, 1).1, None);
        assert_eq!(fallback(48).unwrap().at(12_345, 1).1, None);
    }

    #[test]
    fn a_size_far_from_the_theme_is_scaled() {
        assert_eq!(shape(&[(24, 0, 0)], 30).zoom, 1.0);
        assert_eq!(shape(&[(24, 0, 0)], 48).zoom, 2.0);
        assert_eq!(shape(&[(96, 0, 0)], 48).zoom, 0.5);
    }

    #[test]
    fn the_size_on_the_screen_follows_its_scale() {
        let mut c = Cursor::load(Some(24), false);
        c.cache.insert((CursorIcon::Default, 48), shape(&[(48, 0, 6)], 48));
        let i = c.image(CursorIcon::Default, 2.0, Duration::ZERO).unwrap();
        assert_eq!((i.size.w, i.hotspot.x), (24, 6));
    }

    #[test]
    fn the_whole_picture_shows_pixel_for_pixel_at_every_scale() {
        for step in 0..=8 {
            let scale = 1.0 + f64::from(step) * 0.25;
            for pixels in 8..=256u32 {
                let (src, logical) = placed(pixels, 1.0, scale);
                assert_eq!(src, (f64::from(logical) * scale).round(), "1:1");
                let spare = src - f64::from(pixels);
                assert!((0.0..=2.0).contains(&spare), "{pixels} at {scale}: {src}");
            }
        }
        assert_eq!(placed(24, 2.0, 2.0), (24.0, 24));
    }

    #[test]
    fn every_shape_finds_a_picture_in_an_old_theme() {
        use CursorIcon as C;
        // The names a plain X11 theme has.
        let old = [
            "left_ptr", "question_arrow", "hand2", "left_ptr_watch", "watch", "cross", "xterm",
            "fleur", "crossed_circle", "right_side", "top_side", "top_right_corner",
            "top_left_corner", "bottom_side", "bottom_right_corner", "bottom_left_corner",
            "left_side", "sb_h_double_arrow", "sb_v_double_arrow", "fd_double_arrow",
            "bd_double_arrow",
        ];
        let all = [
            C::Default, C::ContextMenu, C::Help, C::Pointer, C::Progress, C::Wait, C::Cell,
            C::Crosshair, C::Text, C::VerticalText, C::Alias, C::Copy, C::Move, C::NoDrop,
            C::NotAllowed, C::Grab, C::Grabbing, C::EResize, C::NResize, C::NeResize,
            C::NwResize, C::SResize, C::SeResize, C::SwResize, C::WResize, C::EwResize,
            C::NsResize, C::NeswResize, C::NwseResize, C::ColResize, C::RowResize,
            C::AllScroll, C::ZoomIn, C::ZoomOut, C::DndAsk, C::AllResize,
        ];
        let pick = |i| names(i).into_iter().find(|n| old.contains(n));
        for icon in all {
            assert!(pick(icon).is_some(), "{}", icon.name());
        }
        assert_eq!(pick(C::Wait), Some("watch"));
        assert_eq!(pick(C::Text), Some("xterm"));
        assert_eq!(pick(C::VerticalText), Some("xterm"));
        assert_eq!(pick(C::NoDrop), Some("crossed_circle"));
        assert_eq!(pick(C::AllResize), Some("fleur"));
        assert_eq!(pick(C::ColResize), Some("sb_h_double_arrow"));
        assert_eq!(pick(C::ZoomIn), Some("left_ptr"));
    }
}
