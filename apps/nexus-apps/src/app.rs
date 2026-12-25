//! App state, message routing and `nexus_app::App` wiring.

use crate::actions::{
    ask_undo, busy_state, group_count, inspect_deb_task, inspect_user_task, refresh_stream,
    run_job_stream, sheet_controls, show_install_plan, unsupported_sheet, updates_controls,
};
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
    model::{self, PAGES, Row, Source, Updates},
    store,
    unpack::{self, FileKind},
    user::{Home, Staged},
};
use nexus_ui::icons::Picture;
use serde_json::{Value, json};
use std::{collections::HashMap, path::PathBuf, time::Duration};

pub const SEARCH: &str = "apps-search";

#[derive(Debug, Clone)]
pub enum Sheet {
    Reading(String),
    Deb(Box<DebInfo>, &'static str),
    User(Box<Staged>, usize),
    /// Title and words, for what cannot be installed. A name to look for.
    Text(String, String, Option<String>),
}

#[derive(Debug, Clone)]
pub struct Busy {
    pub title: String,
    pub percent: u32,
    pub words: String,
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
    DataTrashed(Result<(), String>),
    RemoveUser(String, Vec<PathBuf>),
    UserRemoved(Result<(), String>),
    Install(String),
    InstallPlanned(String, Result<Plan, String>),
    Run(Job, String, bool),
    CheckUpdates,
    AskUndo,
    Undo,
    Progress(u32, String),
    Done(Result<(), String>, Option<Job>),
    Sheet(u64, Sheet),
    Choose(usize),
    Confirm,
    UserInstalled(Result<nexus_apps::user::Record, String>),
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
    pub busy: Option<Busy>,
    pub app_icons: HashMap<String, Picture>,
    pub store_icons: HashMap<String, Picture>,
    icon_worker: Option<IconWorker>,
    rows_seq: u64,
    updates_seq: u64,
    store_seq: u64,
    icon_seq: u64,
    sheet_seq: u64,
    pending_file: Option<PathBuf>,
    wanted: Option<String>,
    pub home: Home,
    /// Data folders waiting for their package to be removed.
    pub then_trash: Vec<PathBuf>,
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
            return sheet_controls(sheet);
        }
        let mut all = Vec::new();
        if self.status.restart_needed || !self.status.repaired.is_empty() {
            all.push(Msg::SeenRepair);
        }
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

    pub fn run(&mut self, job: Option<Job>, title: String, without_undo: bool) -> Task<Msg> {
        self.busy = Some(busy_state(title));
        self.ring = None;
        run_job_stream(job, without_undo)
    }

    pub fn changed(&mut self) -> Task<Msg> {
        self.updates = None;
        self.store = None;
        Task::batch([self.load(), self.page_task(), Self::status_task()])
    }

    fn open_file(&mut self, path: PathBuf) -> Task<Msg> {
        if self.busy.is_some() {
            return Task::none();
        }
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
        if let Some(Sheet::User(staged, _)) = self.sheet.take() {
            let home = self.home.clone();
            std::thread::spawn(move || home.discard(&staged));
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
            | Msg::Choose(_)
            | Msg::Confirm
            | Msg::UserInstalled(_)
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
            | Msg::DataTrashed(_)
            | Msg::RemoveUser(..)
            | Msg::UserRemoved(_)
            | Msg::Install(_)
            | Msg::InstallPlanned(..) => self.handle_app_action(message, cx),
            Msg::Run(..)
            | Msg::CheckUpdates
            | Msg::AskUndo
            | Msg::Undo
            | Msg::Progress(..)
            | Msg::Done(..)
            | Msg::SeenRepair => self.handle_job_msg(message, cx),
            Msg::Key(k) => self.typed(k, cx),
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
                } else if let Sheet::User(staged, _) = sheet {
                    let home = self.home.clone();
                    std::thread::spawn(move || home.discard(&staged));
                }
            }
            Msg::Sheet(_, Sheet::User(staged, _)) => {
                let home = self.home.clone();
                std::thread::spawn(move || home.discard(&staged));
            }
            Msg::Choose(i) => {
                if let Some(Sheet::User(_, chosen)) = &mut self.sheet {
                    *chosen = i;
                }
            }
            Msg::Confirm => return self.confirm_sheet(),
            Msg::UserInstalled(Ok(r)) => {
                cx.toast(format!("{} is installed", r.name));
                self.sheet = None;
                self.ring = None;
                return self.load();
            }
            Msg::UserInstalled(Err(e)) => cx.toast(e),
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
            Msg::DataTrashed(Err(e)) => cx.toast(e),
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
            Msg::Run(job, title, without_undo) => return self.run(Some(job), title, without_undo),
            Msg::CheckUpdates => {
                self.page = 1;
                self.updates = None;
                self.busy = Some(busy_state("Checking for updates".into()));
                return refresh_stream();
            }
            Msg::AskUndo => ask_undo(&self.status, cx),
            Msg::Undo => return self.run(None, "Undoing the last update".into(), false),
            Msg::Progress(percent, words) => {
                if let Some(busy) = &mut self.busy {
                    busy.percent = percent;
                    busy.words = words;
                }
            }
            Msg::Done(result, job) => return self.handle_done(result, job, cx),
            Msg::SeenRepair => {
                self.status.repaired.clear();
                self.status.restart_needed = false;
                return Task::perform(client::repair_seen(), |_| Msg::Nothing);
            }
            _ => {}
        }
        Task::none()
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
            busy: None,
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
            then_trash: Vec::new(),
        };
        app.pending_file = app.take(args);
        app
    }

    fn opened(&mut self, _cx: &mut Cx<Msg>) -> Task<Msg> {
        let (worker, icon_task) = IconWorker::start(Msg::Icon);
        self.icon_worker = Some(worker);
        let file = match self.pending_file.take() {
            Some(f) => self.open_file(f),
            None => Task::none(),
        };
        Task::batch([
            icon_task,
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
        self.icon_seq += 1;
        self.app_icons.clear();
        if let Some(w) = &mut self.icon_worker {
            w.clear();
        }
        self.request_app_icons(cx.ui.dark);
        if self.page == 2 {
            self.request_store_icons();
        }
        Task::none()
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
            "sheet": match &self.sheet {
                None => Value::Null,
                Some(Sheet::Reading(n)) => json!({ "reading": n }),
                Some(Sheet::Deb(i, verb)) => json!({ "deb": i.package, "verb": verb }),
                Some(Sheet::User(s, _)) => json!({ "app": s.record.name, "version": s.record.version }),
                Some(Sheet::Text(t, w, _)) => json!({ "title": t, "words": w }),
            },
        })
    }
}
