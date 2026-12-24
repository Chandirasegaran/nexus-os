//! The questions and panels that come up over the window.

use crate::actions::{InputFor, Kind as JobKind, Props, Sheet, off, shown_name};
use crate::app::{Files, INPUT_ID, Msg};
use crate::{open, thumbs, types};
use iced::widget::{Space, column, container, image, row, text, text_input};
use iced::{Alignment, Element, Length, Task};
use nexus_app::Cx;
use nexus_fs::{Answer, Op, name};
use nexus_ui::{Kind, Ui};
use serde_json::{Value, json};
use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

#[derive(Debug, Clone)]
pub enum Content {
    Loading,
    Picture(image::Handle),
    Text(String),
    Facts(Vec<String>),
}

#[derive(Debug, Clone)]
pub struct Preview {
    pub path: PathBuf,
    pub title: String,
    pub content: Content,
}

impl Preview {
    pub fn debug(&self) -> Value {
        let (kind, text) = match &self.content {
            Content::Loading => ("loading", String::new()),
            Content::Picture(_) => ("picture", String::new()),
            Content::Text(t) => ("text", t.chars().take(200).collect()),
            Content::Facts(f) => ("facts", f.join("; ")),
        };
        json!({"kind": "preview", "title": self.title, "content": kind, "text": text})
    }
}

fn facts(path: &Path) -> Vec<String> {
    let Some(e) = nexus_fs::entry::stat(path) else {
        return vec!["It is no longer there".into()];
    };
    let mut out = vec![types::of(&e.ending(), e.is_dir()).0];
    if e.is_dir() {
        let mut names = Vec::new();
        let _ = nexus_fs::list(path, &AtomicBool::new(false), |b| {
            names.extend(b.into_iter().map(|e| name::shown(&e.name)));
        });
        names.sort();
        out.push(format!("{} things inside", names.len()));
        out.extend(names.into_iter().take(12));
    } else {
        out.push(types::size(e.size));
        out.push(format!("Changed {}", types::date(e.mtime)));
    }
    out
}

/// What there is to see of a file. Runs on its own thread.
fn look(path: &Path) -> Content {
    let Some(e) = nexus_fs::entry::stat(path) else {
        return Content::Facts(vec!["It is no longer there".into()]);
    };
    if e.kind == nexus_fs::Kind::File {
        if thumbs::can(&e.ending())
            && let Some((handle, _)) = thumbs::make(path, e.mtime, thumbs::LARGE)
        {
            return Content::Picture(handle);
        }
        let mut data = Vec::new();
        if let Ok(f) = std::fs::File::open(path)
            && f.take(32 << 10).read_to_end(&mut data).is_ok()
            && !data.contains(&0)
        {
            let text = match std::str::from_utf8(&data) {
                Ok(t) => Some(t),
                // Cut in the middle of a letter.
                Err(x) if x.error_len().is_none() => {
                    std::str::from_utf8(&data[..x.valid_up_to()]).ok()
                }
                Err(_) => None,
            };
            if let Some(t) = text {
                return Content::Text(
                    t.lines()
                        .take(60)
                        .map(|l| l.chars().take(160).collect::<String>())
                        .collect::<Vec<_>>()
                        .join("\n"),
                );
            }
        }
    }
    Content::Facts(facts(path))
}

/// New names for many things: a pattern (`Photo ##`, `{name} old`) or find
/// and replace. The ending stays.
pub fn bulk_names(paths: &[PathBuf], find: &str, replace: &str, pattern: &str) -> Vec<OsString> {
    paths
        .iter()
        .enumerate()
        .map(|(n, p)| {
            let old = p.file_name().unwrap_or_default();
            let (Some(text), cut) = (old.to_str(), name::stem_len(old, p.is_dir())) else {
                return old.to_owned();
            };
            let (stem, ending) = text.split_at(cut.min(text.len()));
            let mut new = if pattern.is_empty() {
                stem.to_owned()
            } else {
                let mut s = pattern.replace("{name}", stem);
                if let Some(start) = s.find('#') {
                    let width = s[start..].chars().take_while(|&c| c == '#').count();
                    s.replace_range(start..start + width, &format!("{:0width$}", n + 1));
                } else if !pattern.contains("{name}") && paths.len() > 1 {
                    s = format!("{s} {}", n + 1);
                }
                s
            };
            if !find.is_empty() {
                new = new.replace(find, replace);
            }
            format!("{new}{ending}").into()
        })
        .collect()
}

fn gather(paths: &[PathBuf]) -> Props {
    let first = paths.first().cloned().unwrap_or_default();
    let mut rows = Vec::new();
    let mut mode = None;
    let mut size = None;
    if paths.len() == 1 {
        let meta = first.symlink_metadata().ok();
        let dir = meta.as_ref().is_some_and(std::fs::Metadata::is_dir);
        let ending = nexus_fs::entry::stat(&first).map_or_else(String::new, |e| e.ending());
        rows.push(("Type", types::of(&ending, dir).0));
        if let Some(m) = types::mime(&ending, dir) {
            rows.push(("Kind", m));
        }
        rows.push((
            "Where",
            first
                .parent()
                .map_or_else(|| "/".into(), |p| p.display().to_string()),
        ));
        if let Some(meta) = &meta {
            if meta.file_type().is_symlink() {
                let to = std::fs::read_link(&first).unwrap_or_default();
                rows.push(("Points to", to.display().to_string()));
            } else {
                mode = Some(meta.mode() & 0o7777);
                if !dir {
                    size = Some((1, meta.len()));
                }
            }
            rows.push(("Modified", types::date(meta.mtime())));
            rows.push(("Read", types::date(meta.atime())));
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
        rows.push(("Things", paths.len().to_string()));
    }
    Props {
        title: if paths.len() == 1 {
            shown_name(&first)
        } else {
            format!("{} things", paths.len())
        },
        paths: paths.to_vec(),
        rows,
        mode,
        size,
        hash: None,
    }
}

/// Files and bytes in all of them, links not followed.
fn total(paths: &[PathBuf]) -> (u64, u64) {
    let (mut files, mut bytes) = (0, 0u64);
    let mut todo: Vec<PathBuf> = paths.to_vec();
    while let Some(p) = todo.pop() {
        let Ok(m) = p.symlink_metadata() else {
            continue;
        };
        if m.is_dir() {
            if let Ok(read) = std::fs::read_dir(&p) {
                todo.extend(read.flatten().map(|e| e.path()));
            }
        } else {
            files += 1;
            bytes = bytes.saturating_add(m.len());
        }
    }
    (files, bytes)
}

impl Files {
    pub fn properties(&mut self) -> Task<Msg> {
        let mut paths = self.tab().paths();
        if paths.is_empty() {
            paths.extend(self.folder());
        }
        if paths.is_empty() {
            return Task::none();
        }
        let props = gather(&paths);
        let count = props.size.is_none();
        self.sheets.push(Sheet::Properties(Box::new(props)));
        // A network folder is not walked without being asked.
        if count && !paths.iter().any(|p| crate::app::gvfs(p)) {
            off(move || total(&paths), |(f, b)| Msg::Sized(f, b))
        } else {
            Task::none()
        }
    }

    pub fn checksum(&mut self) -> Task<Msg> {
        let Some(Sheet::Properties(p)) = self.sheets.first_mut() else {
            return Task::none();
        };
        let Some(path) = p.paths.first().cloned() else {
            return Task::none();
        };
        p.hash = Some("Working\u{2026}".into());
        off(
            move || {
                std::process::Command::new("sha256sum")
                    .arg("--")
                    .arg(&path)
                    .output()
                    .ok()
                    .filter(|o| o.status.success())
                    .and_then(|o| {
                        String::from_utf8_lossy(&o.stdout)
                            .split_whitespace()
                            .next()
                            .map(|h| h.trim_start_matches('\\').to_owned())
                    })
                    .unwrap_or_else(|| "It could not be read".into())
            },
            Msg::Hashed,
        )
    }

    pub fn chmod(&mut self, mode: u32) {
        let Some(Sheet::Properties(p)) = self.sheets.first_mut() else {
            return;
        };
        let Some(path) = p.paths.first() else { return };
        if std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).is_ok() {
            p.mode = Some(mode);
        } else {
            self.sheets.clear();
            self.queued.push(Task::done(Msg::Toast(
                "Only its owner can change that".into(),
            )));
        }
    }

    pub fn preview(&mut self, _cx: &mut Cx<Msg>) -> Task<Msg> {
        let t = self.tab();
        let Some(item) = t
            .focus
            .filter(|i| t.selected.contains(i))
            .and_then(|i| t.item(i))
        else {
            return Task::none();
        };
        let path = item.path.clone();
        self.sheets.push(Sheet::Preview(Box::new(Preview {
            title: item.shown(),
            path: path.clone(),
            content: Content::Loading,
        })));
        off(
            move || (look(&path), path),
            |(content, path)| Msg::Previewed(path, content),
        )
    }

    pub fn previewed(&mut self, path: &Path, content: Content) {
        for s in &mut self.sheets {
            if let Sheet::Preview(p) = s
                && p.path == path
            {
                p.content = content.clone();
            }
        }
    }

    pub fn ask_unlock(&mut self, id: String) {
        self.sheets.push(password_sheet(
            "Unlock the disk",
            "Unlock",
            InputFor::Unlock,
            vec![PathBuf::from(id)],
        ));
    }

    pub fn ask_server_password(&mut self, address: String) {
        self.sheets.push(password_sheet(
            "Password for the server",
            "Connect",
            InputFor::ServerPassword,
            vec![PathBuf::from(address)],
        ));
    }

    pub fn sheet_typed(&mut self, field: usize, value: String) {
        match self.sheets.first_mut() {
            Some(Sheet::Input { value: v, .. }) => *v = value,
            Some(Sheet::Rename {
                find,
                replace,
                pattern,
                ..
            }) => match field {
                0 => *pattern = value,
                1 => *find = value,
                _ => *replace = value,
            },
            _ => {}
        }
    }

    pub fn sheet_toggle(&mut self) {
        match self.sheets.first_mut() {
            Some(Sheet::Clash { all, .. }) => *all = !*all,
            Some(Sheet::OpenWith { always, .. }) => *always = !*always,
            _ => {}
        }
    }

    pub fn sheet_pick(&mut self, i: usize) {
        if let Some(Sheet::OpenWith { pick, .. }) = self.sheets.first_mut() {
            *pick = i;
        }
    }

    /// Escape, or a click beside the sheet.
    pub fn sheet_close(&mut self, _cx: &mut Cx<Msg>) -> Task<Msg> {
        if self.sheets.is_empty() {
            return Task::none();
        }
        match self.sheets.remove(0) {
            // A job waits for a word: cancel it.
            s if s.job().is_some() => {
                let id = s.job().unwrap_or_default();
                self.sheets.insert(0, s);
                self.answer(id, Answer::Cancel);
            }
            Sheet::StillWorking => self.closing = false,
            _ => {}
        }
        Task::none()
    }

    pub fn sheet_ok(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        if self.sheets.is_empty() {
            return Task::none();
        }
        match self.sheets.remove(0) {
            Sheet::Input {
                value,
                what,
                template,
                paths,
                job,
                ..
            } => match what {
                InputFor::Password => {
                    if let Some(id) = job {
                        self.answer(id, Answer::Password(value));
                    }
                }
                InputFor::Server => return self.mount_address(value.trim().to_owned()),
                InputFor::ServerPassword => {
                    let address = paths
                        .first()
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    return self.connect(address, Some(value));
                }
                InputFor::Unlock => {
                    let id = paths
                        .first()
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    return off(
                        move || {
                            crate::disks::unlock(&id, &value)
                                .and_then(|clear| crate::disks::mount(&clear))
                        },
                        |r| match r {
                            Ok(at) => Msg::Go(crate::tab::Place::Folder(at)),
                            Err(e) => Msg::Toast(e),
                        },
                    );
                }
                InputFor::NewFolder | InputFor::NewFile => {
                    if let Err(why) = name::check(OsStr::new(&value)) {
                        cx.toast(why);
                        return Task::none();
                    }
                    let Some(dir) = self.folder() else {
                        return Task::none();
                    };
                    let name = value.into();
                    let op = if what == InputFor::NewFolder {
                        Op::NewFolder { dir, name }
                    } else {
                        Op::NewFile {
                            dir,
                            name,
                            template,
                        }
                    };
                    return self.run_op(op, JobKind::New);
                }
                InputFor::Compress => {
                    if let Err(why) = name::check(OsStr::new(&value)) {
                        cx.toast(why);
                        return Task::none();
                    }
                    let Some(dest) = self
                        .folder()
                        .or_else(|| paths.first()?.parent().map(Path::to_owned))
                    else {
                        return Task::none();
                    };
                    let format = if value.ends_with(".7z") {
                        nexus_fs::archive::Format::SevenZ
                    } else if value.ends_with(".tar.zst") {
                        nexus_fs::archive::Format::TarZst
                    } else {
                        nexus_fs::archive::Format::Zip
                    };
                    return self.run_op(
                        Op::Compress {
                            sources: paths,
                            dest,
                            name: value.into(),
                            format,
                        },
                        JobKind::New,
                    );
                }
            },
            Sheet::Rename {
                paths,
                find,
                replace,
                pattern,
            } => {
                let names = bulk_names(&paths, &find, &replace, &pattern);
                if let Some(why) = names.iter().find_map(|n| name::check(n).err()) {
                    cx.toast(why);
                    return Task::none();
                }
                let list: Vec<(PathBuf, OsString)> = paths
                    .into_iter()
                    .zip(names)
                    .filter(|(p, n)| p.file_name() != Some(n))
                    .collect();
                if !list.is_empty() {
                    return self.run_op(Op::Rename(list), JobKind::New);
                }
            }
            Sheet::OpenWith {
                path,
                mime,
                programs,
                pick,
                always,
            } => {
                if let Some(p) = programs.get(pick) {
                    if always && let Err(e) = open::set_default(&self.env.home, &mime, &p.id) {
                        cx.toast(format!("Not remembered: {e}"));
                    }
                    self.open_using(p, &path, cx);
                }
            }
            other => self.sheets.insert(0, other),
        }
        Task::none()
    }
}

fn password_sheet(title: &str, ok: &'static str, what: InputFor, paths: Vec<PathBuf>) -> Sheet {
    Sheet::Input {
        title: title.into(),
        hint: "Password",
        value: String::new(),
        ok,
        what,
        secret: true,
        template: None,
        paths,
        job: None,
    }
}

fn button<'a>(ui: Ui, label: String, solid: bool, message: Msg, focused: bool) -> Element<'a, Msg> {
    let kind = if solid { Kind::Solid } else { Kind::Plain };
    ui.button(label, kind, Some(message), focused)
        .height(34)
        .into()
}

fn buttons<'a>(ui: Ui, list: Vec<(String, Msg)>, focus: usize) -> Element<'a, Msg> {
    let last = list.len().saturating_sub(1);
    let mut line = row![].spacing(8);
    for (i, (label, message)) in list.into_iter().enumerate() {
        line = line.push(button(ui, label, i == last, message, i == focus));
    }
    container(line.wrap())
        .width(Length::Fill)
        .align_x(Alignment::End)
        .into()
}

fn title<'a>(words: String) -> Element<'a, Msg> {
    text(words)
        .size(15)
        .font(nexus_ui::bold())
        .width(Length::Fill)
        .wrapping(text::Wrapping::WordOrGlyph)
        .into()
}

fn body<'a>(words: String) -> Element<'a, Msg> {
    text(words)
        .size(13)
        .width(Length::Fill)
        .wrapping(text::Wrapping::WordOrGlyph)
        .into()
}

fn field<'a>(ui: Ui, hint: &'a str, value: &'a str, n: usize) -> text_input::TextInput<'a, Msg> {
    ui.text_field(hint, value)
        .on_input(move |v| Msg::SheetTyped(n, v))
}

fn switch<'a>(ui: Ui, label: &'a str, on: bool, message: Msg) -> Element<'a, Msg> {
    row![ui.toggle(on, Some(message), false), text(label).size(13),]
        .spacing(10)
        .align_y(Alignment::Center)
        .into()
}

pub fn view<'a>(
    f: &'a Files,
    sheet: &'a Sheet,
    cx: &'a Cx<Msg>,
) -> Option<(Element<'a, Msg>, Msg)> {
    let ui = cx.ui;
    let mut col = column![].spacing(12);
    let mut width = 440.0;
    let mut dismiss = Msg::SheetClose;
    match sheet {
        Sheet::Buttons {
            title: t,
            body: b,
            buttons: list,
            escape,
            focus,
            ..
        } => {
            col = col.push(title(t.clone()));
            for line in b {
                col = col.push(body(line.clone()));
            }
            col = col.push(buttons(ui, list.clone(), *focus));
            dismiss = (**escape).clone();
        }
        Sheet::Clash {
            job,
            title: t,
            sides,
            can_replace,
            folder,
            all,
            focus,
        } => {
            col = col
                .push(title(t.clone()))
                .push(body(sides[0].clone()))
                .push(body(sides[1].clone()))
                .push(switch(ui, "Do this for all", *all, Msg::SheetToggle));
            let mut list = vec![
                ("Skip".to_owned(), Msg::ClashAnswer(*job, 0)),
                ("Keep both".to_owned(), Msg::ClashAnswer(*job, 1)),
            ];
            if *can_replace {
                let label = if *folder { "Merge" } else { "Replace" };
                list.push((label.to_owned(), Msg::ClashAnswer(*job, 2)));
            }
            let mut line = row![button(
                ui,
                "Cancel".into(),
                false,
                Msg::Answer(*job, Answer::Cancel),
                false
            )]
            .spacing(8);
            line = line.push(Space::new().width(Length::Fill));
            for (i, (label, message)) in list.into_iter().enumerate() {
                line = line.push(button(ui, label, i == 1, message, i == *focus));
            }
            col = col.push(line);
            dismiss = Msg::Answer(*job, Answer::Cancel);
        }
        Sheet::Input {
            title: t,
            hint,
            value,
            ok,
            secret,
            job,
            ..
        } => {
            if let Some(id) = job {
                dismiss = Msg::Answer(*id, Answer::Cancel);
            }
            col = col
                .push(title(t.clone()))
                .push(field(ui, hint, value, 0).id(INPUT_ID).secure(*secret))
                .push(buttons(
                    ui,
                    vec![
                        ("Cancel".into(), dismiss.clone()),
                        ((*ok).to_owned(), Msg::SheetOk),
                    ],
                    usize::MAX,
                ));
        }
        Sheet::Rename {
            paths,
            find,
            replace,
            pattern,
        } => {
            col = col
                .push(title(format!("Rename {} things", paths.len())))
                .push(field(ui, "New name, e.g. Photo ##", pattern, 0).id(INPUT_ID))
                .push(
                    row![
                        field(ui, "Find", find, 1),
                        field(ui, "Replace with", replace, 2)
                    ]
                    .spacing(8),
                );
            let names = bulk_names(&paths[..paths.len().min(4)], find, replace, pattern);
            let mut preview = column![].spacing(2);
            for (p, n) in paths.iter().zip(names) {
                preview = preview.push(
                    text(format!("{}  \u{2192}  {}", shown_name(p), name::shown(&n)))
                        .size(12)
                        .color(ui.mute())
                        .wrapping(text::Wrapping::None),
                );
            }
            col = col.push(container(preview).width(Length::Fill).clip(true));
            col = col.push(buttons(
                ui,
                vec![
                    ("Cancel".into(), Msg::SheetClose),
                    ("Rename".into(), Msg::SheetOk),
                ],
                usize::MAX,
            ));
        }
        Sheet::OpenWith {
            path,
            programs,
            pick,
            always,
            ..
        } => {
            col = col.push(title(format!("Open {} with", shown_name(path))));
            let mut list = column![].spacing(2);
            for (i, p) in programs.iter().enumerate() {
                list = list.push(
                    ui.row_button(
                        text(p.name.clone()).size(13),
                        Some(Msg::SheetPick(i)),
                        i == *pick,
                        false,
                    )
                    .height(32),
                );
            }
            if programs.is_empty() {
                col = col.push(body("No program is installed for this.".into()));
            } else {
                col = col
                    .push(
                        container(ui.scroll(list)).max_height((cx.size.height - 240.0).max(100.0)),
                    )
                    .push(switch(
                        ui,
                        "Always use it for this type",
                        *always,
                        Msg::SheetToggle,
                    ));
            }
            col = col.push(buttons(
                ui,
                vec![
                    ("Cancel".into(), Msg::SheetClose),
                    ("Open".into(), Msg::SheetOk),
                ],
                usize::MAX,
            ));
        }
        Sheet::Properties(p) => {
            col = col.push(title(p.title.clone()));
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
            let mut rows = column![].spacing(5);
            for (k, v) in &p.rows {
                rows = rows.push(fact(k, v.clone()));
            }
            let size = match p.size {
                Some((1, bytes)) => {
                    format!("{} ({bytes} bytes)", types::size(bytes))
                }
                Some((files, bytes)) => format!("{}, {files} files", types::size(bytes)),
                None => "Counting\u{2026}".into(),
            };
            rows = rows.push(fact("Size", size));
            if let Some(h) = &p.hash {
                rows = rows.push(fact("SHA-256", h.clone()));
            }
            col = col.push(rows);
            let one_file = p.paths.len() == 1 && p.paths[0].is_file();
            if let Some(mode) = p.mode
                && p.paths.len() == 1
            {
                col = col.push(switch(
                    ui,
                    "I can change it",
                    mode & 0o200 != 0,
                    Msg::Chmod(mode ^ 0o200),
                ));
                col = col.push(switch(
                    ui,
                    "Others can read it",
                    mode & 0o004 != 0,
                    Msg::Chmod(mode ^ if p.paths[0].is_dir() { 0o055 } else { 0o044 }),
                ));
                if one_file {
                    col = col.push(switch(
                        ui,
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
            let mut list = Vec::new();
            if one_file && p.hash.is_none() {
                list.push(("Checksum".into(), Msg::Checksum));
            }
            list.push(("Close".into(), Msg::SheetClose));
            col = col.push(buttons(ui, list, usize::MAX));
        }
        Sheet::Preview(p) => {
            width = 720.0;
            col = col.push(title(p.title.clone()));
            let room = (cx.size.height - 190.0).max(120.0);
            let inside: Element<'a, Msg> = match &p.content {
                Content::Loading => body("Reading\u{2026}".into()),
                Content::Picture(h) => image(h.clone()).width(Length::Fill).height(room).into(),
                Content::Text(t) => container(
                    ui.scroll(
                        text(t.as_str())
                            .size(12)
                            .font(nexus_ui::mono())
                            .width(Length::Fill),
                    ),
                )
                .max_height(room)
                .into(),
                Content::Facts(f) => {
                    let mut c = column![].spacing(4);
                    for line in f {
                        c = c.push(body(line.clone()));
                    }
                    c.into()
                }
            };
            col = col.push(inside);
            col = col.push(buttons(
                ui,
                vec![("Close".into(), Msg::SheetClose)],
                usize::MAX,
            ));
        }
        Sheet::StillWorking => {
            col = col.push(title("Still working".into()));
            for j in &f.jobs {
                col = col.push(body(j.label.clone()));
            }
            col = col.push(buttons(
                ui,
                vec![
                    ("Cancel and close".into(), Msg::CancelAll),
                    ("Keep working".into(), Msg::SheetClose),
                ],
                1,
            ));
        }
        Sheet::PropertiesWanted => return None,
    }
    let card = ui
        .panel(col, 14.0)
        .padding(18)
        .width((cx.size.width - 24.0).min(width));
    Some((card.into(), dismiss))
}
