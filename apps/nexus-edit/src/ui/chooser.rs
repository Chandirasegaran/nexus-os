//! The sheet for opening and saving: one folder, a name field, the keyboard.

use iced::keyboard::{Key, key::Named};
use iced::widget::operation;
use iced::{Task, widget::Id};
use nexus_app::KeyPress;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub const NAME_ID: &str = "nexus-edit-name";
const LIST_ID: &str = "nexus-edit-files";
/// Rows made at once; typing narrows a longer folder.
pub const SHOWN: usize = 300;

#[derive(Debug, Clone)]
pub enum Msg {
    Name(String),
    Step(bool),
    Pick(usize),
    Parent,
    Accept,
    Cancel,
}

pub enum Outcome {
    Stay(Task<Msg>),
    Close,
    Open(PathBuf),
    Save(PathBuf),
}

pub struct Chooser {
    pub save: bool,
    pub dir: PathBuf,
    pub name: String,
    /// Name and whether it is a folder.
    entries: Vec<(String, bool)>,
    pub selected: Option<usize>,
    pub note: Option<String>,
}

pub fn key(k: &KeyPress) -> Option<Msg> {
    match k.key {
        Key::Named(Named::ArrowDown) => Some(Msg::Step(true)),
        Key::Named(Named::ArrowUp) if k.modifiers.alt() => Some(Msg::Parent),
        Key::Named(Named::ArrowUp) => Some(Msg::Step(false)),
        Key::Named(Named::Enter) => Some(Msg::Accept),
        _ => None,
    }
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| "/".into(), PathBuf::from)
}

impl Chooser {
    fn new(save: bool, dir: Option<&Path>, name: &str) -> Self {
        let dir = dir.map_or_else(
            || {
                let documents = home().join("Documents");
                if documents.is_dir() {
                    documents
                } else {
                    home()
                }
            },
            Path::to_path_buf,
        );
        let mut c = Self {
            save,
            dir,
            name: name.to_owned(),
            entries: Vec::new(),
            selected: None,
            note: None,
        };
        c.list();
        c
    }

    pub fn open(dir: Option<&Path>) -> Self {
        Self::new(false, dir, "")
    }

    pub fn save(dir: Option<&Path>, name: &str) -> Self {
        Self::new(true, dir, name)
    }

    fn list(&mut self) {
        self.note = None;
        self.entries = match std::fs::read_dir(&self.dir) {
            Ok(d) => d
                .flatten()
                .take(20_000)
                .filter_map(|e| {
                    let name = e.file_name().into_string().ok()?;
                    let folder = e.path().is_dir();
                    Some((name, folder))
                })
                .collect(),
            Err(_) => {
                self.note = Some("This folder cannot be read.".into());
                Vec::new()
            }
        };
        self.entries.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then_with(|| nexus_fs::name::natural(&a.0, &b.0))
        });
    }

    /// The entries shown: in Open, those that hold what was typed.
    pub fn rows(&self) -> Vec<(&str, bool)> {
        let typed = self.name.to_lowercase();
        let filter = !self.save && !typed.contains('/');
        let hidden = typed.starts_with('.');
        self.entries
            .iter()
            .filter(|e| hidden || !e.0.starts_with('.'))
            .filter(|e| !filter || e.0.to_lowercase().contains(&typed))
            .take(SHOWN)
            .map(|e| (e.0.as_str(), e.1))
            .collect()
    }

    fn typed_path(&self) -> PathBuf {
        match self.name.strip_prefix("~/") {
            Some(rest) => home().join(rest),
            None => self.dir.join(&self.name),
        }
    }

    fn enter(&mut self, dir: PathBuf) -> Outcome {
        self.dir = dir;
        if !self.save || self.name.contains('/') {
            self.name.clear();
        }
        self.selected = None;
        self.list();
        Outcome::Stay(operation::focus(Id::new(NAME_ID)))
    }

    fn take(&mut self, i: usize) -> Outcome {
        let Some((name, folder)) = self.rows().get(i).map(|r| (r.0.to_owned(), r.1)) else {
            return Outcome::Stay(Task::none());
        };
        let path = self.dir.join(&name);
        if folder {
            return self.enter(path);
        }
        if self.save {
            self.name = name;
            self.selected = None;
            return Outcome::Stay(Task::none());
        }
        Outcome::Open(path)
    }

    pub fn update(&mut self, msg: Msg) -> Outcome {
        match msg {
            Msg::Name(n) => {
                self.name = n;
                self.selected = None;
                self.note = None;
            }
            Msg::Step(down) => {
                let n = self.rows().len();
                if n > 0 {
                    let at = match (self.selected, down) {
                        (None, true) => 0,
                        (None, false) => n - 1,
                        (Some(i), true) => (i + 1).min(n - 1),
                        (Some(i), false) => i.saturating_sub(1),
                    };
                    self.selected = Some(at);
                    let y = (at as f32 * 30.0 - 90.0).max(0.0);
                    return Outcome::Stay(operation::scroll_to(
                        Id::new(LIST_ID),
                        operation::AbsoluteOffset { x: 0.0, y },
                    ));
                }
            }
            Msg::Pick(i) => return self.take(i),
            Msg::Parent => {
                if let Some(p) = self.dir.parent() {
                    return self.enter(p.to_path_buf());
                }
            }
            Msg::Cancel => return Outcome::Close,
            Msg::Accept => {
                if let Some(i) = self.selected {
                    return self.take(i);
                }
                if self.name.is_empty() {
                    return Outcome::Stay(Task::none());
                }
                let path = self.typed_path();
                if path.is_dir() {
                    return self.enter(path);
                }
                if self.save {
                    if path.parent().is_some_and(Path::is_dir) {
                        return Outcome::Save(path);
                    }
                    self.note = Some("There is no such folder.".into());
                } else if path.is_file() {
                    return Outcome::Open(path);
                } else if !self.rows().is_empty() {
                    return self.take(0);
                } else if path.parent().is_some_and(Path::is_dir) {
                    // A new file.
                    return Outcome::Open(path);
                }
            }
        }
        Outcome::Stay(Task::none())
    }

    pub fn list_id() -> Id {
        Id::new(LIST_ID)
    }

    pub fn debug(&self) -> Value {
        json!({
            "save": self.save,
            "dir": self.dir,
            "name": self.name,
            "selected": self.selected,
            "rows": self.rows().iter().take(40).map(|r| r.0).collect::<Vec<_>>(),
        })
    }
}
