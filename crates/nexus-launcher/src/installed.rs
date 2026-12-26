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

/// The id of the menu entry of the program that Apps installed for this user
/// and that runs as process `pid`, whatever its windows call themselves.
/// `proc` is `/proc`.
pub fn installed_by_apps(data_home: &Path, proc: &Path, pid: i32) -> Option<String> {
    if pid <= 0 {
        return None;
    }
    let apps = std::fs::canonicalize(data_home.join("nexus-apps")).ok()?;
    let own = |path: &Path| {
        let mut parts = path.strip_prefix(&apps).ok()?.components();
        let id = parts.next()?.as_os_str().to_str()?;
        // A file inside it, and no half-unpacked folder.
        (parts.next().is_some() && !id.starts_with('.')).then(|| id.to_owned())
    };
    let proc = proc.join(pid.to_string());
    let exe = std::fs::read_link(proc.join("exe")).ok()?;
    let id = own(&exe).or_else(|| {
        let exe_text = exe.to_string_lossy();
        // An AppImage runs from where it unpacks or mounts itself, and says
        // which file it is. The folder is asked for too: what it starts
        // inherits the word, and is another program.
        if exe_text.contains("/.mount_") || exe_text.contains("/appimage_extracted_") {
            let environ = std::fs::read(proc.join("environ")).ok()?;
            let file = environ
                .split(|b| *b == 0)
                .find_map(|v| v.strip_prefix(b"APPIMAGE="))?;
            return own(Path::new(std::str::from_utf8(file).ok()?));
        }
        // A script: the file it was started with.
        let interpreter = exe.file_name()?.to_str()?;
        if !["sh", "bash", "dash", "perl"].contains(&interpreter)
            && !interpreter.starts_with("python")
        {
            return None;
        }
        let line = std::fs::read(proc.join("cmdline")).ok()?;
        let script = line
            .split(|b| *b == 0)
            .skip(1)
            .find(|a| !a.starts_with(b"-"))?;
        own(Path::new(std::str::from_utf8(script).ok()?))
    })?;
    let entry = format!("nexus-app-{id}");
    data_home
        .join("applications")
        .join(format!("{entry}.desktop"))
        .is_file()
        .then_some(entry)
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
    fn a_window_of_an_installed_program_is_that_program() {
        use std::os::unix::fs::symlink;
        let dir = std::env::temp_dir().join(format!("nexus-by-apps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let data = dir.join("data");
        let files = data.join("nexus-apps/localsend/files");
        std::fs::create_dir_all(&files).unwrap();
        std::fs::create_dir_all(data.join("applications")).unwrap();
        std::fs::write(data.join("applications/nexus-app-localsend.desktop"), "x").unwrap();
        let files = std::fs::canonicalize(&files).unwrap();
        let proc = dir.join("proc");
        let process = |pid: i32, exe: &Path, cmdline: &str, environ: &str| {
            let at = proc.join(pid.to_string());
            std::fs::create_dir_all(&at).unwrap();
            symlink(exe, at.join("exe")).unwrap();
            std::fs::write(at.join("cmdline"), cmdline).unwrap();
            std::fs::write(at.join("environ"), environ).unwrap();
            installed_by_apps(&data, &proc, pid)
        };
        let ours = Some("nexus-app-localsend".to_owned());
        let program = files.join("localsend_app");
        let script = files.join("run.sh");
        assert_eq!(process(1, &program, "", ""), ours);
        assert_eq!(
            process(
                2,
                Path::new("/usr/bin/bash"),
                &format!("bash\0-e\0{}\0", script.display()),
                ""
            ),
            ours
        );
        let image = format!("A=1\0APPIMAGE={}\0", program.display());
        assert_eq!(process(3, Path::new("/tmp/.mount_abc/app"), "", &image), ours);
        // Started by it, but not it.
        assert_eq!(process(4, Path::new("/usr/bin/foot"), "", &image), None);
        // Opening a file in its folder is not being it.
        let opened = format!("nexus-edit\0{}\0", script.display());
        assert_eq!(process(5, Path::new("/usr/bin/nexus-edit"), &opened, ""), None);
        assert_eq!(installed_by_apps(&data, &proc, 0), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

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
