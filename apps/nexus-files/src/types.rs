//! What a file is, by its name: the words for it, its icon and MIME type.

use std::path::{Path, PathBuf};
use shell_core::icons::IconId;
use std::collections::HashMap;
use std::sync::OnceLock;

/// The words shown in the Type column, and the picture.
/// The folders of the XDG user directories, whatever they are called, and the
/// home folder, each with its own drawing.
pub fn special(home: &Path) -> Vec<(PathBuf, IconId)> {
    use IconId::{
        FolderDesktop, FolderDocuments, FolderDownloads, FolderHome, FolderMusic, FolderPictures,
        FolderPublic, FolderTemplates, FolderVideos,
    };
    let mut out = vec![(home.to_owned(), FolderHome)];
    for (key, usual, icon) in [
        ("DESKTOP", "Desktop", FolderDesktop),
        ("DOCUMENTS", "Documents", FolderDocuments),
        ("DOWNLOAD", "Downloads", FolderDownloads),
        ("MUSIC", "Music", FolderMusic),
        ("PICTURES", "Pictures", FolderPictures),
        ("VIDEOS", "Videos", FolderVideos),
        ("PUBLICSHARE", "Public", FolderPublic),
        ("TEMPLATES", "Templates", FolderTemplates),
    ] {
        out.push((crate::store::user_dir(home, key, usual), icon));
    }
    out
}

/// The drawing of the folder at `path`.
pub fn folder(path: &Path) -> IconId {
    static SPECIAL: OnceLock<Vec<(PathBuf, IconId)>> = OnceLock::new();
    SPECIAL
        .get_or_init(|| special(&nexus_fs::Env::from_system().home))
        .iter()
        .find(|(p, _)| p == path)
        .map_or(IconId::Folder, |f| f.1)
}

/// The words and the picture of a thing in a folder, by its name. What the
/// first bytes say comes later, with the previews (`thumbs.rs`).
pub fn of(e: &nexus_fs::Entry) -> (String, IconId) {
    if e.is_dir() {
        return ("Folder".into(), IconId::Folder);
    }
    let t = shell_core::filetype::of_file(&e.name.to_string_lossy(), e.size, &[]);
    (t.words, t.icon)
}

/// shared-mime-info's list of endings.
fn globs() -> &'static HashMap<String, String> {
    static GLOBS: OnceLock<HashMap<String, String>> = OnceLock::new();
    GLOBS.get_or_init(|| {
        let text = std::fs::read_to_string("/usr/share/mime/globs2").unwrap_or_default();
        let mut map = HashMap::new();
        // Heaviest first in the file: the first one stays.
        for line in text.lines().filter(|l| !l.starts_with('#')) {
            let mut f = line.split(':').skip(1);
            if let (Some(mime), Some(glob)) = (f.next(), f.next())
                && let Some(end) = glob.strip_prefix("*.")
            {
                map.entry(end.to_lowercase())
                    .or_insert_with(|| mime.to_owned());
            }
        }
        map
    })
}

/// The MIME type of a name; `None` when the ending says nothing.
pub fn mime(ending: &str, is_dir: bool) -> Option<String> {
    if is_dir {
        return Some("inode/directory".into());
    }
    if let Some(m) = globs().get(ending) {
        return Some(m.clone());
    }
    // The last part of a longer ending, then a few for bare systems.
    let last = ending.rsplit('.').next().unwrap_or(ending);
    globs().get(last).cloned().or_else(|| {
        let m = match ending {
            "tar.gz" | "tgz" => "application/x-compressed-tar",
            "tar.xz" | "txz" => "application/x-xz-compressed-tar",
            _ => match last {
                "txt" | "md" | "log" => "text/plain",
                "pdf" => "application/pdf",
                "png" => "image/png",
                "jpg" | "jpeg" => "image/jpeg",
                "zip" => "application/zip",
                "deb" => "application/vnd.debian.binary-package",
                "appimage" => "application/vnd.appimage",
                "rpm" => "application/x-rpm",
                "desktop" => "application/x-desktop",
                "sh" => "application/x-shellscript",
                _ => return None,
            },
        };
        Some(m.into())
    })
}

/// `1234567` as `1.2 MB`.
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut v = bytes as f64;
    let mut unit = "B";
    for u in UNITS {
        v /= 1000.0;
        unit = u;
        if v < 999.5 {
            break;
        }
    }
    if v < 9.95 {
        format!("{v:.1} {unit}")
    } else {
        format!("{v:.0} {unit}")
    }
}

/// Seconds since 1970 as local time: `24-12-2026 18:30`.
pub fn date(secs: i64) -> String {
    chrono::DateTime::from_timestamp(secs, 0)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%d-%m-%Y %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_and_sizes() {
        let all = special(Path::new("/h"));
        assert!(all.contains(&(PathBuf::from("/h"), IconId::FolderHome)));
        assert_eq!(all.len(), 9);
        assert_eq!(size(999), "999 B");
        assert_eq!(size(1500), "1.5 KB");
        assert_eq!(size(25_000_000), "25 MB");
        assert_eq!(
            mime("desktop", false).as_deref(),
            Some("application/x-desktop")
        );
    }

    /// Every picture of a kind of file, at three sizes on both grounds, into
    /// the file `NEXUS_OVERVIEW` names. Each must also be a good drawing.
    #[test]
    fn every_kind_has_a_drawing_that_renders() {
        use resvg::{tiny_skia, usvg};
        const COLUMNS: usize = 6;
        const CELL: (usize, usize) = (200, 122);
        let kinds = IconId::FILE_TYPES;
        let rows = kinds.len().div_ceil(COLUMNS);
        let (w, half) = (COLUMNS * CELL.0, rows * CELL.1);
        let mut map = tiny_skia::Pixmap::new(w as u32, 2 * half as u32).unwrap();
        let mut options = usvg::Options::default();
        options.fontdb_mut().load_system_fonts();
        for (dark, top, ground, ink) in [
            (false, 0, "#f3f4f6", "#111827"),
            (true, half, "#1f2328", "#e5e7eb"),
        ] {
            let mut labels = format!(
                "<svg xmlns='http://www.w3.org/2000/svg' width='{w}' height='{half}'>\
                 <rect width='{w}' height='{half}' fill='{ground}'/>"
            );
            for (n, id) in kinds.iter().enumerate() {
                let (x, y) = (n % COLUMNS * CELL.0, n / COLUMNS * CELL.1);
                labels.push_str(&format!(
                    "<text x='{}' y='{}' font-family='Noto Sans' font-size='13' fill='{ink}'>{}</text>",
                    x + 10,
                    y + 116,
                    id.name()
                ));
            }
            labels.push_str("</svg>");
            let labels = usvg::Tree::from_data(labels.as_bytes(), &options).unwrap();
            let at = tiny_skia::Transform::from_translate(0.0, top as f32);
            resvg::render(&labels, at, &mut map.as_mut());
            for (n, id) in kinds.iter().enumerate() {
                let tree = usvg::Tree::from_data(id.svg_for(dark), &options)
                    .unwrap_or_else(|e| panic!("{}: {e}", id.name()));
                assert_eq!(tree.size().width(), 32.0, "{}", id.name());
                assert!(id.svg_bytes().len() < 1500, "{}", id.name());
                let (x, y) = (n % COLUMNS * CELL.0, top + n / COLUMNS * CELL.1);
                for (size, dx, dy) in [(96, 8, 4), (32, 114, 36), (16, 160, 44)] {
                    let scale = size as f32 / 32.0;
                    let at = tiny_skia::Transform::from_row(
                        scale,
                        0.0,
                        0.0,
                        scale,
                        (x + dx) as f32,
                        (y + dy) as f32,
                    );
                    resvg::render(&tree, at, &mut map.as_mut());
                }
            }
        }
        if let Some(out) = std::env::var_os("NEXUS_OVERVIEW") {
            map.save_png(out).unwrap();
        }
    }
}
