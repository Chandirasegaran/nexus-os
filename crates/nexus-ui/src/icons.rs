//! App icons: our own first, then the freedesktop icon themes.
//!
//! [`Icons`] remembers what it found, so a view may ask on every frame.

use iced::{
    Element,
    widget::{image, svg},
};
use nexus_launcher::{data_dirs, find_icon as find};
use shell_core::icons::IconId;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

/// A picture ready to draw.
#[derive(Debug, Clone)]
pub enum Picture {
    Vector(svg::Handle),
    Raster(image::Handle),
}

impl Picture {
    /// Our drawing as on a light theme.
    pub fn of(id: IconId) -> Self {
        Self::themed(id, false)
    }

    pub fn themed(id: IconId, dark: bool) -> Self {
        Self::Vector(svg::Handle::from_memory(id.svg_for(dark)))
    }

    pub fn view<'a, M: 'a>(&self, size: f32, alpha: f32) -> Element<'a, M> {
        match self {
            Self::Vector(h) => svg(h.clone())
                .width(size)
                .height(size)
                .opacity(alpha)
                .into(),
            Self::Raster(h) => image(h.clone())
                .width(size)
                .height(size)
                .opacity(alpha)
                .into(),
        }
    }
}

/// Our drawing for a program we know by its id or icon name.
/// Other makers' programs keep their own logos.
fn own(name: &str, dark: bool) -> Option<Picture> {
    IconId::for_app(name).map(|id| Picture::themed(id, dark))
}

fn load(path: &Path) -> Option<Picture> {
    let ext = path.extension()?.to_str()?;
    // Nothing that large is an icon.
    if std::fs::metadata(path).ok()?.len() > 2 << 20 {
        return None;
    }
    match ext {
        "svg" | "svgz" => Some(Picture::Vector(svg::Handle::from_path(path))),
        "png" => Some(Picture::Raster(image::Handle::from_path(path))),
        _ => None,
    }
}

#[derive(Debug)]
pub struct Icons {
    dirs: Vec<PathBuf>,
    cache: HashMap<String, Picture>,
    /// The `Icon=` each was learned with.
    from: HashMap<String, String>,
    dark: bool,
}

impl Default for Icons {
    fn default() -> Self {
        Self {
            dirs: data_dirs(),
            cache: HashMap::new(),
            from: HashMap::new(),
            dark: false,
        }
    }
}

impl Icons {
    /// Follow the theme. A change forgets every picture: learn them again.
    pub fn set_dark(&mut self, dark: bool) {
        if self.dark != dark {
            self.dark = dark;
            self.cache.clear();
        }
    }

    /// Make sure `name` is known. `icon` is the desktop file's `Icon=`.
    pub fn learn(&mut self, name: &str, icon: &str) {
        // Looked for again when the menu entry now names a file of its own,
        // as after Apps has given an installed program its icon.
        if self.cache.contains_key(name)
            && (!icon.starts_with('/') || self.from.get(name).is_some_and(|had| had == icon))
        {
            return;
        }
        self.from.insert(name.to_owned(), icon.to_owned());
        let picture = own(name, self.dark)
            .or_else(|| own(icon, self.dark))
            .or_else(|| find(&self.dirs, icon).and_then(|p| load(&p)))
            .or_else(|| find(&self.dirs, name).and_then(|p| load(&p)))
            .unwrap_or_else(|| tile(name));
        self.cache.insert(name.to_owned(), picture);
    }

    /// The picture for `name`; its letter until it has been learned.
    pub fn get(&self, name: &str) -> Picture {
        self.cache
            .get(name)
            .cloned()
            .or_else(|| own(name, self.dark))
            .unwrap_or_else(|| tile(name))
    }
}

/// For a program with no icon: its first letter, never a sheet of paper.
pub fn tile(name: &str) -> Picture {
    Picture::Vector(svg::Handle::from_memory(
        shell_core::tile::svg(name).into_bytes(),
    ))
}
