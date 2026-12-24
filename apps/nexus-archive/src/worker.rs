//! Bounded background worker for listing, checksums, and opening files inside archives.
//! Also manages an inotify watcher for opened temporary files so edits can be saved back.

use iced::futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use nexus_fs::archive::{self, Checksums, ListError, Listing};
use nexus_fs::watch;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};

#[derive(Debug, Clone)]
pub struct OpenedFile {
    pub archive: PathBuf,
    pub entry: PathBuf,
    pub temp_dir: PathBuf,
    pub temp_path: PathBuf,
    pub initial_len: u64,
    pub initial_mtime: Option<std::time::SystemTime>,
    pub writable: bool,
    /// What opened it, for saving the change back.
    pub password: Option<String>,
}

#[derive(Debug, Clone)]
pub enum WorkResult {
    Listed(u64, Result<Listing, ListError>),
    Checksums(u64, String, Result<Checksums, String>),
    OpenedInside(u64, Result<OpenedFile, String>),
    TempChanged(PathBuf),
}

pub enum WorkReq {
    List {
        seq: u64,
        path: PathBuf,
        password: Option<String>,
        stop: Arc<AtomicBool>,
    },
    Checksums {
        seq: u64,
        label: String,
        archive: PathBuf,
        entry: Option<PathBuf>,
        password: Option<String>,
    },
    OpenInside {
        seq: u64,
        archive: PathBuf,
        entry: PathBuf,
        password: Option<String>,
        writable: bool,
    },
}

pub struct Worker {
    tx: SyncSender<WorkReq>,
    out_tx: UnboundedSender<WorkResult>,
    watcher: Option<watch::Watcher>,
}

impl Worker {
    pub fn start() -> (Self, UnboundedReceiver<WorkResult>) {
        let (req_tx, req_rx) = sync_channel::<WorkReq>(16);
        let (out_tx, out_rx) = unbounded::<WorkResult>();
        let worker_out = out_tx.clone();
        if let Err(e) = std::thread::Builder::new()
            .name("archive-worker".into())
            .spawn(move || {
                while let Ok(req) = req_rx.recv() {
                    let msg = run_request(req);
                    // Receiver dropped only on window shutdown.
                    let _ = worker_out.unbounded_send(msg);
                }
            })
        {
            eprintln!("archive worker failed to start: {e}");
        }
        (
            Self {
                tx: req_tx,
                out_tx,
                watcher: None,
            },
            out_rx,
        )
    }

    pub fn send(&self, req: WorkReq) -> bool {
        self.tx.try_send(req).is_ok()
    }

    pub fn watch_temp(&mut self, dir: &Path, target_file: PathBuf) {
        self.watcher = None;
        let out = self.out_tx.clone();
        let target_name = target_file.file_name().map(|n| n.to_os_string());
        if let Ok(w) = watch::watch(dir, move |change| {
            let hit = change.reread
                || target_name
                    .as_ref()
                    .is_some_and(|n| change.names.contains(n));
            if hit {
                let _ = out.unbounded_send(WorkResult::TempChanged(target_file.clone()));
            }
        }) {
            self.watcher = Some(w);
        }
    }

    pub fn stop_watch(&mut self) {
        self.watcher = None;
    }
}

fn run_request(req: WorkReq) -> WorkResult {
    match req {
        WorkReq::List {
            seq,
            path,
            password,
            stop,
        } => {
            if stop.load(Ordering::Relaxed) {
                return WorkResult::Listed(seq, Err(ListError::Other("Superseded".into())));
            }
            WorkResult::Listed(seq, archive::list(&path, password.as_deref(), &stop))
        }
        WorkReq::Checksums {
            seq,
            label,
            archive,
            entry,
            password,
        } => {
            let res = match entry {
                Some(e) => archive::checksums_of_entry(&archive, &e, password.as_deref()),
                None => archive::checksums_of_file(&archive),
            };
            WorkResult::Checksums(seq, label, res)
        }
        WorkReq::OpenInside {
            seq,
            archive,
            entry,
            password,
            writable,
        } => {
            let res = extract_temp_and_open(seq, &archive, &entry, password, writable);
            WorkResult::OpenedInside(seq, res)
        }
    }
}

/// A new folder only this user can look into. An existing one is refused.
fn private_dir(seq: u64) -> std::io::Result<PathBuf> {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let id = std::process::id();
    let now = std::time::UNIX_EPOCH
        .elapsed()
        .map_or(0, |d| d.as_nanos());
    let dir = base.join(format!("nexus-archive-open-{id}-{seq}-{now}"));
    std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
    Ok(dir)
}

fn extract_temp_and_open(
    seq: u64,
    archive: &Path,
    entry: &Path,
    password: Option<String>,
    writable: bool,
) -> Result<OpenedFile, String> {
    let temp_dir = private_dir(seq).map_err(|e| e.to_string())?;
    let fname = entry
        .file_name()
        .ok_or_else(|| "Select a file to open".to_owned())?;
    let temp_path = temp_dir.join(fname);
    archive::extract_one_to(archive, entry, &temp_path, password.as_deref())?;
    let meta = std::fs::metadata(&temp_path).map_err(|e| e.to_string())?;
    let initial_len = meta.len();
    let initial_mtime = meta.modified().ok();
    match std::process::Command::new("xdg-open")
        .arg(&temp_path)
        .spawn()
    {
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(e) => return Err(format!("Could not open file: {e}")),
    }
    Ok(OpenedFile {
        archive: archive.to_path_buf(),
        entry: entry.to_path_buf(),
        temp_dir,
        temp_path,
        initial_len,
        initial_mtime,
        writable,
        password,
    })
}
