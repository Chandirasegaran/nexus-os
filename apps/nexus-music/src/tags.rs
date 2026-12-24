//! Tags, read in Rust with limits: the files are not trusted.

use lofty::config::{GlobalOptions, ParseOptions, apply_global_options};
use lofty::file::{AudioFile, TaggedFile, TaggedFileExt};
use lofty::probe::Probe;
use lofty::tag::{Accessor, ItemKey};
use std::path::Path;

/// Longest tag text kept.
const TEXT: usize = 300;
/// The most one tag item may take in memory.
const ITEM: usize = 16 << 20;
const KINDS: [&str; 8] = ["mp3", "flac", "ogg", "oga", "opus", "m4a", "aac", "wav"];

pub fn is_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| KINDS.iter().any(|k| e.eq_ignore_ascii_case(k)))
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tags {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub genre: String,
    pub track: u32,
    pub disc: u32,
    pub year: u32,
    pub ms: u32,
}

fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .take(TEXT)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn open(path: &Path, covers: bool) -> Option<TaggedFile> {
    if !path.is_file() {
        return None;
    }
    std::panic::catch_unwind(|| {
        apply_global_options(GlobalOptions::new().allocation_limit(ITEM));
        Probe::open(path)
            .ok()?
            .options(ParseOptions::new().read_cover_art(covers))
            .guess_file_type()
            .ok()?
            .read()
            .ok()
    })
    .ok()
    .flatten()
}

/// What the file says about itself; the name of the file stands in for a
/// missing title, so a file with broken tags still shows.
pub fn read(path: &Path) -> Tags {
    let mut t = Tags::default();
    if let Some(file) = open(path, false) {
        t.ms = u32::try_from(file.properties().duration().as_millis()).unwrap_or(0);
        if let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) {
            t.title = tag.title().map(|s| clean(&s)).unwrap_or_default();
            t.artist = tag.artist().map(|s| clean(&s)).unwrap_or_default();
            t.album = tag.album().map(|s| clean(&s)).unwrap_or_default();
            t.genre = tag.genre().map(|s| clean(&s)).unwrap_or_default();
            t.album_artist = tag
                .get_string(&ItemKey::AlbumArtist)
                .map(clean)
                .unwrap_or_default();
            t.track = tag.track().unwrap_or(0);
            t.disc = tag.disk().unwrap_or(0);
            t.year = tag.year().unwrap_or(0);
        }
    }
    if t.title.is_empty() {
        t.title = path
            .file_stem()
            .map(|s| clean(&s.to_string_lossy()))
            .unwrap_or_default();
    }
    t
}

/// The bytes of the front cover, or else of the first picture.
pub fn picture(path: &Path) -> Option<Vec<u8>> {
    let file = open(path, true)?;
    let all = || file.tags().iter().flat_map(|t| t.pictures());
    all()
        .find(|p| p.pic_type() == lofty::picture::PictureType::CoverFront)
        .or_else(|| all().next())
        .map(|p| p.data().to_vec())
}

/// Song words kept in the tags.
pub fn words(path: &Path) -> Option<String> {
    let file = open(path, false)?;
    file.tags()
        .iter()
        .find_map(|t| t.get_string(&ItemKey::Lyrics))
        .map(|s| s.chars().take(100_000).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{dir, wav};

    #[test]
    fn reads_length_and_survives_rubbish() {
        let d = dir("tags");
        wav(&d.join("One Song.wav"), 1500);
        let t = read(&d.join("One Song.wav"));
        assert_eq!((t.title.as_str(), t.ms), ("One Song", 1500));
        for (name, bytes) in [
            ("bad.mp3", &b"ID3\x04\0\0\x7f\x7f\x7f\x7f rubbish"[..]),
            ("bad.flac", b"fLaC\xff\xff\xff\xff"),
            ("empty.ogg", b""),
        ] {
            std::fs::write(d.join(name), bytes).unwrap();
            assert!(!read(&d.join(name)).title.is_empty(), "{name}");
            assert_eq!(picture(&d.join(name)), None);
        }
        assert!(is_audio(Path::new("a.FLAC")) && !is_audio(Path::new("a.txt")));
        let _ = std::fs::remove_dir_all(d);
    }
}
