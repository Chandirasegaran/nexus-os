//! Finding the desktop file and the icon of an installed program.

use crate::{parse_desktop_entry, DesktopEntry};
use std::path::{Path, PathBuf};

/// The base directories of XDG data: the user's first.
pub fn data_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")));
    let system = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    home.into_iter()
        .chain(
            system
                .split(':')
                .filter(|d| !d.is_empty())
                .map(PathBuf::from),
        )
        .collect()
}

/// The desktop entry of the windows with this `app_id`, and its file id.
pub fn app_of(dirs: &[PathBuf], app_id: &str) -> Option<(String, DesktopEntry)> {
    if app_id.is_empty() || app_id.contains('/') {
        return None;
    }
    let read = |path: &Path| parse_desktop_entry(&std::fs::read_to_string(path).ok()?);
    let direct = dirs.iter().find_map(|d| {
        let path = d.join("applications").join(format!("{app_id}.desktop"));
        Some((app_id.to_owned(), read(&path)?))
    });
    if direct.is_some() {
        return direct;
    }
    let low = app_id.to_lowercase();
    dirs.iter()
        .filter_map(|d| std::fs::read_dir(d.join("applications")).ok())
        .flat_map(|d| d.flatten())
        .find_map(|file| {
            let path = file.path();
            let id = path.file_stem()?.to_str()?.to_owned();
            let entry = read(&path)?;
            let last = id.to_lowercase();
            (entry.wm_class == app_id || last.rsplit('.').next() == Some(&low))
                .then_some((id, entry))
        })
}

/// Look the icon `name` up in the themes under `dirs`.
pub fn find_icon(dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
    if name.is_empty() {
        return None;
    }
    let direct = Path::new(name);
    if direct.is_absolute() {
        return direct.is_file().then(|| direct.to_owned());
    }
    if name.contains('/') || name.starts_with('.') {
        return None;
    }
    const PLACES: [&str; 7] = [
        "scalable/apps",
        "48x48/apps",
        "64x64/apps",
        "96x96/apps",
        "128x128/apps",
        "256x256/apps",
        "32x32/apps",
    ];
    for theme in ["hicolor", "Adwaita"] {
        for dir in dirs {
            for place in PLACES {
                for ext in ["svg", "png"] {
                    let path = dir
                        .join("icons")
                        .join(theme)
                        .join(place)
                        .join(format!("{name}.{ext}"));
                    if path.is_file() {
                        return Some(path);
                    }
                }
            }
        }
    }
    dirs.iter()
        .flat_map(|d| ["svg", "png"].map(|e| d.join("pixmaps").join(format!("{name}.{e}"))))
        .find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_and_entries_are_found_and_paths_stay_inside() {
        let dir = std::env::temp_dir().join(format!("nexus-installed-{}", std::process::id()));
        let at = dir.join("icons/hicolor/48x48/apps");
        std::fs::create_dir_all(&at).unwrap();
        std::fs::create_dir_all(dir.join("applications")).unwrap();
        std::fs::write(at.join("thing.png"), b"x").unwrap();
        std::fs::write(
            dir.join("applications/org.example.Thing.desktop"),
            "[Desktop Entry]\nType=Application\nName=Thing\nExec=thing\nIcon=thing\n",
        )
        .unwrap();
        let dirs = vec![dir.clone()];
        assert_eq!(find_icon(&dirs, "thing"), Some(at.join("thing.png")));
        assert_eq!(find_icon(&dirs, "../thing"), None);
        assert_eq!(find_icon(&dirs, "other"), None);
        assert_eq!(app_of(&dirs, "thing").unwrap().1.name, "Thing");
        assert!(app_of(&dirs, "nothing").is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
