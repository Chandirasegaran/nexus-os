//! The pointer image: the client's surface, or a shape from the xcursor theme.

use crate::render::decor::upload;
use smithay::{
    backend::renderer::element::memory::MemoryRenderBuffer,
    input::pointer::{CursorIcon, CursorImageStatus},
    utils::{Logical, Point},
};
use std::collections::HashMap;
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};

#[derive(Clone)]
pub struct Image {
    pub buffer: MemoryRenderBuffer,
    pub hotspot: Point<i32, Logical>,
}

pub struct Cursor {
    /// What the focused client asked for.
    pub status: CursorImageStatus,
    /// Our own shape, over borders and title bars.
    over: Option<CursorIcon>,
    theme: xcursor::CursorTheme,
    size: u32,
    cache: HashMap<CursorIcon, Image>,
}

impl Cursor {
    /// `chosen` is the size from Settings.
    pub fn load(chosen: Option<u32>) -> Self {
        let name = std::env::var("XCURSOR_THEME").unwrap_or_else(|_| "default".into());
        let size = chosen
            .or_else(|| std::env::var("XCURSOR_SIZE").ok()?.parse().ok())
            .unwrap_or(24u32)
            .clamp(8, 128);
        Self {
            status: CursorImageStatus::default_named(),
            over: None,
            theme: xcursor::CursorTheme::load(&name),
            size,
            cache: HashMap::new(),
        }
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

    pub fn image(&mut self, icon: CursorIcon) -> Option<Image> {
        if !self.cache.contains_key(&icon) {
            let image = self.theme_image(icon).or_else(fallback)?;
            self.cache.insert(icon, image);
        }
        self.cache.get(&icon).cloned()
    }

    fn theme_image(&self, icon: CursorIcon) -> Option<Image> {
        let path = std::iter::once(icon.name())
            .chain(icon.alt_names().iter().copied())
            .find_map(|name| self.theme.load_icon(name))?;
        let data = std::fs::read(path).ok()?;
        let images = xcursor::parser::parse_xcursor(&data)?;
        let best = images.iter().min_by_key(|i| i.size.abs_diff(self.size))?;
        let mut pm = Pixmap::new(best.width, best.height)?;
        // Theme pixels are premultiplied, in RGBA order.
        let len = pm.data().len();
        pm.data_mut().copy_from_slice(best.pixels_rgba.get(..len)?);
        Some(Image {
            buffer: upload(&pm, 1),
            hotspot: (best.xhot as i32, best.yhot as i32).into(),
        })
    }
}

/// An arrow of our own, for systems without a cursor theme.
fn fallback() -> Option<Image> {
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
    Some(Image {
        buffer: upload(&pm, 1),
        hotspot: (2, 2).into(),
    })
}
