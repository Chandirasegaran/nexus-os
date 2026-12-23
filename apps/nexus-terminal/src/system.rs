//! Threads that watch things outside the window: the settings files, the
//! programs in the terminals, the session bus and logind.

use crate::{procs, pty, session::lock};
use std::{
    collections::HashMap,
    fs::File,
    sync::{Arc, Mutex, OnceLock, mpsc},
    time::{Duration, Instant},
};

/// Call `changed` when one of our settings files changes. Sleeps on inotify.
pub fn watch_config(mut changed: impl FnMut() + Send + 'static) {
    use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
    let Some(dir) = nexus_config::config_dir() else {
        return;
    };
    let _ = std::fs::create_dir_all(&dir);
    let Ok(fd) = inotify::init(CreateFlags::CLOEXEC) else {
        return;
    };
    let flags = WatchFlags::CLOSE_WRITE | WatchFlags::MOVED_TO | WatchFlags::DELETE;
    if inotify::add_watch(&fd, &dir, flags).is_err() {
        return;
    }
    std::thread::spawn(move || {
        let mut buffer = [std::mem::MaybeUninit::uninit(); 4096];
        let mut reader = inotify::Reader::new(&fd, &mut buffer);
        let mut hit = false;
        loop {
            match reader.next() {
                Ok(e) => {
                    hit |= e.file_name().is_some_and(|n| {
                        matches!(n.to_bytes(), b"terminal.toml" | b"settings.toml")
                    });
                }
                Err(rustix::io::Errno::INTR) => continue,
                Err(_) => return,
            }
            if reader.is_buffer_empty() && std::mem::take(&mut hit) {
                changed();
            }
        }
    });
}

/// The terminals whose front program is followed.
/// The terminal, its shell, and what was last reported.
type Watched = (File, u32, procs::Running);

#[derive(Clone, Default)]
pub struct Monitor(Arc<Mutex<HashMap<u64, Watched>>>);

impl Monitor {
    pub fn add(&self, id: u64, master: File, shell: u32) {
        lock(&self.0).insert(id, (master, shell, procs::Running::default()));
        activity();
    }

    pub fn remove(&self, id: u64) {
        lock(&self.0).remove(&id);
    }

    /// What is in front right now, for a decision that cannot use a stale
    /// answer, such as closing without asking.
    pub fn current(&self, id: u64) -> Option<procs::Running> {
        let mut map = lock(&self.0);
        let (master, shell, last) = map.get_mut(&id)?;
        *last = inspect(master, *shell);
        Some(last.clone())
    }

    /// Report changes; nothing is sent while nothing changes. The thread sleeps
    /// until a terminal has input or output, looks a few times just after, and
    /// sleeps again: an idle terminal is never woken.
    pub fn run(&self, mut changed: impl FnMut(u64, procs::Running) + Send + 'static) {
        let map = self.0.clone();
        let (tx, rx) = mpsc::sync_channel::<()>(1);
        // A second monitor would never be woken; there is only ever one.
        let _ = ACTIVITY.set(tx);
        std::thread::spawn(move || {
            while rx.recv().is_ok() {
                let start = Instant::now();
                // Soon, a little later, and once for a program slow to start.
                for after in [100, 400, 1500] {
                    let mut due = start + Duration::from_millis(after);
                    loop {
                        let now = Instant::now();
                        if now >= due || rx.recv_timeout(due - now).is_err() {
                            break;
                        }
                        // More activity brings a far-off look closer.
                        due = due.min(Instant::now() + Duration::from_millis(100));
                    }
                    let mut out = Vec::new();
                    for (id, (master, shell, last)) in lock(&map).iter_mut() {
                        let now = inspect(master, *shell);
                        if now != *last {
                            *last = now.clone();
                            out.push((*id, now));
                        }
                    }
                    for (id, r) in out {
                        changed(id, r);
                    }
                }
            }
        });
    }
}

static ACTIVITY: OnceLock<mpsc::SyncSender<()>> = OnceLock::new();

/// Something went into or came out of a terminal. Cheap enough for every read:
/// while a wake-up is already waiting it does nothing more.
pub fn activity() {
    if let Some(tx) = ACTIVITY.get() {
        let _ = tx.try_send(());
    }
}

fn inspect(master: &File, shell: u32) -> procs::Running {
    pty::foreground(master)
        .map(|g| procs::inspect(g, shell))
        .unwrap_or_default()
}

pub enum Bus {
    Notify {
        title: String,
        body: String,
    },
    /// Hold back power-off while something runs; `false` lets go.
    Inhibit(bool),
}

/// Talking to D-Bus happens here, so that a slow bus never stalls a window.
pub fn bus() -> mpsc::Sender<Bus> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut held: Option<zbus::zvariant::OwnedFd> = None;
        let mut session = None;
        for msg in rx {
            match msg {
                Bus::Notify { title, body } => {
                    if session.is_none() {
                        session = zbus::blocking::Connection::session().ok();
                    }
                    if let Some(c) = &session {
                        let hints = HashMap::<&str, zbus::zvariant::Value<'_>>::new();
                        let _ = c.call_method(
                            Some("org.freedesktop.Notifications"),
                            "/org/freedesktop/Notifications",
                            Some("org.freedesktop.Notifications"),
                            "Notify",
                            &(
                                "Terminal",
                                0u32,
                                "org.nexusos.Terminal",
                                title,
                                // The body may be read as markup.
                                body.replace('&', "&amp;").replace('<', "&lt;"),
                                Vec::<&str>::new(),
                                hints,
                                -1i32,
                            ),
                        );
                    }
                }
                Bus::Inhibit(false) => held = None,
                Bus::Inhibit(true) if held.is_none() => {
                    held = zbus::blocking::Connection::system().ok().and_then(|c| {
                        c.call_method(
                            Some("org.freedesktop.login1"),
                            "/org/freedesktop/login1",
                            Some("org.freedesktop.login1.Manager"),
                            "Inhibit",
                            &(
                                "shutdown",
                                "Terminal",
                                "Commands are still running",
                                "block",
                            ),
                        )
                        .ok()?
                        .body()
                        .deserialize()
                        .ok()
                    });
                }
                Bus::Inhibit(true) => {}
            }
        }
    });
    tx
}
