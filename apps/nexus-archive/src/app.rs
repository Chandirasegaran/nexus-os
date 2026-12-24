//! Thin application state, messages, and `nexus_app::App` wiring.

use crate::model::{FilterKind, Page, Row};
use crate::profiles::ProfileStore;
use crate::queue::JobQueue;
use crate::worker::{OpenedFile, WorkResult, Worker};
use iced::futures::channel::mpsc::unbounded;
use iced::futures::channel::oneshot;
use iced::{Task, window};
use nexus_app::{App, BarButton, Cx, KeyPress, Tabs};
use nexus_exchange::{Drag, Exchange};
use nexus_fs::archive::{Checksums, Format, Listing, Overwrite};
use nexus_fs::{Answer, Event};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

pub const ROW: f32 = 34.0;
const HELP_GLYPH: &str =
    "M12 3a9 9 0 1 0 .01 0zM9.5 9.5a2.5 2.5 0 1 1 3.8 2.1c-.8.5-1.3 1-1.3 1.9v.5M12 17.5v.01";
const OPEN_GLYPH: &str = "M3 7h6l2 2h10v10H3z";

type DragListeners = Mutex<Vec<(u64, iced::futures::channel::mpsc::UnboundedSender<Drag>)>>;
static LISTENERS: DragListeners = Mutex::new(Vec::new());
static EXCHANGE: OnceLock<Option<Arc<Exchange>>> = OnceLock::new();

fn route_drag(drag: Drag) {
    let list = LISTENERS.lock().unwrap_or_else(PoisonError::into_inner);
    let win = match &drag {
        Drag::Over { window, .. } | Drag::Drop { window, .. } => Some(*window),
        _ => None,
    };
    for (id, tx) in list.iter() {
        if win.is_none_or(|w| w == *id) {
            let _ = tx.unbounded_send(drag.clone());
        }
    }
}

pub fn beside<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Task<Option<T>> {
    let (tx, rx) = oneshot::channel();
    std::thread::spawn(move || {
        // Ignore send failure if the UI task was dropped before completion.
        let _ = tx.send(work());
    });
    Task::perform(rx, Result::ok)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    Open,
    UnpackTo,
    AddToArchive,
    CreateFiles,
    CreateFolder,
    CreateDest,
    ToolsTarget,
    ConvertDest,
    RepairTarget,
    Par2Target,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Page(Page),
    Worker(WorkResult),
    Search(String),
    Filter(FilterKind),
    GlobFilter(String),
    Overwrite(Overwrite),
    Click(usize),
    Activate(usize),
    Choose(usize),
    SelectAll,
    ClearChosen,
    Enter(PathBuf),
    OpenInside(PathBuf),
    Up,
    Scrolled(f32, f32),
    Unpack(bool),
    Ask(Pick),
    Picked(Pick, Option<Vec<PathBuf>>),
    BrowseMenu,
    RowMenu(usize),
    AskNewFolder,
    AskRename(PathBuf),
    DeleteChosen,
    SaveBack(bool),
    AskComment,
    // Create page messages
    CreateName(String),
    CreateFormat(usize),
    CreateLevel(u32),
    CreateSolid(bool),
    CreateDict(u32),
    CreateThreads(u32),
    CreatePassword(String),
    CreateHideNames(bool),
    CreateSplit(u64),
    CreatePar2(u8),
    CreateInclude(String),
    CreateExclude(String),
    CreateComment(String),
    CreateClearSources,
    CreateRemoveSource(usize),
    PickProfile(usize),
    AskSaveProfile,
    DeleteProfile(usize),
    StartCreate,
    // Tools page messages
    TestArchive,
    ComputeChecksums(Option<PathBuf>),
    VerifyHash(String),
    CopyHash(String),
    ConvertFormat(usize),
    ConvertLevel(u32),
    ConvertSolid(bool),
    ConvertPassword(String),
    ConvertSplit(u64),
    StartConvert,
    RepairZip,
    Par2Redundancy(u8),
    Par2Create,
    Par2Verify,
    Par2Repair,
    // Queue messages
    Job(u64, Arc<Event>),
    PauseJob(u64),
    CancelJob(u64),
    MoveJobUp(u64),
    RemoveJob(u64),
    ClearQueue,
    // Sheets & overlays
    Answer(Answer),
    SheetField(String),
    AcceptSheet,
    DismissSheet,
    Help,
    CloseAfter,
    StopAndClose,
    ShowMade(Option<PathBuf>),
    Surface(Option<u64>),
    Drag(Drag),
    FileDropped(PathBuf),
    Key(KeyPress),
}

pub enum Sheet {
    Password {
        value: String,
        wrong: bool,
        then: Then,
    },
    NewFolder {
        value: String,
    },
    Rename {
        from: PathBuf,
        value: String,
    },
    Comment {
        value: String,
    },
    SaveProfile {
        value: String,
    },
    Help,
}

pub enum Then {
    List,
    Unpack(bool, PathBuf),
    Job(Sender<Answer>),
    /// Do this once the password is in.
    Again(Box<Msg>),
}

pub enum First {
    Open(PathBuf),
    Compress(Vec<PathBuf>),
    ExtractTo(PathBuf),
}

#[derive(Debug, Clone)]
pub struct CreateState {
    pub sources: Vec<PathBuf>,
    pub dest: PathBuf,
    pub name: String,
    pub format_idx: usize,
    pub level: u8,
    pub solid: bool,
    pub dict_mb: u32,
    pub threads: u32,
    pub password: String,
    pub hide_names: bool,
    pub split_mb: u64,
    pub par2_pct: u8,
    pub include: String,
    pub exclude: String,
    pub comment: String,
    pub profile_idx: usize,
}

impl Default for CreateState {
    fn default() -> Self {
        let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from);
        Self {
            sources: Vec::new(),
            dest: home,
            name: "Archive".into(),
            format_idx: 0,
            level: 6,
            solid: true,
            dict_mb: 0,
            threads: 0,
            password: String::new(),
            hide_names: true,
            split_mb: 0,
            par2_pct: 0,
            include: String::new(),
            exclude: String::new(),
            comment: String::new(),
            profile_idx: 0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ToolsState {
    pub target: Option<PathBuf>,
    pub convert_format: usize,
    pub convert_level: u8,
    pub convert_solid: bool,
    pub convert_password: String,
    pub convert_split_mb: u64,
    pub par2_pct: u8,
    pub checksums: Option<(String, Checksums)>,
    pub checksum_loading: bool,
    pub checksum_error: Option<String>,
    pub verify_hash: String,
    pub note: Option<String>,
}

impl Default for ToolsState {
    fn default() -> Self {
        Self {
            target: None,
            convert_format: 0,
            convert_level: 6,
            convert_solid: true,
            convert_password: String::new(),
            convert_split_mb: 0,
            par2_pct: 10,
            checksums: None,
            checksum_loading: false,
            checksum_error: None,
            verify_hash: String::new(),
            note: None,
        }
    }
}

pub struct Archives {
    pub page: Page,
    pub path: Option<PathBuf>,
    pub listing: Listing,
    pub loading: bool,
    pub error: Option<String>,
    pub password: Option<String>,
    pub folder: PathBuf,
    pub query: String,
    pub filter: FilterKind,
    pub glob_filter: String,
    pub overwrite: Overwrite,
    pub rows: Vec<Row>,
    pub chosen: HashSet<PathBuf>,
    pub at: usize,
    pub scroll: f32,
    pub view_height: f32,
    pub create: CreateState,
    pub tools: ToolsState,
    pub profiles: ProfileStore,
    pub queue: JobQueue,
    pub worker: Worker,
    pub worker_rx: Option<iced::futures::channel::mpsc::UnboundedReceiver<WorkResult>>,
    pub reading_seq: u64,
    pub checksum_seq: u64,
    pub open_seq: u64,
    pub stop: Arc<AtomicBool>,
    pub opened_file: Option<OpenedFile>,
    pub save_back_prompt: Option<OpenedFile>,
    pub sheet: Option<Sheet>,
    pub pending: Option<Sender<Answer>>,
    pub done: Option<(String, Option<PathBuf>)>,
    pub drag_over: bool,
    pub surface_key: Option<u64>,
    pub first: Option<First>,
    pub closing: bool,
}

impl Archives {
    pub fn current_format(&self) -> Format {
        Format::ALL[self.create.format_idx.min(Format::ALL.len() - 1)]
    }

    fn parse_args(&mut self, args: &[String]) {
        match args {
            [flag, sources @ ..] if flag == "--compress" && !sources.is_empty() => {
                self.first = Some(First::Compress(sources.iter().map(PathBuf::from).collect()));
            }
            [flag, path, ..] if flag == "--extract-to" => {
                self.first = Some(First::ExtractTo(path.into()));
            }
            [path, ..] => self.first = Some(First::Open(path.into())),
            [] => {}
        }
    }
}

impl App for Archives {
    type Message = Msg;

    fn new(args: &[String], _: &mut Cx<Msg>) -> Self {
        let (worker, rx) = Worker::start();
        let mut me = Self {
            page: Page::Browse,
            path: None,
            listing: Listing::default(),
            loading: false,
            error: None,
            password: None,
            folder: PathBuf::new(),
            query: String::new(),
            filter: FilterKind::All,
            glob_filter: String::new(),
            overwrite: Overwrite::Rename,
            rows: Vec::new(),
            chosen: HashSet::new(),
            at: 0,
            scroll: 0.0,
            view_height: 440.0,
            create: CreateState::default(),
            tools: ToolsState::default(),
            profiles: ProfileStore::load(ProfileStore::default_path()),
            queue: JobQueue::default(),
            worker,
            worker_rx: Some(rx),
            reading_seq: 0,
            checksum_seq: 0,
            open_seq: 0,
            stop: Arc::default(),
            opened_file: None,
            save_back_prompt: None,
            sheet: None,
            pending: None,
            done: None,
            drag_over: false,
            surface_key: None,
            first: None,
            closing: false,
        };
        me.parse_args(args);
        me
    }

    fn opened(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        let mut tasks = Vec::new();
        if let Some(rx) = self.worker_rx.take() {
            tasks.push(Task::run(rx, Msg::Worker));
        }
        let (dtx, drx) = unbounded();
        tasks.push(Task::run(drx, Msg::Drag));
        tasks.push(
            window::run(cx.window, move |w| {
                let ex = EXCHANGE.get_or_init(|| Exchange::new(w, route_drag));
                let key = ex.as_ref().and_then(|e| e.register(w));
                if let Some(k) = key {
                    LISTENERS
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push((k, dtx));
                }
                key
            })
            .map(Msg::Surface),
        );
        match self.first.take() {
            Some(First::Open(p)) => tasks.push(self.open(p)),
            Some(First::Compress(sources)) => self.load_compress_sources(sources),
            Some(First::ExtractTo(p)) => {
                tasks.push(self.open(p));
                tasks.push(self.handle(Msg::Ask(Pick::UnpackTo), cx));
            }
            None => {}
        }
        Task::batch(tasks)
    }

    fn update(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        self.handle(message, cx)
    }

    fn view<'a>(&'a self, cx: &'a Cx<Msg>) -> iced::Element<'a, Msg> {
        crate::view::page(self, cx)
    }

    fn modal<'a>(&'a self, cx: &'a Cx<Msg>) -> Option<(iced::Element<'a, Msg>, Msg)> {
        crate::view_sheets::sheet_view(self, cx).map(|s| (s, Msg::DismissSheet))
    }

    fn title(&self) -> Option<String> {
        let name = self.path.as_ref()?.file_name()?;
        Some(name.to_string_lossy().into_owned())
    }

    fn tabs(&self) -> Option<Tabs<Msg>> {
        let labels = Page::ALL
            .iter()
            .map(|p| {
                let label = if *p == Page::Queue && self.queue.has_pending() {
                    format!("Queue ({})", self.queue.entries.len())
                } else {
                    p.label().to_owned()
                };
                (label, Msg::Page(*p))
            })
            .collect();
        Some(Tabs {
            labels,
            selected: Page::ALL.iter().position(|p| *p == self.page).unwrap_or(0),
        })
    }

    fn buttons(&self) -> Vec<BarButton<Msg>> {
        vec![
            BarButton {
                glyph: OPEN_GLYPH,
                label: "Open archive (Ctrl+O)",
                on: false,
                message: Msg::Ask(Pick::Open),
            },
            BarButton {
                glyph: HELP_GLYPH,
                label: "Help (F1)",
                on: matches!(self.sheet, Some(Sheet::Help)),
                message: Msg::Help,
            },
        ]
    }

    fn claims(&self, _press: &KeyPress) -> bool {
        self.sheet.is_some()
    }

    fn key(&self, press: &KeyPress) -> Option<Msg> {
        Some(Msg::Key(press.clone()))
    }

    fn file_dropped(&self, path: PathBuf) -> Option<Msg> {
        Some(Msg::FileDropped(path))
    }

    fn may_close(&self) -> Option<Msg> {
        (self.queue.has_pending() && !self.closing).then_some(Msg::CloseAfter)
    }

    fn debug(&self) -> Value {
        json!({
            "page": self.page.label(),
            "path": self.path,
            "loading": self.loading,
            "error": self.error,
            "folder": self.folder,
            "rows": self.rows.iter().map(|r| r.name.clone()).collect::<Vec<_>>(),
            "chosen": self.chosen.len(),
            "locked": self.listing.locked,
            "writable": self.listing.writable,
            "volumes": self.listing.volumes,
            "refused": self.listing.refused,
            "filter": self.filter.label(),
            "overwrite": self.overwrite.label(),
            "queue_len": self.queue.entries.len(),
            "active_job": self.queue.active().map(|j| j.title.clone()),
            "paused": self.queue.active().is_some_and(|j| j.status == crate::queue::JobStatus::Paused),
            "checksums": self.tools.checksums.as_ref().map(|(_, c)| c.sha256.clone()),
            "profiles": self.profiles.list.len(),
            "sheet": match &self.sheet {
                Some(Sheet::Password { .. }) => "password",
                Some(Sheet::NewFolder { .. }) => "new_folder",
                Some(Sheet::Rename { .. }) => "rename",
                Some(Sheet::Comment { .. }) => "comment",
                Some(Sheet::SaveProfile { .. }) => "save_profile",
                Some(Sheet::Help) => "help",
                None => "",
            },
            "done": self.done.as_ref().map(|d| d.0.clone()),
        })
    }
}

pub fn exchange_ref() -> Option<&'static Arc<Exchange>> {
    EXCHANGE.get().and_then(Option::as_ref)
}
