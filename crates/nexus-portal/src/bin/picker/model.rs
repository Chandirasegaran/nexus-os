//! Pure file-picker state, sorting, filtering, selection and navigation.
//! Contains no `iced` types so every rule can be unit tested directly.

use crate::error::PickerError;
use crate::filter::matches_filter;
use crate::kinds;
use crate::store::SortBy;
use nexus_fs::Entry;
use nexus_fs::name::natural;
use nexus_portal::picker::{Filter, PickerMode, PickerRequest, os_from_bytes};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    Folder(PathBuf),
    Recent,
    Search { base: PathBuf, query: String },
}

impl Location {
    pub fn folder(&self) -> Option<&Path> {
        match self {
            Self::Folder(p) => Some(p),
            Self::Recent | Self::Search { .. } => None,
        }
    }

    pub fn title(&self, home: &Path) -> String {
        match self {
            Self::Folder(p) if p == home => "Home".into(),
            Self::Folder(p) => p
                .file_name()
                .map_or_else(|| "System".into(), nexus_fs::name::shown),
            Self::Recent => "Recent".into(),
            Self::Search { query, .. } => format!("Search: {query}"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct PickerItem {
    pub entry: Entry,
    pub path: PathBuf,
    pub display_name: String,
    pub note: String,
    pub selectable: bool,
}

impl PickerItem {
    pub fn new(entry: Entry, path: PathBuf, note: String) -> Self {
        let display_name = nexus_fs::name::shown(&entry.name);
        Self {
            entry,
            path,
            display_name,
            note,
            selectable: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crumb {
    pub label: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmOutcome {
    Navigate(PathBuf),
    Accept(Vec<PathBuf>),
    AskOverwrite(Vec<PathBuf>),
    Error(PickerError),
}

pub struct PickerModel {
    pub location: Location,
    pub back: Vec<Location>,
    pub forward: Vec<Location>,
    pub all: Vec<PickerItem>,
    pub visible: Vec<usize>,
    pub selected: BTreeSet<usize>,
    /// Preserves exact non-UTF-8 filename bytes when a SaveFile user clicks an entry.
    pub selected_raw_name: Option<(String, OsString)>,
    pub focus: Option<usize>,
    pub anchor: usize,
    pub sort: SortBy,
    pub descending: bool,
    pub hidden: bool,
    pub loading: bool,
    pub error: Option<PickerError>,
    pub generation: u64,
    pub typed: (String, Option<Instant>),
    pub wanted_name: Option<OsString>,
}

impl PickerModel {
    pub fn new(start: PathBuf, sort: SortBy, descending: bool, hidden: bool) -> Self {
        Self {
            location: Location::Folder(start),
            back: Vec::new(),
            forward: Vec::new(),
            all: Vec::new(),
            visible: Vec::new(),
            selected: BTreeSet::new(),
            selected_raw_name: None,
            focus: None,
            anchor: 0,
            sort,
            descending,
            hidden,
            loading: true,
            error: None,
            generation: 1,
            typed: (String::new(), None),
            wanted_name: None,
        }
    }

    pub fn len(&self) -> usize {
        self.visible.len()
    }

    pub fn item(&self, vis_idx: usize) -> Option<&PickerItem> {
        self.visible.get(vis_idx).map(|&i| &self.all[i])
    }

    pub fn chosen(&self) -> impl Iterator<Item = &PickerItem> {
        self.selected.iter().filter_map(|&i| self.item(i))
    }

    pub fn begin_load(&mut self) -> u64 {
        self.generation += 1;
        self.loading = true;
        self.error = None;
        self.all.clear();
        self.visible.clear();
        self.selected.clear();
        self.focus = None;
        self.generation
    }

    pub fn go(&mut self, next: Location) -> Option<u64> {
        if self.location == next {
            return None;
        }
        let old = std::mem::replace(&mut self.location, next);
        self.back.push(old);
        self.forward.clear();
        Some(self.begin_load())
    }

    pub fn back(&mut self) -> Option<u64> {
        let prev = self.back.pop()?;
        let old = std::mem::replace(&mut self.location, prev);
        self.forward.push(old);
        Some(self.begin_load())
    }

    pub fn forward(&mut self) -> Option<u64> {
        let next = self.forward.pop()?;
        let old = std::mem::replace(&mut self.location, next);
        self.back.push(old);
        Some(self.begin_load())
    }

    pub fn up(&mut self) -> Option<u64> {
        let parent = self.location.folder()?.parent()?.to_path_buf();
        self.go(Location::Folder(parent))
    }

    pub fn arrange(&mut self, active_filter: Option<&Filter>, directory_mode: bool) {
        let prev_paths: Vec<PathBuf> = self.chosen().map(|i| i.path.clone()).collect();
        let prev_focus = self
            .focus
            .and_then(|i| self.item(i))
            .map(|i| i.path.clone());
        let hidden = self.hidden;
        let sort = self.sort;
        let desc = self.descending;
        for item in &mut self.all {
            item.selectable = if directory_mode {
                item.entry.is_dir()
            } else {
                item.entry.is_dir() || matches_filter(active_filter, &item.entry)
            };
        }
        self.visible = (0..self.all.len())
            .filter(|&i| {
                let item = &self.all[i];
                (hidden || !item.entry.hidden())
                    && (item.entry.is_dir()
                        || directory_mode
                        || matches_filter(active_filter, &item.entry))
            })
            .collect();
        if !matches!(self.location, Location::Recent) {
            let all = &self.all;
            self.visible
                .sort_by_cached_key(|&i| sort_key(&all[i].entry, sort, desc));
        }
        self.restore_selection(&prev_paths, prev_focus.as_deref());
    }

    fn restore_selection(&mut self, prev_paths: &[PathBuf], prev_focus: Option<&Path>) {
        self.selected.clear();
        self.focus = None;
        let wanted = self.wanted_name.take();
        for (vis_idx, &all_idx) in self.visible.iter().enumerate() {
            let item = &self.all[all_idx];
            if wanted.as_ref() == Some(&item.entry.name) {
                self.selected.insert(vis_idx);
                self.focus = Some(vis_idx);
                self.anchor = vis_idx;
                return;
            }
            if prev_paths.contains(&item.path) && item.selectable {
                self.selected.insert(vis_idx);
            }
            if prev_focus == Some(item.path.as_path()) {
                self.focus = Some(vis_idx);
            }
        }
        if self.focus.is_none() {
            self.focus = self.selected.first().copied();
        }
    }

    pub fn select_only(&mut self, i: usize, directory_mode: bool) {
        self.focus = (i < self.len()).then_some(i);
        self.anchor = i;
        self.selected.clear();
        if let Some(item) = self.item(i)
            && (!directory_mode || item.entry.is_dir())
        {
            self.selected.insert(i);
        }
    }

    pub fn choose(&mut self, i: usize, ctrl: bool, shift: bool, multiple: bool, dir_mode: bool) {
        if i >= self.len() {
            return;
        }
        let fits = |m: &Self, idx: usize| {
            m.item(idx)
                .is_some_and(|x| x.selectable && (!dir_mode || x.entry.is_dir()))
        };
        if shift && multiple {
            let (a, b) = (self.anchor.min(i), self.anchor.max(i));
            let range: Vec<usize> = (a..=b).filter(|&idx| fits(self, idx)).collect();
            if !ctrl {
                self.selected.clear();
            }
            self.selected.extend(range);
            self.focus = Some(i);
        } else if ctrl && multiple {
            let can = fits(self, i);
            if !self.selected.remove(&i) && can {
                self.selected.insert(i);
            }
            self.focus = Some(i);
            self.anchor = i;
        } else {
            self.select_only(i, dir_mode);
        }
    }

    pub fn select_all(&mut self, multiple: bool, dir_mode: bool) {
        if !multiple {
            return;
        }
        self.selected.clear();
        for i in 0..self.len() {
            let ok = self.item(i).is_some_and(|x| {
                if dir_mode {
                    x.entry.is_dir()
                } else {
                    !x.entry.is_dir()
                }
            });
            if ok {
                self.selected.insert(i);
            }
        }
    }

    pub fn jump(&mut self, more: &str, dir_mode: bool) -> Option<usize> {
        let fresh = self.typed.1.is_none_or(|t| t.elapsed().as_millis() > 900);
        if fresh {
            self.typed.0.clear();
        }
        self.typed.0.push_str(&more.to_lowercase());
        self.typed.1 = Some(Instant::now());
        let n = self.len();
        if n == 0 {
            return None;
        }
        let start = self.focus.unwrap_or(n - 1);
        let skip = usize::from(self.typed.0.chars().count() == 1 || self.focus.is_none());
        let found = (0..n).map(|k| (start + k + skip) % n).find(|&i| {
            self.item(i)
                .is_some_and(|item| item.display_name.to_lowercase().starts_with(&self.typed.0))
        })?;
        self.select_only(found, dir_mode);
        Some(found)
    }

    pub fn crumbs(&self, home: &Path) -> Vec<Crumb> {
        match &self.location {
            Location::Folder(dir) => {
                let (mut at, name, rest) = match dir.strip_prefix(home) {
                    Ok(rest) => (home.to_path_buf(), "Home", rest),
                    Err(_) => (
                        PathBuf::from("/"),
                        "System",
                        dir.strip_prefix("/").unwrap_or(dir),
                    ),
                };
                let mut out = vec![Crumb {
                    label: name.to_owned(),
                    path: at.clone(),
                }];
                for part in rest.iter() {
                    at.push(part);
                    out.push(Crumb {
                        label: nexus_fs::name::shown(part),
                        path: at.clone(),
                    });
                }
                out
            }
            Location::Recent => Vec::new(),
            Location::Search { base, .. } => Self::crumbs_for(base, home),
        }
    }

    fn crumbs_for(dir: &Path, home: &Path) -> Vec<Crumb> {
        let m = Self::new(dir.to_path_buf(), SortBy::Name, false, false);
        m.crumbs(home)
    }

    /// What the accept button means now. `kind` is the chosen file type.
    pub fn resolve_confirm(
        &self,
        req: &PickerRequest,
        save_name: &str,
        kind: Option<&Filter>,
    ) -> ConfirmOutcome {
        match &req.mode {
            PickerMode::OpenFile {
                multiple,
                directory: true,
            } => self.confirm_folder(*multiple),
            PickerMode::OpenFile {
                multiple,
                directory: false,
            } => self.confirm_open(*multiple),
            PickerMode::SaveFile { .. } => self.confirm_save(save_name, kind),
            PickerMode::SaveFiles { files } => self.confirm_save_files(files),
        }
    }

    fn confirm_folder(&self, multiple: bool) -> ConfirmOutcome {
        let dirs: Vec<PathBuf> = self
            .chosen()
            .filter(|i| i.entry.is_dir())
            .map(|i| i.path.clone())
            .collect();
        if !dirs.is_empty() {
            return ConfirmOutcome::Accept(if multiple {
                dirs
            } else {
                vec![dirs[0].clone()]
            });
        }
        if let Some(dir) = self.location.folder() {
            return ConfirmOutcome::Accept(vec![dir.to_path_buf()]);
        }
        ConfirmOutcome::Error(PickerError::SavePathInvalid)
    }

    fn confirm_open(&self, multiple: bool) -> ConfirmOutcome {
        let chosen: Vec<&PickerItem> = self.chosen().collect();
        if chosen.len() == 1 && chosen[0].entry.is_dir() {
            return ConfirmOutcome::Navigate(chosen[0].path.clone());
        }
        let files: Vec<PathBuf> = chosen
            .into_iter()
            .filter(|i| !i.entry.is_dir())
            .map(|i| i.path.clone())
            .collect();
        if files.is_empty() {
            ConfirmOutcome::Error(PickerError::NothingSelected)
        } else {
            ConfirmOutcome::Accept(if multiple {
                files
            } else {
                vec![files[0].clone()]
            })
        }
    }

    fn confirm_save(&self, save_name: &str, kind: Option<&Filter>) -> ConfirmOutcome {
        let Some(dir) = self.location.folder() else {
            return ConfirmOutcome::Error(PickerError::SavePathInvalid);
        };
        let trimmed = save_name.trim();
        let file_os = match &self.selected_raw_name {
            Some((shown, raw)) if shown == trimmed => raw.clone(),
            _ => {
                let os = OsString::from(trimmed);
                if let Err(why) = nexus_fs::name::check(&os) {
                    return ConfirmOutcome::Error(PickerError::InvalidName(why));
                }
                os
            }
        };
        let typed = dir.join(&file_os);
        if typed.is_dir() {
            return ConfirmOutcome::Navigate(typed);
        }
        // The ending comes first, so that the question is about the real file.
        let full = os_from_bytes(&kinds::completed(file_os.as_bytes(), kind));
        if let Err(why) = nexus_fs::name::check(&full) {
            return ConfirmOutcome::Error(PickerError::InvalidName(why));
        }
        let target = dir.join(full);
        if target.is_dir() {
            return ConfirmOutcome::Navigate(target);
        }
        if target.symlink_metadata().is_ok() {
            ConfirmOutcome::AskOverwrite(vec![target])
        } else {
            ConfirmOutcome::Accept(vec![target])
        }
    }

    fn confirm_save_files(&self, files: &[Vec<u8>]) -> ConfirmOutcome {
        let dir = match self.confirm_folder(false) {
            ConfirmOutcome::Accept(mut dirs) if !dirs.is_empty() => dirs.remove(0),
            other => return other,
        };
        if files.is_empty() {
            return ConfirmOutcome::Accept(vec![dir]);
        }
        let targets: Vec<PathBuf> = files.iter().map(|f| dir.join(os_from_bytes(f))).collect();
        if targets.iter().any(|p| p.symlink_metadata().is_ok()) {
            ConfirmOutcome::AskOverwrite(targets)
        } else {
            ConfirmOutcome::Accept(targets)
        }
    }
}

#[derive(PartialEq, Eq)]
struct Key {
    file: bool,
    number: i64,
    ending: String,
    name: String,
    reverse: bool,
}

impl Ord for Key {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        let inner = self
            .number
            .cmp(&o.number)
            .then_with(|| self.ending.cmp(&o.ending))
            .then_with(|| natural(&self.name, &o.name));
        self.file
            .cmp(&o.file)
            .then(if self.reverse { inner.reverse() } else { inner })
    }
}

impl PartialOrd for Key {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}

fn sort_key(e: &Entry, sort: SortBy, reverse: bool) -> Key {
    Key {
        file: !e.is_dir(),
        number: match sort {
            SortBy::Modified => e.mtime,
            SortBy::Size => e.size.min(i64::MAX as u64) as i64,
            _ => 0,
        },
        ending: if sort == SortBy::Type {
            e.ending()
        } else {
            String::new()
        },
        name: e.name.to_string_lossy().into_owned(),
        reverse,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_fs::Kind;
    use nexus_portal::picker::{FilterKind, FilterRule};

    fn req(mode: PickerMode) -> PickerRequest {
        PickerRequest {
            mode,
            app_key: "test".into(),
            app_name: "Test".into(),
            parent_window: None,
            title: "Test".into(),
            accept_label: "Open".into(),
            current_folder: None,
            filters: Vec::new(),
            current_filter: None,
            choices: Vec::new(),
        }
    }

    fn item(dir: &Path, name: &[u8], is_dir: bool) -> PickerItem {
        let os = std::ffi::OsStr::from_bytes(name);
        let entry = Entry {
            name: os.to_owned(),
            kind: if is_dir { Kind::Folder } else { Kind::File },
            link: false,
            size: 42,
            mtime: 100,
            mode: 0o644,
            uid: 0,
        };
        PickerItem::new(entry, dir.join(os), String::new())
    }

    #[test]
    fn filters_hidden_jump_and_non_utf8_selection() {
        let dir = PathBuf::from("/tmp");
        let mut m = PickerModel::new(dir.clone(), SortBy::Name, false, false);
        m.all = vec![
            item(&dir, b"Docs", true),
            item(&dir, b".secret.txt", false),
            item(&dir, b"alpha.png", false),
            item(&dir, b"bad\xff.png", false),
            item(&dir, b"notes.txt", false),
        ];
        let png = Filter {
            name: "PNG".into(),
            rules: vec![FilterRule {
                kind: FilterKind::Glob,
                pattern: "*.png".into(),
            }],
        };
        m.arrange(Some(&png), false);
        assert_eq!(m.len(), 3);
        assert_eq!(m.jump("b", false), Some(2));
        assert_eq!(m.item(2).unwrap().entry.name.as_bytes(), b"bad\xff.png");
        m.hidden = true;
        m.arrange(None, false);
        assert_eq!(m.len(), 5);
    }

    #[test]
    fn save_overwrite_and_folder_confirmation() {
        let base = std::env::temp_dir().join(format!("nexus-picker-model-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let existing = base.join("report.txt");
        std::fs::write(&existing, b"hi").unwrap();
        let m = PickerModel::new(base.clone(), SortBy::Name, false, false);
        let r_save = req(PickerMode::SaveFile {
            current_name: "report.txt".into(),
        });
        assert_eq!(
            m.resolve_confirm(&r_save, "report.txt", None),
            ConfirmOutcome::AskOverwrite(vec![existing.clone()])
        );
        assert_eq!(
            m.resolve_confirm(&r_save, "fresh.txt", None),
            ConfirmOutcome::Accept(vec![base.join("fresh.txt")])
        );
        let png = Filter {
            name: "PNG".into(),
            rules: vec![FilterRule {
                kind: FilterKind::Glob,
                pattern: "*.png".into(),
            }],
        };
        std::fs::write(base.join("shot.png"), b"x").unwrap();
        assert_eq!(
            m.resolve_confirm(&r_save, "shot", Some(&png)),
            ConfirmOutcome::AskOverwrite(vec![base.join("shot.png")])
        );
        let r_dir = req(PickerMode::OpenFile {
            multiple: false,
            directory: true,
        });
        assert_eq!(
            m.resolve_confirm(&r_dir, "", None),
            ConfirmOutcome::Accept(vec![base.clone()])
        );
        let r_many = req(PickerMode::SaveFiles {
            files: vec![b"report.txt".to_vec(), b"new.txt".to_vec()],
        });
        assert_eq!(
            m.resolve_confirm(&r_many, "", None),
            ConfirmOutcome::AskOverwrite(vec![existing, base.join("new.txt")])
        );
        std::fs::remove_dir_all(&base).unwrap();
    }
}
