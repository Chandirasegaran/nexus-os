//! Names of the files under `$HOME`, for search. Hidden and generated
//! directories are left out, inotify keeps it fresh, and its size is bounded.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};

/// Most names kept, and most directories watched.
const NAMES: usize = 200_000;
const WATCHES: usize = 16_000;
/// Directories full of generated files.
const IGNORED: [&str; 5] = [
    "node_modules",
    "target",
    "__pycache__",
    "venv",
    "site-packages",
];

#[derive(Debug, Clone, PartialEq, Eq)]
struct Name {
    name: Box<str>,
    dir: bool,
}

#[derive(Debug, Default)]
pub struct Index {
    /// Each directory's content, by path.
    dirs: BTreeMap<PathBuf, Vec<Name>>,
    count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub path: PathBuf,
    pub dir: bool,
    pub score: u32,
}

fn skip(name: &str, path: &Path, dir: bool) -> bool {
    name.starts_with('.')
        || (dir && (IGNORED.contains(&name) || path.join("CACHEDIR.TAG").exists()))
}

/// The entries of one directory. Links are listed but never followed.
fn read(dir: &Path) -> Vec<Name> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let is_dir = e.file_type().ok()?.is_dir();
            (!skip(&name, &e.path(), is_dir)).then(|| Name {
                name: name.into(),
                dir: is_dir,
            })
        })
        .collect()
}

impl Index {
    /// Read `dir` again, and any directory in it that is new. Returns the
    /// directories added, for watching.
    pub fn refresh(&mut self, dir: &Path) -> Vec<PathBuf> {
        let mut added = Vec::new();
        let mut queue = vec![(dir.to_owned(), true)];
        while let Some((dir, again)) = queue.pop() {
            if !again && self.dirs.contains_key(&dir) {
                continue;
            }
            if !dir.is_dir() {
                self.remove(&dir);
                continue;
            }
            let names = read(&dir);
            let old = self.dirs.remove(&dir);
            if let Some(old) = &old {
                self.count -= old.len();
                for gone in old.iter().filter(|o| o.dir && !names.contains(o)) {
                    self.remove(&dir.join(&*gone.name));
                }
            } else {
                added.push(dir.clone());
            }
            let room = NAMES.saturating_sub(self.count);
            let names: Vec<Name> = names.into_iter().take(room).collect();
            self.count += names.len();
            queue.extend(
                names
                    .iter()
                    .filter(|n| n.dir)
                    .map(|n| (dir.join(&*n.name), false)),
            );
            self.dirs.insert(dir, names);
        }
        added
    }

    /// Forget a directory and all below it.
    fn remove(&mut self, dir: &Path) {
        let below: Vec<PathBuf> = self
            .dirs
            .range(dir.to_owned()..)
            .take_while(|(p, _)| p.starts_with(dir))
            .map(|(p, _)| p.clone())
            .collect();
        for p in below {
            if let Some(names) = self.dirs.remove(&p) {
                self.count -= names.len();
            }
        }
    }

    pub fn len(&self) -> usize {
        self.count
    }

    /// The best `limit` names containing `query`: a name that starts with it
    /// first, then a word that does, shorter names before longer.
    pub fn search(&self, query: &str, limit: usize) -> Vec<Found> {
        let q = query.to_lowercase();
        if q.is_empty() || limit == 0 {
            return Vec::new();
        }
        let mut best: Vec<(u32, usize, &Path, &Name)> = Vec::with_capacity(limit + 1);
        let mut lower = String::new();
        for (dir, names) in &self.dirs {
            for n in names {
                lower.clear();
                if n.name.is_ascii() {
                    lower.push_str(&n.name);
                    lower.make_ascii_lowercase();
                } else {
                    lower.push_str(&n.name.to_lowercase());
                }
                let Some(at) = lower.find(&q) else { continue };
                let score = if at == 0 {
                    3
                } else if lower[..at].ends_with([' ', '-', '_', '.', '(']) {
                    2
                } else {
                    1
                };
                let rank = (u32::MAX - score, n.name.len());
                if best.len() == limit && best.last().is_some_and(|b| (b.0, b.1) <= rank) {
                    continue;
                }
                let i = best.partition_point(|b| (b.0, b.1) <= rank);
                best.insert(i, (rank.0, rank.1, dir, n));
                best.truncate(limit);
            }
        }
        best.into_iter()
            .map(|(inverse, _, dir, n)| Found {
                path: dir.join(&*n.name),
                dir: n.dir,
                score: u32::MAX - inverse,
            })
            .collect()
    }
}

pub type Shared = Arc<RwLock<Index>>;

/// Read `root` on a thread and keep watching it. `changed` is called after
/// the first reading and after every change.
pub fn start(root: PathBuf, changed: impl Fn() + Send + 'static) -> Shared {
    let shared = Shared::default();
    let index = shared.clone();
    std::thread::Builder::new()
        .name("file-index".into())
        .spawn(move || {
            if let Err(err) = watch(&root, &index, &changed) {
                eprintln!("nexus-shell: file index is not kept up to date: {err}");
            }
        })
        .map(drop)
        .unwrap_or_else(|err| eprintln!("nexus-shell: no file index: {err}"));
    shared
}

fn watch(root: &Path, index: &Shared, changed: &dyn Fn()) -> std::io::Result<()> {
    use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};
    use std::collections::{BTreeSet, HashMap};
    let fd = inotify::init(CreateFlags::CLOEXEC)?;
    let mut watched: HashMap<i32, PathBuf> = HashMap::new();
    let add = |watched: &mut HashMap<i32, PathBuf>, dirs: Vec<PathBuf>| {
        for dir in dirs {
            if watched.len() >= WATCHES {
                break;
            }
            let flags = WatchFlags::CREATE
                | WatchFlags::DELETE
                | WatchFlags::MOVED_FROM
                | WatchFlags::MOVED_TO
                | WatchFlags::ONLYDIR
                | WatchFlags::DONT_FOLLOW;
            if let Ok(wd) = inotify::add_watch(&fd, &dir, flags) {
                watched.insert(wd, dir);
            }
        }
    };
    let first = index
        .write()
        .map_err(|_| std::io::Error::other("poisoned"))?
        .refresh(root);
    add(&mut watched, first);
    changed();
    let mut buffer = [std::mem::MaybeUninit::uninit(); 8192];
    let mut reader = inotify::Reader::new(&fd, &mut buffer);
    loop {
        let mut dirty = BTreeSet::new();
        loop {
            match reader.next() {
                Ok(event) => {
                    let wd = event.wd();
                    if event.events().contains(ReadFlags::IGNORED) {
                        watched.remove(&wd);
                    } else if event.events().contains(ReadFlags::QUEUE_OVERFLOW) {
                        dirty.extend(watched.values().cloned());
                    } else if let Some(dir) = watched.get(&wd) {
                        dirty.insert(dir.clone());
                    }
                }
                Err(rustix::io::Errno::INTR) => continue,
                Err(err) => return Err(err.into()),
            }
            if reader.is_buffer_empty() {
                break;
            }
        }
        if dirty.is_empty() {
            continue;
        }
        let mut new = Vec::new();
        if let Ok(mut index) = index.write() {
            for dir in dirty {
                new.extend(index.refresh(&dir));
            }
        }
        add(&mut watched, new);
        changed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nexus-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn skips_hidden_and_generated_and_follows_changes() {
        let root = temp("index");
        for d in [".secret", "node_modules", "docs/old"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        for f in [
            ".secret/notes",
            "node_modules/notes",
            "docs/old/My notes.txt",
            "notes.md",
            "footnotes",
        ] {
            std::fs::write(root.join(f), "").unwrap();
        }
        let mut i = Index::default();
        i.refresh(&root);
        let names = |i: &Index, q: &str| -> Vec<String> {
            i.search(q, 5)
                .iter()
                .map(|f| f.path.file_name().unwrap().to_string_lossy().into_owned())
                .collect()
        };
        assert_eq!(
            names(&i, "NOTES"),
            ["notes.md", "My notes.txt", "footnotes"]
        );
        std::fs::remove_dir_all(root.join("docs")).unwrap();
        i.refresh(&root);
        assert_eq!(names(&i, "notes"), ["notes.md", "footnotes"]);
        assert_eq!(i.len(), 2);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn fifty_thousand_files_are_searched_in_under_50_ms() {
        let root = temp("index-big");
        for d in 0..500 {
            let dir = root.join(format!("project-{d}"));
            std::fs::create_dir(&dir).unwrap();
            for f in 0..100 {
                std::fs::File::create(dir.join(format!("report-{d}-{f}.txt"))).unwrap();
            }
        }
        let mut i = Index::default();
        let start = std::time::Instant::now();
        i.refresh(&root);
        println!("indexed {} names in {:?}", i.len(), start.elapsed());
        assert!(i.len() >= 50_000);
        let mut worst = std::time::Duration::ZERO;
        for q in ["r", "report", "report-499-99", "7-7", "nothing at all"] {
            let start = std::time::Instant::now();
            let found = i.search(q, 6);
            let took = start.elapsed();
            println!("search {q:?}: {} hits in {took:?}", found.len());
            worst = worst.max(took);
        }
        std::fs::remove_dir_all(root).unwrap();
        assert!(worst.as_millis() < 50, "{worst:?}");
    }
}
