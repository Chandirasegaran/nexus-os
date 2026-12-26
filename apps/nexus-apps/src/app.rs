//! App state, message routing and `nexus_app::App` wiring.

use crate::actions::{
    ask_undo, group_count, inspect_deb_task, inspect_user_task, sheet_controls, show_install_plan,
    unsupported_sheet, updates_controls,
};
use crate::form::{Form, FormMsg};
use crate::view;
use crate::worker::{IconDone, IconKey, IconReq, IconWorker, off_or};
use iced::{
    Task,
    keyboard::{Key, key::Named},
};
use nexus_app::{App, Cx, KeyPress, Tabs};
use nexus_appd::{
    DebInfo, Plan, Status,
    service::client,
    work::{Job, Work},
};
use nexus_apps::{
    jobs::{self, Item, State, What},
    model::{self, PAGES, Row, Source, Updates},
    store,
    unpack::{self, FileKind},
    user::Home,
    worker_jobs,
};
use nexus_ui::icons::Picture;
use serde_json::{Value, json};
use std::{collections::HashMap, path::PathBuf, sync::Arc, time::Duration};

pub const SEARCH: &str = "apps-search";

#[derive(Debug, Clone)]
pub enum Sheet {
    Reading(String),
    /// What the file holds, the verb for its button and where it is.
    Deb(Box<DebInfo>, &'static str, PathBuf),
    /// An archive or AppImage, being filled in.
    User(Box<Form>),
    /// Being put in place: nothing left to press.
    Placing(String),
    /// How far a job is.
    Job(u64),
    /// Title and words, for what cannot be installed. A name to look for.
    Text(String, String, Option<String>),
}

#[derive(Debug, Clone)]
pub enum Msg {
    Loaded(u64, Vec<Row>),
    Updates(u64, Result<Updates, String>),
    Store(u64, Vec<store::Entry>),
    Status(Result<Status, String>),
    PollStatus,
    Icon(IconDone),
    Page(usize),
    Search(String),
    BySize(bool),
    Group(usize),
    Select(usize),
    More,
    Open(usize),
    Uninstall(usize),
    UninstallPlanned(usize, Result<Plan, String>, Vec<PathBuf>),
    RemoveDeb(String, Vec<PathBuf>),
    RemoveUser(String, Vec<PathBuf>),
    UserRemoved(Result<(), String>),
    Install(String),
    InstallPlanned(String, Result<Plan, String>),
    Run(What, String),
    CheckUpdates,
    AskUndo,
    Undo,
    /// The queue changed.
    Jobs,
    /// Open the sheet of a job.
    Show(u64),
    /// Take a waiting job out of the line.
    Stop(u64),
    Retry(u64),
    OpenDone(u64),
    Details,
    /// The moving bar takes a step.
    Tick,
    Sheet(u64, Sheet),
    Form(FormMsg),
    /// Change an installed app.
    Edit(usize),
    Confirm,
    UserInstalled(Result<nexus_apps::user::Record, String>),
    Saved(Result<nexus_apps::user::Record, String>),
    Cancel,
    Find(String),
    SeenRepair,
    Nothing,
    Key(KeyPress),
}

pub struct Apps {
    pub page: usize,
    pub rows: Option<Vec<Row>>,
    pub updates: Option<Result<Updates, String>>,
    pub store: Option<Vec<store::Entry>>,
    pub status: Status,
    pub query: String,
    pub by_size: bool,
    pub group: usize,
    pub shown: usize,
    pub selected: usize,
    pub ring: Option<usize>,
    pub sheet: Option<Sheet>,
    /// The queue as last seen.
    pub jobs: Vec<Item>,
    pub details: bool,
    /// Where the moving bar is, 0 to 1.
    pub phase: f32,
    ticking: bool,
    /// Gone with the window: what watches the queue for it ends.
    alive: Arc<()>,
    pub app_icons: HashMap<String, Picture>,
    pub store_icons: HashMap<String, Picture>,
    icon_worker: Option<IconWorker>,
    rows_seq: u64,
    updates_seq: u64,
    store_seq: u64,
    icon_seq: u64,
    pub sheet_seq: u64,
    pending_file: Option<PathBuf>,
    wanted: Option<String>,
    pub home: Home,
}

impl Drop for Apps {
    fn drop(&mut self) {
        jobs::window_closed();
    }
}

impl Apps {
    pub fn visible(&self) -> Vec<usize> {
        model::filter_rows(
            self.rows.as_deref().unwrap_or_default(),
            &self.query,
            self.by_size,
        )
    }

    pub fn found(&self) -> Vec<&store::Entry> {
        store::find(
            self.store.as_deref().unwrap_or_default(),
            &self.query,
            self.group,
        )
    }

    pub fn installed_package(&self, package: &str) -> Option<usize> {
        self.rows
            .as_deref()?
            .iter()
            .position(|r| matches!(&r.source, Source::Deb { package: p, .. } if p == package))
    }

    pub fn rows_on_page(&self) -> usize {
        match self.page {
            0 => self.visible().len(),
            1 => match &self.updates {
                Some(Ok(u)) => u.update.install.len(),
                _ => 0,
            },
            _ => self.found().len().min(self.shown),
        }
    }

    pub fn controls(&self) -> Vec<Msg> {
        if let Some(sheet) = &self.sheet {
            return sheet_controls(self, sheet);
        }
        let mut all = Vec::new();
        if self.status.restart_needed || !self.status.repaired.is_empty() {
            all.push(Msg::SeenRepair);
        }
        all.extend(
            self.jobs
                .iter()
                .filter(|j| j.active())
                .map(|j| Msg::Show(j.id)),
        );
        match self.page {
            0 => all.extend([Msg::BySize(false), Msg::BySize(true)]),
            1 => all.extend(updates_controls(self)),
            _ => all.extend((0..group_count()).map(Msg::Group)),
        }
        all
    }

    fn load(&mut self) -> Task<Msg> {
        self.rows_seq += 1;
        let seq = self.rows_seq;
        let home = self.home.clone();
        off_or(
            Msg::Nothing,
            move || {
                home.repair(true);
                model::rows(&home)
            },
            move |r| Msg::Loaded(seq, r),
        )
    }

    fn status_task() -> Task<Msg> {
        Task::perform(client::status(), Msg::Status)
    }

    fn page_task(&mut self) -> Task<Msg> {
        match self.page {
            1 if self.updates.is_none() => {
                self.updates_seq += 1;
                let seq = self.updates_seq;
                off_or(Msg::Nothing, model::updates, move |u| Msg::Updates(seq, u))
            }
            2 if self.store.is_none() => {
                self.store_seq += 1;
                let seq = self.store_seq;
                off_or(Msg::Nothing, store::load, move |s| Msg::Store(seq, s))
            }
            _ => Task::none(),
        }
    }

    pub fn request_app_icons(&mut self, dark: bool) {
        let Some(worker) = &mut self.icon_worker else {
            return;
        };
        for row in self.rows.as_deref().unwrap_or_default() {
            worker.want(
                self.icon_seq,
                &format!("app:{}", row.id),
                IconReq::App {
                    id: row.id.clone(),
                    icon: row.icon.clone(),
                    dark,
                },
            );
        }
    }

    /// Read the pictures again.
    fn forget_icons(&mut self) {
        self.icon_seq += 1;
        self.app_icons.clear();
        if let Some(w) = &mut self.icon_worker {
            w.clear();
        }
    }

    pub fn request_store_icons(&mut self) {
        let Some(worker) = &mut self.icon_worker else {
            return;
        };
        let entries: Vec<(String, PathBuf)> = store::find(
            self.store.as_deref().unwrap_or_default(),
            &self.query,
            self.group,
        )
        .into_iter()
        .take(self.shown)
        .filter_map(|e| Some((e.package.clone(), e.icon.clone()?)))
        .collect();
        for (package, path) in entries {
            worker.want(
                self.icon_seq,
                &format!("store:{package}"),
                IconReq::Store { package, path },
            );
        }
    }

    pub fn job(&self, id: u64) -> Option<&Item> {
        self.jobs.iter().find(|j| j.id == id)
    }

    /// The job that is changing this package.
    pub fn job_on(&self, package: &str) -> Option<&Item> {
        self.jobs
            .iter()
            .find(|j| j.active() && j.what.touches(package))
    }

    /// Put `what` in the line and show how far it is.
    pub fn start_job(&mut self, what: What, name: String) -> Task<Msg> {
        let id = jobs::change(|q| q.add(what, name));
        self.drop_sheet();
        self.open_job(id)
    }

    fn open_job(&mut self, id: u64) -> Task<Msg> {
        self.sheet = Some(Sheet::Job(id));
        self.details = false;
        self.ring = None;
        jobs::change(|q| q.show(Some(id)));
        self.jobs = jobs::read(|q| q.items.clone());
        self.animate()
    }

    /// Step the moving bar, only while one is on show.
    fn animate(&mut self) -> Task<Msg> {
        if self.ticking || !self.jobs.iter().any(Item::active) {
            return Task::none();
        }
        self.ticking = true;
        off_or(
            Msg::Nothing,
            || std::thread::sleep(Duration::from_millis(80)),
            |()| Msg::Tick,
        )
    }

    fn jobs_changed(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        let before: Vec<u64> = self
            .jobs
            .iter()
            .filter(|j| j.active())
            .map(|j| j.id)
            .collect();
        self.jobs = jobs::read(|q| q.items.clone());
        if let Some(Sheet::Job(id)) = self.sheet
            && self.job(id).is_none()
        {
            self.sheet = None;
            self.ring = None;
        }
        // A look for updates has no sheet: say here that it failed.
        let failed = self.jobs.iter().find_map(|j| match &j.state {
            State::Failed(e) if j.what == What::Refresh => Some((j.id, e.clone())),
            _ => None,
        });
        if let Some((id, error)) = failed {
            jobs::change(|q| q.items.retain(|i| i.id != id));
            self.jobs.retain(|i| i.id != id);
            cx.dialog(nexus_app::Dialog {
                title: "Checking for updates did not work".into(),
                body: error,
                actions: vec![("Close", None)],
            });
        }
        let ended = before
            .iter()
            .any(|&id| !self.job(id).is_some_and(Item::active));
        let step = self.animate();
        if ended {
            Task::batch([step, self.changed()])
        } else {
            step
        }
    }

    pub fn changed(&mut self) -> Task<Msg> {
        self.updates = None;
        self.store = None;
        Task::batch([self.load(), self.page_task(), Self::status_task()])
    }

    fn open_file(&mut self, path: PathBuf) -> Task<Msg> {
        self.drop_sheet();
        self.ring = None;
        self.sheet_seq += 1;
        let seq = self.sheet_seq;
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        self.sheet = Some(Sheet::Reading(name.clone()));
        let stem = unpack::name_and_version(&name).0;
        match unpack::file_kind(&path) {
            FileKind::Deb => inspect_deb_task(seq, path, name),
            FileKind::AppImage | FileKind::Archive => {
                inspect_user_task(seq, self.home.clone(), path, name)
            }
            kind => {
                self.sheet = Some(unsupported_sheet(kind, stem));
                Task::none()
            }
        }
    }

    pub fn drop_sheet(&mut self) {
        match self.sheet.take() {
            Some(Sheet::User(form)) => {
                let home = self.home.clone();
                std::thread::spawn(move || home.discard(&form.staged));
            }
            // The work goes on; it says so with a notification at the end.
            Some(Sheet::Job(_)) => {
                jobs::change(|q| q.show(None));
                self.jobs = jobs::read(|q| q.items.clone());
            }
            _ => {}
        }
    }

    fn take(&mut self, args: &[String]) -> Option<PathBuf> {
        let mut file = None;
        let mut args = args.iter();
        while let Some(a) = args.next() {
            match a.as_str() {
                "--page" => {
                    let wanted = args.next();
                    if let Some(i) = PAGES
                        .iter()
                        .position(|p| wanted.is_some_and(|w| p.eq_ignore_ascii_case(w)))
                    {
                        self.page = i;
                    }
                }
                "--uninstall" => {
                    self.page = 0;
                    self.wanted = args.next().cloned();
                }
                f if !f.starts_with("--") => file = Some(model::file_arg(f)),
                _ => {}
            }
        }
        file
    }

    fn uninstall_id(&mut self, id: &str, cx: &mut Cx<Msg>) -> Task<Msg> {
        let Some(rows) = &self.rows else {
            self.wanted = Some(id.to_owned());
            return Task::none();
        };
        let at = rows.iter().position(|r| r.id == id).or_else(|| {
            rows.iter()
                .position(|r| matches!(&r.source, Source::Deb { package, .. } if package == id))
        });
        match at {
            Some(i) => {
                self.selected = self.visible().iter().position(|&v| v == i).unwrap_or(0);
                self.update_msg(Msg::Uninstall(i), cx)
            }
            None => {
                cx.toast("That app cannot be removed here");
                Task::none()
            }
        }
    }

    pub fn update_msg(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        match message {
            Msg::Loaded(..)
            | Msg::Updates(..)
            | Msg::Store(..)
            | Msg::Status(..)
            | Msg::PollStatus
            | Msg::Icon(_) => self.handle_loaded(message, cx),
            Msg::Sheet(..)
            | Msg::Form(_)
            | Msg::Edit(_)
            | Msg::Confirm
            | Msg::UserInstalled(_)
            | Msg::Saved(_)
            | Msg::Cancel
            | Msg::Find(_) => self.handle_sheet_msg(message, cx),
            Msg::Page(_)
            | Msg::Search(_)
            | Msg::BySize(_)
            | Msg::Group(_)
            | Msg::Select(_)
            | Msg::More => self.handle_browse_msg(message),
            Msg::Open(_)
            | Msg::Uninstall(_)
            | Msg::UninstallPlanned(..)
            | Msg::RemoveDeb(..)
            | Msg::RemoveUser(..)
            | Msg::UserRemoved(_)
            | Msg::Install(_)
            | Msg::InstallPlanned(..) => self.handle_app_action(message, cx),
            Msg::Run(..)
            | Msg::CheckUpdates
            | Msg::AskUndo
            | Msg::Undo
            | Msg::Jobs
            | Msg::Show(_)
            | Msg::Stop(_)
            | Msg::Retry(_)
            | Msg::OpenDone(_)
            | Msg::Details
            | Msg::Tick
            | Msg::SeenRepair => self.handle_job_msg(message, cx),
            Msg::Key(k) => match self.form_key(&k) {
                Some(task) => task,
                None => self.typed(k, cx),
            },
            Msg::Nothing => Task::none(),
        }
    }

    fn handle_loaded(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        match message {
            Msg::Loaded(seq, rows) if seq == self.rows_seq => {
                self.rows = Some(rows);
                self.request_app_icons(cx.ui.dark);
                if let Some(id) = self.wanted.take() {
                    return self.uninstall_id(&id, cx);
                }
            }
            Msg::Updates(seq, u) if seq == self.updates_seq => {
                self.updates = Some(u);
                self.selected = 0;
            }
            Msg::Store(seq, s) if seq == self.store_seq => {
                self.store = Some(s);
                self.request_store_icons();
            }
            Msg::Status(Ok(s)) => {
                let busy = s.busy;
                self.status = s;
                if busy {
                    return off_or(
                        Msg::Nothing,
                        || std::thread::sleep(Duration::from_secs(1)),
                        |()| Msg::PollStatus,
                    );
                }
            }
            Msg::PollStatus => return Self::status_task(),
            Msg::Icon(done) if done.seq == self.icon_seq => {
                if let Some(pic) = done.picture {
                    match done.key {
                        IconKey::App(id) => {
                            self.app_icons.insert(id, pic);
                        }
                        IconKey::Store(pkg) => {
                            self.store_icons.insert(pkg, pic);
                        }
                    }
                }
            }
            _ => {}
        }
        Task::none()
    }

    fn handle_browse_msg(&mut self, message: Msg) -> Task<Msg> {
        match message {
            Msg::Page(page) => {
                self.drop_sheet();
                self.page = page;
                self.query.clear();
                self.selected = 0;
                self.ring = None;
                if self.page == 2 && self.store.is_some() {
                    self.request_store_icons();
                }
                return self.page_task();
            }
            Msg::Search(q) => {
                self.query = q;
                self.selected = 0;
                self.shown = 60;
                if self.page == 2 {
                    self.request_store_icons();
                }
            }
            Msg::BySize(by) => self.by_size = by,
            Msg::Group(g) => {
                self.group = g;
                self.selected = 0;
                self.shown = 60;
                self.request_store_icons();
            }
            Msg::Select(i) => {
                self.selected = i;
                self.ring = None;
            }
            Msg::More => {
                self.shown += 60;
                self.request_store_icons();
            }
            _ => {}
        }
        Task::none()
    }

    fn handle_sheet_msg(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        match message {
            Msg::Sheet(seq, sheet) if seq == self.sheet_seq => {
                if matches!(self.sheet, Some(Sheet::Reading(_))) {
                    self.sheet = Some(sheet);
                } else if let Sheet::User(form) = sheet {
                    let home = self.home.clone();
                    std::thread::spawn(move || home.discard(&form.staged));
                }
            }
            Msg::Sheet(_, Sheet::User(form)) => {
                let home = self.home.clone();
                std::thread::spawn(move || home.discard(&form.staged));
            }
            Msg::Form(m) => return self.form_msg(m, cx),
            Msg::Edit(i) => return self.edit(i),
            Msg::Confirm => return self.confirm_sheet(),
            Msg::UserInstalled(Ok(r)) => {
                cx.toast(format!("{} is installed", r.name));
                self.sheet = None;
                self.ring = None;
                self.forget_icons();
                return self.load();
            }
            Msg::Saved(Ok(r)) => {
                cx.toast(format!("{} is changed", r.name));
                self.sheet = None;
                self.ring = None;
                self.forget_icons();
                return self.load();
            }
            Msg::UserInstalled(Err(e)) | Msg::Saved(Err(e)) => {
                if matches!(self.sheet, Some(Sheet::Placing(_))) {
                    self.sheet = None;
                }
                cx.toast(e);
            }
            Msg::Cancel => {
                if self.sheet.is_some() {
                    self.drop_sheet();
                } else {
                    self.query.clear();
                }
                self.ring = None;
            }
            Msg::Find(name) => {
                let task = self.update_msg(Msg::Page(2), cx);
                self.query = name;
                self.request_store_icons();
                return task;
            }
            _ => {}
        }
        Task::none()
    }

    fn handle_app_action(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        match message {
            Msg::Open(i) => {
                if let Some(row) = self.rows.as_ref().and_then(|r| r.get(i))
                    && let Err(e) = model::launch(&row.id)
                {
                    cx.toast(e.to_string());
                }
            }
            Msg::Uninstall(i) => return self.plan_uninstall(i),
            Msg::UninstallPlanned(i, plan, data) => self.ask_uninstall(i, plan, data, cx),
            Msg::RemoveDeb(package, data) => return self.remove_deb(package, data),
            Msg::RemoveUser(id, data) => {
                let home = self.home.clone();
                return off_or(
                    Msg::Nothing,
                    move || home.uninstall(&id, data),
                    Msg::UserRemoved,
                );
            }
            Msg::UserRemoved(Ok(())) => {
                cx.toast("Moved to the Trash");
                return self.load();
            }
            Msg::UserRemoved(Err(e)) => cx.toast(e),
            Msg::Install(package) => {
                let job = Job::Install(vec![package.clone()]);
                return off_or(
                    Msg::Nothing,
                    move || Work::default().plan(&job).map_err(|e| e.to_string()),
                    move |p| Msg::InstallPlanned(package, p),
                );
            }
            Msg::InstallPlanned(package, plan) => show_install_plan(&package, plan, cx),
            _ => {}
        }
        Task::none()
    }

    fn handle_job_msg(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        match message {
            Msg::Run(what, name) => return self.start_job(what, name),
            Msg::CheckUpdates => {
                self.page = 1;
                self.drop_sheet();
                jobs::change(|q| q.add(What::Refresh, "a look for updates".into()));
                return self.jobs_changed(cx);
            }
            Msg::AskUndo => ask_undo(&self.status, cx),
            Msg::Undo => return self.start_job(What::Undo, "the undo".into()),
            Msg::Jobs => return self.jobs_changed(cx),
            Msg::Show(id) if self.job(id).is_some() => {
                self.drop_sheet();
                return self.open_job(id);
            }
            Msg::Stop(id) => {
                worker_jobs::cancel(id);
                return self.jobs_changed(cx);
            }
            Msg::Retry(id) => {
                jobs::change(|q| q.retry_without_undo(id));
                return self.jobs_changed(cx);
            }
            Msg::OpenDone(id) => {
                let open = self.job(id).and_then(|j| self.installed_by(j));
                self.drop_sheet();
                if let Some(i) = open {
                    return self.update_msg(Msg::Open(i), cx);
                }
            }
            Msg::Details => self.details = !self.details,
            Msg::Tick => {
                self.ticking = false;
                self.phase = (self.phase + 0.04) % 1.0;
                return self.animate();
            }
            Msg::SeenRepair => {
                self.status.repaired.clear();
                self.status.restart_needed = false;
                return Task::perform(client::repair_seen(), |_| Msg::Nothing);
            }
            _ => {}
        }
        Task::none()
    }

    /// The row of what a finished install brought, if it can be opened.
    pub fn installed_by(&self, job: &Item) -> Option<usize> {
        match &job.what {
            What::Install(names) => self.installed_package(names.first()?),
            What::Deb { package, .. } => self.installed_package(package),
            _ => None,
        }
    }
}

impl App for Apps {
    type Message = Msg;

    fn new(args: &[String], _cx: &mut Cx<Msg>) -> Self {
        let mut app = Self {
            page: 0,
            rows: None,
            updates: None,
            store: None,
            status: Status::default(),
            query: String::new(),
            by_size: false,
            group: 0,
            shown: 60,
            selected: 0,
            ring: None,
            sheet: None,
            jobs: Vec::new(),
            details: false,
            phase: 0.0,
            ticking: false,
            alive: Arc::new(()),
            app_icons: HashMap::new(),
            store_icons: HashMap::new(),
            icon_worker: None,
            rows_seq: 0,
            updates_seq: 0,
            store_seq: 0,
            icon_seq: 0,
            sheet_seq: 0,
            pending_file: None,
            wanted: None,
            home: Home::from_system(),
        };
        jobs::window_opened();
        app.pending_file = app.take(args);
        app
    }

    fn opened(&mut self, _cx: &mut Cx<Msg>) -> Task<Msg> {
        let (worker, icon_task) = IconWorker::start(Msg::Icon);
        self.icon_worker = Some(worker);
        worker_jobs::start(nexus_app::quit);
        let (send, receive) = iced::futures::channel::mpsc::unbounded();
        let alive = Arc::downgrade(&self.alive);
        jobs::watch(move || alive.strong_count() > 0 && send.unbounded_send(()).is_ok());
        let watched = Task::run(receive, |()| Msg::Jobs);
        // What an earlier window started goes on showing.
        self.jobs = jobs::read(|q| q.items.clone());
        let step = self.animate();
        let file = match self.pending_file.take() {
            Some(f) => self.open_file(f),
            None => Task::none(),
        };
        Task::batch([
            icon_task,
            watched,
            step,
            file,
            self.load(),
            self.page_task(),
            Self::status_task(),
        ])
    }

    fn reuse(&mut self, args: &[String], cx: &mut Cx<Msg>) -> Option<Task<Msg>> {
        self.drop_sheet();
        let file = match self.take(args) {
            Some(f) => self.open_file(f),
            None => Task::none(),
        };
        let remove = match self.wanted.take() {
            Some(id) => self.uninstall_id(&id, cx),
            None => Task::none(),
        };
        Some(Task::batch([file, remove, self.page_task()]))
    }

    fn settings_changed(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        self.forget_icons();
        self.request_app_icons(cx.ui.dark);
        if self.page == 2 {
            self.request_store_icons();
        }
        Task::none()
    }

    fn keep_alive(&self) -> bool {
        jobs::busy()
    }

    fn update(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        self.update_msg(message, cx)
    }

    fn view<'a>(&'a self, cx: &'a Cx<Msg>) -> iced::Element<'a, Msg> {
        self.page_view(cx)
    }

    fn modal<'a>(&'a self, cx: &'a Cx<Msg>) -> Option<(iced::Element<'a, Msg>, Msg)> {
        self.sheet
            .as_ref()
            .map(|s| (view::sheet::sheet_modal(self, cx, s), Msg::Cancel))
    }

    fn tabs(&self) -> Option<Tabs<Msg>> {
        Some(Tabs {
            labels: PAGES
                .iter()
                .enumerate()
                .map(|(i, l)| ((*l).to_owned(), Msg::Page(i)))
                .collect(),
            selected: self.page,
        })
    }

    fn key(&self, press: &KeyPress) -> Option<Msg> {
        let allow_captured = matches!(
            press.key,
            Key::Named(Named::Tab | Named::ArrowDown | Named::ArrowUp | Named::Escape)
        ) || (self.query.is_empty()
            && matches!(press.key, Key::Named(Named::Delete)));
        if press.captured && !allow_captured {
            return None;
        }
        Some(Msg::Key(press.clone()))
    }

    fn debug(&self) -> Value {
        json!({
            "page": PAGES[self.page],
            "rows": self.rows.as_ref().map(|r| r.iter().map(|r| r.name.clone()).collect::<Vec<_>>()),
            "visible": self.visible().len(),
            "selected": self.selected,
            "ring": self.ring,
            "query": self.query,
            "store": self.store.as_ref().map(Vec::len),
            "found": self.found().len(),
            "updates": match &self.updates {
                Some(Ok(u)) => json!(u.update.install.len()),
                Some(Err(e)) => json!(e),
                None => Value::Null,
            },
            "jobs": self.jobs.iter().map(|j| json!({ "name": j.name, "line": j.line() })).collect::<Vec<_>>(),
            "sheet": match &self.sheet {
                None => Value::Null,
                Some(Sheet::Reading(n)) => json!({ "reading": n }),
                Some(Sheet::Deb(i, verb, _)) => json!({ "deb": i.package, "verb": verb }),
                Some(Sheet::Placing(n)) => json!({ "placing": n }),
                Some(Sheet::Job(id)) => self.job(*id).map_or(Value::Null, |j| {
                    json!({
                        "job": j.name,
                        "line": j.line(),
                        "active": j.active(),
                        "percent": j.percent(),
                        "cancel": j.cancellable(),
                        "open": self.installed_by(j).is_some(),
                        "error": match &j.state { State::Failed(e) => Some(e), _ => None },
                    })
                }),
                Some(Sheet::User(f)) => json!({
                    "app": f.choices.name,
                    "version": f.choices.version,
                    "program": f.staged.programs.get(f.choices.program),
                    "programs": f.staged.programs.len(),
                    "category": f.choices.category,
                    "command": f.choices.command,
                    "icons": f.pictures.len(),
                    "icon": f.choices.icon,
                    "name_wrong": f.wrong.name,
                    "command_wrong": f.wrong.command,
                    "replaces": f.staged.replaces,
                    "verb": f.verb(),
                }),
                Some(Sheet::Text(t, w, _)) => json!({ "title": t, "words": w }),
            },
        })
    }
}
