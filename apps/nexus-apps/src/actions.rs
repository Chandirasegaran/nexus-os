//! Background tasks, dialogs, keyboard actions and sheet flows.

use crate::app::{Apps, Busy, Msg, Sheet};
use crate::worker::off_or;
use iced::{
    Task,
    keyboard::{Key, key::Named},
    widget::operation,
};
use nexus_app::{Cx, Dialog, KeyPress};
use nexus_appd::{
    Plan, Status,
    service::client,
    work::{Job, NO_ROOM, Work},
};
use nexus_apps::{
    model::{self, Source},
    store,
    unpack::FileKind,
    user::{Home, Looked},
};
use std::{path::PathBuf, process::Command};

/// The message that removes, with or without the data folders.
type Remove = Box<dyn Fn(Vec<PathBuf>) -> Msg>;

impl Apps {
    pub fn typed(&mut self, k: KeyPress, cx: &mut Cx<Msg>) -> Task<Msg> {
        if self.busy.is_some() {
            return Task::none();
        }
        if k.modifiers.control() {
            return self.ctrl_key(&k.key, cx);
        }
        let named = match k.key {
            Key::Named(n) => Some(n),
            _ => None,
        };
        let msg = match named {
            Some(Named::Tab) => {
                self.step_ring(k.modifiers.shift());
                return Task::none();
            }
            Some(Named::ArrowDown | Named::ArrowUp | Named::Home | Named::End) => {
                self.move_selection(named);
                return Task::none();
            }
            Some(Named::F5) => Msg::CheckUpdates,
            Some(Named::Escape) => Msg::Cancel,
            Some(Named::Enter | Named::Space) => match self.activate_key() {
                Some(m) => m,
                None => return Task::none(),
            },
            Some(Named::Delete) if self.page == 0 && self.sheet.is_none() => {
                match self.visible().get(self.selected) {
                    Some(&i) => Msg::Uninstall(i),
                    None => return Task::none(),
                }
            }
            _ => return Task::none(),
        };
        self.update_msg(msg, cx)
    }

    fn ctrl_key(&mut self, key: &Key, cx: &mut Cx<Msg>) -> Task<Msg> {
        let Key::Character(c) = key else {
            return Task::none();
        };
        let msg = match c.as_str() {
            "1" => Msg::Page(0),
            "2" => Msg::Page(1),
            "3" => Msg::Page(2),
            "f" => return operation::focus(crate::app::SEARCH),
            "z" if !self.status.undo.is_empty() => Msg::AskUndo,
            _ => return Task::none(),
        };
        self.update_msg(msg, cx)
    }

    fn step_ring(&mut self, back: bool) {
        let n = self.controls().len();
        if n == 0 {
            return;
        }
        self.ring = Some(match self.ring {
            Some(i) => (i + if back { n - 1 } else { 1 }) % n,
            None if back => n - 1,
            None => 0,
        });
    }

    fn move_selection(&mut self, named: Option<Named>) {
        self.ring = None;
        let last = self.rows_on_page().saturating_sub(1);
        self.selected = match named {
            Some(Named::ArrowDown) => (self.selected + 1).min(last),
            Some(Named::ArrowUp) => self.selected.saturating_sub(1),
            Some(Named::Home) => 0,
            _ => last,
        };
    }

    fn activate_key(&self) -> Option<Msg> {
        if let Some(i) = self.ring {
            return self.controls().get(i).cloned();
        }
        if self.sheet.is_some() {
            return Some(Msg::Confirm);
        }
        self.primary()
    }

    fn primary(&self) -> Option<Msg> {
        match self.page {
            0 => self.visible().get(self.selected).map(|&i| Msg::Open(i)),
            1 => {
                let Some(Ok(u)) = &self.updates else {
                    return None;
                };
                let c = u.update.install.get(self.selected)?;
                Some(Msg::Run(
                    Job::Update(vec![c.name.clone()]),
                    format!("Updating {}", c.name),
                    false,
                ))
            }
            _ => {
                let package = self.found().get(self.selected)?.package.clone();
                Some(match self.installed_package(&package) {
                    Some(i) => Msg::Open(i),
                    None => Msg::Install(package),
                })
            }
        }
    }

    pub fn ask_uninstall(
        &mut self,
        i: usize,
        plan: Result<Plan, String>,
        data: Vec<PathBuf>,
        cx: &mut Cx<Msg>,
    ) {
        let Some(row) = self.rows.as_ref().and_then(|r| r.get(i)).cloned() else {
            return;
        };
        let (mut body, remove): (String, Remove) = match &row.source {
            Source::Deb { package, .. } => {
                let plan = match plan {
                    Ok(p) if p.refused.is_none() => p,
                    Ok(p) => return refuse(cx, &row.name, p.refused.unwrap_or_default()),
                    Err(e) => return refuse(cx, &row.name, e),
                };
                let kb = plan.remove.iter().map(|c| c.kb).sum();
                let body = format!(
                    "Removes {}. Frees {}.",
                    model::names(&plan.remove),
                    model::size(kb)
                );
                let package = package.clone();
                (body, Box::new(move |d| Msg::RemoveDeb(package.clone(), d)))
            }
            Source::User { id, .. } => {
                let body = format!("It goes to the Trash. Frees {}.", model::size(row.kb));
                let id = id.clone();
                (body, Box::new(move |d| Msg::RemoveUser(id.clone(), d)))
            }
        };
        let mut actions = vec![("Cancel", None)];
        if data.is_empty() {
            body += " Your settings and files stay.";
        } else {
            body += " Your settings and files stay, unless you delete its data:";
            for folder in &data {
                body += &format!("\n{}", folder.display());
            }
            actions.push(("Delete data too", Some(remove(data))));
        }
        actions.push(("Uninstall", Some(remove(Vec::new()))));
        cx.dialog(Dialog {
            title: format!("Uninstall {}?", row.name),
            body,
            actions,
        });
    }

    pub fn plan_uninstall(&mut self, i: usize) -> Task<Msg> {
        let Some(row) = self.rows.as_ref().and_then(|r| r.get(i)).cloned() else {
            return Task::none();
        };
        let home = self.home.clone();
        match row.source {
            Source::Deb { package, .. } => off_or(
                Msg::Nothing,
                move || {
                    let job = Job::Remove {
                        names: vec![package.clone()],
                        purge: false,
                    };
                    let plan = Work::default().plan(&job).map_err(|e| e.to_string());
                    let data = home.data_folders(&[&package]);
                    (plan, data)
                },
                move |(plan, data)| Msg::UninstallPlanned(i, plan, data),
            ),
            Source::User { id, .. } => {
                let name = row.name;
                off_or(
                    Msg::Nothing,
                    move || home.data_folders(&[&id, &name]),
                    move |data| Msg::UninstallPlanned(i, Ok(Plan::default()), data),
                )
            }
        }
    }

    /// `data` goes to the Trash only once the package has gone: a cancelled
    /// password must leave everything where it was.
    pub fn remove_deb(&mut self, package: String, data: Vec<PathBuf>) -> Task<Msg> {
        self.then_trash = data;
        let title = format!("Uninstalling {package}");
        let job = Job::Remove {
            names: vec![package],
            purge: false,
        };
        self.run(Some(job), title, false)
    }

    fn trash_after(&mut self) -> Task<Msg> {
        let data = std::mem::take(&mut self.then_trash);
        if data.is_empty() {
            return Task::none();
        }
        let home = self.home.clone();
        off_or(Msg::Nothing, move || home.trash(data), Msg::DataTrashed)
    }

    pub fn confirm_sheet(&mut self) -> Task<Msg> {
        match &self.sheet {
            Some(Sheet::Deb(info, verb)) if info.plan.refused.is_none() => {
                let job = Job::InstallDeb(info.token.clone());
                let title = format!("{verb}: {}", info.package);
                self.run(Some(job), title, false)
            }
            Some(Sheet::User(staged, chosen)) => {
                let staged = staged.clone();
                let chosen = *chosen;
                let home = self.home.clone();
                off_or(
                    Msg::Nothing,
                    move || home.install(&staged, chosen),
                    Msg::UserInstalled,
                )
            }
            _ => Task::none(),
        }
    }

    pub fn handle_done(
        &mut self,
        result: Result<(), String>,
        job: Option<Job>,
        cx: &mut Cx<Msg>,
    ) -> Task<Msg> {
        self.busy = None;
        let trash = if result.is_ok() && matches!(job, Some(Job::Remove { .. })) {
            self.trash_after()
        } else {
            // "Continue anyway" is never asked of a removal.
            self.then_trash.clear();
            Task::none()
        };
        match result {
            Ok(()) => {
                if matches!(job, Some(Job::InstallDeb(_) | Job::Install(_))) {
                    cx.toast("Installed");
                }
                self.drop_sheet();
            }
            Err(e) if e.starts_with(NO_ROOM) && job.is_some() => {
                let job = job.unwrap_or(Job::CleanUp);
                cx.dialog(Dialog {
                    title: "No room for an undo".into(),
                    body: "The disk is too full to keep the old versions. Free some space, or go on without a way back.".into(),
                    actions: vec![
                        ("Cancel", None),
                        ("Continue anyway", Some(Msg::Run(job, "Installing".into(), true))),
                    ],
                });
            }
            Err(e) => cx.dialog(Dialog {
                title: "It did not work".into(),
                body: e,
                actions: vec![("Close", None)],
            }),
        }
        Task::batch([trash, self.changed()])
    }
}

pub fn sheet_controls(sheet: &Sheet) -> Vec<Msg> {
    let mut all = vec![Msg::Cancel];
    match sheet {
        Sheet::Deb(info, _) if info.plan.refused.is_none() => all.push(Msg::Confirm),
        Sheet::User(staged, _) => {
            if staged.unsure {
                all.splice(0..0, (0..staged.programs.len()).map(Msg::Choose));
            }
            all.push(Msg::Confirm);
        }
        Sheet::Text(_, _, Some(name)) => all.push(Msg::Find(name.clone())),
        _ => {}
    }
    all
}

pub fn updates_controls(app: &Apps) -> Vec<Msg> {
    let mut all = vec![Msg::CheckUpdates];
    if let Some(Ok(u)) = &app.updates {
        if !u.update.install.is_empty() {
            all.push(Msg::Run(Job::Update(Vec::new()), "Updating".into(), false));
        }
        if !u.unused.remove.is_empty() {
            all.push(Msg::Run(Job::CleanUp, "Cleaning up".into(), false));
        }
    }
    if !app.status.undo.is_empty() {
        all.push(Msg::AskUndo);
    }
    all
}

pub fn run_job_stream(job: Option<Job>, without_undo: bool) -> Task<Msg> {
    let stream = iced::stream::channel(
        64,
        async move |mut out: iced::futures::channel::mpsc::Sender<Msg>| {
            let tell = {
                let out = out.clone();
                move |percent, words| {
                    // Best-effort progress forwarding; dropped ticks are harmless.
                    let _ = out.clone().try_send(Msg::Progress(percent, words));
                }
            };
            let result = match &job {
                Some(j) => client::run(j.clone(), without_undo, tell).await,
                None => client::undo(tell).await,
            };
            // Best-effort final completion delivery.
            let _ = iced::futures::SinkExt::send(&mut out, Msg::Done(result, job)).await;
        },
    );
    Task::stream(stream)
}

pub fn refresh_stream() -> Task<Msg> {
    let stream = iced::stream::channel(
        64,
        async move |mut out: iced::futures::channel::mpsc::Sender<Msg>| {
            let tell = {
                let out = out.clone();
                move |percent, words| {
                    // Best-effort progress forwarding; dropped ticks are harmless.
                    let _ = out.clone().try_send(Msg::Progress(percent, words));
                }
            };
            let result = client::refresh(tell).await;
            // Best-effort completion delivery.
            let _ = iced::futures::SinkExt::send(&mut out, Msg::Done(result, None)).await;
        },
    );
    Task::stream(stream)
}

pub fn inspect_deb_task(seq: u64, path: PathBuf, name: String) -> Task<Msg> {
    Task::perform(
        async move {
            let file = std::fs::File::open(&path).map_err(|e| e.to_string())?;
            client::inspect(file).await
        },
        move |r| {
            Msg::Sheet(
                seq,
                match r {
                    Ok(info) => {
                        let v = model::verb(&info);
                        Sheet::Deb(Box::new(info), v)
                    }
                    Err(e) => Sheet::Text(name.clone(), e, None),
                },
            )
        },
    )
}

pub fn inspect_user_task(seq: u64, home: Home, path: PathBuf, name: String) -> Task<Msg> {
    off_or(
        Msg::Nothing,
        move || home.look(&path, true),
        move |r| {
            Msg::Sheet(
                seq,
                match r {
                    Ok(Looked::App(staged)) => Sheet::User(staged, 0),
                    Ok(Looked::Source(to)) => {
                        // Best-effort folder opening for extracted source archive.
                        let _ = Command::new("xdg-open").arg(&to).spawn();
                        Sheet::Text(
                            "This is source code".into(),
                            format!(
                                "There is nothing ready to run. It is unpacked in {}.",
                                to.display()
                            ),
                            None,
                        )
                    }
                    Err(e) => Sheet::Text(name.clone(), e, None),
                },
            )
        },
    )
}

pub fn unsupported_sheet(kind: FileKind, stem: String) -> Sheet {
    match kind {
        FileKind::Rpm => Sheet::Text(
            "Not for this system".into(),
            "An .rpm package is made for Fedora and its relatives. NexusOS uses Debian packages."
                .into(),
            Some(stem),
        ),
        FileKind::Windows => Sheet::Text(
            "A Windows program".into(),
            "Windows programs do not run here. The Store may have the same app.".into(),
            Some(stem),
        ),
        _ => Sheet::Text(
            "Not an app".into(),
            "This kind of file cannot be installed.".into(),
            None,
        ),
    }
}

pub fn show_install_plan(package: &str, plan: Result<Plan, String>, cx: &mut Cx<Msg>) {
    match plan {
        Ok(p) if p.refused.is_none() => {
            let kb = p.install.iter().map(|c| c.kb).sum();
            let mut body = format!(
                "Installs {}. Uses {}.",
                model::names(&p.install),
                model::size(kb)
            );
            if !p.remove.is_empty() {
                body += &format!(" Removes {}.", model::names(&p.remove));
            }
            cx.dialog(Dialog {
                title: format!("Install {package}?"),
                body,
                actions: vec![
                    ("Cancel", None),
                    (
                        "Install",
                        Some(Msg::Run(
                            Job::Install(vec![package.to_owned()]),
                            format!("Installing {package}"),
                            false,
                        )),
                    ),
                ],
            });
        }
        Ok(p) => refuse(cx, package, p.refused.unwrap_or_default()),
        Err(e) => refuse(cx, package, e),
    }
}

pub fn ask_undo(status: &Status, cx: &mut Cx<Msg>) {
    if let Some(u) = status.undo.first() {
        let mut list: Vec<&str> = u.packages.iter().take(8).map(String::as_str).collect();
        if u.packages.len() > 8 {
            list.push("and more");
        }
        cx.dialog(Dialog {
            title: "Undo the last update?".into(),
            body: format!(
                "Puts back the versions from {} for {}. No network is needed.",
                model::date(u.when),
                list.join(", ")
            ),
            actions: vec![("Cancel", None), ("Undo", Some(Msg::Undo))],
        });
    }
}

pub fn refuse(cx: &mut Cx<Msg>, name: &str, why: String) {
    cx.dialog(Dialog {
        title: format!("{name} stays"),
        body: why,
        actions: vec![("Close", None)],
    });
}

pub fn busy_state(title: String) -> Busy {
    Busy {
        title,
        percent: 0,
        words: "Waiting".into(),
    }
}

pub fn group_count() -> usize {
    store::GROUPS.len()
}
