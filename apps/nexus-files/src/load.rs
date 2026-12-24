//! Filling a tab: a folder, the trash, recent files or a search. All of it off
//! the thread that draws, so a slow or dead network never freezes the window.

use crate::app::{Files, Msg};
use crate::tab::{Item, Place};
use iced::Task;
use iced::futures::channel::mpsc::{UnboundedSender, unbounded};
use nexus_app::Cx;
use nexus_fs::{Env, watch};
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// A search stops after this many finds.
const MOST_FOUND: usize = 5000;

#[derive(Debug, Clone)]
pub enum Loaded {
    Some(Arc<Vec<Item>>),
    Done,
    Failed(String),
    /// Names that changed, with what each is now.
    Changed(Arc<Vec<(OsString, Option<nexus_fs::Entry>)>>),
    Reread,
    Gone,
}

fn trash_items(env: &Env) -> Vec<Item> {
    nexus_fs::trash::list(env)
        .into_iter()
        .filter_map(|t| {
            let mut entry = nexus_fs::entry::stat(&t.file)?;
            entry.name = t.orig.file_name()?.to_owned();
            // When it was thrown away is what matters here.
            if let Ok(d) = chrono::NaiveDateTime::parse_from_str(&t.date, "%Y-%m-%dT%H:%M:%S")
                && let Some(d) = d.and_local_timezone(chrono::Local).single()
            {
                entry.mtime = d.timestamp();
            }
            let mut item = Item::new(entry, t.file.clone());
            item.note = t
                .orig
                .parent()
                .map_or_else(String::new, |p| p.display().to_string());
            item.trashed = Some(Box::new(t));
            Some(item)
        })
        .collect()
}

pub fn recent_file(env: &Env) -> PathBuf {
    env.data_home.join("recently-used.xbel")
}

/// The files of `recently-used.xbel`, newest first.
pub fn parse_recent(text: &str) -> Vec<PathBuf> {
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
            let path = crate::uri::path(attr(tag, "href")?.as_bytes())?;
            let when = attr(tag, "modified")
                .or_else(|| attr(tag, "added"))
                .unwrap_or_default();
            Some((when, path))
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0));
    let mut seen = std::collections::HashSet::new();
    found
        .into_iter()
        .filter(|f| seen.insert(f.1.clone()))
        .map(|f| f.1)
        .take(100)
        .collect()
}

fn item_at(path: &Path) -> Option<Item> {
    let mut item = Item::new(nexus_fs::entry::stat(path)?, path.to_owned());
    item.note = path
        .parent()
        .map_or_else(String::new, |p| p.display().to_string());
    Some(item)
}

/// Whether the text is in the file. Only small files that look like text.
fn holds(path: &Path, needle: &str) -> bool {
    let Ok(f) = std::fs::File::open(path) else {
        return false;
    };
    if !f.metadata().is_ok_and(|m| m.is_file() && m.len() < 4 << 20) {
        return false;
    }
    let mut data = Vec::new();
    if f.take(4 << 20).read_to_end(&mut data).is_err() || data.contains(&0) {
        return false;
    }
    String::from_utf8_lossy(&data)
        .to_lowercase()
        .contains(needle)
}

/// What a search asks: the words of a name, and filters typed with them
/// (`type:picture`, `size:>10mb`, `date:week`).
#[derive(Debug, Default, PartialEq)]
pub struct Query {
    pub words: Vec<String>,
    pub kind: Option<String>,
    pub larger: Option<u64>,
    pub smaller: Option<u64>,
    /// Changed within this many days.
    pub days: Option<i64>,
}

impl Query {
    pub fn parse(text: &str) -> Self {
        let mut q = Query::default();
        for word in text.to_lowercase().split_whitespace() {
            let size = |t: &str| {
                let digits: String = t.chars().take_while(char::is_ascii_digit).collect();
                let unit = match &t[digits.len()..] {
                    "kb" | "k" => 1000,
                    "mb" | "m" => 1_000_000,
                    "gb" | "g" => 1_000_000_000,
                    _ => 1,
                };
                digits.parse::<u64>().ok().map(|n| n.saturating_mul(unit))
            };
            if let Some(k) = word.strip_prefix("type:") {
                q.kind = Some(k.to_owned());
            } else if let Some(s) = word.strip_prefix("size:>") {
                q.larger = size(s);
            } else if let Some(s) = word.strip_prefix("size:<") {
                q.smaller = size(s);
            } else if let Some(d) = word.strip_prefix("date:") {
                q.days = match d {
                    "today" => Some(1),
                    "week" => Some(7),
                    "month" => Some(31),
                    "year" => Some(365),
                    d => d.parse().ok(),
                };
            } else {
                q.words.push(word.to_owned());
            }
        }
        q
    }

    /// Everything but the words.
    pub fn filters(&self, e: &nexus_fs::Entry, now: i64) -> bool {
        self.kind.as_ref().is_none_or(|k| {
            crate::types::of(&e.ending(), e.is_dir())
                .0
                .to_lowercase()
                .contains(k)
                || e.ending() == *k
        }) && self.larger.is_none_or(|n| !e.is_dir() && e.size > n)
            && self.smaller.is_none_or(|n| !e.is_dir() && e.size < n)
            && self.days.is_none_or(|d| now - e.mtime <= d * 86_400)
    }

    pub fn name(&self, name: &str) -> bool {
        let name = name.to_lowercase();
        self.words.iter().all(|w| name.contains(w.as_str()))
    }
}

/// Breadth first, so that near things come first. Links are not followed.
fn search(
    base: &Path,
    text: &str,
    contents: bool,
    hidden: bool,
    stop: &AtomicBool,
    send: &dyn Fn(Vec<Item>),
) {
    let q = Query::parse(text);
    let needle = q.words.join(" ");
    let now = chrono::Utc::now().timestamp();
    let mut dirs = std::collections::VecDeque::from([base.to_owned()]);
    let mut found = 0;
    let mut batch = Vec::new();
    let mut sent = std::time::Instant::now();
    while let Some(dir) = dirs.pop_front() {
        let mut here = Vec::new();
        let _ = nexus_fs::list(&dir, stop, |b| here.extend(b));
        for entry in here {
            if stop.load(Ordering::Relaxed) || found >= MOST_FOUND {
                break;
            }
            if entry.hidden() && !hidden {
                continue;
            }
            let path = dir.join(&entry.name);
            // Another disk's trash, a network mount, the system's own trees.
            let skip = crate::app::gvfs(&path)
                || matches!(path.to_str(), Some("/proc" | "/sys" | "/dev" | "/run"));
            if entry.is_dir() && !entry.link && !skip {
                dirs.push_back(path.clone());
            }
            let matches = q.filters(&entry, now)
                && (q.name(&entry.name.to_string_lossy())
                    || (contents && !needle.is_empty() && holds(&path, &needle)));
            if matches {
                let mut item = Item::new(entry, path);
                item.note = dir
                    .strip_prefix(base)
                    .map_or_else(|_| dir.display().to_string(), |p| p.display().to_string());
                batch.push(item);
                found += 1;
            }
        }
        if !batch.is_empty() && (batch.len() > 100 || sent.elapsed().as_millis() > 150) {
            send(std::mem::take(&mut batch));
            sent = std::time::Instant::now();
        }
        if stop.load(Ordering::Relaxed) || found >= MOST_FOUND {
            break;
        }
    }
    send(batch);
}

fn folder(dir: &Path, stop: &AtomicBool, tx: &UnboundedSender<Loaded>) {
    let listed = nexus_fs::list(dir, stop, |batch| {
        let items = batch
            .into_iter()
            .map(|e| {
                let path = dir.join(&e.name);
                Item::new(e, path)
            })
            .collect();
        let _ = tx.unbounded_send(Loaded::Some(Arc::new(items)));
    });
    let _ = tx.unbounded_send(match listed {
        Ok(()) => Loaded::Done,
        Err(e) => Loaded::Failed(nexus_fs::job::words(&e)),
    });
}

impl Files {
    /// Read (again) what tab `i` shows.
    pub fn load(&mut self, i: usize, _cx: &mut Cx<Msg>) -> Task<Msg> {
        let env = self.env.clone();
        let hidden = self.prefs.hidden;
        let looks = match self.tabs[i].place.folder() {
            Some(dir) => self.prefs.views.get(dir).copied(),
            None => None,
        };
        let t = &mut self.tabs[i];
        // Reading the same folder again keeps what is on screen until the end.
        t.begin();
        t.watcher = None;
        t.looks = looks.unwrap_or_else(|| {
            let mut l = match t.place {
                Place::Folder(_) => self.prefs.usual,
                _ => crate::tab::Looks::default(),
            };
            match t.place {
                Place::Trash => {
                    l.mode = crate::geometry::Mode::Details;
                    l.sort = crate::tab::Sort::Modified;
                    l.descending = true;
                }
                Place::Recent | Place::Search { .. } => l.mode = crate::geometry::Mode::Details,
                _ => {}
            }
            l
        });
        let (id, generation, stop) = (t.id, t.generation, t.stop.clone());
        let (tx, rx) = unbounded();
        match t.place.clone() {
            Place::Folder(dir) => {
                if !crate::app::gvfs(&dir) {
                    let watch_tx = tx.clone();
                    let watched = dir.clone();
                    t.watcher = watch::watch(&dir, move |change| {
                        let loaded = if change.gone {
                            Loaded::Gone
                        } else if change.reread || change.names.len() > 100 {
                            Loaded::Reread
                        } else {
                            Loaded::Changed(Arc::new(
                                change
                                    .names
                                    .into_iter()
                                    .map(|n| {
                                        let e = nexus_fs::entry::stat(&watched.join(&n));
                                        (n, e)
                                    })
                                    .collect(),
                            ))
                        };
                        let _ = watch_tx.unbounded_send(loaded);
                    })
                    .ok();
                }
                std::thread::spawn(move || folder(&dir, &stop, &tx));
            }
            Place::Trash => {
                std::thread::spawn(move || {
                    let _ = tx.unbounded_send(Loaded::Some(Arc::new(trash_items(&env))));
                    let _ = tx.unbounded_send(Loaded::Done);
                });
            }
            Place::Recent => {
                std::thread::spawn(move || {
                    let text = std::fs::read_to_string(recent_file(&env)).unwrap_or_default();
                    let items = parse_recent(&text)
                        .iter()
                        .filter_map(|p| item_at(p))
                        .collect();
                    let _ = tx.unbounded_send(Loaded::Some(Arc::new(items)));
                    let _ = tx.unbounded_send(Loaded::Done);
                });
            }
            Place::Computer => {
                t.all.clear();
                t.view.clear();
                t.loading = false;
                return Task::none();
            }
            Place::Search { base, query } => {
                let contents = self.search_contents;
                std::thread::spawn(move || {
                    search(&base, &query, contents, hidden, &stop, &|items| {
                        let _ = tx.unbounded_send(Loaded::Some(Arc::new(items)));
                    });
                    let _ = tx.unbounded_send(Loaded::Done);
                });
            }
        }
        Task::run(rx, move |l| Msg::Loaded(id, generation, l))
    }

    pub fn loaded(&mut self, tab: u64, generation: u64, loaded: Loaded, cx: &mut Cx<Msg>) {
        let hidden = self.prefs.hidden;
        let Some(i) = self
            .tabs
            .iter()
            .position(|t| t.id == tab && t.generation == generation)
        else {
            return;
        };
        let env_home = self.env.home.clone();
        let t = &mut self.tabs[i];
        match loaded {
            Loaded::Some(items) => {
                // The first batch of a fresh read replaces the old list.
                if t.loading {
                    t.pending_clear();
                }
                t.all.extend(Arc::unwrap_or_clone(items));
                t.arrange(hidden);
            }
            Loaded::Done => {
                if t.loading {
                    t.pending_clear();
                }
                t.loading = false;
                t.arrange(hidden);
                t.wanted.clear();
                if i == self.active
                    && let Some(f) = self.tabs[i].focus
                {
                    self.show_item(f);
                }
            }
            Loaded::Failed(why) => {
                t.loading = false;
                t.all.clear();
                t.error = Some(why);
                t.arrange(hidden);
            }
            Loaded::Changed(changes) => {
                let Some(dir) = t.place.folder().map(Path::to_owned) else {
                    return;
                };
                for (name, entry) in changes.iter() {
                    let at = t.all.iter().position(|x| &x.entry.name == name);
                    match (at, entry) {
                        (Some(n), Some(e)) => t.all[n].entry = e.clone(),
                        (Some(n), None) => {
                            // Indices in `view` go stale: arrange() below.
                            let gone = t.all[n].path.clone();
                            let keep: Vec<PathBuf> =
                                t.paths().into_iter().filter(|p| *p != gone).collect();
                            t.selected.clear();
                            t.focus = None;
                            t.all.remove(n);
                            t.view.clear();
                            t.arrange(hidden);
                            t.select_paths(&keep);
                        }
                        (None, Some(e)) => t.all.push(Item::new(e.clone(), dir.join(name))),
                        (None, None) => {}
                    }
                }
                t.arrange(hidden);
                self.want_thumbs();
            }
            Loaded::Reread => {
                // The watcher and the list are renewed together.
                let task = self.load(i, cx);
                self.queued.push(task);
            }
            Loaded::Gone => {
                if let Some(dir) = t.place.folder() {
                    let there = dir
                        .ancestors()
                        .find(|p| p.is_dir())
                        .map_or(env_home, Path::to_owned);
                    t.place = Place::Folder(there);
                    t.all.clear();
                    t.view.clear();
                    t.selected.clear();
                    t.focus = None;
                    cx.toast("The folder was removed or moved");
                    let task = self.load(i, cx);
                    self.queued.push(task);
                }
            }
        }
        if i == self.active {
            self.want_thumbs();
        }
    }

    /// Searching while typing, in this folder and below.
    pub fn search(&mut self, text: String, contents: bool, cx: &mut Cx<Msg>) -> Task<Msg> {
        self.search_text.clone_from(&text);
        self.search_contents = contents;
        let base = match &self.tab().place {
            Place::Folder(p) => p.clone(),
            Place::Search { base, .. } => base.clone(),
            _ => self.env.home.clone(),
        };
        if text.trim().is_empty() {
            if matches!(self.tab().place, Place::Search { .. }) {
                let t = self.tab_mut();
                t.back.pop();
                t.place = Place::Folder(base);
                t.all.clear();
                t.view.clear();
                t.selected.clear();
                t.focus = None;
                return self.load(self.active, cx);
            }
            return Task::none();
        }
        let t = self.tab_mut();
        if !matches!(t.place, Place::Search { .. }) {
            t.back.push(t.place.clone());
            t.forward.clear();
        }
        t.place = Place::Search { base, query: text };
        t.all.clear();
        t.view.clear();
        t.groups.clear();
        t.selected.clear();
        t.focus = None;
        t.scroll = 0.0;
        self.load(self.active, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_and_queries() {
        let x = r#"<xbel><bookmark href="file:///a%20b" modified="2026-01-01T00:00:00Z">
            </bookmark><bookmark href="file:///c" modified="2026-02-01T00:00:00Z"/>
            <bookmark href="http://x" modified="2027"/></xbel>"#;
        assert_eq!(
            parse_recent(x),
            [PathBuf::from("/c"), PathBuf::from("/a b")]
        );
        let q = Query::parse("Rep type:pdf size:>2mb date:week 2026");
        assert_eq!(q.words, ["rep", "2026"]);
        assert_eq!((q.larger, q.days), (Some(2_000_000), Some(7)));
        assert!(q.name("2026 Report.pdf") && !q.name("2025 report"));
    }
}
