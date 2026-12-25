//! The saved computers, in `~/.config/nexus/remote.json`, and their last
//! pictures under `~/.cache/nexus/remote`. No password is ever in either.

use crate::engine::{Screen, Trust};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read as _, Write as _},
    os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _},
    path::{Path, PathBuf},
};

pub const PORT: u16 = 3389;
pub const THUMB: (u16, u16) = (192, 108);

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Computer {
    pub id: u64,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub domain: String,
    pub sound: bool,
    pub clipboard: bool,
    /// Always ask for the password (a `.rdp` file can say so).
    pub ask: bool,
    pub trust: Option<Trust>,
}

impl Computer {
    pub fn new(id: u64) -> Self {
        Self {
            id,
            port: PORT,
            sound: true,
            clipboard: true,
            ..Self::default()
        }
    }

    pub fn title(&self) -> &str {
        if self.name.is_empty() {
            &self.host
        } else {
            &self.name
        }
    }

    pub fn address(&self) -> String {
        match (self.host.contains(':'), self.port) {
            (_, PORT) => self.host.clone(),
            (false, p) => format!("{}:{p}", self.host),
            (true, p) => format!("[{}]:{p}", self.host),
        }
    }

    pub fn matches(&self, typed: &str) -> bool {
        let typed = typed.trim().to_lowercase();
        [&self.name, &self.host, &self.user]
            .iter()
            .any(|s| s.to_lowercase().contains(&typed))
    }
}

/// `host`, `host:port`, `[v6]` or `[v6]:port`. `None` when it cannot be one.
pub fn address(typed: &str) -> Option<(String, u16)> {
    let typed = typed.trim();
    let (host, port) = if let Some(rest) = typed.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        match after.strip_prefix(':') {
            Some(p) => (host, Some(p)),
            None if after.is_empty() => (host, None),
            None => return None,
        }
    } else {
        match typed.split_once(':') {
            // More than one colon and no brackets is a bare IPv6 address.
            Some((_, rest)) if rest.contains(':') => (typed, None),
            Some((host, port)) => (host, Some(port)),
            None => (typed, None),
        }
    };
    let port = match port {
        Some(p) => p.parse().ok().filter(|&p| p != 0)?,
        None => PORT,
    };
    let fine = !host.is_empty()
        && host.len() <= 255
        && host
            .chars()
            .all(|c| c.is_alphanumeric() || "-._:%".contains(c));
    fine.then(|| (host.to_owned(), port))
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Book {
    pub computers: Vec<Computer>,
}

impl Book {
    fn path() -> Option<PathBuf> {
        Some(nexus_config::config_dir()?.join("remote.json"))
    }

    pub fn load() -> Result<Self, String> {
        let Some(path) = Self::path() else {
            return Ok(Self::default());
        };
        Self::load_from(&path)
    }

    /// A missing file is an empty list; a damaged one is said, not replaced.
    pub fn load_from(path: &Path) -> Result<Self, String> {
        match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|_| format!("The list in {} is damaged.", path.display())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::path().ok_or("No home folder.")?;
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        write(&path, &bytes).map_err(|e| e.to_string())
    }

    pub fn next_id(&self) -> u64 {
        self.computers.iter().map(|c| c.id).max().unwrap_or(0) + 1
    }

    pub fn get(&self, id: u64) -> Option<&Computer> {
        self.computers.iter().find(|c| c.id == id)
    }

    /// Replace the computer of this id, or add it; the newest used is first.
    pub fn put(&mut self, computer: Computer) {
        match self.computers.iter_mut().find(|c| c.id == computer.id) {
            Some(c) => *c = computer,
            None => self.computers.push(computer),
        }
    }

    pub fn first(&mut self, id: u64) {
        if let Some(at) = self.computers.iter().position(|c| c.id == id) {
            let c = self.computers.remove(at);
            self.computers.insert(0, c);
        }
    }

    pub fn remove(&mut self, id: u64) {
        self.computers.retain(|c| c.id != id);
        if let Some(path) = picture_path(id) {
            // None was taken, or it is already gone.
            let _ = fs::remove_file(path);
        }
    }
}

/// For the owner alone, and never half written.
fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let folder = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)?;
    let part = path.with_extension(format!("part{}", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&part)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(&part, path)
}

fn picture_path(id: u64) -> Option<PathBuf> {
    Some(nexus_config::cache_dir()?.join(format!("remote/{id}.rgba")))
}

/// The screen, made small.
pub fn shrink(screen: &Screen) -> Option<Vec<u8>> {
    let (w, h) = (usize::from(screen.width), usize::from(screen.height));
    if w == 0 || h == 0 || screen.rgba.len() < w * h * 4 {
        return None;
    }
    let (tw, th) = (usize::from(THUMB.0), usize::from(THUMB.1));
    let mut out = Vec::with_capacity(tw * th * 4);
    for y in 0..th {
        for x in 0..tw {
            let at = ((y * h / th) * w + x * w / tw) * 4;
            out.extend_from_slice(&screen.rgba[at..at + 3]);
            out.push(255);
        }
    }
    Some(out)
}

pub fn save_picture(id: u64, rgba: &[u8]) {
    if let Some(path) = picture_path(id) {
        // Only a convenience; a full disk must not end anything.
        let _ = write(&path, rgba);
    }
}

pub fn load_picture(id: u64) -> Option<Vec<u8>> {
    let size = usize::from(THUMB.0) * usize::from(THUMB.1) * 4;
    let mut file = fs::File::open(picture_path(id)?).ok()?;
    let mut out = vec![0; size];
    file.read_exact(&mut out).ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        let ok = |s: &str, h: &str, p| assert_eq!(address(s), Some((h.to_owned(), p)), "{s}");
        ok("office", "office", 3389);
        ok(" 10.0.0.2:3390 ", "10.0.0.2", 3390);
        ok("fe80::1%eth0", "fe80::1%eth0", 3389);
        ok("[::1]:3391", "::1", 3391);
        for bad in ["", "a b", "a:0", "a:99999", "[::1]x", "a/b", "a;b", "a\nb"] {
            assert_eq!(address(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn book_and_picture() {
        let folder = std::env::temp_dir().join(format!("nx-remote-{}", std::process::id()));
        let path = folder.join("remote.json");
        assert!(Book::load_from(&path).unwrap().computers.is_empty());
        let mut book = Book::default();
        let mut c = Computer::new(book.next_id());
        c.host = "a".into();
        c.port = 4000;
        book.put(c.clone());
        book.put(Computer::new(book.next_id()));
        book.first(2);
        assert_eq!(book.computers[0].id, 2);
        assert_eq!(c.address(), "a:4000");
        write(&path, &serde_json::to_vec(&book).unwrap()).unwrap();
        assert_eq!(Book::load_from(&path).unwrap().get(1), Some(&c));
        write(&path, b"{ nonsense").unwrap();
        assert!(Book::load_from(&path).is_err());
        fs::remove_dir_all(folder).unwrap();

        let screen = |w: u16, h: u16| {
            let mut s = Screen::default();
            s.take(
                &vec![7; usize::from(w) * usize::from(h) * 4],
                w,
                h,
                crate::engine::Area {
                    x: 0,
                    y: 0,
                    width: w,
                    height: h,
                },
            );
            s
        };
        let small = shrink(&screen(300, 200)).unwrap();
        assert_eq!(small.len(), 192 * 108 * 4);
        assert_eq!(&small[..4], &[7, 7, 7, 255]);
        assert!(shrink(&Screen::default()).is_none());
    }
}
