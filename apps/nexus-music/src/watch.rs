//! Folders watched with inotify: the thread sleeps until something changes.

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};
use std::collections::{BTreeSet, HashMap};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

#[derive(Clone)]
pub struct Watcher {
    fd: Arc<OwnedFd>,
    dirs: Arc<Mutex<HashMap<i32, PathBuf>>>,
}

impl Watcher {
    /// `changed` gets the paths that changed, once things are quiet; `None`
    /// means events were lost and everything should be looked at.
    pub fn start(mut changed: impl FnMut(Option<Vec<PathBuf>>) + Send + 'static) -> Option<Self> {
        let fd = Arc::new(inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK).ok()?);
        let watcher = Self {
            fd,
            dirs: Arc::default(),
        };
        let me = watcher.clone();
        std::thread::Builder::new()
            .name("music-watch".into())
            .spawn(move || {
                let mut buffer = [std::mem::MaybeUninit::uninit(); 8192];
                let mut reader = inotify::Reader::new(&*me.fd, &mut buffer);
                let mut hit = BTreeSet::new();
                let mut lost = false;
                loop {
                    let idle = hit.is_empty() && !lost;
                    match reader.next() {
                        Ok(e) => {
                            let flags = e.events();
                            if flags.contains(ReadFlags::QUEUE_OVERFLOW) {
                                lost = true;
                            }
                            let mut dirs = me.dirs.lock().unwrap_or_else(PoisonError::into_inner);
                            if flags.contains(ReadFlags::IGNORED) {
                                dirs.remove(&e.wd());
                            } else if let (Some(dir), Some(name)) = (dirs.get(&e.wd()), e.file_name())
                            {
                                let name = <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(
                                    name.to_bytes(),
                                );
                                hit.insert(dir.join(name));
                            }
                        }
                        Err(rustix::io::Errno::AGAIN) => {
                            // Wait for more; after a change, only until quiet.
                            let quiet = Timespec { tv_sec: 0, tv_nsec: 400_000_000 };
                            let mut fds = [PollFd::new(&*me.fd, PollFlags::IN)];
                            let wait = (!idle).then_some(&quiet);
                            match poll(&mut fds, wait) {
                                Ok(0) => {
                                    let paths = std::mem::take(&mut hit).into_iter().collect();
                                    changed((!std::mem::take(&mut lost)).then_some(paths));
                                }
                                Ok(_) | Err(rustix::io::Errno::INTR) => {}
                                Err(_) => return,
                            }
                        }
                        Err(rustix::io::Errno::INTR) => {}
                        Err(_) => return,
                    }
                }
            })
            .ok()?;
        Some(watcher)
    }

    pub fn add(&self, dir: &Path) {
        let flags = WatchFlags::CLOSE_WRITE
            | WatchFlags::CREATE
            | WatchFlags::DELETE
            | WatchFlags::MOVED_FROM
            | WatchFlags::MOVED_TO;
        if let Ok(wd) = inotify::add_watch(&*self.fd, dir, flags) {
            let mut dirs = self.dirs.lock().unwrap_or_else(PoisonError::into_inner);
            dirs.insert(wd, dir.to_owned());
        }
    }
}
