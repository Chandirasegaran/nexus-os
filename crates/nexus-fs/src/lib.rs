//! File work without a window: listing, watching, copy, move, trash, rename,
//! archives and undo. People's files are at stake, so the rules are:
//! nothing is overwritten without an answer, a partly written thing never has
//! the real name, and a source is deleted only after its copy is complete.
#![forbid(unsafe_code)]

pub mod archive;
pub mod entry;
pub mod job;
pub mod name;
pub mod save;
pub mod trash;
pub mod undo;
pub mod watch;

mod delete;
mod sys;
mod transfer;

pub use entry::{Entry, Kind, SortBy, list, sort};
pub use job::{
    Answer, Control, Event, Extra, Op, Progress, Question, Report, Side, start, start_with,
};
pub use undo::{Record, Step};

use std::path::PathBuf;

/// Where this user's things are. Tests point it somewhere else.
#[derive(Debug, Clone)]
pub struct Env {
    pub home: PathBuf,
    /// `$XDG_DATA_HOME`; the home trash is below it.
    pub data_home: PathBuf,
    pub uid: u32,
    /// Unpacking more than this, and more than a hundred times the size of the
    /// archive, is asked about first.
    pub unpack_ask_over: u64,
    /// Whether the trashes on other disks are listed and emptied too.
    pub disk_trashes: bool,
}

impl Env {
    pub fn from_system() -> Self {
        let home = std::env::var_os("HOME").map_or_else(|| "/".into(), PathBuf::from);
        let data_home = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(".local/share"));
        Self {
            home,
            data_home,
            uid: rustix::process::getuid().as_raw(),
            unpack_ask_over: 1 << 30,
            disk_trashes: true,
        }
    }
}
