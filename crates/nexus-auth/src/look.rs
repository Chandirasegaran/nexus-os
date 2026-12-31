//! The colours, wallpaper and picture a sign-in screen shows. The login screen
//! runs as `_greetd` and may not read home folders, so each user's session
//! leaves a copy of its choice in [`SHARED`] (sticky, one file per user id).

use serde::{Deserialize, Serialize};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

pub const SHARED: &str = "/var/lib/nexus/greeter";
/// Largest picture copied or read.
const PICTURE_LIMIT: u64 = 24 << 20;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub dark: bool,
    pub accent: String,
    /// A built-in wallpaper's name, or a picture file.
    pub wallpaper: String,
    pub h24: bool,
    /// A copy of the user's picture was left too.
    #[serde(default)]
    pub face: bool,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            dark: true,
            accent: nexus_config::Appearance::default().accent,
            wallpaper: "confluence".into(),
            h24: true,
            face: false,
        }
    }
}

impl Look {
    /// The signed-in user's own settings.
    pub fn own() -> Self {
        let loaded = nexus_config::load();
        let s = loaded.settings;
        // Dark unless the user has chosen otherwise.
        let chosen = loaded.table.contains_key("appearance");
        Self {
            dark: !chosen || s.appearance.dark,
            accent: s.appearance.accent,
            wallpaper: s.wallpaper.picture,
            h24: s.clock.h24,
            face: false,
        }
    }

    pub fn appearance(&self) -> nexus_config::Appearance {
        nexus_config::Appearance {
            dark: self.dark,
            accent: self.accent.clone(),
            ..Default::default()
        }
    }

    /// Leave the copy for the login screen. `dir` is [`SHARED`].
    pub fn publish(&self, dir: &Path, uid: u32) -> io::Result<()> {
        let mut copy = self.clone();
        copy.face = std::env::var_os("HOME").is_some_and(|home| {
            read_small(&Path::new(&home).join(".face"), None, PICTURE_LIMIT)
                .and_then(|bytes| replace(&Self::face_of(dir, uid), &bytes))
                .is_ok()
        });
        if Path::new(&self.wallpaper).is_absolute() {
            let target = dir.join(format!("{uid}.picture"));
            let bytes = read_small(Path::new(&self.wallpaper), None, PICTURE_LIMIT)?;
            replace(&target, &bytes)?;
            copy.wallpaper = target.to_string_lossy().into_owned();
        }
        let text = toml::to_string(&copy).map_err(io::Error::other)?;
        replace(&dir.join(format!("{uid}.toml")), text.as_bytes())
    }

    pub fn face_of(dir: &Path, uid: u32) -> PathBuf {
        dir.join(format!("{uid}.face"))
    }

    /// The copy `uid` left, if it is one that user made. Anything else in the
    /// folder is ignored.
    pub fn published(dir: &Path, uid: u32) -> Option<Self> {
        let bytes = read_small(&dir.join(format!("{uid}.toml")), Some(uid), 4096).ok()?;
        let mut look: Self = toml::from_str(std::str::from_utf8(&bytes).ok()?).ok()?;
        look.face = look.face && check(&Self::face_of(dir, uid), uid).is_ok();
        // A path may only name this user's own copy.
        let own = dir.join(format!("{uid}.picture"));
        if Path::new(&look.wallpaper).is_absolute()
            && (Path::new(&look.wallpaper) != own || check(&own, uid).is_err())
        {
            look.wallpaper = Self::default().wallpaper;
        }
        Some(look)
    }
}

/// Who signed in last, if the login screen (`me`) wrote it itself. Anybody may
/// make files in [`SHARED`]: a link or a pipe there must not be read, or the
/// login screen would wait for ever.
pub fn last_user(dir: &Path, me: u32) -> Option<String> {
    let bytes = read_small(&dir.join("last"), Some(me), 256).ok()?;
    String::from_utf8(bytes).ok()
}

/// Remember who signed in, for [`last_user`].
pub fn keep_last_user(dir: &Path, name: &str) -> io::Result<()> {
    replace(&dir.join("last"), name.as_bytes())
}

/// Open without following a link or waiting on a pipe.
fn open(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
}

fn check(path: &Path, uid: u32) -> io::Result<()> {
    let data = open(path)?.metadata()?;
    if data.is_file() && data.uid() == uid && data.len() <= PICTURE_LIMIT {
        Ok(())
    } else {
        Err(io::ErrorKind::InvalidData.into())
    }
}

fn read_small(path: &Path, owner: Option<u32>, limit: u64) -> io::Result<Vec<u8>> {
    // The user's own picture may be a link; a file in the shared folder not.
    let file = match owner {
        Some(_) => open(path)?,
        None => File::open(path)?,
    };
    let data = file.metadata()?;
    if !data.is_file() || data.len() > limit || owner.is_some_and(|u| data.uid() != u) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = Vec::new();
    file.take(limit).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Write beside, then rename over: never through a link someone else made.
fn replace(target: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut beside: PathBuf = target.to_owned();
    beside.as_mut_os_string().push(format!(".{}.new", std::process::id()));
    let _ = std::fs::remove_file(&beside);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(&beside)?;
    file.write_all(bytes)?;
    // The umask may have taken read access from others.
    std::fs::set_permissions(
        &beside,
        std::os::unix::fs::PermissionsExt::from_mode(0o644),
    )?;
    std::fs::rename(&beside, target)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nexus-look-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_published_look_comes_back_and_foreign_files_do_not() {
        let dir = folder("own");
        // SAFETY: getuid cannot fail.
        let uid = unsafe { libc::getuid() };
        let picture = dir.join("source");
        std::fs::write(&picture, b"not really a picture").unwrap();
        let look = Look {
            wallpaper: picture.to_string_lossy().into(),
            accent: "#FF0000".into(),
            ..Look::default()
        };
        look.publish(&dir, uid).unwrap();
        let back = Look::published(&dir, uid).unwrap();
        assert_eq!(back.accent, "#FF0000");
        assert_eq!(back.wallpaper, dir.join(format!("{uid}.picture")).to_string_lossy());
        // Another user's name on a file this user wrote.
        std::fs::copy(dir.join(format!("{uid}.toml")), dir.join(format!("{}.toml", uid + 1))).unwrap();
        assert_eq!(Look::published(&dir, uid + 1), None);
        // A link and a path elsewhere are refused.
        std::fs::write(dir.join(format!("{uid}.toml")), "wallpaper = \"/etc/shadow\"\n").unwrap();
        assert_eq!(Look::published(&dir, uid).unwrap().wallpaper, "confluence");
        std::fs::remove_file(dir.join(format!("{uid}.toml"))).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", dir.join(format!("{uid}.toml"))).unwrap();
        assert_eq!(Look::published(&dir, uid), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_planted_last_user_is_neither_read_nor_waited_for() {
        let dir = folder("last");
        // SAFETY: getuid cannot fail.
        let uid = unsafe { libc::getuid() };
        keep_last_user(&dir, "asha").unwrap();
        assert_eq!(last_user(&dir, uid).as_deref(), Some("asha"));
        // Somebody else's file, however it got there.
        assert_eq!(last_user(&dir, uid + 1), None);
        // A link is not followed.
        std::fs::remove_file(dir.join("last")).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", dir.join("last")).unwrap();
        assert_eq!(last_user(&dir, uid), None);
        // A pipe would hold the login screen for ever.
        std::fs::remove_file(dir.join("last")).unwrap();
        let pipe = std::ffi::CString::new(dir.join("last").to_str().unwrap()).unwrap();
        // SAFETY: a NUL-ended path.
        assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o644) }, 0);
        let (done, answer) = std::sync::mpsc::channel();
        let at = dir.clone();
        std::thread::spawn(move || done.send(last_user(&at, uid)));
        assert_eq!(answer.recv_timeout(std::time::Duration::from_secs(5)), Ok(None));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
