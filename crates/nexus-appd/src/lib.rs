//! What the app window and `nexus-appd` share: names, the plan of a change and
//! the reading of apt's output. The work itself is in `work`, the D-Bus service
//! in `service`. See docs/app-manager.md.
#![forbid(unsafe_code)]

pub mod apt;
mod deb;
pub mod protect;
mod recover;
pub mod restore;
pub mod service;
pub mod undo;
pub mod update;
pub mod work;

use serde::{Deserialize, Serialize};
use std::{
    fmt, fs, io,
    path::Path,
    sync::atomic::{AtomicU8, Ordering},
};

pub const BUS_NAME: &str = "org.nexusos.Apps1";
pub const BUS_PATH: &str = "/org/nexusos/Apps1";

pub type Result<T> = std::result::Result<T, Error>;

/// What a cancelled job says.
pub const STOPPED: &str = "Stopped before anything changed.";

/// Lets a job be cancelled while it has changed nothing: open, asked for, or
/// too late.
#[derive(Debug, Default)]
pub struct Stop(AtomicU8);

impl Stop {
    /// Ask it to stop. False when it is past the point where it can.
    pub fn ask(&self) -> bool {
        let was = self
            .0
            .compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst);
        matches!(was, Ok(_) | Err(1))
    }

    pub fn asked(&self) -> bool {
        self.0.load(Ordering::SeqCst) == 1
    }

    /// From here on it is not stopped; an error if that was already asked.
    pub fn close(&self) -> Result<()> {
        self.0
            .compare_exchange(0, 2, Ordering::SeqCst, Ordering::SeqCst)
            .map(drop)
            .map_err(|_| Error::Stopped)
    }
}

/// Errors returned by `nexus-appd`, each with a plain sentence for people.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    InvalidPackageName,
    NoSuchPackage(String),
    NotInstalled(String),
    ReopenFile,
    NotPackageFile,
    NoSpace,
    BrokenPackage,
    Protected(String),
    NoRoomForUndo,
    UndoSaveFailed(String),
    NothingToUndo,
    IncompleteUndo,
    OddKernelName,
    /// Cancelled while it only waited or downloaded.
    Stopped,
    Command { program: String, detail: String },
    Io(String),
    Message(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPackageName => write!(f, "That is not a package name."),
            Self::NoSuchPackage(n) => write!(f, "There is no package \"{n}\"."),
            Self::NotInstalled(n) => write!(f, "{n} is not installed."),
            Self::ReopenFile => write!(f, "Open the file again."),
            Self::NotPackageFile => write!(f, "That is not a package file."),
            Self::NoSpace => write!(f, "There is not enough free space."),
            Self::BrokenPackage => write!(f, "This package file is broken."),
            Self::Protected(why) => write!(f, "{why}"),
            Self::NoRoomForUndo => {
                write!(
                    f,
                    "{}: free some space, or go on without an undo.",
                    work::NO_ROOM
                )
            }
            Self::UndoSaveFailed(why) => write!(f, "The undo could not be kept: {why}"),
            Self::NothingToUndo => write!(f, "There is nothing to undo."),
            Self::IncompleteUndo => write!(f, "The kept packages are not complete."),
            Self::OddKernelName => write!(f, "Odd kernel name."),
            Self::Stopped => write!(f, "{STOPPED}"),
            Self::Command { detail, .. } => write!(f, "{detail}"),
            Self::Io(e) | Self::Message(e) => write!(f, "{e}"),
        }
    }
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

/// A Debian package name, and nothing that could be read as an option, a path,
/// a version or a pattern by apt.
pub fn package_name(name: &str) -> bool {
    name.len() >= 2
        && name.len() <= 128
        && name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.'))
        // apt reads a trailing "+" or "-" as "install" or "remove" unless a
        // package has that very name (g++, libsigc++).
        && !name.ends_with('-')
        && (!name.ends_with('+') || name.ends_with("++"))
}

/// Strip `:arch` from a multiarch package name.
pub fn base_name(name: &str) -> &str {
    name.split(':').next().unwrap_or(name)
}

/// Strip control characters from untrusted metadata and bound its length.
pub fn sanitize(text: &str, max_chars: usize) -> String {
    text.trim()
        .chars()
        .map(|c| {
            if matches!(c, '\n' | '\r' | '\t') {
                ' '
            } else {
                c
            }
        })
        .filter(|c| !c.is_control())
        .take(max_chars)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Write `bytes` beside `path` and rename into place so a power cut leaves
/// either the old file or the whole new one.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let tmp = parent.join(format!(".{name}.new.{}", std::process::id()));
    let result = (|| {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp)?;
        io::Write::write_all(&mut f, bytes)?;
        f.sync_all()?;
        fs::rename(&tmp, path)?;
        // Best-effort directory sync; some virtual filesystems (e.g. /run) ignore it.
        if let Ok(dir) = fs::File::open(parent) {
            let _ = dir.sync_all();
        }
        Ok(())
    })();
    if result.is_err() {
        // Best-effort cleanup of the temporary file after a write error.
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// One package in a plan.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub name: String,
    /// The version installed now.
    pub old: Option<String>,
    /// The version afterwards.
    pub new: Option<String>,
    /// Installed size in KiB, of the new version (of the old when it goes).
    pub kb: u64,
}

/// What a change would do, before it is done.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub install: Vec<Change>,
    pub remove: Vec<Change>,
    /// Why it will not be done.
    pub refused: Option<String>,
    /// Whether there is room to keep what an undo needs.
    pub undo_room: bool,
}

/// A `.deb` that was copied to root's folder and looked at there.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DebInfo {
    pub token: String,
    pub package: String,
    pub version: String,
    /// The version installed now.
    pub installed: Option<String>,
    pub kb: u64,
    pub summary: String,
    pub maintainer: String,
    /// The same version is in a repository this computer uses.
    pub known_source: bool,
    pub plan: Plan,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub busy: bool,
    /// What was repaired after an unfinished install, if anything.
    pub repaired: String,
    pub restart_needed: bool,
    /// Newest first.
    pub undo: Vec<undo::Info>,
    #[serde(default)]
    pub restore: restore::Overview,
}

/// The `Inst` and `Remv` lines of `apt-get -s`.
pub fn parse_simulation(text: &str) -> Plan {
    let mut plan = Plan::default();
    for line in text.lines() {
        let mut words = line.split_whitespace();
        let (Some(verb), Some(name)) = (words.next(), words.next()) else {
            continue;
        };
        let name = sanitize(name, 160);
        let old = line
            .split_once(" [")
            .filter(|(before, _)| !before.contains('('))
            .and_then(|(_, rest)| rest.split_once(']'))
            .map(|(v, _)| sanitize(v, 128));
        let new = line
            .split_once(" (")
            .and_then(|(_, rest)| rest.split([' ', ')']).next())
            .map(|v| sanitize(v, 128));
        match verb {
            "Inst" => plan.install.push(Change {
                name,
                old,
                new,
                kb: 0,
            }),
            "Remv" | "Purg" => plan.remove.push(Change {
                name,
                old,
                new: None,
                kb: 0,
            }),
            _ => {}
        }
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        for good in [
            "firefox-esr",
            "g++",
            "libsigc++",
            "0ad",
            "libgtk-4-1",
            "python3.13",
        ] {
            assert!(package_name(good), "{good}");
        }
        for bad in [
            "",
            "a",
            "-o",
            "--purge",
            "Apt",
            "a b",
            "a;b",
            "../x",
            "/tmp/x.deb",
            "x=1",
            "x/sid",
            "vim-",
            "vim+",
            "lib*",
            "x$(y)",
        ] {
            assert!(!package_name(bad), "{bad}");
        }
    }

    #[test]
    fn a_stop_is_taken_only_before_the_point_of_no_return() {
        let early = Stop::default();
        assert!(early.ask() && early.ask());
        assert_eq!(early.close(), Err(Error::Stopped));
        let late = Stop::default();
        late.close().unwrap();
        assert!(!late.ask() && !late.asked());
    }

    #[test]
    fn simulation() {
        let p = parse_simulation(
            "Reading package lists...\n\
             Inst libfoo [1.0-1] (1.0-2 Debian:13.0/stable [amd64])\n\
             Inst newdep (2.0 local-deb [all]) []\n\
             Conf libfoo (1.0-2 Debian:13.0/stable [amd64])\n\
             Remv gone [3.1] [other:amd64 ]\n",
        );
        assert_eq!(p.install.len(), 2);
        assert_eq!(p.install[0].old.as_deref(), Some("1.0-1"));
        assert_eq!(p.install[0].new.as_deref(), Some("1.0-2"));
        assert_eq!(p.install[1].old, None);
        assert_eq!(p.install[1].new.as_deref(), Some("2.0"));
        assert_eq!(p.remove[0].name, "gone");
        assert_eq!(p.remove[0].old.as_deref(), Some("3.1"));
    }

    #[test]
    fn sanitize_strips_controls_and_caps() {
        assert_eq!(sanitize("hello\x1b[31m\nworld", 20), "hello[31m world");
        assert_eq!(sanitize("abcdef", 3), "abc");
    }
}
