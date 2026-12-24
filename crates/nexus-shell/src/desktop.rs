//! The menus of the desktop and the top bar, and the next wallpaper picture.

use crate::{apps, effect::Effect, flyouts::Kind};
use nexus_config::Wallpaper;
use nexus_ui::{MenuItem, wall::WALLS};
use std::path::{Path, PathBuf};

fn run(words: &[&str]) -> Effect {
    Effect::Exec(words.iter().map(ToString::to_string).collect())
}

/// Right click on the empty desktop of `output`, at this place of its free area.
pub fn menu(output: &str, wallpaper: &Wallpaper, x: f32, y: f32) -> Kind {
    let mut items = Vec::new();
    if next_picture(wallpaper.for_output(output)).is_some() {
        items.push(MenuItem::new(
            "Next wallpaper picture",
            Effect::NextWallpaper(output.to_owned()),
        ));
    }
    if apps::in_path("nexus-settings") {
        for (label, page) in [
            ("Change wallpaper", "personalize"),
            ("Display settings", "display"),
            ("Personalize", "personalize"),
        ] {
            items.push(MenuItem::new(
                label,
                run(&["nexus-settings", "--page", page]),
            ));
        }
    }
    if apps::in_path("nexus-files") {
        items.push(MenuItem::new("Open Files", run(&["nexus-files"])));
    }
    if apps::in_path("nexus-terminal") {
        // Programs start in the home folder.
        items.push(MenuItem::new("Open in terminal", run(&["nexus-terminal"])));
    }
    Kind::Menu {
        items,
        x,
        y: Some(y),
    }
}

/// Right click on an empty place of the top bar, `x` along it.
pub fn top_bar_menu(x: f32) -> Kind {
    let mut items = Vec::new();
    if apps::in_path("nexus-settings") {
        items.push(MenuItem::new(
            "Top bar settings",
            run(&[
                "nexus-settings",
                "--page",
                "personalize",
                "--row",
                "top-bar",
            ]),
        ));
    }
    if apps::in_path("nexus-taskman") {
        items.push(MenuItem::new("Task manager", run(&["nexus-taskman"])));
    }
    items.push(MenuItem::new(
        "Show desktop",
        Effect::Action("show-desktop".into()),
    ));
    Kind::Menu {
        items,
        x,
        y: Some(0.0),
    }
}

fn pictures(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| ["png", "jpg", "jpeg"].contains(&e.to_lowercase().as_str()))
        })
        .collect();
    found.sort();
    found
}

/// What follows `now`: the next built-in one, or the next picture in the same
/// folder. `None` when there is no other.
pub fn next_picture(now: &str) -> Option<String> {
    if !now.contains('/') {
        let at = WALLS.iter().position(|w| w.0 == now);
        let next = at.map_or(0, |i| (i + 1) % WALLS.len());
        return Some(WALLS[next].0.to_owned());
    }
    let all = pictures(Path::new(now).parent()?);
    let at = all.iter().position(|p| p == Path::new(now));
    let next = at.map_or(0, |i| (i + 1) % all.len().max(1));
    let next = all.get(next)?.to_str()?;
    (next != now).then(|| next.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_go_round() {
        let mut name = WALLS[0].0.to_owned();
        for _ in 0..WALLS.len() {
            name = next_picture(&name).unwrap();
        }
        assert_eq!(name, WALLS[0].0);
        assert_eq!(next_picture("gone").unwrap(), WALLS[0].0);
        let dir = std::env::temp_dir().join(format!("nexus-walls-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.png"), dir.join("b.jpg"));
        std::fs::write(&a, "").unwrap();
        assert_eq!(next_picture(a.to_str().unwrap()), None);
        std::fs::write(&b, "").unwrap();
        assert_eq!(next_picture(a.to_str().unwrap()).as_deref(), b.to_str());
        assert_eq!(next_picture(b.to_str().unwrap()).as_deref(), a.to_str());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
