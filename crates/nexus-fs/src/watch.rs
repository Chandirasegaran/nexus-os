//! Changes to one folder made by anyone, through inotify.

use rustix::event::{EventfdFlags, PollFd, PollFlags, Timespec, eventfd, poll};
use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};
use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Change {
    /// Names that appeared, went or changed. Look them up again.
    pub names: BTreeSet<OsString>,
    /// Too much happened to say what: read the folder again.
    pub reread: bool,
    /// The folder itself is gone or moved away.
    pub gone: bool,
}

/// Watches until dropped.
pub struct Watcher {
    stop: Arc<OwnedFd>,
}

impl Drop for Watcher {
    fn drop(&mut self) {
        let _ = rustix::io::write(&*self.stop, &1u64.to_ne_bytes());
    }
}

/// Call `changed` after each burst of changes in `dir`. The thread sleeps in
/// the kernel in between.
pub fn watch(dir: &Path, mut changed: impl FnMut(Change) + Send + 'static) -> io::Result<Watcher> {
    let ino = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)?;
    inotify::add_watch(
        &ino,
        dir,
        WatchFlags::CREATE
            | WatchFlags::DELETE
            | WatchFlags::MOVED_FROM
            | WatchFlags::MOVED_TO
            | WatchFlags::CLOSE_WRITE
            | WatchFlags::ATTRIB
            | WatchFlags::DELETE_SELF
            | WatchFlags::MOVE_SELF
            | WatchFlags::ONLYDIR,
    )?;
    let stop = Arc::new(eventfd(0, EventfdFlags::CLOEXEC)?);
    let theirs = stop.clone();
    std::thread::Builder::new()
        .name("watch".into())
        .spawn(move || {
            let wait = |ms: Option<i64>| {
                let mut fds = [
                    PollFd::new(&ino, PollFlags::IN),
                    PollFd::new(&*theirs, PollFlags::IN),
                ];
                let t = ms.map(|ms| Timespec {
                    tv_sec: 0,
                    tv_nsec: ms * 1_000_000,
                });
                match poll(&mut fds, t.as_ref()) {
                    Ok(_) if fds[1].revents().is_empty() => Some(!fds[0].revents().is_empty()),
                    Err(rustix::io::Errno::INTR) => Some(false),
                    _ => None,
                }
            };
            let mut buf = [MaybeUninit::uninit(); 8192];
            while wait(None).is_some() {
                let mut change = Change::default();
                // A writer sends many events: collect for a moment.
                for _ in 0..3 {
                    let mut reader = inotify::Reader::new(&ino, &mut buf);
                    while let Ok(e) = reader.next() {
                        let f = e.events();
                        change.reread |= f.contains(ReadFlags::QUEUE_OVERFLOW);
                        change.gone |= f.intersects(
                            ReadFlags::DELETE_SELF | ReadFlags::MOVE_SELF | ReadFlags::UNMOUNT,
                        );
                        if let Some(n) = e.file_name() {
                            change
                                .names
                                .insert(OsStr::from_bytes(n.to_bytes()).to_owned());
                        }
                    }
                    match wait(Some(60)) {
                        Some(true) => {}
                        Some(false) => break,
                        None => return,
                    }
                }
                let gone = change.gone;
                if change != Change::default() {
                    changed(change);
                }
                if gone {
                    return;
                }
            }
        })?;
    Ok(Watcher { stop })
}
