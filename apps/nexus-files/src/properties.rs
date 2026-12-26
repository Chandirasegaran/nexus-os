//! The properties of one thing or many: name, type, what opens it, place,
//! size, times and permissions.
//!
//! Sizes, and the dimensions or length of a picture or a sound, are read on a
//! thread. It stops when the panel is closed: it holds only a weak handle on
//! the panel's `alive`.

use crate::actions::{Kind as JobKind, Sheet, off, shown_name};
use crate::app::{Files, Msg};
use crate::open::{self, Program};
use crate::types;
use iced::widget::{column, container, row, text};
use iced::{Alignment, Element, Length, Task};
use nexus_app::Cx;
use nexus_fs::{Op, name};
use nexus_ui::{Kind, Ui};
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};

#[derive(Debug, Clone)]
pub struct Props {
    pub paths: Vec<PathBuf>,
    pub title: String,
    /// The name being typed, for one thing.
    pub name: String,
    pub rows: Vec<(&'static str, String)>,
    /// The type of all of them, when it is one and they are files.
    pub mime: Option<String>,
    /// What opens it, the default first.
    pub programs: Vec<Program>,
    /// The list of programs is open.
    pub choosing: bool,
    /// Of the one thing; `None` for a link and for many.
    pub mode: Option<u32>,
    pub read_only: bool,
    pub counted: Option<Counted>,
    pub hash: Option<String>,
    pub alive: Arc<()>,
}

/// What takes reading: everything inside folders, and a look into one file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Counted {
    pub files: u64,
    pub bytes: u64,
    pub on_disk: u64,
    /// `("Dimensions", "640 x 480")` or `("Length", "3:07")`.
    pub look: Option<(&'static str, String)>,
}

#[derive(Debug, Clone)]
pub enum PropMsg {
    Name(String),
    Rename,
    Done,
    Change,
    Choose(String),
    ReadOnly(bool),
    Counted(Weak<()>, Counted),
}

fn length(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// The dimensions of a picture or the length of a sound. Only headers are read.
fn look_into(path: &Path) -> Option<(&'static str, String)> {
    let ending = nexus_fs::entry::stat(path)?.ending();
    let mime = types::mime(&ending, false)?;
    if mime.starts_with("image/") {
        let (w, h) = image::ImageReader::open(path)
            .ok()?
            .with_guessed_format()
            .ok()?
            .into_dimensions()
            .ok()?;
        return Some(("Dimensions", format!("{w} x {h}")));
    }
    if mime.starts_with("audio/") || mime.starts_with("video/") {
        use lofty::file::AudioFile;
        let file = lofty::read_from_path(path).ok()?;
        let seconds = file.properties().duration().as_secs();
        return (seconds > 0).then(|| ("Length", length(seconds)));
    }
    None
}

/// Files, bytes and bytes on disk in all of them, links not followed. `None`
/// when nobody waits for it any more.
fn count(paths: &[PathBuf], alive: &Weak<()>) -> Option<Counted> {
    let mut out = Counted::default();
    let mut todo: Vec<PathBuf> = paths.to_vec();
    while let Some(p) = todo.pop() {
        if alive.strong_count() == 0 {
            return None;
        }
        let Ok(m) = p.symlink_metadata() else {
            continue;
        };
        out.on_disk = out.on_disk.saturating_add(m.blocks() * 512);
        if m.is_dir() {
            if let Ok(read) = std::fs::read_dir(&p) {
                todo.extend(read.flatten().map(|e| e.path()));
            }
        } else {
            out.files += 1;
            out.bytes = out.bytes.saturating_add(m.len());
        }
    }
    if let [one] = paths
        && one.symlink_metadata().is_ok_and(|m| m.is_file())
    {
        out.look = look_into(one);
    }
    Some(out)
}

fn kind_of(path: &Path) -> (String, Option<String>, bool) {
    let dir = path.symlink_metadata().is_ok_and(|m| m.is_dir());
    let ending = nexus_fs::entry::stat(path).map_or_else(String::new, |e| e.ending());
    let words = match dir {
        true => "Folder".into(),
        false => crate::thumbs::kind(path).words,
    };
    (
        words,
        types::mime(&ending, dir).filter(|_| !dir),
        dir,
    )
}

fn many(paths: &[PathBuf]) -> (String, Option<String>) {
    let kinds: Vec<_> = paths.iter().map(|p| kind_of(p)).collect();
    let dirs = kinds.iter().filter(|k| k.2).count();
    let files = kinds.len() - dirs;
    let same = kinds.windows(2).all(|w| w[0].0 == w[1].0);
    let words = if same && let Some(first) = kinds.first() {
        format!("All {}", first.0)
    } else {
        let s = |n: usize| if n == 1 { "" } else { "s" };
        format!("{files} file{}, {dirs} folder{}", s(files), s(dirs))
    };
    let mime = kinds
        .first()
        .and_then(|k| k.1.clone())
        .filter(|m| kinds.iter().all(|k| k.1.as_ref() == Some(m)));
    (words, mime)
}

fn place(paths: &[PathBuf]) -> String {
    let parent = |p: &PathBuf| {
        p.parent()
            .map_or_else(|| "/".into(), |p| p.display().to_string())
    };
    let first = paths.first().map(&parent).unwrap_or_default();
    if paths.iter().all(|p| parent(p) == first) {
        first
    } else {
        "Various places".into()
    }
}

fn no_write(path: &Path) -> bool {
    path.symlink_metadata()
        .is_ok_and(|m| !m.file_type().is_symlink() && m.mode() & 0o222 == 0)
}

pub fn gather(paths: &[PathBuf]) -> Props {
    let first = paths.first().cloned().unwrap_or_default();
    let mut rows = Vec::new();
    let mut mode = None;
    let mime;
    if paths.len() == 1 {
        let (words, kind, dir) = kind_of(&first);
        mime = kind;
        // One line: the plain word, and the exact kind after it.
        rows.push(("Type", match mime.clone().or_else(|| types::mime("", dir)) {
            Some(m) if !dir => format!("{words} ({m})"),
            _ => words,
        }));
        rows.push(("Where", place(paths)));
        if let Ok(meta) = first.symlink_metadata() {
            if meta.file_type().is_symlink() {
                let to = std::fs::read_link(&first).unwrap_or_default();
                rows.push(("Points to", to.display().to_string()));
            } else {
                mode = Some(meta.mode() & 0o7777);
            }
            if let Ok(made) = meta.created()
                && let Ok(since) = made.duration_since(std::time::UNIX_EPOCH)
            {
                rows.push(("Made", types::date(since.as_secs() as i64)));
            }
            rows.push(("Changed", types::date(meta.mtime())));
            rows.push(("Opened", types::date(meta.atime())));
            let owner = if meta.uid() == rustix::process::getuid().as_raw() {
                "You".to_owned()
            } else if meta.uid() == 0 {
                "The system".into()
            } else {
                format!("User {}", meta.uid())
            };
            rows.push(("Owner", owner));
        }
    } else {
        let (words, kind) = many(paths);
        mime = kind;
        rows.push(("Type", words));
        rows.push(("Where", place(paths)));
    }
    Props {
        title: if paths.len() == 1 {
            shown_name(&first)
        } else {
            format!("{} things", paths.len())
        },
        name: first
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        read_only: !paths.is_empty() && paths.iter().all(|p| no_write(p)),
        paths: paths.to_vec(),
        rows,
        mime,
        programs: Vec::new(),
        choosing: false,
        mode,
        counted: None,
        hash: None,
        alive: Arc::new(()),
    }
}

/// The programs that open `mime`; all of them when none says so.
fn fitting(home: &Path, mime: &str) -> Vec<Program> {
    let all = open::programs();
    let mut out = open::for_mime(home, &all, mime);
    if out.is_empty() {
        out = all.into_iter().filter(|p| !p.hidden).collect();
        // No default among them yet: none is named as the one.
        out.insert(
            0,
            Program {
                id: String::new(),
                name: "Nothing yet".into(),
                exec: String::new(),
                mimes: Vec::new(),
                terminal: false,
                hidden: true,
            },
        );
    }
    out
}

impl Props {
    pub fn debug(&self) -> Value {
        let c = self.counted.as_ref();
        json!({
            "kind": "properties", "title": self.title, "name": self.name,
            "rows": self.rows, "size": c.map(|c| (c.files, c.bytes)),
            "on_disk": c.map(|c| c.on_disk),
            "look": c.and_then(|c| c.look.clone()),
            "read_only": self.read_only, "hash": self.hash,
            "opens": self.programs.first().map(|p| p.name.clone()),
            "choosing": self.choosing,
            "programs": self.programs.iter().map(|p| p.name.clone()).collect::<Vec<_>>(),
        })
    }
}

impl Files {
    fn props(&mut self) -> Option<&mut Props> {
        match self.sheets.first_mut() {
            Some(Sheet::Properties(p)) => Some(p),
            _ => None,
        }
    }

    pub fn properties(&mut self) -> Task<Msg> {
        let mut paths = self.tab().paths();
        if paths.is_empty() {
            paths.extend(self.folder());
        }
        if paths.is_empty() {
            return Task::none();
        }
        let mut props = gather(&paths);
        if let Some(mime) = &props.mime {
            props.programs = fitting(&self.env.home, mime);
        }
        let alive = Arc::downgrade(&props.alive);
        self.sheets.push(Sheet::Properties(Box::new(props)));
        // A network folder is not walked without being asked.
        if paths.iter().any(|p| crate::app::gvfs(p)) {
            return Task::none();
        }
        let waiting = alive.clone();
        off(
            move || count(&paths, &waiting).unwrap_or_default(),
            move |c| Msg::Prop(PropMsg::Counted(alive.clone(), c)),
        )
    }

    /// Give the one thing the name in the field, if it is another.
    fn rename_shown(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        let Some(p) = self.props() else {
            return Task::none();
        };
        let [path] = p.paths.as_slice() else {
            return Task::none();
        };
        let path = path.clone();
        let new = p.name.clone();
        if path
            .file_name()
            .is_none_or(|old| old.to_string_lossy() == new)
        {
            return Task::none();
        }
        if let Err(why) = name::check(OsStr::new(&new)) {
            cx.toast(why);
            return Task::none();
        }
        let to = path.with_file_name(&new);
        if to.symlink_metadata().is_ok() {
            cx.toast("Something here already has that name");
            return Task::none();
        }
        p.paths = vec![to];
        p.title = new.clone();
        self.run_op(Op::Rename(vec![(path, new.into())]), JobKind::New)
    }

    pub fn prop(&mut self, message: PropMsg, cx: &mut Cx<Msg>) -> Task<Msg> {
        let home = self.env.home.clone();
        match message {
            PropMsg::Name(name) => {
                if let Some(p) = self.props() {
                    p.name = name;
                }
            }
            PropMsg::Rename => return self.rename_shown(cx),
            PropMsg::Done => {
                let task = self.rename_shown(cx);
                if matches!(self.sheets.first(), Some(Sheet::Properties(_))) {
                    self.sheets.remove(0);
                }
                return task;
            }
            PropMsg::Change => {
                if let Some(p) = self.props() {
                    p.choosing = !p.choosing;
                }
            }
            PropMsg::Choose(id) => {
                if let Some(p) = self.props()
                    && let Some(mime) = p.mime.clone()
                {
                    match open::set_default(&home, &mime, &id) {
                        Ok(()) => {
                            p.programs = fitting(&home, &mime);
                            p.choosing = false;
                        }
                        Err(e) => cx.toast(format!("Could not save: {e}")),
                    }
                }
            }
            PropMsg::ReadOnly(on) => {
                let Some(p) = self.props() else {
                    return Task::none();
                };
                for path in &p.paths {
                    let Ok(m) = path.symlink_metadata() else {
                        continue;
                    };
                    if m.file_type().is_symlink() {
                        continue;
                    }
                    let old = m.mode() & 0o7777;
                    let new = if on { old & !0o222 } else { old | 0o200 };
                    let set = std::fs::Permissions::from_mode(new);
                    if std::fs::set_permissions(path, set).is_err() {
                        cx.toast("Only its owner can change that");
                        break;
                    }
                }
                p.read_only = p.paths.iter().all(|path| no_write(path));
                if let [path] = p.paths.as_slice() {
                    p.mode = path
                        .symlink_metadata()
                        .ok()
                        .filter(|m| !m.file_type().is_symlink())
                        .map(|m| m.mode() & 0o7777);
                }
            }
            PropMsg::Counted(of, counted) => {
                if let Some(p) = self.props()
                    && of
                        .upgrade()
                        .is_some_and(|of| Arc::ptr_eq(&of, &p.alive))
                {
                    p.counted = Some(counted);
                }
            }
        }
        Task::none()
    }
}

fn prop(m: PropMsg) -> Msg {
    Msg::Prop(m)
}

/// The panel's insides, without its buttons at the bottom.
pub fn view<'a>(p: &'a Props, ui: Ui) -> Element<'a, Msg> {
    let fact = |k: &'static str, v: String| {
        row![
            text(k).size(13).color(ui.mute()).width(90),
            text(v)
                .size(13)
                .width(Length::Fill)
                .wrapping(text::Wrapping::WordOrGlyph),
        ]
        .spacing(8)
    };
    let mut col = column![].spacing(12);
    if p.paths.len() == 1 {
        col = col.push(
            ui.text_field("Name", &p.name)
                .id(crate::app::INPUT_ID)
                .on_input(|t| prop(PropMsg::Name(t)))
                .on_submit(prop(PropMsg::Rename)),
        );
    } else {
        col = col.push(text(p.title.clone()).size(16).font(nexus_ui::bold()));
    }
    let mut rows = column![].spacing(5);
    for (k, v) in &p.rows {
        rows = rows.push(fact(k, v.clone()));
    }
    match &p.counted {
        Some(c) => {
            let size = if p.paths.len() == 1 && c.files == 1 {
                format!("{} ({} bytes)", types::size(c.bytes), c.bytes)
            } else {
                format!("{}, {} files", types::size(c.bytes), c.files)
            };
            rows = rows.push(fact("Size", size));
            rows = rows.push(fact("On disk", types::size(c.on_disk)));
            if let Some((k, v)) = &c.look {
                rows = rows.push(fact(k, v.clone()));
            }
        }
        None => rows = rows.push(fact("Size", "Counting\u{2026}".into())),
    }
    if let Some(h) = &p.hash {
        rows = rows.push(fact("SHA-256", h.clone()));
    }
    col = col.push(rows);
    if let Some(first) = p.programs.first() {
        col = col.push(
            row![
                text("Opens with").size(13).color(ui.mute()).width(90),
                text(first.name.clone()).size(13).width(Length::Fill),
                ui.button("Change", Kind::Plain, Some(prop(PropMsg::Change)), p.choosing),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
    }
    if p.choosing {
        let mut list = column![].spacing(2);
        for program in p.programs.iter().filter(|x| !x.id.is_empty()) {
            let chosen = p.programs.first().is_some_and(|f| f.id == program.id);
            list = list.push(
                ui.row_button(
                    text(program.name.clone()).size(13),
                    Some(prop(PropMsg::Choose(program.id.clone()))),
                    chosen,
                    false,
                )
                .width(Length::Fill),
            );
        }
        col = col.push(container(ui.scroll(list)).max_height(160));
    }
    let toggle = |label: &'static str, on: bool, message: Msg| {
        row![ui.toggle(on, Some(message), false), text(label).size(13)]
            .spacing(10)
            .align_y(Alignment::Center)
    };
    col = col.push(toggle(
        "Read-only",
        p.read_only,
        prop(PropMsg::ReadOnly(!p.read_only)),
    ));
    if let Some(mode) = p.mode {
        let dir = p.paths[0].is_dir();
        col = col.push(toggle(
            "Others can read it",
            mode & 0o004 != 0,
            Msg::Chmod(mode ^ if dir { 0o055 } else { 0o044 }),
        ));
        if !dir {
            col = col.push(toggle(
                "It can run as a program",
                mode & 0o100 != 0,
                Msg::Chmod(if mode & 0o100 != 0 {
                    mode & !0o111
                } else {
                    mode | 0o100
                }),
            ));
        }
    }
    col.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_and_many_are_counted_and_a_closed_panel_stops_the_count() {
        let dir = std::env::temp_dir().join(format!("nexus-props-{}", std::process::id()));
        let inner = dir.join("in");
        std::fs::create_dir_all(&inner).unwrap();
        std::fs::write(dir.join("a.txt"), "12345").unwrap();
        std::fs::write(inner.join("b.txt"), "123").unwrap();
        image::RgbImage::new(7, 4).save(dir.join("p.png")).unwrap();

        let both = [dir.join("a.txt"), inner.clone()];
        let p = gather(&both);
        assert_eq!(p.rows[0], ("Type", "1 file, 1 folder".to_owned()));
        let alive = Arc::downgrade(&p.alive);
        let c = count(&both, &alive).unwrap();
        assert_eq!((c.files, c.bytes), (2, 8));
        assert!(c.on_disk >= 8);
        drop(p);
        assert_eq!(count(&both, &alive), None);

        let p = gather(&[dir.join("p.png")]);
        assert_eq!(p.rows[0], ("Type", "PNG picture (image/png)".to_owned()));
        assert!(p.rows.iter().all(|r| r.0 != "Kind"));
        let c = count(&p.paths, &Arc::downgrade(&p.alive)).unwrap();
        assert_eq!(c.look, Some(("Dimensions", "7 x 4".to_owned())));
        assert_eq!(length(187), "3:07");
        assert_eq!(length(3723), "1:02:03");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
