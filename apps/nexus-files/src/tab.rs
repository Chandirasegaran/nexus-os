//! One tab: where it is, what it shows, what is selected.

use crate::geometry::{Geometry, Group, Mode};
use crate::types;
use nexus_fs::name::natural;
use nexus_fs::trash::Trashed;
use nexus_fs::{Entry, SortBy, watch::Watcher};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    Folder(PathBuf),
    Trash,
    Recent,
    Computer,
    Search { base: PathBuf, query: String },
}

impl Place {
    pub fn folder(&self) -> Option<&Path> {
        match self {
            Place::Folder(p) => Some(p),
            _ => None,
        }
    }

    pub fn title(&self, home: &Path) -> String {
        match self {
            Place::Folder(p) if p == home => "Home".into(),
            Place::Folder(p) => p
                .file_name()
                .map_or_else(|| "This computer".into(), nexus_fs::name::shown),
            Place::Trash => "Trash".into(),
            Place::Recent => "Recent".into(),
            Place::Computer => "Disks".into(),
            Place::Search { query, .. } => format!("Search: {query}"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Item {
    pub entry: Entry,
    pub path: PathBuf,
    /// Where it was, or where it was found.
    pub note: String,
    pub trashed: Option<Box<Trashed>>,
}

impl Item {
    pub fn new(entry: Entry, path: PathBuf) -> Self {
        Item {
            entry,
            path,
            note: String::new(),
            trashed: None,
        }
    }

    pub fn shown(&self) -> String {
        nexus_fs::name::shown(&self.entry.name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GroupBy {
    #[default]
    None,
    Name,
    Modified,
    Type,
    Size,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Sort {
    #[default]
    Name,
    Modified,
    Type,
    Size,
}

impl Sort {
    pub fn by(self) -> SortBy {
        match self {
            Sort::Name => SortBy::Name,
            Sort::Modified => SortBy::Modified,
            Sort::Type => SortBy::Type,
            Sort::Size => SortBy::Size,
        }
    }
}

/// How one folder is looked at.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Looks {
    pub mode: Mode,
    pub sort: Sort,
    pub descending: bool,
    pub group: GroupBy,
}

impl Default for Looks {
    fn default() -> Self {
        Looks {
            mode: Mode::Large,
            sort: Sort::Name,
            descending: false,
            group: GroupBy::None,
        }
    }
}

/// A number for the group and its words.
fn group_key(item: &Item, by: GroupBy, today: i64) -> (i64, String) {
    let e = &item.entry;
    match by {
        GroupBy::None => (0, String::new()),
        GroupBy::Name => {
            let c = e
                .name
                .to_string_lossy()
                .chars()
                .next()
                .unwrap_or(' ')
                .to_uppercase()
                .next()
                .unwrap_or(' ');
            match c {
                '0'..='9' => (1, "0-9".into()),
                c if c.is_alphabetic() => (i64::from(u32::from(c)), c.to_string()),
                _ => (0, "Other".into()),
            }
        }
        GroupBy::Modified => {
            let age = today - e.mtime.div_euclid(86_400);
            match age {
                i64::MIN..=0 => (0, "Today".into()),
                1 => (1, "Yesterday".into()),
                2..=7 => (2, "This week".into()),
                8..=31 => (3, "This month".into()),
                32..=365 => (4, "This year".into()),
                _ => (5, "Older".into()),
            }
        }
        GroupBy::Type => {
            let words = types::of(&e.ending(), e.is_dir()).0;
            (if e.is_dir() { 0 } else { 1 }, words)
        }
        GroupBy::Size => match e.size {
            _ if e.is_dir() => (0, "Folders".into()),
            0..=16_000 => (1, "Tiny".into()),
            16_001..=1_000_000 => (2, "Small".into()),
            1_000_001..=128_000_000 => (3, "Medium".into()),
            _ => (4, "Large".into()),
        },
    }
}

pub struct Tab {
    pub id: u64,
    pub place: Place,
    pub back: Vec<Place>,
    pub forward: Vec<Place>,
    pub all: Vec<Item>,
    /// What is shown, in order: indices into `all`.
    pub view: Vec<u32>,
    pub groups: Vec<Group>,
    /// Indices into `view`.
    pub selected: BTreeSet<usize>,
    pub focus: Option<usize>,
    pub anchor: usize,
    pub scroll: f32,
    pub looks: Looks,
    /// Counts the reads, so that a late answer for an old folder is dropped.
    pub generation: u64,
    pub loading: bool,
    pub stop: Arc<AtomicBool>,
    pub watcher: Option<Watcher>,
    pub error: Option<String>,
    /// Typed letters, to jump to a name.
    pub typed: (String, Option<Instant>),
    /// To be selected once it appears.
    pub wanted: HashSet<OsString>,
    /// What was selected before a new read of the same folder.
    again: Vec<PathBuf>,
    again_done: bool,
}

impl Tab {
    pub fn new(id: u64, place: Place) -> Self {
        Tab {
            id,
            place,
            back: Vec::new(),
            forward: Vec::new(),
            all: Vec::new(),
            view: Vec::new(),
            groups: Vec::new(),
            selected: BTreeSet::new(),
            focus: None,
            anchor: 0,
            scroll: 0.0,
            looks: Looks::default(),
            generation: 0,
            loading: false,
            stop: Arc::default(),
            watcher: None,
            error: None,
            typed: (String::new(), None),
            wanted: HashSet::new(),
            again: Vec::new(),
            again_done: false,
        }
    }

    pub fn len(&self) -> usize {
        self.view.len()
    }

    pub fn item(&self, i: usize) -> Option<&Item> {
        self.view.get(i).map(|&n| &self.all[n as usize])
    }

    pub fn chosen(&self) -> impl Iterator<Item = &Item> {
        self.selected.iter().filter_map(|&i| self.item(i))
    }

    pub fn paths(&self) -> Vec<PathBuf> {
        self.chosen().map(|i| i.path.clone()).collect()
    }

    pub fn geometry(&self, zoom: f32, width: f32) -> Geometry {
        Geometry::new(self.looks.mode, zoom, width, self.len(), &self.groups)
    }

    /// Forget the folder shown, for another or the same one read again.
    pub fn begin(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.stop = Arc::default();
        self.generation += 1;
        self.loading = true;
        self.again_done = false;
        self.error = None;
    }

    /// The new read has begun to arrive: the old list goes.
    pub fn pending_clear(&mut self) {
        if !self.again_done {
            self.again = self.paths();
            self.all.clear();
            self.view.clear();
            self.selected.clear();
            self.focus = None;
            self.again_done = true;
        }
    }

    pub fn select_paths(&mut self, paths: &[PathBuf]) {
        let set: HashSet<&PathBuf> = paths.iter().collect();
        for n in 0..self.view.len() {
            if set.contains(&self.all[self.view[n] as usize].path) {
                self.selected.insert(n);
                self.focus.get_or_insert(n);
            }
        }
    }

    /// Filter, sort and group what there is, keeping the selection.
    pub fn arrange(&mut self, hidden: bool) {
        let mut chosen: HashSet<PathBuf> = self.chosen().map(|i| i.path.clone()).collect();
        let focused = self
            .focus
            .and_then(|i| self.item(i))
            .map(|i| i.path.clone());
        let looks = self.looks;
        let today = chrono::Utc::now().timestamp().div_euclid(86_400);
        let all = &self.all;
        self.view = (0..all.len() as u32)
            .filter(|&i| hidden || !all[i as usize].entry.hidden())
            .collect();
        // The order of `Recent` and of a search is its own.
        let ordered = matches!(self.place, Place::Recent);
        if !ordered {
            self.view.sort_by_cached_key(|&i| {
                let item = &all[i as usize];
                let e = &item.entry;
                let group = group_key(item, looks.group, today);
                let number = match looks.sort {
                    Sort::Modified => e.mtime,
                    Sort::Size => e.size.min(i64::MAX as u64) as i64,
                    _ => 0,
                };
                let ending = if looks.sort == Sort::Type {
                    e.ending()
                } else {
                    String::new()
                };
                SortKey {
                    group,
                    file: !e.is_dir(),
                    number,
                    ending,
                    name: e.name.to_string_lossy().into_owned(),
                    reverse: looks.descending,
                }
            });
        }
        self.groups.clear();
        if looks.group != GroupBy::None && !ordered {
            for (n, &i) in self.view.iter().enumerate() {
                let label = group_key(&all[i as usize], looks.group, today).1;
                match self.groups.last_mut() {
                    Some(g) if g.label == label => g.count += 1,
                    _ => self.groups.push(Group {
                        label,
                        first: n,
                        count: 1,
                    }),
                }
            }
        }
        if !self.wanted.is_empty() {
            let found: Vec<_> = self
                .view
                .iter()
                .map(|&i| &all[i as usize])
                .filter(|i| self.wanted.contains(&i.entry.name))
                .map(|i| i.path.clone())
                .collect();
            if !found.is_empty() {
                for p in &found {
                    self.wanted.remove(p.file_name().unwrap_or_default());
                }
                chosen = found.into_iter().collect();
            }
        }
        if !self.again.is_empty() {
            chosen.extend(self.again.iter().cloned());
            if !self.loading {
                self.again.clear();
            }
        }
        self.selected.clear();
        self.focus = None;
        if !chosen.is_empty() || focused.is_some() {
            for n in 0..self.view.len() {
                let path = &self.all[self.view[n] as usize].path;
                if chosen.contains(path) {
                    self.selected.insert(n);
                }
                if focused.as_ref() == Some(path) {
                    self.focus = Some(n);
                }
            }
        }
        if self.focus.is_none() {
            self.focus = self.selected.first().copied();
        }
    }

    pub fn select_only(&mut self, i: usize) {
        self.selected = BTreeSet::from([i]);
        self.focus = Some(i);
        self.anchor = i;
    }

    /// A click or an arrow with Ctrl and Shift as held.
    pub fn choose(&mut self, i: usize, ctrl: bool, shift: bool) {
        if shift {
            let (a, b) = (self.anchor.min(i), self.anchor.max(i));
            if !ctrl {
                self.selected.clear();
            }
            self.selected
                .extend(a..=b.min(self.len().saturating_sub(1)));
            self.focus = Some(i);
        } else if ctrl {
            if !self.selected.remove(&i) {
                self.selected.insert(i);
            }
            self.focus = Some(i);
            self.anchor = i;
        } else {
            self.select_only(i);
        }
    }

    pub fn clear(&mut self) {
        self.selected.clear();
    }

    /// The next thing, after the focus, whose name begins with what was typed.
    pub fn jump(&mut self, more: &str) -> Option<usize> {
        let fresh = self.typed.1.is_none_or(|t| t.elapsed().as_millis() > 900);
        if fresh {
            self.typed.0.clear();
        }
        self.typed.0.push_str(&more.to_lowercase());
        self.typed.1 = Some(Instant::now());
        let n = self.len();
        let start = self.focus.unwrap_or(n.saturating_sub(1));
        // A first letter typed again moves on; a longer word may stay.
        let skip = usize::from(self.typed.0.chars().count() == 1 || self.focus.is_none());
        let found = (0..n).map(|k| (start + k + skip) % n.max(1)).find(|&i| {
            self.item(i)
                .is_some_and(|item| item.shown().to_lowercase().starts_with(&self.typed.0))
        })?;
        self.select_only(found);
        Some(found)
    }
}

#[derive(PartialEq, Eq)]
struct SortKey {
    group: (i64, String),
    file: bool,
    number: i64,
    ending: String,
    name: String,
    reverse: bool,
}

impl Ord for SortKey {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        let inner = self
            .number
            .cmp(&o.number)
            .then_with(|| self.ending.cmp(&o.ending))
            .then_with(|| natural(&self.name, &o.name));
        self.group
            .cmp(&o.group)
            // Folders stay first, whichever way round.
            .then(self.file.cmp(&o.file))
            .then(if self.reverse { inner.reverse() } else { inner })
    }
}

impl PartialOrd for SortKey {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(names: &[(&str, bool, u64)]) -> Tab {
        let mut t = Tab::new(1, Place::Folder("/x".into()));
        t.all = names
            .iter()
            .map(|&(n, dir, size)| {
                let entry = Entry {
                    name: n.into(),
                    kind: if dir {
                        nexus_fs::Kind::Folder
                    } else {
                        nexus_fs::Kind::File
                    },
                    link: false,
                    size,
                    mtime: 0,
                    mode: 0o644,
                    uid: 0,
                };
                Item::new(entry, Path::new("/x").join(n))
            })
            .collect();
        t.arrange(false);
        t
    }

    fn names(t: &Tab) -> Vec<String> {
        (0..t.len()).map(|i| t.item(i).unwrap().shown()).collect()
    }

    #[test]
    fn sorting_keeps_selection_and_folders_first() {
        let mut t = tab(&[
            ("b", false, 5),
            ("a", false, 9),
            (".h", false, 1),
            ("z", true, 0),
        ]);
        assert_eq!(names(&t), ["z", "a", "b"]);
        t.select_only(2);
        t.looks.sort = Sort::Size;
        t.looks.descending = true;
        t.arrange(true);
        assert_eq!(names(&t), ["z", "a", "b", ".h"]);
        assert_eq!(t.paths(), [PathBuf::from("/x/b")]);
    }

    #[test]
    fn choosing_ranges_and_typing() {
        let mut t = tab(&[
            ("apple", false, 0),
            ("avocado", false, 0),
            ("banana", false, 0),
        ]);
        t.select_only(0);
        t.choose(2, false, true);
        assert_eq!(t.selected.len(), 3);
        t.choose(1, true, false);
        assert_eq!(t.selected.len(), 2);
        t.focus = None;
        assert_eq!(t.jump("a"), Some(0));
        assert_eq!(t.jump("v"), Some(1));
    }
}
