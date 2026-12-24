//! The index of songs: what was found, how it is grouped and searched.

use crate::tags::{self, Tags};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

pub const UNKNOWN: &str = "Unknown";
const MOST: usize = 200_000;
const DEEP: usize = 24;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub genre: String,
    pub no: u32,
    pub disc: u32,
    pub year: u32,
    pub ms: u32,
    pub mtime: i64,
    pub size: u64,
    /// When the file first appeared, in seconds since 1970.
    pub added: i64,
    #[serde(skip)]
    key: String,
}

fn stamp(meta: &std::fs::Metadata) -> (i64, u64) {
    let secs = |t: std::io::Result<std::time::SystemTime>| {
        t.ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs() as i64)
    };
    (secs(meta.modified()), meta.len())
}

impl Track {
    pub fn from(path: PathBuf, t: Tags, mtime: i64, size: u64) -> Self {
        let mut track = Self {
            path,
            title: t.title,
            artist: t.artist,
            album: t.album,
            album_artist: t.album_artist,
            genre: t.genre,
            no: t.track,
            disc: t.disc,
            year: t.year,
            ms: t.ms,
            mtime,
            size,
            added: mtime,
            key: String::new(),
        };
        track.index();
        track
    }

    pub fn index(&mut self) {
        self.key = format!("{}\n{}\n{}\n{}", self.title, self.artist, self.album, self.genre)
            .to_lowercase();
    }

    /// The track of one file, read again only if it changed since `old`.
    pub fn of(path: &Path, old: Option<&Track>) -> Option<Self> {
        // Names that are not text cannot be kept in the index or a playlist.
        path.to_str()?;
        let meta = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
        let (mtime, size) = stamp(&meta);
        if let Some(o) = old
            && o.mtime == mtime
            && o.size == size
        {
            let mut o = o.clone();
            o.index();
            return Some(o);
        }
        let mut t = Self::from(path.to_owned(), tags::read(path), mtime, size);
        if let Some(o) = old {
            t.added = o.added;
        }
        Some(t)
    }

    pub fn artist_name(&self) -> &str {
        if self.artist.is_empty() { UNKNOWN } else { &self.artist }
    }

    pub fn album_name(&self) -> &str {
        if self.album.is_empty() { UNKNOWN } else { &self.album }
    }

    pub fn album_key(&self) -> String {
        let by = if self.album_artist.is_empty() { &self.artist } else { &self.album_artist };
        // Songs without an album are kept by folder.
        if self.album.is_empty() {
            let dir = self.path.parent().map(Path::to_string_lossy).unwrap_or_default();
            format!("\u{1}{dir}")
        } else {
            format!("{}\u{1}{}", by.to_lowercase(), self.album.to_lowercase())
        }
    }
}

/// Folders and files below `dir`: audio files and playlists. Hidden names and
/// linked folders are left out.
pub fn walk(dir: &Path, depth: usize, dirs: &mut Vec<PathBuf>, files: &mut Vec<PathBuf>) {
    let Ok(list) = std::fs::read_dir(dir) else {
        return;
    };
    dirs.push(dir.to_owned());
    for e in list.flatten() {
        if files.len() >= MOST {
            return;
        }
        if e.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let path = e.path();
        match e.file_type() {
            Ok(t) if t.is_dir() => {
                if depth < DEEP {
                    walk(&path, depth + 1, dirs, files);
                }
            }
            Ok(_) if tags::is_audio(&path) || crate::playlist::is_playlist(&path) => {
                files.push(path);
            }
            _ => {}
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    /// What names the group in a view.
    pub key: String,
    pub name: String,
    pub sub: String,
    pub songs: Vec<u32>,
}

#[derive(Debug, Default)]
pub struct Library {
    /// Sorted by path.
    pub tracks: Vec<Track>,
    pub playlists: Vec<PathBuf>,
    pub albums: Vec<Group>,
    pub artists: Vec<Group>,
    pub genres: Vec<Group>,
    pub folders: Vec<Group>,
    /// Newest first.
    pub recent: Vec<u32>,
    by_path: HashMap<PathBuf, u32>,
    /// A first look through the folders is still going on.
    pub reading: bool,
}

fn songs_of(n: usize) -> String {
    if n == 1 { "1 song".into() } else { format!("{n} songs") }
}

fn groups(
    tracks: &[Track],
    order: &[u32],
    key: impl Fn(&Track) -> String,
    name: impl Fn(&Track) -> String,
    sub: impl Fn(&Track, usize) -> String,
) -> Vec<Group> {
    let mut map: BTreeMap<String, Vec<u32>> = BTreeMap::new();
    for &i in order {
        map.entry(key(&tracks[i as usize])).or_default().push(i);
    }
    let mut out: Vec<Group> = map
        .into_iter()
        .map(|(key, songs)| {
            let first = &tracks[songs[0] as usize];
            Group {
                name: name(first),
                sub: sub(first, songs.len()),
                key,
                songs,
            }
        })
        .collect();
    out.sort_by_cached_key(|g| (g.name == UNKNOWN, g.name.to_lowercase()));
    out
}

fn build_albums(tracks: &[Track], order: &[u32]) -> Vec<Group> {
    groups(
        tracks,
        order,
        Track::album_key,
        |t| t.album_name().to_owned(),
        |t, _| {
            let by = if t.album_artist.is_empty() {
                t.artist_name()
            } else {
                &t.album_artist
            };
            by.to_owned()
        },
    )
}

fn build_folders(tracks: &[Track], order: &[u32]) -> Vec<Group> {
    let folder = |t: &Track| t.path.parent().unwrap_or(Path::new("/")).to_owned();
    groups(
        tracks,
        order,
        |t| folder(t).to_string_lossy().into_owned(),
        |t| {
            folder(t)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "/".into())
        },
        |_, n| songs_of(n),
    )
}

impl Library {
    pub fn build(mut tracks: Vec<Track>, mut playlists: Vec<PathBuf>) -> Self {
        tracks.sort_by(|a, b| a.path.cmp(&b.path));
        tracks.dedup_by(|a, b| a.path == b.path);
        playlists.sort_by_cached_key(|p| crate::playlist::name(p).to_lowercase());
        playlists.dedup();
        // Album order: disc, number, then title.
        let mut order: Vec<u32> = (0..tracks.len() as u32).collect();
        order.sort_by_cached_key(|&i| {
            let t = &tracks[i as usize];
            (t.album.to_lowercase(), t.disc, t.no, t.title.to_lowercase())
        });
        let albums = build_albums(&tracks, &order);
        let artists = groups(
            &tracks,
            &order,
            |t| t.artist_name().to_lowercase(),
            |t| t.artist_name().to_owned(),
            |_, n| songs_of(n),
        );
        let genre = |t: &Track| if t.genre.is_empty() { UNKNOWN.to_owned() } else { t.genre.clone() };
        let genres = groups(&tracks, &order, |t| genre(t).to_lowercase(), genre, |_, n| songs_of(n));
        let folders = build_folders(&tracks, &order);
        let mut recent: Vec<u32> = order;
        recent.sort_by_key(|&i| std::cmp::Reverse(tracks[i as usize].added));
        recent.truncate(200);
        let by_path = tracks
            .iter()
            .enumerate()
            .map(|(i, t)| (t.path.clone(), i as u32))
            .collect();
        Self {
            tracks,
            playlists,
            albums,
            artists,
            genres,
            folders,
            recent,
            by_path,
            reading: false,
        }
    }

    pub fn find(&self, path: &Path) -> Option<u32> {
        self.by_path.get(path).copied()
    }

    pub fn get(&self, path: &Path) -> Option<&Track> {
        self.find(path).map(|i| &self.tracks[i as usize])
    }

    /// Songs in which every word of `words` is found in title, artist or album.
    pub fn search(&self, words: &str) -> Vec<u32> {
        let words: Vec<String> = words.to_lowercase().split_whitespace().map(str::to_owned).collect();
        if words.is_empty() {
            return Vec::new();
        }
        (0..self.tracks.len() as u32)
            .filter(|&i| words.iter().all(|w| self.tracks[i as usize].key.contains(w.as_str())))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{dir, wav};

    fn made(n: u32) -> Track {
        let t = Tags {
            title: format!("Song {n}"),
            artist: format!("Artist {}", n % 100),
            album: format!("Album {}", n % 500),
            ..Tags::default()
        };
        Track::from(PathBuf::from(format!("/m/{n:05}.mp3")), t, i64::from(n), 1)
    }

    #[test]
    fn twenty_thousand_songs() {
        let lib = Library::build((0..20_000).map(made).collect(), Vec::new());
        assert_eq!((lib.albums.len(), lib.artists.len()), (500, 100));
        let at = std::time::Instant::now();
        // 1999, 11999 and 19990 to 19999.
        assert_eq!(lib.search("SONG 1999 artist").len(), 12);
        assert!(at.elapsed().as_millis() < 100, "{:?}", at.elapsed());
        assert_eq!(lib.recent[0], 19_999);
        assert!(lib.search("  ").is_empty() && lib.search("zzz").is_empty());
    }

    #[test]
    fn walk_leaves_hidden_and_other_files() {
        let d = dir("walk");
        wav(&d.join("a/one.wav"), 100);
        wav(&d.join(".hidden/two.wav"), 100);
        std::fs::write(d.join("a/notes.txt"), "x").unwrap();
        std::fs::write(d.join("list.m3u8"), "a/one.wav\n").unwrap();
        std::os::unix::fs::symlink(&d, d.join("a/loop")).unwrap();
        let (mut dirs, mut files) = (Vec::new(), Vec::new());
        walk(&d, 0, &mut dirs, &mut files);
        files.sort();
        assert_eq!(files, [d.join("a/one.wav"), d.join("list.m3u8")]);
        let first = Track::of(&d.join("a/one.wav"), None).unwrap();
        let again = Track::of(&d.join("a/one.wav"), Some(&first)).unwrap();
        assert_eq!(first, again);
        let _ = std::fs::remove_dir_all(d);
    }
}
