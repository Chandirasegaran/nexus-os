//! The socket to the window manager (`nexus_ipc::remote`): pictures and the
//! clipboard come in, what the other computer does goes out.

use std::{
    io::{self, BufReader, Read},
    os::{fd::FromRawFd, unix::net::UnixStream},
    sync::{
        Arc, Mutex,
        mpsc::{SyncSender, sync_channel},
    },
};

use nexus_ipc::remote::{Act, FD_ENV, SIDE, Show, receive, send};
use tokio::sync::{mpsc, watch};

/// A part of the picture, or its end.
pub enum Picture {
    Resize(u16, u16),
    Tile {
        x: u16,
        y: u16,
        w: u16,
        h: u16,
        rgba: Vec<u8>,
    },
    /// The pointer's shape, premultiplied RGBA as drawn.
    Pointer {
        width: u16,
        height: u16,
        hot_x: u16,
        hot_y: u16,
        rgba: Vec<u8>,
    },
    PointerHidden,
    End,
}

/// Where pictures go while somebody is connected.
pub type Viewer = Arc<Mutex<Option<mpsc::UnboundedSender<Picture>>>>;

#[derive(Clone)]
pub struct Acts(SyncSender<Act>);

impl Acts {
    pub fn send(&self, act: Act) {
        // Fails only once the window manager has gone, and then we leave.
        let _ = self.0.send(act);
    }
}

pub struct Link {
    pub acts: Acts,
    pub viewer: Viewer,
    /// Width and height of the screen; 0 until the window manager has said.
    pub size: watch::Receiver<(u16, u16)>,
    /// Clipboard text and Disconnect. Closed when the window manager has gone.
    pub news: mpsc::Receiver<Show>,
}

/// The socket the window manager left open for us; started any other way there
/// is none, and nothing to do.
pub fn inherited() -> io::Result<UnixStream> {
    let fd: i32 = std::env::var(FD_ENV)
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|fd| *fd > 2)
        .ok_or_else(|| io::Error::other("only the desktop starts this program"))?;
    // SAFETY: the window manager put a socket there for us, and only this takes it.
    let stream = unsafe { UnixStream::from_raw_fd(fd) };
    stream.peer_addr()?;
    // Not for programs we start.
    // SAFETY: a plain flag on a descriptor we own.
    if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(stream)
}

pub fn start(stream: UnixStream) -> io::Result<Link> {
    let mut to = stream.try_clone()?;
    let (acts, queued) = sync_channel::<Act>(256);
    std::thread::spawn(move || {
        while let Ok(act) = queued.recv() {
            if send(&mut to, &act).is_err() {
                return;
            }
        }
    });
    let viewer = Viewer::default();
    let (size, sizes) = watch::channel((0, 0));
    let (news, heard) = mpsc::channel(16);
    let acts = Acts(acts);
    let (shared, answers) = (viewer.clone(), acts.clone());
    std::thread::spawn(move || {
        if let Err(e) = read(BufReader::new(stream), &shared, &answers, &size, &news) {
            eprintln!("nexus-remoted: the window manager: {e}");
        }
        // Dropping `news` ends the program.
    });
    Ok(Link {
        acts,
        viewer,
        size: sizes,
        news: heard,
    })
}

fn read(
    mut from: BufReader<UnixStream>,
    viewer: &Viewer,
    acts: &Acts,
    size: &watch::Sender<(u16, u16)>,
    news: &mpsc::Sender<Show>,
) -> io::Result<()> {
    let bad = || io::Error::from(io::ErrorKind::InvalidData);
    let side = |n: u32| {
        u16::try_from(n)
            .ok()
            .filter(|_| n > 0 && n <= SIDE)
            .ok_or_else(bad)
    };
    let pass = |picture: Picture| {
        let viewer = viewer.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        viewer.as_ref().is_some_and(|v| v.send(picture).is_ok())
    };
    while let Some(show) = receive::<Show>(&mut from)? {
        match show {
            Show::Screen { w, h } => {
                let now = (side(w)?, side(h)?);
                if size.send_replace(now) != now {
                    pass(Picture::Resize(now.0, now.1));
                }
            }
            Show::Tile { x, y, w, h } => {
                let (w, h) = (side(w)?, side(h)?);
                let (x, y) = (
                    u16::try_from(x).map_err(|_| bad())?,
                    u16::try_from(y).map_err(|_| bad())?,
                );
                let mut rgba = vec![0; usize::from(w) * usize::from(h) * 4];
                from.read_exact(&mut rgba)?;
                pass(Picture::Tile { x, y, w, h, rgba });
            }
            Show::Pointer { w: 0, .. } | Show::Pointer { h: 0, .. } => {
                pass(Picture::PointerHidden);
            }
            Show::Pointer { w, h, x, y } => {
                let (width, height) = (side(w)?, side(h)?);
                let at = |n: u32| u16::try_from(n).map_err(|_| bad());
                let (hot_x, hot_y) = (at(x)?, at(y)?);
                let mut rgba = vec![0; usize::from(width) * usize::from(height) * 4];
                from.read_exact(&mut rgba)?;
                pass(Picture::Pointer {
                    width,
                    height,
                    hot_x,
                    hot_y,
                    rgba,
                });
            }
            // With nobody to show it to, it counts as seen: nothing waits.
            Show::End => {
                if !pass(Picture::End) {
                    acts.send(Act::Seen);
                }
            }
            other => {
                if news.blocking_send(other).is_err() {
                    break;
                }
            }
        }
    }
    Ok(())
}
