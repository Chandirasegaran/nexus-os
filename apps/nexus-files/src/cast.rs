//! "Cast…" on a film, song or photo: `nexus-castd` has the desktop ask where.

use std::path::{Path, PathBuf};

const NAME: &str = "org.nexusos.Cast1";

/// Whether casting is installed and `path` is of a kind a television plays.
pub fn can(path: &Path) -> bool {
    let ending = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    Path::new("/usr/libexec/nexus-castd").exists()
        && matches!(
            ending.as_str(),
            "mp4"
                | "m4v"
                | "webm"
                | "mkv"
                | "mov"
                | "avi"
                | "mp3"
                | "m4a"
                | "aac"
                | "ogg"
                | "oga"
                | "opus"
                | "flac"
                | "wav"
                | "jpg"
                | "jpeg"
                | "png"
                | "gif"
                | "webp"
        )
}

pub fn offer(path: PathBuf) {
    std::thread::spawn(move || {
        let result = zbus::blocking::Connection::session().and_then(|conn| {
            conn.call_method(
                Some(NAME),
                "/org/nexusos/Cast1",
                Some(NAME),
                "Offer",
                &(path.to_string_lossy().as_ref(),),
            )?;
            Ok(())
        });
        if let Err(e) = result {
            eprintln!("cast: {e}");
        }
    });
}
