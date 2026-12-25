//! What can be done with files: the jobs and their questions, the clipboard,
//! opening, and the menus that offer it all.

use crate::app::{Files, INPUT_ID, Msg, RENAME_ID, exchange, shared};
use crate::fileview::Column;
use crate::geometry::Mode;
use crate::open::{self, Program, Risk};
use crate::tab::{GroupBy, Item, Place, Sort};
use crate::{types, uri};
use iced::futures::channel::{mpsc::unbounded, oneshot};
use iced::{Task, clipboard, widget::operation};
use nexus_app::{Cx, Item as Row};
use nexus_exchange::{GNOME_FILES, PLAIN, URI_LIST};
use nexus_fs::archive::{self, Format};
use nexus_fs::trash::Trashed;
use nexus_fs::{Answer, Control, Event, Op, Progress, Question, Record, name};
use serde_json::{Value, json};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::Instant;

/// What a finished job's record is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    New,
    Undo,
    Redo,
}

pub struct Job {
    pub id: u64,
    pub label: String,
    pub ctl: Arc<Control>,
    pub progress: Progress,
    pub began: Instant,
    pub waiting: bool,
    /// Long enough to deserve a line at the bottom.
    pub shown: bool,
    kind: Kind,
    reply: Option<Sender<Answer>>,
    /// Where made things should be selected.
    into: Option<PathBuf>,
    /// What it reads and writes, so that its disk is not ejected under it.
    touches: Vec<PathBuf>,
}

impl Job {
    /// Bytes a second since the start, and seconds left.
    pub fn speed(&self) -> Option<(u64, u64)> {
        let secs = self.began.elapsed().as_secs_f64();
        let done = self.progress.bytes_done;
        if secs < 0.7 || done == 0 {
            return None;
        }
        let rate = done as f64 / secs;
        let left = self.progress.bytes.saturating_sub(done) as f64 / rate;
        Some((rate as u64, left as u64))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputFor {
    NewFolder,
    NewFile,
    Compress,
    Password,
    Server,
    ServerPassword,
    Unlock,
}

#[derive(Debug, Clone)]
pub struct Props {
    pub paths: Vec<PathBuf>,
    pub title: String,
    pub rows: Vec<(&'static str, String)>,
    pub mode: Option<u32>,
    /// Counting the size of folders in the background.
    pub size: Option<(u64, u64)>,
    pub hash: Option<String>,
}

#[derive(Debug, Clone)]
pub enum Sheet {
    /// A question with buttons; the last is the one Enter picks.
    Buttons {
        title: String,
        body: Vec<String>,
        buttons: Vec<(String, Msg)>,
        escape: Box<Msg>,
        focus: usize,
        job: Option<u64>,
    },
    Clash {
        job: u64,
        title: String,
        sides: [String; 2],
        can_replace: bool,
        folder: bool,
        all: bool,
        focus: usize,
    },
    Input {
        title: String,
        hint: &'static str,
        value: String,
        ok: &'static str,
        what: InputFor,
        secret: bool,
        /// Kept for the deed: the archive's sources, the job asking.
        template: Option<PathBuf>,
        paths: Vec<PathBuf>,
        job: Option<u64>,
    },
    Rename {
        paths: Vec<PathBuf>,
        find: String,
        replace: String,
        pattern: String,
    },
    OpenWith {
        path: PathBuf,
        mime: String,
        programs: Vec<Program>,
        pick: usize,
        always: bool,
    },
    Properties(Box<Props>),
    /// Asked for by the command line, before anything is selected.
    PropertiesWanted,
    Preview(Box<crate::sheets::Preview>),
    /// Closing while work runs.
    StillWorking,
}

impl Sheet {
    pub fn job(&self) -> Option<u64> {
        match self {
            Sheet::Buttons { job, .. } | Sheet::Input { job, .. } => *job,
            Sheet::Clash { job, .. } => Some(*job),
            _ => None,
        }
    }

    pub fn debug(&self) -> Value {
        match self {
            Sheet::Buttons { title, buttons, .. } => json!({
                "kind": "buttons", "title": title,
                "buttons": buttons.iter().map(|b| b.0.clone()).collect::<Vec<_>>(),
            }),
            Sheet::Clash { title, all, .. } => {
                json!({"kind": "clash", "title": title, "all": all})
            }
            Sheet::Input { title, value, .. } => {
                json!({"kind": "input", "title": title, "value": value})
            }
            Sheet::Rename { .. } => json!({"kind": "rename"}),
            Sheet::OpenWith { programs, pick, .. } => json!({
                "kind": "openwith", "pick": pick,
                "programs": programs.iter().map(|p| p.name.clone()).collect::<Vec<_>>(),
            }),
            Sheet::Properties(p) => json!({
                "kind": "properties", "title": p.title, "rows": p.rows,
                "size": p.size, "hash": p.hash,
            }),
            Sheet::PropertiesWanted => json!({"kind": "properties-wanted"}),
            Sheet::Preview(p) => p.debug(),
            Sheet::StillWorking => json!({"kind": "working"}),
        }
    }
}

fn buttons(
    title: impl Into<String>,
    body: Vec<String>,
    list: Vec<(&str, Msg)>,
    escape: Msg,
    job: Option<u64>,
) -> Sheet {
    let focus = list.len().saturating_sub(1);
    Sheet::Buttons {
        title: title.into(),
        body,
        buttons: list.into_iter().map(|(l, m)| (l.to_owned(), m)).collect(),
        escape: Box::new(escape),
        focus,
        job,
    }
}

pub fn shown_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| path.display().to_string(), name::shown)
}

fn count(n: usize, path: Option<&Path>) -> String {
    match (n, path) {
        (1, Some(p)) => format!("\u{201c}{}\u{201d}", shown_name(p)),
        _ => format!("{n} items"),
    }
}

/// A closure on a thread of its own, its result as a message.
pub fn off<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    then: impl Fn(T) -> Msg + Send + 'static,
) -> Task<Msg> {
    let (tx, rx) = oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    Task::perform(rx, move |r| r.map_or(Msg::Nothing, &then))
}

impl Files {
    pub fn run_op(&mut self, op: Op, kind: Kind) -> Task<Msg> {
        self.next_job += 1;
        let id = self.next_job;
        let label = match &op {
            Op::Copy { sources, dest } => format!(
                "Copying {} to {}",
                count(sources.len(), sources.first().map(PathBuf::as_path)),
                shown_name(dest)
            ),
            Op::Move { sources, dest } => format!(
                "Moving {} to {}",
                count(sources.len(), sources.first().map(PathBuf::as_path)),
                shown_name(dest)
            ),
            Op::Trash(p) => format!("Moving {} to the trash", count(p.len(), None)),
            Op::Delete(p) => format!("Deleting {}", count(p.len(), None)),
            Op::Restore(t) => format!("Restoring {}", count(t.len(), None)),
            Op::EmptyTrash => "Emptying the trash".into(),
            Op::Compress { name, .. } => format!("Packing {}", name::shown(name)),
            Op::Extract { archive, .. } => format!("Unpacking {}", shown_name(archive)),
            Op::Undo(_) => "Undoing".into(),
            _ => "Working".into(),
        };
        let into = match &op {
            Op::Copy { dest, .. }
            | Op::Move { dest, .. }
            | Op::Compress { dest, .. }
            | Op::Extract { dest, .. } => Some(dest.clone()),
            Op::NewFolder { dir, .. } | Op::NewFile { dir, .. } | Op::Link { dir, .. } => {
                Some(dir.clone())
            }
            _ => self.folder(),
        };
        let mut touches: Vec<PathBuf> = match &op {
            Op::Copy { sources, .. } | Op::Move { sources, .. } | Op::Compress { sources, .. } => {
                sources.clone()
            }
            Op::Trash(p) | Op::Delete(p) => p.clone(),
            Op::Extract { archive, .. } => vec![archive.clone()],
            Op::Restore(t) => t
                .iter()
                .flat_map(|t| [t.file.clone(), t.orig.clone()])
                .collect(),
            _ => Vec::new(),
        };
        touches.extend(into.clone());
        let (tx, rx) = unbounded();
        let ctl = nexus_fs::start(self.env.clone(), op, move |e| {
            let _ = tx.unbounded_send(e);
        });
        self.jobs.push(Job {
            id,
            label,
            ctl,
            progress: Progress::default(),
            began: Instant::now(),
            waiting: false,
            shown: false,
            kind,
            reply: None,
            into,
            touches,
        });
        Task::run(rx, move |e| Msg::Job(id, Arc::new(e)))
    }

    pub fn jobs_touch(&self, root: &Path) -> bool {
        self.jobs
            .iter()
            .any(|j| j.touches.iter().any(|p| p.starts_with(root)))
    }

    pub fn job_event(&mut self, id: u64, event: &Event, cx: &mut Cx<Msg>) -> Task<Msg> {
        let Some(j) = self.jobs.iter_mut().find(|j| j.id == id) else {
            return Task::none();
        };
        match event {
            Event::Waiting => {
                j.waiting = true;
                j.shown = true;
            }
            Event::Progress(p) => {
                j.waiting = false;
                j.progress = p.clone();
                j.shown |= j.began.elapsed().as_millis() > 400;
            }
            Event::Ask(q, reply) => {
                j.reply = Some(reply.clone());
                let sheet = question(id, q);
                let focus = matches!(sheet, Sheet::Input { .. });
                self.sheets.push(sheet);
                if focus {
                    return operation::focus(INPUT_ID);
                }
            }
            Event::Done(report) => {
                let kind = j.kind;
                let into = j.into.clone();
                self.jobs.retain(|j| j.id != id);
                self.sheets.retain(|s| s.job() != Some(id));
                if !report.record.is_empty() {
                    let mut s = shared();
                    let record = report.record.clone();
                    match kind {
                        Kind::New => {
                            s.undo.push(record);
                            s.redo.clear();
                        }
                        Kind::Undo => s.redo.push(record),
                        Kind::Redo => s.undo.push(record),
                    }
                    if s.undo.len() > 100 {
                        s.undo.remove(0);
                    }
                }
                // What arrived is selected, where it is looked at.
                let hidden = self.prefs.hidden;
                for t in &mut self.tabs {
                    if t.place.folder().is_some() && t.place.folder() == into.as_deref() {
                        let names: Vec<OsString> = report
                            .made
                            .iter()
                            .filter(|m| m.parent() == into.as_deref())
                            .filter_map(|m| m.file_name().map(OsStr::to_owned))
                            .collect();
                        if !names.is_empty() {
                            t.selected.clear();
                            t.focus = None;
                            t.wanted = names.into_iter().collect();
                            t.arrange(hidden);
                        }
                    }
                }
                let mut tasks = Vec::new();
                // A folder without a watcher, and the lists that are not folders.
                let t = self.tab();
                if t.watcher.is_none() || matches!(t.place, Place::Trash | Place::Recent) {
                    tasks.push(self.load(self.active, cx));
                }
                if !report.errors.is_empty() {
                    let mut body: Vec<String> = report
                        .errors
                        .iter()
                        .take(6)
                        .map(|(p, why)| format!("{}: {why}", shown_name(p)))
                        .collect();
                    if report.errors.len() > 6 {
                        body.push(format!("and {} more", report.errors.len() - 6));
                    }
                    self.sheets.push(buttons(
                        "Not everything was done",
                        body,
                        vec![("Close", Msg::SheetClose)],
                        Msg::SheetClose,
                        None,
                    ));
                }
                if self.closing && self.jobs.is_empty() {
                    cx.close();
                }
                return Task::batch(tasks);
            }
        }
        Task::none()
    }

    /// Answer the waiting question of a job and close its sheet.
    pub fn answer(&mut self, id: u64, answer: Answer) {
        if let Some(j) = self.jobs.iter_mut().find(|j| j.id == id) {
            if answer == Answer::Cancel {
                j.ctl.cancel();
            }
            if let Some(reply) = j.reply.take() {
                let _ = reply.send(answer);
            }
        }
        if let Some(i) = self.sheets.iter().position(|s| s.job() == Some(id)) {
            self.sheets.remove(i);
        }
    }

    pub fn clash_answer(&mut self, id: u64, choice: u8) {
        let all = self
            .sheets
            .iter()
            .find_map(|s| match s {
                Sheet::Clash { job, all, .. } if *job == id => Some(*all),
                _ => None,
            })
            .unwrap_or(false);
        let answer = match choice {
            0 => Answer::Skip(all),
            1 => Answer::KeepBoth(all),
            _ => Answer::Replace(all),
        };
        self.answer(id, answer);
    }

    pub fn ask_close(&mut self) {
        if !self.sheets.iter().any(|s| matches!(s, Sheet::StillWorking)) {
            self.sheets.insert(0, Sheet::StillWorking);
        }
    }

    pub fn open_selected(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        let chosen: Vec<Item> = self.tab().chosen().cloned().collect();
        let Some(first) = chosen.first() else {
            return Task::none();
        };
        if self.tab().place == Place::Trash {
            self.sheets.push(buttons(
                "This is in the trash",
                vec!["Restore it first to open it.".into()],
                vec![
                    ("Close", Msg::SheetClose),
                    ("Restore", Msg::Then(Box::new(Msg::Restore))),
                ],
                Msg::SheetClose,
                None,
            ));
            return Task::none();
        }
        if chosen.len() == 1 && first.entry.is_dir() {
            return self.go(Place::Folder(first.path.clone()), cx);
        }
        let files: Vec<PathBuf> = chosen
            .iter()
            .filter(|i| !i.entry.is_dir())
            .map(|i| i.path.clone())
            .collect();
        for dir in chosen.iter().filter(|i| i.entry.is_dir()) {
            cx.new_window(vec![dir.path.display().to_string()]);
        }
        if files.len() > 20 {
            cx.toast("Open at most 20 files at once");
            return Task::none();
        }
        // Anything that could run something is asked about, one at a time.
        if let Some((path, risk)) = files.iter().find_map(|f| Some((f, open::risk(f)?))) {
            self.sheets.push(run_question(path, &risk));
            return Task::none();
        }
        for f in &files {
            self.open_file(f, cx);
        }
        Task::none()
    }

    /// With the usual program of its type.
    pub fn open_file(&mut self, path: &Path, cx: &mut Cx<Msg>) {
        let mime = open::mime_of(path);
        let all = open::programs();
        match open::for_mime(&self.env.home, &all, &mime).first() {
            Some(p) => self.open_using(&p.clone(), path, cx),
            None => self.open_with_sheet(path, mime, all),
        }
    }

    pub fn open_using(&mut self, p: &Program, path: &Path, cx: &mut Cx<Msg>) {
        let dir = path.parent();
        for argv in open::commands(p, std::slice::from_ref(&path.to_path_buf())) {
            let started = if p.terminal {
                open::terminal(dir.unwrap_or(Path::new("/")), &argv)
            } else {
                open::spawn(&argv, dir)
            };
            if let Err(e) = started {
                cx.toast(format!("{} did not start: {e}", p.name));
                return;
            }
        }
        add_recent(&crate::load::recent_file(&self.env), path);
    }

    fn open_with_sheet(&mut self, path: &Path, mime: String, all: Vec<Program>) {
        let mut programs = open::for_mime(&self.env.home, &all, &mime);
        for p in all {
            if !p.hidden && !programs.iter().any(|x| x.id == p.id) {
                programs.push(p);
            }
        }
        self.sheets.push(Sheet::OpenWith {
            path: path.to_owned(),
            mime,
            programs,
            pick: 0,
            always: false,
        });
    }

    pub fn open_with(&mut self, cx: &mut Cx<Msg>) {
        let Some(item) = self.tab().chosen().next().cloned() else {
            return;
        };
        if item.entry.is_dir() || self.tab().place == Place::Trash {
            cx.toast("Choose a file");
            return;
        }
        let mime = open::mime_of(&item.path);
        self.open_with_sheet(&item.path, mime, open::programs());
    }

    /// The person asked for it to run.
    pub fn run_program(&mut self, path: &Path, cx: &mut Cx<Msg>) {
        let dir = path.parent().unwrap_or(Path::new("/"));
        let desktop = path.extension().is_some_and(|e| e == "desktop");
        let started = if desktop {
            let program = std::fs::read_to_string(path)
                .ok()
                .and_then(|t| open::parse("x.desktop", &t));
            match program {
                Some(p) => open::commands(&p, &[])
                    .first()
                    .map_or(Ok(()), |argv| open::spawn(argv, Some(dir))),
                None => Err(std::io::Error::other("It names nothing to run")),
            }
        } else {
            let runs = std::fs::metadata(path).is_ok_and(|m| {
                std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o111 != 0
            });
            let script = !runs && path.extension().is_some();
            let shell = match path.extension().and_then(OsStr::to_str) {
                Some("py") => "python3",
                Some("pl") => "perl",
                _ => "sh",
            };
            if script {
                open::terminal(dir, &[shell.into(), path.into()])
            } else if runs {
                open::terminal(dir, &[path.into()])
            } else {
                Err(std::io::Error::other("Allow it to run in Properties first"))
            }
        };
        if let Err(e) = started {
            cx.toast(e.to_string());
        }
    }

    pub fn open_terminal(&mut self, cx: &mut Cx<Msg>) {
        let dir = self
            .tab()
            .chosen()
            .find(|i| i.entry.is_dir())
            .map(|i| i.path.clone())
            .or_else(|| self.folder())
            .unwrap_or_else(|| self.env.home.clone());
        if let Err(e) = open::terminal(&dir, &[]) {
            cx.toast(format!("No terminal started: {e}"));
        }
    }

    pub fn copy_path(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        let mut paths = self.tab().paths();
        if paths.is_empty() {
            paths.extend(self.folder());
        }
        if paths.is_empty() {
            return Task::none();
        }
        cx.toast("Path copied");
        let text = paths
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join("\n");
        clipboard::write(text)
    }

    pub fn put_on_clipboard(&mut self, cut: bool, cx: &mut Cx<Msg>) {
        let paths = self.tab().paths();
        if paths.is_empty() || self.tab().place == Place::Trash {
            return;
        }
        {
            let mut s = shared();
            s.cut.clear();
            if cut {
                s.cut.extend(paths.iter().cloned());
            }
            s.clipboard = Some((cut, paths.clone()));
        }
        if let Some(x) = exchange() {
            let text = paths
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join("\n");
            let gnome = uri::gnome(cut, &paths);
            x.copy(vec![
                (GNOME_FILES.into(), gnome),
                (URI_LIST.into(), uri::list(&paths)),
                (PLAIN.into(), text.clone().into_bytes()),
                ("UTF8_STRING".into(), text.into_bytes()),
            ]);
        }
        cx.toast(format!(
            "{} {}",
            if cut { "Cut" } else { "Copied" },
            count(paths.len(), paths.first().map(PathBuf::as_path))
        ));
    }

    pub fn paste(&mut self) -> Task<Msg> {
        let Some(dest) = self.paste_target() else {
            return Task::none();
        };
        match exchange() {
            Some(x) => off(
                move || x.paste(&[GNOME_FILES, URI_LIST]),
                move |got| match got {
                    Some((mime, data)) => {
                        let (cut, paths) = uri::read(&mime, &data);
                        Msg::Pasted(cut, paths, dest.clone())
                    }
                    None => Msg::Toast("There are no files on the clipboard".into()),
                },
            ),
            None => match shared().clipboard.clone() {
                Some((cut, paths)) => Task::done(Msg::Pasted(cut, paths, dest)),
                None => Task::none(),
            },
        }
    }

    /// Into the one selected folder when pasting from its menu, else here.
    fn paste_target(&self) -> Option<PathBuf> {
        self.folder()
    }

    pub fn pasted(&mut self, cut: bool, paths: Vec<PathBuf>, dest: PathBuf) -> Task<Msg> {
        if paths.is_empty() {
            return Task::none();
        }
        if cut {
            // Once moved, the old places are gone.
            let mut s = shared();
            s.cut.clear();
            s.clipboard = None;
            drop(s);
            if let Some(x) = exchange() {
                x.copy(vec![(PLAIN.into(), Vec::new())]);
            }
            self.run_op(
                Op::Move {
                    sources: paths,
                    dest,
                },
                Kind::New,
            )
        } else {
            self.run_op(
                Op::Copy {
                    sources: paths,
                    dest,
                },
                Kind::New,
            )
        }
    }

    pub fn paste_link(&mut self) -> Task<Msg> {
        let (Some(dir), Some((_, targets))) = (self.folder(), shared().clipboard.clone()) else {
            return Task::none();
        };
        self.run_op(Op::Link { targets, dir }, Kind::New)
    }

    pub fn delete(&mut self, for_good: bool, cx: &mut Cx<Msg>) -> Task<Msg> {
        let paths = self.tab().paths();
        if paths.is_empty() {
            return Task::none();
        }
        let in_trash = self.tab().place == Place::Trash;
        if !for_good && !in_trash {
            cx.toast("Moved to the trash. Ctrl+Z brings it back");
            return self.run_op(Op::Trash(paths), Kind::New);
        }
        let what = count(paths.len(), paths.first().map(PathBuf::as_path));
        self.doomed = paths;
        self.sheets.push(buttons(
            format!("Delete {what} for ever?"),
            vec!["This cannot be undone.".into()],
            vec![
                ("Cancel", Msg::SheetClose),
                ("Delete for ever", Msg::Then(Box::new(Msg::DeleteNow))),
            ],
            Msg::SheetClose,
            None,
        ));
        // Deleting for ever is never the default.
        if let Some(Sheet::Buttons { focus, .. }) = self.sheets.last_mut() {
            *focus = 0;
        }
        Task::none()
    }

    /// The person said yes.
    pub fn delete_now(&mut self) -> Task<Msg> {
        let mut paths = std::mem::take(&mut self.doomed);
        if self.tab().place == Place::Trash {
            // The note about where it came from goes with it.
            let infos: Vec<PathBuf> = self
                .tab()
                .all
                .iter()
                .filter(|i| paths.contains(&i.path))
                .filter_map(|i| i.trashed.as_ref().map(|t| t.info.clone()))
                .collect();
            paths.extend(infos);
        }
        self.run_op(Op::Delete(paths), Kind::New)
    }

    pub fn ask_empty_trash(&mut self) {
        self.sheets.push(buttons(
            "Empty the trash?",
            vec!["Everything in it is deleted for ever.".into()],
            vec![
                ("Cancel", Msg::SheetClose),
                ("Empty trash", Msg::Then(Box::new(Msg::EmptyNow))),
            ],
            Msg::SheetClose,
            None,
        ));
        if let Some(Sheet::Buttons { focus, .. }) = self.sheets.last_mut() {
            *focus = 0;
        }
    }

    pub fn restore(&mut self) -> Task<Msg> {
        let items: Vec<Trashed> = self
            .tab()
            .chosen()
            .filter_map(|i| i.trashed.as_deref().cloned())
            .collect();
        if items.is_empty() {
            return Task::none();
        }
        self.run_op(Op::Restore(items), Kind::New)
    }

    pub fn undo(&mut self, redo: bool, cx: &mut Cx<Msg>) -> Task<Msg> {
        let record: Option<Record> = {
            let mut s = shared();
            if redo { s.redo.pop() } else { s.undo.pop() }
        };
        match record {
            Some(r) => self.run_op(Op::Undo(r), if redo { Kind::Redo } else { Kind::Undo }),
            None => {
                cx.toast(if redo {
                    "Nothing to redo"
                } else {
                    "Nothing to undo"
                });
                Task::none()
            }
        }
    }

    pub fn rename(&mut self) -> Task<Msg> {
        let t = self.tab();
        if t.place == Place::Trash || t.place == Place::Computer {
            return Task::none();
        }
        if t.selected.len() > 1 {
            let paths = t.paths();
            self.sheets.push(Sheet::Rename {
                paths,
                find: String::new(),
                replace: String::new(),
                pattern: String::new(),
            });
            return Task::none();
        }
        let Some(i) = t.focus.filter(|i| t.selected.contains(i)) else {
            return Task::none();
        };
        let Some(item) = t.item(i) else {
            return Task::none();
        };
        // A name that is not text cannot be edited as text.
        let text = item.entry.name.to_string_lossy().into_owned();
        let stem_bytes = name::stem_len(&item.entry.name, item.entry.is_dir());
        let stem = text
            .get(..stem_bytes)
            .map_or_else(|| text.chars().count(), |s| s.chars().count());
        self.renaming = Some((item.path.clone(), text));
        self.show_item(i);
        Task::batch([
            operation::focus(RENAME_ID),
            operation::select_range(RENAME_ID, 0, stem),
        ])
    }

    pub fn rename_done(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        let Some((path, new)) = self.renaming.take() else {
            return Task::none();
        };
        let old = path.file_name().unwrap_or_default();
        if new == old.to_string_lossy() {
            return Task::none();
        }
        if let Err(why) = name::check(OsStr::new(&new)) {
            cx.toast(why);
            return Task::none();
        }
        let hidden = self.prefs.hidden;
        let t = self.tab_mut();
        t.wanted.insert((&new).into());
        t.arrange(hidden);
        self.run_op(Op::Rename(vec![(path, new.into())]), Kind::New)
    }

    pub fn new_named(&mut self, template: Option<PathBuf>, folder: bool) -> Task<Msg> {
        if self.folder().is_none() {
            return Task::none();
        }
        let value = match (&template, folder) {
            (_, true) => "New folder".to_owned(),
            (Some(t), _) => t
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            (None, false) => "New file.txt".to_owned(),
        };
        let stem = if folder {
            value.chars().count()
        } else {
            value
                .rfind('.')
                .map_or(value.len(), |i| value[..i].chars().count())
        };
        self.sheets.push(Sheet::Input {
            title: if folder { "New folder" } else { "New file" }.into(),
            hint: "Name",
            value,
            ok: "Create",
            what: if folder {
                InputFor::NewFolder
            } else {
                InputFor::NewFile
            },
            secret: false,
            template,
            paths: Vec::new(),
            job: None,
        });
        Task::batch([
            operation::focus(INPUT_ID),
            operation::select_range(INPUT_ID, 0, stem),
        ])
    }

    pub fn make_link(&mut self) -> Task<Msg> {
        let targets = self.tab().paths();
        match self.folder() {
            Some(dir) if !targets.is_empty() => self.run_op(Op::Link { targets, dir }, Kind::New),
            _ => Task::none(),
        }
    }

    pub fn compress(&mut self, format: Format) {
        let paths = self.tab().paths();
        let Some(first) = paths.first() else { return };
        let stem = if paths.len() == 1 {
            let n = first.file_name().unwrap_or_default();
            let cut = name::stem_len(n, first.is_dir());
            String::from_utf8_lossy(&n.as_encoded_bytes()[..cut]).into_owned()
        } else {
            "Archive".into()
        };
        let value = format!("{stem}{}", format.ending());
        self.sheets.push(Sheet::Input {
            title: "Compress".into(),
            hint: "Name of the archive",
            value,
            ok: "Compress",
            what: InputFor::Compress,
            secret: false,
            template: None,
            paths,
            job: None,
        });
    }

    pub fn extract(&mut self) -> Task<Msg> {
        let Some(dest) = self.folder().or_else(|| {
            let p = self.tab().paths();
            p.first().and_then(|p| p.parent().map(Path::to_owned))
        }) else {
            return Task::none();
        };
        let tasks: Vec<Task<Msg>> = self
            .tab()
            .paths()
            .into_iter()
            .filter(|p| p.file_name().is_some_and(archive::can_extract))
            .collect::<Vec<_>>()
            .into_iter()
            .map(|archive| {
                self.run_op(
                    Op::Extract {
                        archive,
                        dest: dest.clone(),
                    },
                    Kind::New,
                )
            })
            .collect();
        Task::batch(tasks)
    }

    fn can_extract(&self) -> bool {
        self.tab()
            .chosen()
            .any(|i| !i.entry.is_dir() && archive::can_extract(&i.entry.name))
    }

    pub fn extract_to(&self, cx: &mut Cx<Msg>) {
        let Some(archive) = self
            .tab()
            .paths()
            .into_iter()
            .find(|p| p.file_name().is_some_and(archive::can_extract))
        else {
            return;
        };
        launch_archive(&["--extract-to".into(), archive.to_string_lossy().into_owned()], cx);
    }

    pub fn compress_dialog(&self, cx: &mut Cx<Msg>) {
        let paths = self.tab().paths();
        if paths.is_empty() {
            return;
        }
        let mut args = vec!["--compress".to_owned()];
        args.extend(paths.into_iter().map(|p| p.to_string_lossy().into_owned()));
        launch_archive(&args, cx);
    }

    pub fn context_menu(&mut self, on_item: bool, cx: &mut Cx<Msg>) {
        let t = self.tab();
        let mut m: Vec<Row<Msg>> = Vec::new();
        let paste = shared().clipboard.is_some()
            || exchange().is_some_and(|x| {
                x.offered()
                    .iter()
                    .any(|m| m == GNOME_FILES || m == URI_LIST)
            });
        if t.place == Place::Trash {
            if on_item {
                m.push(Row::new("Restore", Msg::Then(Box::new(Msg::Restore))));
                m.push(Row::new("Delete for ever", Msg::DeleteForGood).detail("Del"));
                m.push(Row::new("Properties", Msg::Properties).detail("Alt+Enter"));
            } else {
                m.push(Row::new("Empty trash", Msg::EmptyTrash));
            }
        } else if on_item {
            let one = t.selected.len() == 1;
            let dir = t.chosen().any(|i| i.entry.is_dir());
            m.push(Row::new("Open", Msg::Open).detail("Enter"));
            if dir {
                m.push(Row::new("Open in new tab", Msg::OpenNewTab).detail("Ctrl+Enter"));
                m.push(Row::new("Open in new window", Msg::OpenNewWindow));
                m.push(Row::new("Open in terminal", Msg::OpenTerminal));
            } else if one {
                m.push(Row::new("Open with\u{2026}", Msg::OpenWith));
                m.push(Row::new("Preview", Msg::Preview).detail("Space"));
                if let Some(item) = t.chosen().next()
                    && crate::cast::can(&item.path)
                {
                    m.push(Row::new("Cast\u{2026}", Msg::Cast(item.path.clone())));
                }
            }
            if t.place.folder().is_none()
                && let Some(parent) = t.chosen().next().and_then(|i| i.path.parent())
            {
                m.push(Row::new(
                    "Open its folder",
                    Msg::Go(Place::Folder(parent.into())),
                ));
            }
            m.push(Row::new("Cut", Msg::Cut).detail("Ctrl+X"));
            m.push(Row::new("Copy", Msg::Copy).detail("Ctrl+C"));
            m.push(Row::new("Copy path", Msg::CopyPath).detail("Ctrl+Shift+C"));
            m.push(Row::new("Rename", Msg::Rename).detail("F2"));
            m.push(Row::new("Move to trash", Msg::Delete).detail("Del"));
            m.push(Row::new("Delete for ever", Msg::DeleteForGood).detail("Shift+Del"));
            if t.place.folder().is_some() {
                m.push(Row::new("Make a link", Msg::MakeLink));
                if self.can_extract() {
                    m.push(Row::new("Extract here", Msg::Extract));
                    m.push(Row::new("Extract to\u{2026}", Msg::ExtractTo));
                }
                m.push(Row::new("Compress to zip", Msg::Compress(Format::Zip)));
                m.push(Row::new(
                    "Compress to tar.zst",
                    Msg::Compress(Format::TarZst),
                ));
                m.push(Row::new("Compress to 7z", Msg::Compress(Format::SevenZ)));
                m.push(Row::new("Compress\u{2026}", Msg::CompressDialog));
            }
            if dir && one {
                let p = t.paths().remove(0);
                if !self.prefs.pins.contains(&p) {
                    m.push(Row::new("Pin to side bar", Msg::Pin(p)));
                }
            }
            m.push(Row::new("Properties", Msg::Properties).detail("Alt+Enter"));
        } else {
            if t.place.folder().is_some() {
                m.push(Row::new("New folder", Msg::NewFolder).detail("Ctrl+Shift+N"));
                m.push(Row::new("New file", Msg::NewFile(None)));
                if paste {
                    m.push(Row::new("Paste", Msg::Paste).detail("Ctrl+V"));
                    m.push(Row::new("Paste as link", Msg::PasteLink));
                }
                m.push(Row::new("Open in terminal", Msg::OpenTerminal));
            }
            m.push(Row::new("Select all", Msg::SelectAll).detail("Ctrl+A"));
            m.push(Row::new("View\u{2026}", Msg::ViewMenu));
            m.push(Row::new("Sort and group\u{2026}", Msg::SortMenu));
            m.push(Row::new("Refresh", Msg::Reload).detail("F5"));
            m.push(Row::new("Properties", Msg::Properties));
        }
        cx.menu(m);
    }

    pub fn new_menu(&mut self, cx: &mut Cx<Msg>) {
        if self.folder().is_none() {
            cx.toast("Open a folder first");
            return;
        }
        let mut m = vec![
            Row::new("Folder", Msg::NewFolder).detail("Ctrl+Shift+N"),
            Row::new("Text file", Msg::NewFile(None)),
        ];
        let templates = crate::store::user_dir(&self.env.home, "TEMPLATES", "Templates");
        let mut found: Vec<PathBuf> = std::fs::read_dir(templates)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .collect();
        found.sort();
        for t in found.into_iter().take(15) {
            m.push(Row::new(shown_name(&t), Msg::NewFile(Some(t))));
        }
        cx.menu(m);
    }

    pub fn sort_menu(&mut self, cx: &mut Cx<Msg>) {
        let looks = self.tab().looks;
        let mut m: Vec<Row<Msg>> = [
            (Sort::Name, "Name"),
            (Sort::Modified, "Date modified"),
            (Sort::Type, "Type"),
            (Sort::Size, "Size"),
        ]
        .into_iter()
        .map(|(s, l)| Row::new(l, Msg::SortBy(s)).checked(looks.sort == s))
        .collect();
        m.push(Row::new("Ascending", Msg::Descending(false)).checked(!looks.descending));
        m.push(Row::new("Descending", Msg::Descending(true)).checked(looks.descending));
        for (g, l) in [
            (GroupBy::None, "No groups"),
            (GroupBy::Name, "Group by name"),
            (GroupBy::Modified, "Group by date"),
            (GroupBy::Type, "Group by type"),
            (GroupBy::Size, "Group by size"),
        ] {
            m.push(Row::new(l, Msg::Group(g)).checked(looks.group == g));
        }
        cx.menu(m);
    }

    pub fn view_menu(&mut self, cx: &mut Cx<Msg>) {
        let now = self.tab().looks.mode;
        let mut m: Vec<Row<Msg>> = Mode::ALL
            .into_iter()
            .enumerate()
            .map(|(i, mode)| {
                Row::new(mode.name(), Msg::SetMode(mode))
                    .detail(format!("Ctrl+{}", i + 1))
                    .checked(mode == now)
            })
            .collect();
        m.push(
            Row::new("Hidden files", Msg::ToggleHidden)
                .detail("Ctrl+H")
                .checked(self.prefs.hidden),
        );
        m.push(Row::new("Details pane", Msg::ToggleDetails).checked(self.prefs.details));
        if self.tab().place.folder().is_some() {
            if self.tab().looks != self.prefs.usual {
                m.push(Row::new("Make this the default view", Msg::Usual { every: false }));
            }
            if !self.prefs.views.is_empty() {
                m.push(Row::new("Use this view in every folder", Msg::Usual { every: true }));
            }
        }
        cx.menu(m);
    }

    pub fn column_menu(&mut self, cx: &mut Cx<Msg>) {
        let trash = self.tab().place == Place::Trash;
        let m = [
            Column::Modified,
            Column::Type,
            Column::Size,
            Column::Rights,
            Column::Note,
        ]
        .into_iter()
        .map(|c| {
            Row::new(c.title(trash), Msg::ToggleColumn(c))
                .checked(self.prefs.columns.iter().any(|x| x.0 == c))
        })
        .collect();
        cx.menu(m);
    }

    /// Added to what is typed in the search field.
    pub fn filter_menu(&mut self, cx: &mut Cx<Msg>) {
        let text = self.search_text.clone();
        let rows = [
            ("Pictures", "type:picture"),
            ("PDF documents", "type:pdf"),
            ("Folders", "type:folder"),
            ("Changed today", "date:today"),
            ("Changed this week", "date:week"),
            ("Changed this month", "date:month"),
            ("Larger than 10 MB", "size:>10mb"),
            ("Larger than 1 GB", "size:>1gb"),
        ]
        .into_iter()
        .map(|(label, token)| {
            let kind = token.split(':').next().unwrap_or_default();
            let mut words: Vec<&str> = text
                .split_whitespace()
                .filter(|w| !w.starts_with(&format!("{kind}:")))
                .collect();
            let on = text.split_whitespace().any(|w| w == token);
            if !on {
                words.push(token);
            }
            Row::new(label, Msg::Search(words.join(" "))).checked(on)
        })
        .collect();
        cx.menu(rows);
    }

    pub fn more_menu(&mut self, cx: &mut Cx<Msg>) {
        let mut m = vec![
            Row::new("Undo", Msg::Undo).detail("Ctrl+Z"),
            Row::new("Redo", Msg::Redo).detail("Ctrl+Y"),
            Row::new("Select all", Msg::SelectAll).detail("Ctrl+A"),
            Row::new("Select the others", Msg::Invert),
            Row::new("New tab", Msg::NewTab(None)).detail("Ctrl+T"),
            Row::new("Copy path", Msg::CopyPath).detail("Ctrl+Shift+C"),
            Row::new("Open in terminal", Msg::OpenTerminal),
            Row::new("Connect to a server\u{2026}", Msg::ConnectServer),
        ];
        if self.can_extract() {
            m.push(Row::new("Extract here", Msg::Extract));
            m.push(Row::new("Extract to\u{2026}", Msg::ExtractTo));
        }
        if self.tab().place.folder().is_some() && !self.tab().selected.is_empty() {
            m.push(Row::new("Compress\u{2026}", Msg::CompressDialog));
        }
        m.push(Row::new("Properties", Msg::Properties).detail("Alt+Enter"));
        cx.menu(m);
    }

    pub fn tab_menu(&mut self, i: usize, cx: &mut Cx<Msg>) {
        let place = self.tabs.get(i).map(|t| t.place.clone());
        let mut m = vec![
            Row::new("New tab", Msg::NewTab(None)).detail("Ctrl+T"),
            Row::new("Duplicate tab", Msg::NewTab(place)),
            Row::new("Move to a new window", Msg::TabToWindow(i)),
            Row::new("Close tab", Msg::CloseTab(i)).detail("Ctrl+W"),
        ];
        if self.tabs.len() > 1 {
            m.push(Row::new("Close the other tabs", Msg::CloseOthers(i)));
        }
        if !shared().closed.is_empty() {
            m.push(Row::new("Reopen closed tab", Msg::ReopenTab).detail("Ctrl+Shift+T"));
        }
        cx.menu(m);
    }

    pub fn path_go(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        let Some(text) = self.path_text.take() else {
            return Task::none();
        };
        let text = text.trim();
        if text.contains("://") && !text.starts_with("file://") {
            if text.starts_with("trash:") {
                return self.go(Place::Trash, cx);
            }
            return self.mount_address(text.to_owned());
        }
        let path = uri::path(text.as_bytes()).unwrap_or_else(|| match text.strip_prefix('~') {
            Some(rest) => self.env.home.join(rest.trim_start_matches('/')),
            None => PathBuf::from(text),
        });
        let path = if path.is_absolute() {
            path
        } else {
            self.folder()
                .unwrap_or_else(|| self.env.home.clone())
                .join(path)
        };
        match std::fs::metadata(&path) {
            Ok(m) if m.is_dir() => self.go(Place::Folder(path), cx),
            Ok(_) => {
                let (Some(dir), Some(file)) = (path.parent(), path.file_name()) else {
                    return Task::none();
                };
                let file = file.to_owned();
                let task = self.go(Place::Folder(dir.into()), cx);
                self.tab_mut().wanted.insert(file);
                task
            }
            Err(e) => {
                cx.toast(nexus_fs::job::words(&e));
                self.path_text = Some(text.to_owned());
                Task::none()
            }
        }
    }
}

fn run_question(path: &Path, risk: &Risk) -> Sheet {
    let name = shown_name(path);
    let (title, body, run) = match risk {
        Risk::Script => (
            format!("\u{201c}{name}\u{201d} is a script"),
            vec!["Running it lets it do anything you can do.".into()],
            true,
        ),
        Risk::Program => (
            format!("\u{201c}{name}\u{201d} is a program"),
            vec!["Run it only when you know where it came from.".into()],
            true,
        ),
        Risk::Shortcut(command) => (
            format!("\u{201c}{name}\u{201d} is a shortcut"),
            vec![
                "Whatever its name and picture say, it would run:".into(),
                command.chars().take(300).collect(),
            ],
            true,
        ),
        Risk::Windows => (
            format!("\u{201c}{name}\u{201d} is a Windows program"),
            vec!["It does not run here by itself.".into()],
            false,
        ),
    };
    let mut list = vec![("Cancel", Msg::SheetClose)];
    if matches!(risk, Risk::Script | Risk::Shortcut(_)) {
        list.push((
            "Open in editor",
            Msg::Then(Box::new(Msg::Edit(path.into()))),
        ));
    }
    if run {
        list.push(("Run", Msg::Then(Box::new(Msg::Run(path.into())))));
    }
    let mut sheet = buttons(title, body, list, Msg::SheetClose, None);
    if let Sheet::Buttons { focus, .. } = &mut sheet {
        *focus = 0;
    }
    sheet
}

fn when(t: i64, size: u64, dir: bool) -> String {
    if dir {
        format!("Folder, changed {}", types::date(t))
    } else {
        format!("{}, changed {}", types::size(size), types::date(t))
    }
}

/// The sheet for a job's question.
fn question(id: u64, q: &Question) -> Sheet {
    let say = |a: Answer| Msg::Answer(id, a);
    match q {
        Question::Clash {
            source,
            dest,
            can_replace,
        } => Sheet::Clash {
            job: id,
            title: format!(
                "\u{201c}{}\u{201d} is already in {}",
                shown_name(&dest.path),
                dest.path.parent().map(shown_name).unwrap_or_default()
            ),
            sides: [
                format!("There now: {}", when(dest.mtime, dest.size, dest.dir)),
                format!("Arriving: {}", when(source.mtime, source.size, source.dir)),
            ],
            can_replace: *can_replace,
            folder: source.dir && dest.dir,
            all: false,
            focus: 1,
        },
        Question::Error { path, what } => buttons(
            format!("Problem with \u{201c}{}\u{201d}", shown_name(path)),
            vec![what.clone()],
            vec![
                ("Cancel", say(Answer::Cancel)),
                ("Skip all", say(Answer::Skip(true))),
                ("Skip", say(Answer::Skip(false))),
                ("Try again", say(Answer::Retry)),
            ],
            say(Answer::Cancel),
            Some(id),
        ),
        Question::NoSpace { needed, free } => buttons(
            "Not enough free space",
            vec![format!(
                "{} are needed and {} are free.",
                types::size(*needed),
                types::size(*free)
            )],
            vec![
                ("Go on anyway", say(Answer::Continue)),
                ("Check again", say(Answer::Retry)),
                ("Cancel", say(Answer::Cancel)),
            ],
            say(Answer::Cancel),
            Some(id),
        ),
        Question::BadName { path, suggestion } => buttons(
            "This drive does not take the name",
            vec![format!(
                "\u{201c}{}\u{201d} can be saved as \u{201c}{}\u{201d}.",
                shown_name(path),
                name::shown(suggestion)
            )],
            vec![
                ("Cancel", say(Answer::Cancel)),
                ("Skip", say(Answer::Skip(false))),
                ("Use that name", say(Answer::Continue)),
            ],
            say(Answer::Cancel),
            Some(id),
        ),
        Question::NoTrash { paths } => {
            let mut s = buttons(
                "This disk has no trash",
                vec![format!(
                    "Delete {} for ever instead?",
                    count(paths.len(), paths.first().map(PathBuf::as_path))
                )],
                vec![
                    ("Cancel", say(Answer::Cancel)),
                    ("Delete for ever", say(Answer::Continue)),
                ],
                say(Answer::Cancel),
                Some(id),
            );
            if let Sheet::Buttons { focus, .. } = &mut s {
                *focus = 0;
            }
            s
        }
        Question::TooBig { archive, bytes } => buttons(
            "This archive unpacks to a lot",
            vec![format!(
                "\u{201c}{}\u{201d} is already past {} and goes on. Archives made to fill a disk look like this.",
                shown_name(archive),
                types::size(*bytes)
            )],
            vec![
                ("Go on", say(Answer::Continue)),
                ("Stop", say(Answer::Cancel)),
            ],
            say(Answer::Cancel),
            Some(id),
        ),
        Question::Password { archive, wrong } => Sheet::Input {
            title: if *wrong {
                "That password is wrong".into()
            } else {
                format!("Password for \u{201c}{}\u{201d}", shown_name(archive))
            },
            hint: "Password",
            value: String::new(),
            ok: "Unpack",
            what: InputFor::Password,
            secret: true,
            template: None,
            paths: Vec::new(),
            job: Some(id),
        },
    }
}

/// Add `path` to the desktop's list of recent files.
pub fn add_recent(file: &Path, path: &Path) {
    if !nexus_config::load().settings.privacy.keep_recent {
        return;
    }
    let old = std::fs::read_to_string(file).unwrap_or_default();
    let now = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let href = uri::of(path);
    if let Some(new) = with_recent(&old, &href, &now) {
        let _ = nexus_config::write_atomic(file, new.as_bytes());
    }
}

fn with_recent(old: &str, href: &str, now: &str) -> Option<String> {
    let entry = format!(
        "  <bookmark href=\"{href}\" added=\"{now}\" modified=\"{now}\" visited=\"{now}\"></bookmark>\n"
    );
    if old.trim().is_empty() {
        return Some(format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<xbel version=\"1.0\">\n{entry}</xbel>\n"
        ));
    }
    // Another program's list is only added to, never rewritten.
    let end = old.rfind("</xbel>")?;
    let mut out = old[..end].to_owned();
    if let Some(at) = out.find(&format!("<bookmark href=\"{href}\"")) {
        let tag_end = at + out[at..].find('>')?;
        let tag = &out[at..tag_end];
        let m = tag.find("modified=\"")? + at + 10;
        let close = m + out[m..].find('"')?;
        out.replace_range(m..close, now);
    } else {
        out.push_str(&entry);
    }
    out.push_str("</xbel>\n");
    Some(out)
}

fn launch_archive(args: &[String], cx: &mut Cx<Msg>) {
    let bin = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("nexus-archive")))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("nexus-archive"));
    match std::process::Command::new(bin).args(args).spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || {
                // Reap child process so no zombie remains.
                let _ = child.wait();
            });
        }
        Err(_) => cx.toast("Archives did not start"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_list_keeps_what_others_wrote() {
        let a = with_recent("", "file:///a", "2026-01-01T00:00:00Z").unwrap();
        let b = with_recent(&a, "file:///b", "2026-01-02T00:00:00Z").unwrap();
        let c = with_recent(&b, "file:///a", "2026-01-03T00:00:00Z").unwrap();
        assert_eq!(c.matches("<bookmark").count(), 2);
        assert_eq!(
            crate::load::parse_recent(&c),
            [PathBuf::from("/a"), PathBuf::from("/b")]
        );
        assert_eq!(with_recent("garbage", "file:///a", "x"), None);
    }
}
