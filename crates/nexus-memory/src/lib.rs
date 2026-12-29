//! Warns before memory runs out. NexusOS never closes a program by itself: the
//! person decides. `docs/low-memory.md`.
#![forbid(unsafe_code)]

pub mod limits;
pub mod procs;
pub mod reading;
mod watch;

pub use procs::{Usage, Window};
pub use watch::{Command, Event, Files, Watcher};
