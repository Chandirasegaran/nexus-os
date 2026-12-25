//! The name and icon of the program a window belongs to.

use shell_core::icons::IconId;
use std::{collections::HashMap, path::Path, rc::Rc};
use tiny_skia::{Pixmap, Transform};

/// Pictures are drawn once at this size and scaled onto the title bar.
const SIDE: u32 = 64;

pub struct Look {
    pub name: String,
    pub icon: Option<Pixmap>,
}

impl Look {
    /// What the title bar says: the window's own title, unless it is empty or
    /// only the program's binary name.
    pub fn title(&self, title: &str, app_id: &str) -> String {
        let last = app_id.rsplit('.').next().unwrap_or(app_id);
        if title.is_empty()
            || title.eq_ignore_ascii_case(app_id)
            || title.eq_ignore_ascii_case(last)
        {
            self.name.clone()
        } else {
            title.to_owned()
        }
    }
}

#[derive(Default)]
pub struct Apps {
    cache: HashMap<String, Rc<Look>>,
    dark: bool,
}

fn svg(bytes: &[u8]) -> Option<Pixmap> {
    let tree = resvg::usvg::Tree::from_data(bytes, &Default::default()).ok()?;
    let mut pixmap = Pixmap::new(SIDE, SIDE)?;
    let size = tree.size();
    let k = SIDE as f32 / size.width().max(size.height());
    resvg::render(&tree, Transform::from_scale(k, k), &mut pixmap.as_mut());
    Some(pixmap)
}

fn file(path: &Path) -> Option<Pixmap> {
    if std::fs::metadata(path).ok()?.len() > 2 << 20 {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    if path.extension()? == "png" {
        Pixmap::decode_png(&bytes).ok()
    } else {
        svg(&bytes)
    }
}

impl Apps {
    pub fn look(&mut self, app_id: &str, dark: bool) -> Rc<Look> {
        if self.dark != dark {
            self.dark = dark;
            self.cache.clear();
        }
        if let Some(look) = self.cache.get(app_id) {
            return look.clone();
        }
        // Windows come and go; a hostile one must not grow this without end.
        if self.cache.len() >= 256 {
            self.cache.clear();
        }
        let dirs = nexus_launcher::data_dirs();
        let found = nexus_launcher::app_of(&dirs, app_id);
        let icon_name = found.as_ref().map_or("", |(_, e)| e.icon.as_str());
        let own = IconId::for_app(app_id).or_else(|| IconId::for_app(icon_name));
        let icon = own.and_then(|id| svg(id.svg_for(dark))).or_else(|| {
            let path = nexus_launcher::find_icon(&dirs, icon_name)
                .or_else(|| nexus_launcher::find_icon(&dirs, app_id))?;
            file(&path)
        });
        // No icon at all: the letter of its name.
        let letter = found.as_ref().map_or(app_id, |(_, e)| e.name.as_str());
        let icon = icon.or_else(|| svg(shell_core::tile::svg(letter).as_bytes()));
        let name = match found {
            _ if matches!(app_id, "foot" | "org.nexusos.Terminal") => "Terminal".into(),
            Some((_, e)) => e.name,
            None => app_id.rsplit('.').next().unwrap_or(app_id).to_owned(),
        };
        let look = Rc::new(Look { name, icon });
        self.cache.insert(app_id.to_owned(), look.clone());
        look
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_terminal_is_called_terminal_and_has_our_icon() {
        let mut apps = Apps::default();
        let look = apps.look("foot", false);
        assert!(look.icon.is_some());
        assert_eq!(look.title("foot", "foot"), "Terminal");
        assert_eq!(look.title("~/src", "foot"), "~/src");
        // One that nobody knows still has a picture: its letter.
        assert!(apps.look("no.such.Thing", true).icon.is_some());
    }
}
