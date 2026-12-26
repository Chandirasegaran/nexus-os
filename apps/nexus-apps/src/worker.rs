//! Bounded background workers and generation counters so slow disk, D-Bus and
//! image-decoding work never runs on the window thread and stale results drop.

use iced::{
    Task,
    futures::channel::{mpsc, oneshot},
    widget::{image, svg},
};
use nexus_launcher::{data_dirs, find_icon};
use nexus_ui::icons::Picture;
use shell_core::icons::IconId;
use std::{
    collections::HashSet,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::mpsc::{SyncSender, sync_channel},
    time::Duration,
};

const QUEUE: usize = 64;
const MOST_ICON_BYTES: u64 = 2 << 20;

/// Run blocking work on a thread of its own, returning `fallback` if cancelled.
pub fn off_or<T: Send + 'static, M: Send + 'static>(
    fallback: M,
    work: impl FnOnce() -> T + Send + 'static,
    then: impl FnOnce(T) -> M + Send + 'static,
) -> Task<M> {
    let (send, receive) = oneshot::channel();
    std::thread::spawn(move || {
        // Best-effort send; the window may have closed before the job finished.
        let _ = send.send(work());
    });
    Task::perform(receive, move |r| r.map_or(fallback, then))
}

#[derive(Debug, Clone)]
pub enum IconKey {
    App(String),
    Store(String),
}

#[derive(Debug, Clone)]
pub enum IconReq {
    App {
        id: String,
        icon: String,
        dark: bool,
    },
    Store {
        package: String,
        path: PathBuf,
    },
}

#[derive(Debug, Clone)]
pub struct IconDone {
    pub seq: u64,
    pub key: IconKey,
    pub picture: Option<Picture>,
}

/// Handle to a bounded icon-loading worker thread.
pub struct IconWorker {
    tx: SyncSender<(u64, IconReq)>,
    asked: HashSet<(u64, String)>,
}

impl IconWorker {
    pub fn start<M: Send + 'static>(
        wrap: impl Fn(IconDone) -> M + Send + 'static,
    ) -> (Self, Task<M>) {
        let (req_tx, req_rx) = sync_channel::<(u64, IconReq)>(QUEUE);
        let (mut res_tx, res_rx) = mpsc::channel::<IconDone>(QUEUE);
        std::thread::spawn(move || {
            let dirs = data_dirs();
            while let Ok((seq, req)) = req_rx.recv() {
                let mut done = handle_req(&dirs, seq, req);
                loop {
                    match res_tx.try_send(done) {
                        Ok(()) => break,
                        Err(e) if e.is_full() => {
                            done = e.into_inner();
                            std::thread::sleep(Duration::from_millis(2));
                        }
                        Err(_) => return,
                    }
                }
            }
        });
        let task = Task::run(res_rx, wrap);
        (
            Self {
                tx: req_tx,
                asked: HashSet::new(),
            },
            task,
        )
    }

    pub fn clear(&mut self) {
        self.asked.clear();
    }

    pub fn want(&mut self, seq: u64, tag: &str, req: IconReq) {
        if !self.asked.insert((seq, tag.to_owned())) {
            return;
        }
        // Drop smoothly when the bounded queue is full instead of blocking the UI.
        let _ = self.tx.try_send((seq, req));
    }
}

fn handle_req(dirs: &[PathBuf], seq: u64, req: IconReq) -> IconDone {
    match req {
        IconReq::App { id, icon, dark } => {
            let pic = IconId::for_app(&id)
                .or_else(|| IconId::for_app(&icon))
                .map(|i| Picture::themed(i, dark))
                .or_else(|| resolve_path(dirs, &icon, &id).and_then(|p| decode_file(&p, 64)));
            IconDone {
                seq,
                key: IconKey::App(id),
                picture: pic,
            }
        }
        IconReq::Store { package, path } => IconDone {
            seq,
            key: IconKey::Store(package),
            picture: decode_file(&path, 64),
        },
    }
}

fn resolve_path(dirs: &[PathBuf], icon: &str, id: &str) -> Option<PathBuf> {
    if !icon.is_empty() {
        let p = Path::new(icon);
        if p.is_absolute() && p.is_file() {
            return Some(p.to_owned());
        }
        if let Some(found) = find_icon(dirs, icon) {
            return Some(found);
        }
    }
    find_icon(dirs, id)
}

pub(crate) fn decode_file(path: &Path, side: u32) -> Option<Picture> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MOST_ICON_BYTES {
        return None;
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)?;
    let mut bytes = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(MOST_ICON_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    match ext.as_str() {
        "svg" => Some(Picture::Vector(svg::Handle::from_memory(bytes))),
        "png" => {
            let img = ::image::load_from_memory_with_format(&bytes, ::image::ImageFormat::Png)
                .ok()?
                .thumbnail(side, side)
                .into_rgba8();
            let (w, h) = img.dimensions();
            Some(Picture::Raster(image::Handle::from_rgba(
                w,
                h,
                img.into_raw(),
            )))
        }
        _ => None,
    }
}
