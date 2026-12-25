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

pub fn of(ending: &str, is_dir: bool) -> (String, IconId) {
    use IconId::{Archive, Code, Doc, Folder, Image, Media};
    if is_dir {
        return ("Folder".into(), Folder);
    }
    let (words, icon) = match ending {
        "" => ("File", Doc),
        "pdf" => ("PDF document", Doc),
        "doc" | "docx" | "odt" | "rtf" => ("Document", Doc),
        "xls" | "xlsx" | "ods" | "csv" => ("Spreadsheet", Doc),
        "ppt" | "pptx" | "odp" => ("Presentation", Doc),
        "txt" | "md" | "log" => ("Text", Doc),
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "heic" => {
            ("Picture", Image)
        }
        "svg" => ("Drawing", Image),
        "mp3" | "ogg" | "oga" | "flac" | "wav" | "m4a" | "opus" | "aac" => ("Sound", Media),
        "mp4" | "mkv" | "webm" | "avi" | "mov" | "m4v" => ("Video", Media),
        "zip" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "7z" | "tar" | "rar" | "jar" | "tar.gz"
        | "tar.xz" | "tar.zst" | "tar.bz2" => ("Archive", Archive),
        "deb" => ("Software package", Archive),
        "iso" | "img" => ("Disc image", Archive),
        "exe" | "msi" => ("Windows program", Code),
        "appimage" => ("AppImage program", Code),
        "desktop" => ("Shortcut", Code),
        "sh" | "py" | "pl" | "rb" => ("Script", Code),
        "rs" | "c" | "h" | "cpp" | "hpp" | "java" | "js" | "ts" | "go" | "html" | "css"
        | "json" | "toml" | "yaml" | "yml" | "xml" | "ini" | "conf" => ("Source", Code),
        _ => return (format!("{} file", ending.to_uppercase()), Doc),
    };
    (words.into(), icon)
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
        assert_eq!(of("pdf", false).0, "PDF document");
        assert_eq!(of("xyz", false).0, "XYZ file");
        assert_eq!(of("v2", true).0, "Folder");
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
}
