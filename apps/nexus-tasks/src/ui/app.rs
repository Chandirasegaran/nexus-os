//! The window's state and what each action does.

use super::sample::{self, Control, Sample};
use iced::futures::channel::oneshot;
use iced::keyboard::{Key, key::Named};
use iced::widget::{Id, operation, scrollable};
use iced::{Task, clipboard};
use nexus_app::{App, Cx, Dialog, Item, KeyPress};
use nexus_tasks::act::{self, Signal, Target};
use nexus_tasks::group::{self, Group};
use nexus_tasks::proc::Process;
use nexus_tasks::startup::{self, Dirs, Source};
use nexus_tasks::units::{self, Unit, Verb};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

pub const SEARCH_ID: &str = "nexus-tasks-search";
pub const LIST_ID: &str = "nexus-tasks-list";
pub const ROW: f32 = 28.0;
/// Readings kept: an hour.
const KEPT: usize = 3600;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Processes,
    Performance,
    Startup,
    Services,
}

impl Page {
    pub const ALL: [Self; 4] = [
        Self::Processes,
        Self::Performance,
        Self::Startup,
        Self::Services,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Processes => "Processes",
            Self::Performance => "Performance",
            Self::Startup => "Start-up",
            Self::Services => "Services",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Apps,
    Tree,
    All,
}

impl View {
    pub fn name(self) -> &'static str {
        match self {
            Self::Apps => "By app",
            Self::Tree => "Tree",
            Self::All => "All processes",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    Name,
    Cpu,
    Memory,
    Disk,
}

/// What a row stands for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Which {
    App(String),
    One(i32, u64),
}

#[derive(Debug, Clone)]
pub struct Row {
    pub key: Which,
    pub name: String,
    pub depth: u16,
    pub cpu: f32,
    pub memory: u64,
    pub disk: Option<f32>,
    /// Processes in an app's row, and whether they are shown.
    pub count: usize,
    pub open: bool,
    pub paused: bool,
    pub app: bool,
    /// Indices of the processes it stands for.
    pub members: Vec<usize>,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Key(KeyPress),
    Sample(Box<Sample>),
    Page(Page),
    View,
    Sort(Sort),
    Search(String),
    Scrolled(f32, f32),
    Select(Which),
    Toggle(Which),
    RowMenu(Which),
    End,
    EndNow(Vec<Which>),
    ConfirmedEnd(String, Vec<i32>),
    Check(u64),
    Kill(u64),
    Pause(bool),
    PriorityMenu,
    Priority(i32),
    OpenFolder,
    CopyDetails,
    Done(Result<String, String>),
    Metric(usize),
    Minutes(u32),
    StartLoaded(Box<(Vec<startup::Entry>, Option<String>)>),
    Switch(usize),
    Services(bool, Box<Result<Vec<Unit>, String>>),
    UserServices(bool),
    Filter(String),
    Unit(usize),
    UnitMenu(usize),
    Act(Verb, String),
    ShowLog(String),
    Log(String, Box<Result<Vec<String>, String>>),
    CloseSheet,
    Nothing,
}

struct Ending {
    id: u64,
    name: String,
    targets: Vec<Target>,
}

pub struct Tasks {
    pub page: Page,
    pub view: View,
    pub sort: Sort,
    /// Largest first.
    pub down: bool,
    pub search: String,
    pub rows: Vec<Row>,
    pub selected: Option<Which>,
    open: HashSet<Which>,
    /// Scroll offset and height of the list.
    pub scroll: (f32, f32),
    pub last: Option<Box<Sample>>,
    control: Arc<Control>,
    pub history: HashMap<String, VecDeque<f32>>,
    pub metric: usize,
    pub minutes: u32,
    pub startup: Vec<startup::Entry>,
    pub startup_at: usize,
    pub startup_note: Option<String>,
    pub user: bool,
    pub units: Vec<Unit>,
    pub unit_at: usize,
    pub filter: String,
    pub services_note: Option<String>,
    pub log: Option<(String, Vec<String>)>,
    ending: Vec<Ending>,
    next: u64,
    names: HashMap<String, String>,
    samples: u64,
}

fn beside<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Task<Option<T>> {
    let (tx, rx) = oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    Task::perform(rx, Result::ok)
}

/// The name a desktop file gives an app id.
fn entry_name(app: &str) -> Option<String> {
    let home = std::env::var_os("HOME")?;
    let mut dirs = vec![std::path::PathBuf::from(home).join(".local/share/applications")];
    let data =
        std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    dirs.extend(
        data.split(':')
            .map(|d| std::path::Path::new(d).join("applications")),
    );
    if app.contains('/') {
        return None;
    }
    dirs.iter().find_map(|d| {
        let text = std::fs::read_to_string(d.join(format!("{app}.desktop"))).ok()?;
        text.lines()
            .find_map(|l| l.strip_prefix("Name="))
            .map(nexus_tasks::clean)
    })
}

pub fn size(bytes: f64) -> String {
    let (mut v, mut unit) = (bytes, "B");
    for next in ["KB", "MB", "GB", "TB"] {
        if v < 1000.0 {
            break;
        }
        v /= 1024.0;
        unit = next;
    }
    if v < 10.0 && unit != "B" {
        format!("{v:.1} {unit}")
    } else {
        format!("{v:.0} {unit}")
    }
}

impl Tasks {
    fn procs(&self) -> &[Process] {
        self.last.as_ref().map_or(&[], |s| &s.procs)
    }

    fn name_of(&self, app: &str) -> String {
        self.names
            .get(app)
            .cloned()
            .unwrap_or_else(|| app.rsplit('.').next().unwrap_or(app).to_owned())
    }

    fn one(&self, i: usize, depth: u16) -> Row {
        let p = &self.procs()[i];
        Row {
            key: Which::One(p.pid(), p.fixed.start),
            name: p.fixed.name.clone(),
            depth,
            cpu: p.cpu,
            memory: p.memory,
            disk: p.disk,
            count: 1,
            open: false,
            paused: matches!(p.state, b'T' | b't'),
            app: false,
            members: vec![i],
        }
    }

    fn matches(&self, p: &Process, words: &str) -> bool {
        words.is_empty()
            || p.fixed.name.to_lowercase().contains(words)
            || p.fixed.command.to_lowercase().contains(words)
            || p.pid().to_string() == words
    }

    fn order(&self, a: &Row, b: &Row) -> std::cmp::Ordering {
        let o = match self.sort {
            Sort::Name => nexus_fs::name::natural(&b.name, &a.name),
            Sort::Cpu => a.cpu.total_cmp(&b.cpu),
            Sort::Memory => a.memory.cmp(&b.memory),
            Sort::Disk => a.disk.unwrap_or(-1.0).total_cmp(&b.disk.unwrap_or(-1.0)),
        };
        let o = if self.down { o.reverse() } else { o };
        o.then_with(|| a.members.first().cmp(&b.members.first()))
    }

    /// The rows of the list, from the last reading.
    fn build(&mut self) {
        let Some(sample) = &self.last else { return };
        let procs = sample.procs.clone();
        let words = self.search.trim().to_lowercase();
        let mut rows = Vec::new();
        match self.view {
            View::Apps => {
                let groups = group::groups(&procs, &sample.windows);
                for g in &groups {
                    if !g.app.is_empty() && !self.names.contains_key(&g.app) {
                        let name = entry_name(&g.app)
                            .unwrap_or_else(|| g.app.rsplit('.').next().unwrap_or("").to_owned());
                        self.names.insert(g.app.clone(), name);
                    }
                }
                let mut top: Vec<(Row, &Group)> = groups
                    .iter()
                    .filter(|g| {
                        g.members.iter().any(|&i| self.matches(&procs[i], &words))
                            || (!g.app.is_empty()
                                && self.name_of(&g.app).to_lowercase().contains(&words))
                    })
                    .map(|g| (self.group_row(g), g))
                    .collect();
                top.sort_by(|a, b| b.0.app.cmp(&a.0.app).then_with(|| self.order(&a.0, &b.0)));
                for (row, g) in top {
                    let open = row.open;
                    rows.push(row);
                    if open {
                        let mut kids: Vec<Row> =
                            g.members.iter().map(|&i| self.one(i, 1)).collect();
                        kids.sort_by(|a, b| self.order(a, b));
                        rows.extend(kids);
                    }
                }
            }
            View::All => {
                rows = (0..procs.len())
                    .filter(|&i| !procs[i].fixed.kernel && self.matches(&procs[i], &words))
                    .map(|i| self.one(i, 0))
                    .collect();
                rows.sort_by(|a, b| self.order(a, b));
            }
            View::Tree => {
                let index: HashMap<i32, usize> = procs
                    .iter()
                    .enumerate()
                    .map(|(i, p)| (p.pid(), i))
                    .collect();
                let mut kids: HashMap<Option<usize>, Vec<Row>> = HashMap::new();
                for (i, p) in procs.iter().enumerate() {
                    if !p.fixed.kernel {
                        let parent = index.get(&p.fixed.ppid).copied();
                        kids.entry(parent).or_default().push(self.one(i, 0));
                    }
                }
                for list in kids.values_mut() {
                    list.sort_by(|a, b| self.order(a, b));
                }
                let mut stack: Vec<Row> = kids.remove(&None).unwrap_or_default();
                stack.reverse();
                while let Some(row) = stack.pop() {
                    let under = kids.remove(&Some(row.members[0])).unwrap_or_default();
                    for mut k in under.into_iter().rev() {
                        k.depth = (row.depth + 1).min(12);
                        stack.push(k);
                    }
                    if self.matches(&procs[row.members[0]], &words) {
                        rows.push(row);
                    }
                }
            }
        }
        self.rows = rows;
    }

    fn group_row(&self, g: &Group) -> Row {
        let procs = self.procs();
        let lead = g.members[0];
        if g.app.is_empty() {
            return self.one(lead, 0);
        }
        let key = Which::App(g.app.clone());
        let disks: Vec<f32> = g.members.iter().filter_map(|&i| procs[i].disk).collect();
        Row {
            name: self.name_of(&g.app),
            depth: 0,
            cpu: g.members.iter().map(|&i| procs[i].cpu).sum(),
            memory: g.members.iter().map(|&i| procs[i].memory).sum(),
            disk: (!disks.is_empty()).then(|| disks.iter().sum()),
            count: g.members.len(),
            open: self.open.contains(&key),
            paused: g
                .members
                .iter()
                .all(|&i| matches!(procs[i].state, b'T' | b't')),
            app: true,
            members: g.members.clone(),
            key,
        }
    }

    pub fn row(&self) -> Option<&Row> {
        let key = self.selected.as_ref()?;
        self.rows.iter().find(|r| &r.key == key)
    }

    fn targets(&self, row: &Row) -> Vec<Target> {
        row.members
            .iter()
            .filter_map(|&i| self.procs().get(i))
            .map(|p| Target {
                pid: p.pid(),
                start: p.fixed.start,
                uid: p.fixed.uid,
            })
            .collect()
    }

    fn select(&mut self, which: Option<Which>) {
        self.selected = which;
        let pids = self
            .row()
            .map(|r| {
                r.members
                    .iter()
                    .filter_map(|&i| self.procs().get(i))
                    .filter(|p| act::mine(p.fixed.uid))
                    .take(64)
                    .map(Process::pid)
                    .collect()
            })
            .unwrap_or_default();
        self.control.select(pids);
    }

    fn step(&mut self, by: isize) -> Task<Msg> {
        if self.rows.is_empty() {
            return Task::none();
        }
        let at = self
            .selected
            .as_ref()
            .and_then(|k| self.rows.iter().position(|r| &r.key == k));
        let next = match at {
            Some(i) => i.saturating_add_signed(by).min(self.rows.len() - 1),
            None if by > 0 => 0,
            None => self.rows.len() - 1,
        };
        let key = self.rows[next].key.clone();
        self.select(Some(key));
        let y = next as f32 * ROW;
        let (top, height) = self.scroll;
        let to = if y < top {
            y
        } else if y + ROW > top + height {
            y + ROW - height
        } else {
            return Task::none();
        };
        self.scroll.0 = to;
        operation::scroll_to(
            Id::new(LIST_ID),
            scrollable::AbsoluteOffset { x: 0.0, y: to },
        )
    }

    fn keep(&mut self, key: String, value: f32, missed: u32) {
        let line = self.history.entry(key).or_default();
        for _ in 0..(missed as usize).min(KEPT) {
            line.push_back(f32::NAN);
        }
        line.push_back(value);
        while line.len() > KEPT {
            line.pop_front();
        }
    }

    fn take(&mut self, s: Box<Sample>) {
        let m = &s.machine;
        let missed = s.missed;
        self.keep("cpu".into(), m.cpu, missed);
        for (i, c) in m.cores.iter().enumerate() {
            self.keep(format!("core{i}"), *c, missed);
        }
        self.keep("memory".into(), m.memory.used as f32, missed);
        for d in &m.disks {
            self.keep(format!("disk {}", d.name), d.read + d.write, missed);
        }
        for n in &m.nets {
            self.keep(format!("net {}", n.name), n.receive + n.send, missed);
        }
        for (i, c) in m.cards.iter().enumerate() {
            self.keep(format!("card{i}"), c.busy.unwrap_or(f32::NAN), missed);
        }
        if let Some(b) = &m.battery {
            self.keep(
                "battery".into(),
                b.power.unwrap_or(f32::from(b.percent)),
                missed,
            );
        }
        self.samples += 1;
        self.last = Some(s);
        self.build();
    }

    /// Whether the desktop needs one of the row's processes.
    fn holds_desktop(&self, row: &Row) -> bool {
        row.members
            .iter()
            .filter_map(|&i| self.procs().get(i))
            .any(|p| group::needed(&p.fixed.name, p.pid()))
    }

    /// End what is selected: first ask, and check again in five seconds.
    fn end(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        let Some(row) = self.row() else {
            return Task::none();
        };
        let name = row.name.clone();
        let needed = self.holds_desktop(row);
        let pids: Vec<i32> = self.targets(row).iter().map(|t| t.pid).collect();
        if needed {
            cx.dialog(Dialog {
                title: format!("End {name}?"),
                body: "The desktop cannot run without it. Everything open will close, and unsaved work is lost.".into(),
                actions: vec![("End it", Some(Msg::ConfirmedEnd(name, pids))), ("Cancel", None)],
            });
            return Task::none();
        }
        self.handle(Msg::ConfirmedEnd(name, pids), cx)
    }

    fn ask_end(&mut self, name: String, pids: &[i32]) -> Task<Msg> {
        let targets: Vec<Target> = self
            .procs()
            .iter()
            .filter(|p| pids.contains(&p.pid()))
            .map(|p| Target {
                pid: p.pid(),
                start: p.fixed.start,
                uid: p.fixed.uid,
            })
            .collect();
        if targets.is_empty() {
            return Task::none();
        }
        let windows: Vec<u64> = self
            .last
            .iter()
            .flat_map(|s| s.windows.iter())
            .filter(|w| pids.contains(&w.pid))
            .map(|w| w.id)
            .collect();
        self.next += 1;
        let id = self.next;
        self.ending.push(Ending {
            id,
            name: name.clone(),
            targets: targets.clone(),
        });
        let asked = beside(move || {
            // Close its windows as a click on them would; without any, ask the
            // process itself.
            if !windows.is_empty() {
                use nexus_ipc::{Client, Request};
                let mut c = Client::connect().map_err(|e| e.to_string())?;
                for id in windows {
                    c.request(&Request::Close { id })
                        .map_err(|e| e.to_string())?;
                }
            } else {
                act::signal(&targets, Signal::Term)?;
            }
            Ok(format!("Asked {name} to close"))
        })
        .map(|r| Msg::Done(r.unwrap_or_else(|| Err("It did not work".into()))));
        let later =
            beside(|| std::thread::sleep(Duration::from_secs(5))).map(move |_| Msg::Check(id));
        Task::batch([asked, later])
    }

    fn signal_row(&mut self, signal: Signal, words: &str) -> Task<Msg> {
        let Some(row) = self.row() else {
            return Task::none();
        };
        let targets = self.targets(row);
        let done = format!("{words} {}", row.name);
        self.run_on(done, move || act::signal(&targets, signal))
    }

    fn run_on(
        &mut self,
        done: String,
        work: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) -> Task<Msg> {
        beside(move || work().map(|()| done))
            .map(|r| Msg::Done(r.unwrap_or_else(|| Err("It did not work".into()))))
    }

    fn details(&self) -> Option<String> {
        let row = self.row()?;
        let mut out = format!("{}\n", row.name);
        for &i in &row.members {
            let p = self.procs().get(i)?;
            out.push_str(&format!(
                "PID {}  parent {}  user {}  threads {}  priority {}  memory {}  processor {:.1}%\n{}\n",
                p.pid(),
                p.fixed.ppid,
                p.fixed.uid,
                p.threads,
                p.nice,
                size(p.memory as f64),
                p.cpu,
                p.fixed.command,
            ));
        }
        Some(out)
    }

    fn row_menu(&mut self, cx: &mut Cx<Msg>) {
        let Some(row) = self.row() else { return };
        let mut items = vec![
            Item::new("End task", Msg::End).detail("Delete"),
            Item::new("End now", Msg::EndNow(vec![row.key.clone()])).detail("Shift+Delete"),
        ];
        items.push(if row.paused {
            Item::new("Go on", Msg::Pause(false))
        } else {
            Item::new("Pause", Msg::Pause(true))
        });
        items.push(Item::new("Priority…", Msg::PriorityMenu));
        items.push(Item::new("Open file location", Msg::OpenFolder));
        items.push(Item::new("Copy details", Msg::CopyDetails).detail("Ctrl+C"));
        cx.menu(items);
    }

    fn load_startup() -> Task<Msg> {
        beside(|| {
            let mut list = startup::autostart(&Dirs::from_env());
            let mut note = None;
            match units::switchable() {
                Ok(services) => {
                    list.extend(services.into_iter().map(|(name, on)| startup::Entry {
                        name: name.trim_end_matches(".service").to_owned(),
                        source: Source::Service(name),
                        on,
                        took: None,
                    }));
                }
                Err(e) => note = Some(format!("Services are not listed: {e}")),
            }
            let times: HashMap<String, String> = units::blame().into_iter().collect();
            for e in &mut list {
                let unit = match &e.source {
                    Source::Service(n) => n.clone(),
                    Source::Autostart(f) => {
                        format!("app-{}@autostart.service", f.trim_end_matches(".desktop"))
                    }
                };
                e.took = times.get(&unit).cloned();
            }
            list.sort_by_key(|e| e.name.to_lowercase());
            (list, note)
        })
        .map(|r| Msg::StartLoaded(Box::new(r.unwrap_or_default())))
    }

    fn load_services(&self) -> Task<Msg> {
        let user = self.user;
        beside(move || units::list(user)).map(move |r| {
            Msg::Services(user, Box::new(r.unwrap_or_else(|| Err("No answer".into()))))
        })
    }

    pub fn shown_units(&self) -> Vec<(usize, &Unit)> {
        let words = self.filter.to_lowercase();
        self.units
            .iter()
            .enumerate()
            .filter(|(_, u)| {
                words.is_empty()
                    || u.name.to_lowercase().contains(&words)
                    || u.what.to_lowercase().contains(&words)
            })
            .collect()
    }

    fn page_to(&mut self, page: Page) -> Task<Msg> {
        self.page = page;
        self.log = None;
        match page {
            Page::Startup => Self::load_startup(),
            Page::Services => self.load_services(),
            Page::Processes | Page::Performance => Task::none(),
        }
    }

    fn pressed(&mut self, k: &KeyPress, cx: &mut Cx<Msg>) -> Task<Msg> {
        let named = match k.key {
            Key::Named(n) => Some(n),
            _ => None,
        };
        let ch = match &k.key {
            Key::Character(c) => c.as_str(),
            _ => "",
        };
        if k.modifiers.control() {
            return match ch {
                "1" | "2" | "3" | "4" => {
                    let i = ch.parse::<usize>().unwrap_or(1) - 1;
                    self.page_to(Page::ALL[i])
                }
                "f" => operation::focus(Id::new(SEARCH_ID)),
                "c" if !k.captured && self.page == Page::Processes => {
                    self.handle(Msg::CopyDetails, cx)
                }
                _ if named == Some(Named::Tab) => {
                    let at = Page::ALL.iter().position(|p| *p == self.page).unwrap_or(0);
                    let step = if k.modifiers.shift() { 3 } else { 1 };
                    self.page_to(Page::ALL[(at + step) % 4])
                }
                _ => Task::none(),
            };
        }
        if named == Some(Named::Escape) {
            if self.log.take().is_some() {
                return Task::none();
            }
            self.search.clear();
            self.filter.clear();
            self.build();
            self.select(None);
            return Task::none();
        }
        // Typing on the list searches it.
        if self.page == Page::Processes && !k.captured && !k.modifiers.alt() {
            if !ch.is_empty() && !ch.chars().any(char::is_control) {
                let words = format!("{}{ch}", self.search);
                return self.handle(Msg::Search(words), cx);
            }
            if named == Some(Named::Backspace) {
                let mut words = self.search.clone();
                words.pop();
                return self.handle(Msg::Search(words), cx);
            }
        }
        let menu_key =
            named == Some(Named::ContextMenu) || (named == Some(Named::F10) && k.modifiers.shift());
        match self.page {
            Page::Processes => match named {
                Some(Named::ArrowDown) => self.step(1),
                Some(Named::ArrowUp) => self.step(-1),
                Some(Named::PageDown) => self.step((self.scroll.1 / ROW) as isize),
                Some(Named::PageUp) => self.step(-((self.scroll.1 / ROW) as isize)),
                Some(Named::ArrowRight | Named::ArrowLeft) if self.selected.is_some() => {
                    let want = named == Some(Named::ArrowRight);
                    if let Some(r) = self.row().filter(|r| r.app && r.open != want) {
                        let key = r.key.clone();
                        return self.handle(Msg::Toggle(key), cx);
                    }
                    Task::none()
                }
                Some(Named::Delete) if k.modifiers.shift() => match self.selected.clone() {
                    Some(s) => self.handle(Msg::EndNow(vec![s]), cx),
                    None => Task::none(),
                },
                Some(Named::Delete) => self.end(cx),
                Some(Named::F5) => {
                    self.control.refresh();
                    Task::none()
                }
                Some(Named::F6) => {
                    let next = match self.sort {
                        Sort::Name => Sort::Cpu,
                        Sort::Cpu => Sort::Memory,
                        Sort::Memory => Sort::Disk,
                        Sort::Disk => Sort::Name,
                    };
                    self.handle(Msg::Sort(next), cx)
                }
                Some(Named::F7) => self.handle(Msg::View, cx),
                Some(Named::Enter) => {
                    self.row_menu(cx);
                    Task::none()
                }
                _ if menu_key => {
                    self.row_menu(cx);
                    Task::none()
                }
                _ => Task::none(),
            },
            Page::Performance => {
                let n = self.metrics().len().max(1);
                match named {
                    Some(Named::ArrowDown) => self.metric = (self.metric + 1) % n,
                    Some(Named::ArrowUp) => self.metric = (self.metric + n - 1) % n,
                    Some(Named::ArrowRight) => {
                        self.minutes = match self.minutes {
                            1 => 5,
                            _ => 60,
                        }
                    }
                    Some(Named::ArrowLeft) => {
                        self.minutes = match self.minutes {
                            60 => 5,
                            _ => 1,
                        }
                    }
                    _ => {}
                }
                Task::none()
            }
            Page::Startup => {
                let n = self.startup.len();
                match named {
                    Some(Named::ArrowDown) if n > 0 => {
                        self.startup_at = (self.startup_at + 1).min(n - 1);
                    }
                    Some(Named::ArrowUp) => self.startup_at = self.startup_at.saturating_sub(1),
                    Some(Named::Space | Named::Enter) => {
                        return self.handle(Msg::Switch(self.startup_at), cx);
                    }
                    _ => {}
                }
                Task::none()
            }
            Page::Services => {
                let shown: Vec<usize> = self.shown_units().iter().map(|u| u.0).collect();
                let at = shown.iter().position(|&i| i == self.unit_at);
                match named {
                    Some(Named::ArrowDown) if !shown.is_empty() => {
                        self.unit_at = shown[at.map_or(0, |a| (a + 1).min(shown.len() - 1))];
                    }
                    Some(Named::ArrowUp) if !shown.is_empty() => {
                        self.unit_at = shown[at.map_or(0, |a| a.saturating_sub(1))];
                    }
                    Some(Named::Enter) => return self.handle(Msg::UnitMenu(self.unit_at), cx),
                    Some(Named::F5) => return self.load_services(),
                    Some(Named::F6) => return self.handle(Msg::UserServices(!self.user), cx),
                    _ if menu_key => return self.handle(Msg::UnitMenu(self.unit_at), cx),
                    _ => {}
                }
                Task::none()
            }
        }
    }

    fn handle(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        match message {
            Msg::Key(k) => return self.pressed(&k, cx),
            Msg::Sample(s) => self.take(s),
            Msg::Page(p) => return self.page_to(p),
            Msg::View => {
                self.view = match self.view {
                    View::Apps => View::Tree,
                    View::Tree => View::All,
                    View::All => View::Apps,
                };
                self.build();
            }
            Msg::Sort(s) => {
                if self.sort == s {
                    self.down = !self.down;
                } else {
                    self.sort = s;
                    self.down = s != Sort::Name;
                }
                self.build();
            }
            Msg::Search(words) => {
                self.search = words.chars().take(100).collect();
                self.build();
            }
            Msg::Filter(words) => self.filter = words.chars().take(100).collect(),
            Msg::Scrolled(top, height) => self.scroll = (top, height),
            Msg::Select(k) => {
                let again = self.selected.as_ref() == Some(&k);
                if again && matches!(k, Which::App(_)) {
                    return self.handle(Msg::Toggle(k), cx);
                }
                self.select(Some(k));
            }
            Msg::Toggle(k) => {
                if !self.open.remove(&k) {
                    self.open.insert(k);
                }
                self.build();
            }
            Msg::RowMenu(k) => {
                self.select(Some(k));
                self.row_menu(cx);
            }
            Msg::End => return self.end(cx),
            Msg::EndNow(keys) => {
                let Some(row) = self.rows.iter().find(|r| keys.contains(&r.key)) else {
                    return Task::none();
                };
                // What holds the desktop is always asked about first.
                if self.holds_desktop(row) {
                    return self.end(cx);
                }
                let targets = self.targets(row);
                let done = format!("Ended {}", row.name);
                return self.run_on(done, move || act::signal(&targets, Signal::Kill));
            }
            Msg::ConfirmedEnd(name, pids) => return self.ask_end(name, &pids),
            Msg::Check(id) => {
                let Some(e) = self.ending.iter().find(|e| e.id == id) else {
                    return Task::none();
                };
                if e.targets.iter().any(|t| act::alive(t.pid, t.start)) {
                    cx.dialog(Dialog {
                        title: format!("{} is still running", e.name),
                        body: "End it now? Unsaved work in it is lost.".into(),
                        actions: vec![("Wait", None), ("End it now", Some(Msg::Kill(id)))],
                    });
                } else {
                    cx.toast(format!("{} has ended", e.name));
                    self.ending.retain(|e| e.id != id);
                }
            }
            Msg::Kill(id) => {
                if let Some(i) = self.ending.iter().position(|e| e.id == id) {
                    let e = self.ending.remove(i);
                    let left: Vec<Target> = e
                        .targets
                        .into_iter()
                        .filter(|t| act::alive(t.pid, t.start))
                        .collect();
                    return self.run_on(format!("Ended {}", e.name), move || {
                        act::signal(&left, Signal::Kill)
                    });
                }
            }
            Msg::Pause(pause) => {
                if pause && self.row().is_some_and(|r| self.holds_desktop(r)) {
                    cx.toast("Pausing it would freeze the desktop");
                    return Task::none();
                }
                return if pause {
                    self.signal_row(Signal::Stop, "Paused")
                } else {
                    self.signal_row(Signal::Cont, "Running again:")
                };
            }
            Msg::PriorityMenu => {
                let now = self
                    .row()
                    .and_then(|r| self.procs().get(r.members[0]))
                    .map_or(0, |p| i32::from(p.nice));
                cx.menu(
                    [
                        ("Very high", -15),
                        ("High", -5),
                        ("Normal", 0),
                        ("Low", 5),
                        ("Very low", 15),
                    ]
                    .iter()
                    .map(|&(name, n)| Item::new(name, Msg::Priority(n)).checked(n == now))
                    .collect(),
                );
            }
            Msg::Priority(nice) => {
                let Some(row) = self.row() else {
                    return Task::none();
                };
                let targets = self.targets(row);
                let done = format!("Priority of {} changed", row.name);
                return self.run_on(done, move || act::renice(&targets, nice));
            }
            Msg::OpenFolder => {
                let pid = self
                    .row()
                    .and_then(|r| self.procs().get(r.members[0]))
                    .map(Process::pid);
                let folder = pid
                    .and_then(|p| std::fs::read_link(format!("/proc/{p}/exe")).ok())
                    .and_then(|p| p.parent().map(std::path::Path::to_path_buf));
                match folder {
                    Some(f) => {
                        let opened = std::process::Command::new("xdg-open").arg(&f).spawn();
                        match opened {
                            Ok(mut c) => {
                                std::thread::spawn(move || c.wait());
                            }
                            Err(e) => cx.toast(e.to_string()),
                        }
                    }
                    None => cx.toast("Where it is cannot be read"),
                }
            }
            Msg::CopyDetails => {
                if let Some(text) = self.details() {
                    cx.toast("Copied");
                    return clipboard::write(text);
                }
            }
            Msg::Done(result) => {
                self.control.refresh();
                cx.toast(result.unwrap_or_else(|words| words));
                if self.page == Page::Services {
                    return self.load_services();
                }
                if self.page == Page::Startup {
                    return Self::load_startup();
                }
            }
            Msg::Metric(i) => self.metric = i,
            Msg::Minutes(m) => self.minutes = m,
            Msg::StartLoaded(l) => {
                (self.startup, self.startup_note) = *l;
                self.startup_at = self.startup_at.min(self.startup.len().saturating_sub(1));
            }
            Msg::Switch(i) => {
                self.startup_at = i;
                let Some(e) = self.startup.get_mut(i) else {
                    return Task::none();
                };
                let on = !e.on;
                let source = e.source.clone();
                let name = e.name.clone();
                e.on = on;
                return beside(move || {
                    match source {
                        Source::Autostart(file) => {
                            startup::set_autostart(&Dirs::from_env(), &file, on)
                                .map_err(|e| e.to_string())?;
                        }
                        Source::Service(unit) => {
                            let verb = if on { Verb::Enable } else { Verb::Disable };
                            units::act(true, verb, &unit)?;
                        }
                    }
                    let when = if on { "starts" } else { "does not start" };
                    Ok(format!("{name} {when} at sign-in"))
                })
                .map(|r| Msg::Done(r.unwrap_or_else(|| Err("It did not work".into()))));
            }
            Msg::Services(user, result) => {
                if user != self.user {
                    return Task::none();
                }
                match *result {
                    Ok(u) => {
                        self.units = u;
                        self.services_note = None;
                    }
                    Err(e) => {
                        self.units.clear();
                        self.services_note = Some(e);
                    }
                }
                self.unit_at = self.unit_at.min(self.units.len().saturating_sub(1));
            }
            Msg::UserServices(user) => {
                self.user = user;
                self.units.clear();
                self.unit_at = 0;
                return self.load_services();
            }
            Msg::Unit(i) => self.unit_at = i,
            Msg::UnitMenu(i) => {
                self.unit_at = i;
                if let Some(u) = self.units.get(i) {
                    let name = u.name.clone();
                    let mut items = Vec::new();
                    if u.state == "active" {
                        items.push(Item::new("Stop", Msg::Act(Verb::Stop, name.clone())));
                        items.push(Item::new("Restart", Msg::Act(Verb::Restart, name.clone())));
                    } else {
                        items.push(Item::new("Start", Msg::Act(Verb::Start, name.clone())));
                    }
                    items.push(Item::new("Show log", Msg::ShowLog(name)));
                    cx.menu(items);
                }
            }
            Msg::Act(verb, name) => {
                let needed = ["dbus", "polkit", "greetd", "user@", "systemd-logind"]
                    .iter()
                    .any(|n| name.starts_with(n));
                if needed && verb == Verb::Stop && self.ending.iter().all(|e| e.name != name) {
                    // Marked, so that the second time goes through.
                    self.next += 1;
                    self.ending.push(Ending {
                        id: self.next,
                        name: name.clone(),
                        targets: Vec::new(),
                    });
                    cx.dialog(Dialog {
                        title: format!("Stop {name}?"),
                        body: "The desktop cannot run without it.".into(),
                        actions: vec![("Stop it", Some(Msg::Act(verb, name))), ("Cancel", None)],
                    });
                    return Task::none();
                }
                self.ending.retain(|e| e.name != name);
                let user = self.user;
                return beside(move || {
                    units::act(user, verb, &name)?;
                    Ok(format!("{name}: done"))
                })
                .map(|r| Msg::Done(r.unwrap_or_else(|| Err("It did not work".into()))));
            }
            Msg::ShowLog(name) => {
                let user = self.user;
                return beside(move || {
                    let log = units::log(user, &name);
                    (name, log)
                })
                .map(|r| match r {
                    Some((name, log)) => Msg::Log(name, Box::new(log)),
                    None => Msg::Nothing,
                });
            }
            Msg::Log(name, lines) => {
                let lines = match *lines {
                    Ok(l) => l,
                    Err(e) => vec![e],
                };
                self.log = Some((name, lines));
            }
            Msg::CloseSheet => self.log = None,
            Msg::Nothing => {}
        }
        Task::none()
    }
}

impl App for Tasks {
    type Message = Msg;

    fn new(_args: &[String], _: &mut Cx<Msg>) -> Self {
        Self {
            page: Page::Processes,
            view: View::Apps,
            sort: Sort::Memory,
            down: true,
            search: String::new(),
            rows: Vec::new(),
            selected: None,
            open: HashSet::new(),
            scroll: (0.0, 400.0),
            last: None,
            control: Arc::default(),
            history: HashMap::new(),
            metric: 0,
            minutes: 1,
            startup: Vec::new(),
            startup_at: 0,
            startup_note: None,
            user: false,
            units: Vec::new(),
            unit_at: 0,
            filter: String::new(),
            services_note: None,
            log: None,
            ending: Vec::new(),
            next: 0,
            names: HashMap::new(),
            samples: 0,
        }
    }

    fn page(&self) -> String {
        format!("{:?}", self.page)
    }

    fn opened(&mut self, _: &mut Cx<Msg>) -> Task<Msg> {
        // The search box is not focused: a blinking cursor would redraw the
        // window all the time. Typing searches all the same.
        sample::start(self.control.clone()).map(|s| Msg::Sample(Box::new(s)))
    }

    fn update(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        self.handle(message, cx)
    }

    fn view<'a>(&'a self, cx: &'a Cx<Msg>) -> iced::Element<'a, Msg> {
        self.all(cx)
    }

    fn modal<'a>(&'a self, cx: &'a Cx<Msg>) -> Option<(iced::Element<'a, Msg>, Msg)> {
        self.log_view(cx).map(|v| (v, Msg::CloseSheet))
    }

    fn claims(&self, press: &KeyPress) -> bool {
        // Shift+F10 is the chosen row's menu, F10 alone the window's.
        press.key == Key::Named(Named::F10) && press.modifiers.shift()
    }

    fn key(&self, press: &KeyPress) -> Option<Msg> {
        Some(Msg::Key(press.clone()))
    }

    fn debug(&self) -> Value {
        let procs = self.procs();
        let m = self.last.as_ref().map(|s| &s.machine);
        json!({
            "page": self.page.name(),
            "view": self.view.name(),
            "samples": self.samples,
            "processes": procs.len(),
            "search": self.search,
            "rows": self.rows.len(),
            "top": self.rows.iter().take(40).map(|r| json!([r.name, r.count, r.cpu, r.memory])).collect::<Vec<_>>(),
            "selected": self.row().map(|r| r.name.clone()),
            "selected_pids": self.row().map(|r| r.members.iter().filter_map(|&i| procs.get(i)).map(Process::pid).collect::<Vec<_>>()),
            "paused": self.row().map(|r| r.paused),
            "cpu": m.map(|m| m.cpu),
            "memory_total": m.map(|m| m.memory.total),
            "memory_used": m.map(|m| m.memory.used),
            "metrics": self.metrics().iter().map(|m| m.name.clone()).collect::<Vec<_>>(),
            "startup": self.startup.iter().map(|e| json!([e.name, e.on])).collect::<Vec<_>>(),
            "units": self.units.len(),
            "services_note": self.services_note,
        })
    }
}
