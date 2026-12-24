//! `.m3u8` playlists.

use std::io::Read;
use std::path::{Component, Path, PathBuf};

const LARGEST: u64 = 4 << 20;

pub fn is_playlist(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("m3u8") || e.eq_ignore_ascii_case("m3u"))
}

pub fn name(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// `a/b/../c` as `a/c`, so that a song is named as the library names it.
fn plain(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// The files a playlist names, those on this computer only.
pub fn parse(text: &str, base: &Path) -> Vec<PathBuf> {
    text.trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            if let Some(rest) = l.strip_prefix("file://") {
                let bytes = percent_encoding::percent_decode_str(rest).collect::<Vec<u8>>();
                return String::from_utf8(bytes).ok().map(PathBuf::from);
            }
            // Nothing from the network.
            if l.contains("://") {
                return None;
            }
            Some(plain(&base.join(l)))
        })
        .take(100_000)
        .collect()
}

pub fn read(path: &Path) -> Vec<PathBuf> {
    let mut text = Vec::new();
    let Some(Ok(file)) = path.is_file().then(|| std::fs::File::open(path)) else {
        return Vec::new();
    };
    if file.take(LARGEST).read_to_end(&mut text).is_err() {
        return Vec::new();
    }
    let base = path.parent().unwrap_or(Path::new("/"));
    parse(&String::from_utf8_lossy(&text), base)
}

/// Songs below the playlist's folder are written relative to it.
pub fn write(path: &Path, songs: &[PathBuf]) -> std::io::Result<()> {
    let base = path.parent().unwrap_or(Path::new("/"));
    let mut text = String::from("#EXTM3U\n");
    for s in songs {
        let s = s.strip_prefix(base).unwrap_or(s).to_string_lossy();
        if !s.contains('\n') {
            text.push_str(&s);
            text.push('\n');
        }
    }
    nexus_config::write_atomic(path, text.as_bytes())
}

/// A free file name in `dir` for a playlist called `wanted`.
pub fn free(dir: &Path, wanted: &str) -> PathBuf {
    let clean: String = wanted
        .chars()
        .filter(|c| !c.is_control() && *c != '/')
        .take(80)
        .collect();
    let clean = clean.trim().trim_start_matches('.');
    let clean = if clean.is_empty() { "Playlist" } else { clean };
    (1..)
        .map(|n| match n {
            1 => dir.join(format!("{clean}.m3u8")),
            n => dir.join(format!("{clean} {n}.m3u8")),
        })
        .find(|p| !p.exists())
        .unwrap_or_else(|| dir.join("Playlist.m3u8"))
}

/// Rename a playlist file inside its own folder.
pub fn rename(path: &Path, wanted: &str) -> Result<PathBuf, crate::error::MusicError> {
    let dir = path.parent().unwrap_or(Path::new("/"));
    let target = free(dir, wanted);
    std::fs::rename(path, &target)
        .map_err(|e| crate::error::MusicError::PlaylistRename(e.to_string()))?;
    Ok(target)
}

/// Delete a playlist file from disk (keeping the music files).
pub fn delete(path: &Path) -> Result<(), crate::error::MusicError> {
    std::fs::remove_file(path)
        .map_err(|e| crate::error::MusicError::PlaylistDelete(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::dir;

    #[test]
    fn written_and_read_again() {
        let d = dir("lists");
        let songs = [d.join("a/1.ogg"), PathBuf::from("/elsewhere/2.ogg")];
        let p = free(&d, "../My/list");
        assert_eq!(p, d.join("Mylist.m3u8"));
        write(&p, &songs).unwrap();
        assert_eq!(read(&p), songs);
        assert_eq!(free(&d, "Mylist"), d.join("Mylist 2.m3u8"));
        assert_eq!(parse("../b/./c.ogg", &d.join("a")), [d.join("b/c.ogg")]);
        let renamed = rename(&p, "Morning").unwrap();
        assert_eq!(renamed, d.join("Morning.m3u8"));
        assert!(!p.exists() && renamed.exists());
        delete(&renamed).unwrap();
        assert!(!renamed.exists());
        assert_eq!(
            parse("#x\nhttp://a/b.mp3\nfile:///a%20b.mp3\n", &d),
            [PathBuf::from("/a b.mp3")]
        );
        let _ = std::fs::remove_dir_all(d);
    }
}
