//! Bounded background worker for folder reading, recent files, search and
//! folder creation. Results carry a generation counter so stale work is dropped.

use crate::error::PickerError;
use crate::model::PickerItem;
use nexus_fs::{Entry, Env};
use nexus_portal::picker::path_from_bytes;
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Instant;

const MAX_SEARCH_RESULTS: usize = 2000;

#[derive(Debug, Clone)]
pub enum WorkCmd {
    List {
        seq: u64,
        dir: PathBuf,
    },
    Recent {
        seq: u64,
        keep_recent: bool,
    },
    Search {
        seq: u64,
        base: PathBuf,
        query: String,
        hidden: bool,
        stop: Arc<AtomicBool>,
    },
}

#[derive(Debug, Clone)]
pub enum WorkResult {
    Batch { seq: u64, items: Vec<PickerItem> },
    Done { seq: u64 },
    Failed { seq: u64, error: PickerError },
}

/// One place for the newest wish: a newer one replaces an older one that has
/// not been started, so the queue is bounded and the last folder never lost.
#[derive(Default)]
struct Mailbox {
    next: Mutex<Option<WorkCmd>>,
    ready: Condvar,
}

pub struct Worker {
    post: Arc<Mailbox>,
    latest_gen: Arc<Mutex<u64>>,
    stop: Arc<AtomicBool>,
}

fn locked<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Worker {
    pub fn spawn(sink: impl Fn(WorkResult) -> bool + Send + 'static) -> Self {
        let post = Arc::new(Mailbox::default());
        let latest_gen = Arc::new(Mutex::new(0u64));
        let (inbox, latest) = (post.clone(), latest_gen.clone());
        let spawned = std::thread::Builder::new()
            .name("picker-worker".into())
            .spawn(move || {
                loop {
                    let mut slot = locked(&inbox.next);
                    let cmd = loop {
                        match slot.take() {
                            Some(cmd) => break cmd,
                            None => {
                                slot = inbox
                                    .ready
                                    .wait(slot)
                                    .unwrap_or_else(PoisonError::into_inner);
                            }
                        }
                    };
                    drop(slot);
                    run_cmd(cmd, &latest, &sink);
                }
            });
        if let Err(err) = spawned {
            eprintln!("nexus-portal-files: folders cannot be read: {err}");
        }
        Self {
            post,
            latest_gen,
            stop: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn send(&mut self, cmd: WorkCmd) {
        self.stop.store(true, Ordering::Relaxed);
        self.stop = match &cmd {
            WorkCmd::Search { stop, .. } => stop.clone(),
            _ => Arc::new(AtomicBool::new(false)),
        };
        *locked(&self.latest_gen) = cmd_seq(&cmd);
        *locked(&self.post.next) = Some(cmd);
        self.post.ready.notify_one();
    }
}

fn cmd_seq(cmd: &WorkCmd) -> u64 {
    match cmd {
        WorkCmd::List { seq, .. } | WorkCmd::Recent { seq, .. } | WorkCmd::Search { seq, .. } => {
            *seq
        }
    }
}

fn is_stale(latest: &Mutex<u64>, seq: u64) -> bool {
    *latest.lock().unwrap_or_else(|e| e.into_inner()) != seq
}

fn run_cmd(cmd: WorkCmd, latest: &Mutex<u64>, sink: &dyn Fn(WorkResult) -> bool) {
    match cmd {
        WorkCmd::List { seq, dir } => {
            let stop = AtomicBool::new(false);
            let res = nexus_fs::list(&dir, &stop, |batch| {
                if is_stale(latest, seq) {
                    stop.store(true, Ordering::Relaxed);
                    return;
                }
                let items = batch
                    .into_iter()
                    .map(|e| {
                        let p = dir.join(&e.name);
                        PickerItem::new(e, p, String::new())
                    })
                    .collect();
                let _ = sink(WorkResult::Batch { seq, items });
            });
            let msg = match res {
                Ok(()) => WorkResult::Done { seq },
                Err(err) => WorkResult::Failed {
                    seq,
                    error: PickerError::ReadFolder {
                        detail: nexus_fs::job::words(&err),
                    },
                },
            };
            let _ = sink(msg);
        }
        WorkCmd::Recent { seq, keep_recent } => {
            let items = if keep_recent {
                read_recent_items(&Env::from_system())
            } else {
                Vec::new()
            };
            let _ = sink(WorkResult::Batch { seq, items });
            let _ = sink(WorkResult::Done { seq });
        }
        WorkCmd::Search {
            seq,
            base,
            query,
            hidden,
            stop,
        } => {
            run_search(seq, &base, &query, hidden, &stop, latest, sink);
            let _ = sink(WorkResult::Done { seq });
        }
    }
}

fn run_search(
    seq: u64,
    base: &Path,
    query: &str,
    hidden: bool,
    stop: &AtomicBool,
    latest: &Mutex<u64>,
    sink: &dyn Fn(WorkResult) -> bool,
) {
    let words: Vec<String> = query
        .to_lowercase()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    let mut dirs = VecDeque::from([base.to_path_buf()]);
    let mut found = 0usize;
    let mut batch = Vec::new();
    let mut sent = Instant::now();
    while let Some(dir) = dirs.pop_front() {
        if stop.load(Ordering::Relaxed) || is_stale(latest, seq) || found >= MAX_SEARCH_RESULTS {
            break;
        }
        let mut here: Vec<Entry> = Vec::new();
        // Unreadable subfolders during recursive search are skipped quietly.
        let _ = nexus_fs::list(&dir, stop, |b| here.extend(b));
        for entry in here {
            if stop.load(Ordering::Relaxed) || found >= MAX_SEARCH_RESULTS {
                break;
            }
            if entry.hidden() && !hidden {
                continue;
            }
            let path = dir.join(&entry.name);
            let sys = matches!(path.to_str(), Some("/proc" | "/sys" | "/dev" | "/run"));
            if entry.is_dir() && !entry.link && !sys {
                dirs.push_back(path.clone());
            }
            let low = entry.name.to_string_lossy().to_lowercase();
            if words.iter().all(|w| low.contains(w.as_str())) {
                let note = dir.display().to_string();
                batch.push(PickerItem::new(entry, path, note));
                found += 1;
            }
        }
        if !batch.is_empty() && (batch.len() >= 100 || sent.elapsed().as_millis() >= 150) {
            if !sink(WorkResult::Batch {
                seq,
                items: std::mem::take(&mut batch),
            }) {
                return;
            }
            sent = Instant::now();
        }
    }
    if !batch.is_empty() && !stop.load(Ordering::Relaxed) && !is_stale(latest, seq) {
        let _ = sink(WorkResult::Batch { seq, items: batch });
    }
}

pub fn create_folder(parent: &Path, name: &str) -> Result<PathBuf, PickerError> {
    let trimmed = name.trim();
    let os = std::ffi::OsStr::new(trimmed);
    nexus_fs::name::check(os).map_err(PickerError::InvalidName)?;
    let target = parent.join(os);
    std::fs::create_dir(&target)
        .map_err(|e| PickerError::CreateFolder(nexus_fs::job::words(&e)))?;
    Ok(target)
}

fn read_recent_items(env: &Env) -> Vec<PickerItem> {
    let path = env.data_home.join("recently-used.xbel");
    let text = std::fs::read_to_string(path).unwrap_or_default();
    parse_recent_xbel(&text)
        .into_iter()
        .filter_map(|p| {
            let entry = nexus_fs::entry::stat(&p)?;
            let note = p
                .parent()
                .map_or_else(String::new, |d| d.display().to_string());
            Some(PickerItem::new(entry, p, note))
        })
        .collect()
}

pub fn parse_recent_xbel(text: &str) -> Vec<PathBuf> {
    let attr = |tag: &str, name: &str| -> Option<String> {
        let at = tag.find(&format!("{name}=\""))? + name.len() + 2;
        let end = tag[at..].find('"')?;
        Some(
            tag[at..at + end]
                .replace("&amp;", "&")
                .replace("&apos;", "'"),
        )
    };
    let mut found: Vec<(String, PathBuf)> = text
        .split("<bookmark ")
        .skip(1)
        .filter_map(|b| {
            let tag = &b[..b.find('>')?];
            let href = attr(tag, "href")?;
            let p = decode_file_uri(href.as_bytes())?;
            let when = attr(tag, "modified")
                .or_else(|| attr(tag, "added"))
                .unwrap_or_default();
            Some((when, p))
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0));
    let mut seen = HashSet::new();
    found
        .into_iter()
        .filter(|f| seen.insert(f.1.clone()))
        .map(|f| f.1)
        .take(100)
        .collect()
}

pub fn decode_file_uri(uri: &[u8]) -> Option<PathBuf> {
    let rest = uri.strip_prefix(b"file://")?;
    let rest = rest.strip_prefix(b"localhost").unwrap_or(rest);
    if rest.first() != Some(&b'/') {
        return None;
    }
    let bytes: Vec<u8> = percent_encoding::percent_decode(rest).collect();
    if bytes.contains(&0) {
        return None;
    }
    let path = path_from_bytes(&bytes);
    path.components()
        .all(|c| c != std::path::Component::ParentDir)
        .then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_recent_xbel_and_creates_folders() {
        let xbel = r#"<xbel><bookmark href="file:///tmp/a%20b" modified="2026-01-01"/>
            <bookmark href="file:///tmp/c%FF" modified="2026-02-01"/></xbel>"#;
        let got = parse_recent_xbel(xbel);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0], path_from_bytes(b"/tmp/c\xff"));
        assert_eq!(got[1], PathBuf::from("/tmp/a b"));
        assert!(create_folder(Path::new("/tmp"), "bad/name").is_err());
    }
}
