//! One window: its tabs and what every key, click and message does.

use super::chooser::{self, Chooser};
use super::engine::{Anchor, Cache, Frame, Metrics, Seen};
use super::surface::Event2;
use iced::futures::channel::mpsc::{UnboundedSender, unbounded};
use iced::futures::channel::oneshot;
use iced::keyboard::{Key, key::Named};
use iced::widget::operation;
use iced::{Point, Rectangle, Task, clipboard, window};
use nexus_app::{App, Cx, Dialog, Item, KeyPress};
use nexus_edit::buffer::{self, Buffer, Kind, Sel};
use nexus_edit::file::{self, Encoding, Eol, Loaded, Stamp, Unfit};
use nexus_edit::recover::{self, Store};
use nexus_edit::search::{self, Found, Query};
use nexus_edit::{diff, syntax};
use ropey::Rope;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::HashSet;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

/// Above this many bytes there are no colours.
const COLOURS_UP_TO: usize = 20 << 20;
/// Lines between two remembered states of the colouring.
const EVERY: usize = 256;
/// Up to this size the search runs at once, else beside the window.
const SEARCH_NOW: usize = 2 << 20;
pub const FIND_ID: &str = "nexus-edit-find";
pub const REPLACE_ID: &str = "nexus-edit-replace";
pub const LINE_ID: &str = "nexus-edit-line";

#[derive(Debug, Clone)]
pub enum Msg {
    Key(KeyPress),
    Text(Event2),
    Select(usize),
    Close(usize),
    CloseForced(u64),
    SaveThenClose(u64),
    NewTab,
    TabPress(usize),
    TabEnter(usize),
    TabRelease,
    Pointer(Point),
    Reopen,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    Pasted(Option<String>),
    SelectAll,
    FileMenu,
    EditMenu,
    ViewMenu,
    TextMenu,
    OpenAsk,
    Open(Vec<PathBuf>),
    Loaded(u64, Box<Result<Arced, String>>),
    Early(u64, String),
    Save,
    SaveAs,
    SaveTo(PathBuf),
    Overwrite(u64),
    Saved(u64, Box<Result<Written, String>>),
    Print,
    Printed(Result<(), String>),
    Find(bool),
    FindText(String),
    ReplaceText(String),
    FindNext,
    FindPrevious,
    ReplaceOne,
    ReplaceAll,
    FindOption(u8),
    Counted(u64, Box<Found>),
    CloseFind,
    GotoAsk,
    GotoText(String),
    Goto,
    Wrap,
    Colours,
    Zoom(i32),
    FullScreen,
    LanguageMenu,
    Language(Option<usize>),
    EncodingMenu,
    Encoding(Encoding),
    Reload(u64, Encoding),
    EolMenu,
    Eol(Eol),
    SpacesMenu,
    Spaces(bool, usize),
    PickEncoding,
    Unlock,
    Chooser(chooser::Msg),
    CloseSheet,
    Changed(PathBuf),
    Disk(u64, Box<Result<Arced, String>>),
    ShowDiff(u64),
    KeepMine(u64),
    TakeTheirs(u64),
    Keep(u64),
    Shut,
}

/// A loaded file that can travel in a message.
#[derive(Clone)]
pub struct Arced(pub std::sync::Arc<Loaded>);

impl std::fmt::Debug for Arced {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} characters", self.0.rope.len_chars())
    }
}

#[derive(Debug, Clone)]
pub struct Written {
    pub path: PathBuf,
    pub mark: u64,
    pub stamp: Stamp,
    /// Where the old content was kept.
    pub backup: Option<PathBuf>,
}

/// Why a tab's text may not be changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Locked {
    /// Still being read.
    Loading,
    Unfit(Unfit),
    /// The file belongs to the administrator.
    Root,
    ReadOnly,
}

pub struct Tab {
    pub id: u64,
    pub path: Option<PathBuf>,
    pub number: u32,
    pub buf: Buffer,
    pub encoding: Encoding,
    pub eol: Eol,
    pub stamp: Option<Stamp>,
    pub locked: Option<Locked>,
    /// The administrator's file, being edited all the same.
    pub root: bool,
    pub lang: Option<usize>,
    pub top: Anchor,
    pub left: f32,
    /// The column wanted when moving up and down.
    column: Option<f32>,
    /// The state of the colouring at every few lines.
    states: RefCell<Vec<syntax::State>>,
    /// What the state folder holds: version of the text, and the rest.
    kept: (u64, String),
    /// The other program's content, while its question is open.
    theirs: Option<Arced>,
    saving: bool,
    close_after: bool,
}

impl Tab {
    pub fn empty(number: u32) -> Self {
        Self {
            id: new_id(),
            path: None,
            number,
            buf: Buffer::new(Rope::new()),
            encoding: Encoding::Utf8,
            eol: Eol::Lf,
            stamp: None,
            locked: None,
            root: false,
            lang: None,
            top: Anchor::default(),
            left: 0.0,
            column: None,
            states: RefCell::default(),
            kept: (0, String::new()),
            theirs: None,
            saving: false,
            close_after: false,
        }
    }

    pub fn name(&self) -> String {
        match &self.path {
            Some(p) => p.file_name().map(nexus_fs::name::shown).unwrap_or_default(),
            None if self.number <= 1 => "Untitled".into(),
            None => format!("Untitled {}", self.number),
        }
    }

    /// Nothing worth keeping: a new tab never typed in.
    fn blank(&self) -> bool {
        self.path.is_none() && self.buf.rope.len_chars() == 0
    }

    pub fn unsaved(&self) -> bool {
        !self.blank() && self.buf.modified()
    }

    pub fn colours(&self) -> bool {
        self.lang.is_some() && self.buf.rope.len_bytes() <= COLOURS_UP_TO
    }

    fn find_language(&mut self) {
        let first: String = self.buf.rope.line(0).chars().take(200).collect();
        self.lang = syntax::find(self.path.as_deref(), &first);
        self.states.borrow_mut().clear();
    }

    /// What the colouring holds open at the start of `line`.
    pub fn state_at(&self, line: usize) -> syntax::State {
        let Some(lang) = self.lang.map(|i| &syntax::LANGS[i]) else {
            return 0;
        };
        let run = |from: usize, to: usize, mut state| {
            let mut text = String::new();
            for slice in self.buf.rope.lines_at(from).take(to - from) {
                text.clear();
                if slice.len_bytes() <= 5000 {
                    text.extend(slice.chunks());
                }
                state = syntax::line(lang, text.trim_end_matches(['\n', '\r']), state, |_, _| {});
            }
            state
        };
        let mut states = self.states.borrow_mut();
        if states.is_empty() {
            states.push(0);
        }
        while states.len() <= line / EVERY {
            let n = states.len();
            let next = run((n - 1) * EVERY, n * EVERY, states[n - 1]);
            states.push(next);
        }
        run(line / EVERY * EVERY, line, states[line / EVERY])
    }

    fn edited(&mut self) {
        if let Some(line) = self.buf.take_dirty_from() {
            self.states.borrow_mut().truncate(line / EVERY + 1);
        }
    }

    fn meta(&self, order: usize, active: bool) -> recover::Tab {
        let s = self.buf.primary();
        recover::Tab {
            id: self.id,
            order,
            path: self.path.clone(),
            number: self.number,
            sel: (s.anchor, s.head),
            top: self.top.line,
            encoding: Some(self.encoding),
            eol: Some(self.eol),
            stamp: self.stamp.clone(),
            unsaved: self.unsaved(),
            active,
        }
    }
}

/// What all windows of this program share.
#[derive(Default)]
struct Shared {
    closed: Vec<PathBuf>,
    /// (window, its title, the files it has open)
    open: Vec<(window::Id, String, Vec<PathBuf>)>,
    untitled: u32,
    restored: bool,
}

fn shared() -> std::sync::MutexGuard<'static, Shared> {
    static S: OnceLock<Mutex<Shared>> = OnceLock::new();
    S.get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

fn new_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_micros() as u64);
    let before = LAST.fetch_max(now, Ordering::Relaxed);
    if before >= now {
        LAST.fetch_add(1, Ordering::Relaxed) + 1
    } else {
        now
    }
}

fn store() -> &'static Store {
    static S: OnceLock<Store> = OnceLock::new();
    S.get_or_init(|| Store::new(&recover::state_dir()))
}

/// The only program that may bring kept tabs back holds this lock.
fn may_restore() -> bool {
    static LOCK: OnceLock<Option<std::fs::File>> = OnceLock::new();
    LOCK.get_or_init(|| {
        let dir = recover::state_dir();
        recover::private_dir(&dir).ok()?;
        use std::os::unix::fs::OpenOptionsExt;
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(dir.join("lock"))
            .ok()?;
        rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive).ok()?;
        Some(file)
    })
    .is_some()
}

/// Run `work` beside the window.
pub fn beside<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Task<Option<T>> {
    let (tx, rx) = oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    Task::perform(rx, Result::ok)
}

fn after(wait: Duration, then: Msg) -> Task<Msg> {
    beside(move || std::thread::sleep(wait)).map(move |_| then.clone())
}

/// What went wrong, and what to do about it.
pub fn trouble(e: &io::Error) -> String {
    use io::ErrorKind as K;
    match e.kind() {
        K::StorageFull | K::QuotaExceeded | K::FileTooLarge => {
            "The disk is full. Free some space, or save somewhere else.".into()
        }
        K::PermissionDenied => "You may not write there. Save somewhere else.".into(),
        K::ReadOnlyFilesystem => "This disk is read only. Save somewhere else.".into(),
        K::NotFound => "The folder is gone. Save somewhere else.".into(),
        _ => e.to_string(),
    }
}

/// Whether the file needs rights the user does not have.
fn lock_of(path: &Path) -> Option<Locked> {
    let meta = std::fs::metadata(path).ok()?;
    if rustix::fs::access(path, rustix::fs::Access::WRITE_OK).is_ok() {
        return None;
    }
    Some(if meta.uid() == 0 {
        Locked::Root
    } else {
        Locked::ReadOnly
    })
}

pub struct FindBar {
    pub query: Query,
    pub replace: String,
    pub with_replace: bool,
    pub found: Found,
    pub error: Option<String>,
    /// The text and query `found` belongs to.
    stamp: u64,
    asked: u64,
}

pub enum Sheet {
    Choose(Chooser),
    Goto(String),
    Diff(u64, Vec<(diff::Mark, String)>),
}

pub struct Editor {
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub find: Option<FindBar>,
    /// The last thing looked for, for the next time the bar opens.
    last_find: Query,
    pub sheet: Option<Sheet>,
    pub cache: Cache,
    pub metrics: Metrics,
    pub zoom: i32,
    pub wrap: bool,
    pub colours: bool,
    pub bounds: Rectangle,
    /// The keyboard is in the find bar, not the text.
    pub in_field: bool,
    tab_drag: Option<usize>,
    pointer: Point,
    drag_from: Option<(u8, Sel)>,
    full: bool,
    keep_asked: u64,
    watched: HashSet<PathBuf>,
    watchers: Vec<nexus_fs::watch::Watcher>,
    changes: Option<UnboundedSender<PathBuf>>,
    waiting: Vec<PathBuf>,
}

fn metrics_at(zoom: i32) -> Metrics {
    Metrics::new((14.0 * 1.1f32.powi(zoom)).round().max(8.0))
}

impl Editor {
    pub fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }

    fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    fn index(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    pub fn gutter(&self) -> f32 {
        let digits = self.tab().buf.rope.len_lines().to_string().len().max(2);
        digits as f32 * self.metrics.advance + 16.0
    }

    pub fn frame(&self) -> Frame {
        Frame {
            metrics: self.metrics,
            width: (self.bounds.width - self.gutter() - super::surface::PAD - 14.0).max(40.0),
            height: self.bounds.height.max(self.metrics.line),
            wrap: self.wrap,
        }
    }

    /// The view of a tab with its colours.
    pub fn seen<'a>(
        &'a self,
        paint: impl Fn(usize, usize, &str) -> super::engine::Paint + 'a,
    ) -> Seen<'a> {
        Seen {
            buf: &self.tab().buf,
            frame: self.frame(),
            cache: &self.cache,
            paint: Box::new(paint),
        }
    }

    fn view_of<R>(&self, run: impl FnOnce(Seen<'_>) -> R) -> R {
        // Colours do not move letters, so none are needed to find places.
        run(self.seen(|_, _, _| Vec::new()))
    }

    fn reveal(&mut self) {
        let head = self.tab().buf.primary().head;
        let (top, x, width) = self.view_of(|v| {
            let top = v.reveal(self.tab().top, head);
            let x = if self.wrap { 0.0 } else { v.x_of(head) };
            (top, x, v.frame.width)
        });
        let advance = self.metrics.advance;
        let wrap = self.wrap;
        let t = self.tab_mut();
        t.top = top;
        if wrap || x < width - advance * 4.0 {
            t.left = 0.0;
        } else if x < t.left + advance * 2.0 {
            t.left = (x - width / 2.0).max(0.0);
        } else if x > t.left + width - advance * 2.0 {
            t.left = x - width + advance * 8.0;
        }
    }

    /// After anything that changed the text or moved a cursor.
    fn moved(&mut self) -> Task<Msg> {
        self.tab_mut().edited();
        self.reveal();
        Task::batch([self.count(), self.keep_soon()])
    }

    /// Put the tabs in the state folder two seconds from now, unless more
    /// happens first.
    fn keep_soon(&mut self) -> Task<Msg> {
        self.keep_asked += 1;
        after(Duration::from_secs(2), Msg::Keep(self.keep_asked))
    }

    /// Write what changed since the last time. `wait` when the window goes.
    fn keep(&mut self, wait: bool) {
        let active = self.active;
        let mut work: Vec<(recover::Tab, Option<Rope>)> = Vec::new();
        for (order, t) in self.tabs.iter_mut().enumerate() {
            if t.locked == Some(Locked::Loading) {
                continue;
            }
            if t.blank() {
                if t.kept.0 != 0 || !t.kept.1.is_empty() {
                    store().forget(t.id);
                    t.kept = (0, String::new());
                }
                continue;
            }
            let meta = t.meta(order, order == active);
            let described = serde_json::to_string(&meta).unwrap_or_default();
            let text_new = meta.unsaved && t.kept.0 != t.buf.version + 1;
            if !text_new && described == t.kept.1 {
                continue;
            }
            t.kept = (if meta.unsaved { t.buf.version + 1 } else { 0 }, described);
            work.push((meta, text_new.then(|| t.buf.rope.clone())));
        }
        if work.is_empty() {
            return;
        }
        // One writer at a time, so an older text never lands on a newer one.
        static WRITING: Mutex<()> = Mutex::new(());
        let write = move || {
            let _one = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
            for (meta, text) in work {
                if let Err(e) = store().keep(&meta, text.as_ref()) {
                    eprintln!("editor: cannot keep unsaved text: {e}");
                }
            }
        };
        if wait {
            write();
        } else {
            std::thread::spawn(write);
        }
    }

    fn publish(&self, id: window::Id) {
        let mut s = shared();
        s.open.retain(|o| o.0 != id);
        s.open.push((
            id,
            self.window_title(),
            self.tabs.iter().filter_map(|t| t.path.clone()).collect(),
        ));
    }

    fn window_title(&self) -> String {
        format!("{} - Text Editor", self.tab().name())
    }

    fn untitled() -> Tab {
        let mut s = shared();
        s.untitled += 1;
        Tab::empty(s.untitled)
    }

    fn add(&mut self, tab: Tab) {
        // A new tab nobody typed in gives way to a file.
        if tab.path.is_some() && self.tabs.len() == 1 && self.tabs[0].blank() {
            store().forget(self.tabs[0].id);
            self.tabs[0] = tab;
            self.active = 0;
        } else {
            self.tabs.push(tab);
            self.active = self.tabs.len() - 1;
        }
        self.cache.clear();
    }

    pub fn open(&mut self, path: PathBuf, cx: &mut Cx<Msg>) -> Task<Msg> {
        let path = std::path::absolute(&path).unwrap_or(path);
        let path = path.canonicalize().unwrap_or(path);
        if let Some(i) = self
            .tabs
            .iter()
            .position(|t| t.path.as_deref() == Some(&path))
        {
            self.active = i;
            return self.moved();
        }
        let elsewhere = shared()
            .open
            .iter()
            .find(|o| o.0 != cx.window && o.2.contains(&path))
            .map(|o| (o.0, o.1.clone()));
        if let Some((window, title)) = elsewhere {
            cx.toast("Open in another window");
            return show_window(window, title);
        }
        match std::fs::metadata(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                // A new file of that name.
                let mut tab = Tab::empty(0);
                tab.path = Some(path);
                tab.find_language();
                tab.buf.never_saved();
                self.add(tab);
                return Task::none();
            }
            Err(e) => {
                cx.toast(trouble(&e));
                return Task::none();
            }
            Ok(m) if !m.is_file() => {
                cx.toast("That is not a file");
                return Task::none();
            }
            Ok(_) => {}
        }
        let mut tab = Tab::empty(0);
        tab.path = Some(path.clone());
        tab.locked = Some(Locked::Loading);
        let id = tab.id;
        self.add(tab);
        read(id, path, None)
    }

    fn loaded(&mut self, id: u64, result: Result<Arced, String>, cx: &mut Cx<Msg>) -> Task<Msg> {
        let Some(i) = self.index(id) else {
            return Task::none();
        };
        let loaded = match result {
            Ok(l) => l,
            Err(words) => {
                cx.toast(words);
                return self.close_now(i, cx);
            }
        };
        let t = &mut self.tabs[i];
        let Some(path) = t.path.clone() else {
            return Task::none();
        };
        let at = t.buf.primary().head;
        let l = &loaded.0;
        t.buf = Buffer::new(l.rope.clone());
        t.encoding = l.encoding;
        t.eol = l.eol;
        t.stamp = Some(l.stamp.clone());
        t.locked = l.unfit.map(Locked::Unfit).or_else(|| lock_of(&path));
        t.top = Anchor::default();
        t.buf.set(Sel::at(at));
        t.find_language();
        t.kept = (0, String::new());
        self.cache.clear();
        self.watch(&path);
        Task::batch([self.count(), self.keep_soon()])
    }

    /// Bring back what was kept, once, in the first window.
    fn restore(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        {
            let mut s = shared();
            if std::mem::replace(&mut s.restored, true) && !s.open.is_empty() {
                return Task::none();
            }
        }
        if !may_restore() {
            return Task::none();
        }
        let mut tasks = Vec::new();
        let mut tabs = Vec::new();
        let mut active = 0;
        for (kept, text) in store().restore() {
            let mut t = Tab::empty(kept.number);
            t.id = kept.id;
            t.path = kept.path.clone();
            t.encoding = kept.encoding.unwrap_or(Encoding::Utf8);
            t.eol = kept.eol.unwrap_or(Eol::Lf);
            t.stamp = kept.stamp.clone();
            if kept.active {
                active = tabs.len();
            }
            {
                let mut s = shared();
                s.untitled = s.untitled.max(kept.number);
            }
            match (text, t.path.clone()) {
                (Some(text), path) => {
                    t.buf = Buffer::new(text);
                    t.buf.never_saved();
                    t.buf.set(Sel {
                        anchor: kept.sel.0,
                        head: kept.sel.1,
                    });
                    t.find_language();
                    if let Some(p) = path {
                        t.root = lock_of(&p) == Some(Locked::Root);
                        self.watch(&p);
                        // Changed on disk while we were away: ask.
                        if t.stamp
                            .as_ref()
                            .is_some_and(|s| !s.same(&p).unwrap_or(true))
                        {
                            tasks.push(disk(t.id, p, t.encoding));
                        }
                    }
                }
                (None, Some(p)) if p.is_file() => {
                    t.locked = Some(Locked::Loading);
                    t.buf.set(Sel::at(0));
                    tasks.push(read(t.id, p, None));
                }
                (None, _) => {
                    store().forget(t.id);
                    continue;
                }
            }
            t.top.line = kept.top;
            tabs.push(t);
        }
        if !tabs.is_empty() {
            if tabs.iter().any(|t| t.buf.modified()) {
                cx.toast("Unsaved text is back");
            }
            self.active = active.min(tabs.len() - 1);
            self.tabs = tabs;
        }
        Task::batch(tasks)
    }

    fn watch(&mut self, path: &Path) {
        let Some(dir) = path.parent().map(Path::to_path_buf) else {
            return;
        };
        let Some(tx) = self.changes.clone() else {
            self.waiting.push(path.to_path_buf());
            return;
        };
        if !self.watched.insert(dir.clone()) {
            return;
        }
        let under = dir.clone();
        if let Ok(w) = nexus_fs::watch::watch(&dir, move |change| {
            if change.gone || change.reread {
                let _ = tx.unbounded_send(under.clone());
            }
            for name in change.names {
                let _ = tx.unbounded_send(under.join(name));
            }
        }) {
            self.watchers.push(w);
        }
    }

    /// Something happened to `path` or to the folder of that name.
    fn changed(&mut self, path: &Path, cx: &mut Cx<Msg>) -> Task<Msg> {
        let mut tasks = Vec::new();
        for t in &mut self.tabs {
            let Some(p) = &t.path else { continue };
            if (p != path && p.parent() != Some(path))
                || t.saving
                || t.locked == Some(Locked::Loading)
            {
                continue;
            }
            let Some(stamp) = &t.stamp else { continue };
            match stamp.same(p) {
                Ok(true) => {}
                Ok(false) => tasks.push(disk(t.id, p.clone(), t.encoding)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    t.stamp = None;
                    t.buf.never_saved();
                    cx.toast(format!("{} is gone. The text stays here.", t.name()));
                }
                Err(_) => {}
            }
        }
        Task::batch(tasks)
    }

    /// The new content of a changed file has been read.
    fn disk_read(&mut self, id: u64, result: Result<Arced, String>, cx: &mut Cx<Msg>) -> Task<Msg> {
        let Some(i) = self.index(id) else {
            return Task::none();
        };
        let Ok(theirs) = result else {
            return Task::none();
        };
        let t = &mut self.tabs[i];
        if t.buf.rope == theirs.0.rope {
            t.stamp = Some(theirs.0.stamp.clone());
            let mark = t.buf.mark();
            t.buf.saved_at(mark);
            return self.keep_soon();
        }
        if !t.buf.modified() && theirs.0.unfit.is_none() {
            t.buf.replace_all_text(&theirs.0.rope);
            t.encoding = theirs.0.encoding;
            t.eol = theirs.0.eol;
            t.stamp = Some(theirs.0.stamp.clone());
            let mark = t.buf.mark();
            t.buf.saved_at(mark);
            t.edited();
            cx.toast(format!("{} changed and was reloaded", t.name()));
            return Task::batch([self.count(), self.keep_soon()]);
        }
        let name = t.name();
        t.theirs = Some(theirs);
        self.active = i;
        cx.dialog(Dialog {
            title: format!("{name} was changed by another program"),
            body: "You have text here that is not saved.".into(),
            actions: vec![
                ("Reload", Some(Msg::TakeTheirs(id))),
                ("Difference", Some(Msg::ShowDiff(id))),
                ("Keep", Some(Msg::KeepMine(id))),
            ],
        });
        Task::none()
    }

    fn save(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        let t = self.tab();
        match t.locked {
            Some(Locked::Loading) => return Task::none(),
            Some(Locked::Unfit(_)) => {
                cx.toast("Pick the encoding first");
                return Task::none();
            }
            Some(Locked::Root | Locked::ReadOnly) => return self.save_as(),
            None => {}
        }
        let Some(path) = t.path.clone() else {
            return self.save_as();
        };
        if t.stamp
            .as_ref()
            .is_some_and(|s| !s.same(&path).unwrap_or(true))
        {
            cx.dialog(Dialog {
                title: format!("Replace the newer {}?", t.name()),
                body: "Another program changed the file since you opened it.".into(),
                actions: vec![("Cancel", None), ("Replace", Some(Msg::Overwrite(t.id)))],
            });
            return Task::none();
        }
        self.write(self.active, path, cx)
    }

    fn save_as(&mut self) -> Task<Msg> {
        let t = self.tab();
        let name = match &t.path {
            Some(p) => p.file_name().map(|n| n.to_string_lossy().into_owned()),
            None => None,
        }
        .unwrap_or_else(|| format!("{}.txt", t.name()));
        let dir = t.path.as_ref().and_then(|p| p.parent());
        self.sheet = Some(Sheet::Choose(Chooser::save(dir, &name)));
        operation::focus(chooser::NAME_ID)
    }

    /// Write tab `i` to `path`, beside the window.
    fn write(&mut self, i: usize, path: PathBuf, cx: &mut Cx<Msg>) -> Task<Msg> {
        let t = &mut self.tabs[i];
        if let Some(c) = file::cannot_write(&t.buf.rope, t.encoding) {
            cx.dialog(Dialog {
                title: format!("“{c}” does not fit {}", t.encoding.name()),
                body: "Save as UTF-8 to keep every letter.".into(),
                actions: vec![
                    ("Cancel", None),
                    ("Use UTF-8", Some(Msg::Encoding(Encoding::Utf8))),
                ],
            });
            return Task::none();
        }
        t.saving = true;
        let (id, rope, encoding, eol, mark) =
            (t.id, t.buf.rope.clone(), t.encoding, t.eol, t.buf.mark());
        let root = t.root;
        let read_stamp = t.stamp.clone();
        beside(move || {
            let written = if root {
                super::admin::write(&path, read_stamp.as_ref(), &rope, encoding, eol).map(|()| None)
            } else {
                let backups = recover::state_dir().join("backups");
                nexus_fs::save::save(&path, &backups, |out| {
                    file::encode(&rope, encoding, eol, out)
                })
                .map(|how| match how {
                    nexus_fs::save::How::Swapped => None,
                    nexus_fs::save::How::InPlace(b) => Some(b),
                })
                .map_err(|e| trouble(&e))
            };
            written.map(|backup| {
                let mut stamp = std::fs::metadata(&path)
                    .map(|m| Stamp {
                        len: m.len(),
                        mtime: m.mtime(),
                        nanos: m.mtime_nsec(),
                        ino: m.ino(),
                        hash: None,
                    })
                    .unwrap_or(Stamp {
                        len: 0,
                        mtime: 0,
                        nanos: 0,
                        ino: 0,
                        hash: None,
                    });
                if stamp.len <= 32 << 20 {
                    stamp.hash = std::fs::File::open(&path).and_then(file::hash).ok();
                }
                Written {
                    path: path.clone(),
                    mark,
                    stamp,
                    backup,
                }
            })
        })
        .map(move |r| {
            Msg::Saved(
                id,
                Box::new(r.unwrap_or_else(|| Err("Saving stopped".into()))),
            )
        })
    }

    fn saved(&mut self, id: u64, result: Result<Written, String>, cx: &mut Cx<Msg>) -> Task<Msg> {
        let Some(i) = self.index(id) else {
            return Task::none();
        };
        let t = &mut self.tabs[i];
        t.saving = false;
        match result {
            Err(words) => {
                t.close_after = false;
                cx.dialog(Dialog {
                    title: format!("{} is not saved", t.name()),
                    body: format!("{words}\nYour text is still here."),
                    actions: vec![("Save as…", Some(Msg::SaveAs)), ("OK", None)],
                });
                Task::none()
            }
            Ok(w) => {
                let renamed = t.path.as_deref() != Some(&w.path);
                t.path = Some(w.path.clone());
                t.stamp = Some(w.stamp);
                t.buf.saved_at(w.mark);
                if !t.root {
                    t.locked = None;
                }
                if renamed {
                    t.find_language();
                }
                t.kept = (0, String::new());
                let close = t.close_after;
                cx.toast(if w.backup.is_some() {
                    "Saved. A copy of the old file is kept."
                } else {
                    "Saved"
                });
                self.watch(&w.path);
                if close {
                    self.close_now(i, cx)
                } else {
                    // A change that arrived while the save was still being
                    // finished was not looked at: look now.
                    let changed = self.changed(&w.path, cx);
                    Task::batch([self.keep_soon(), changed])
                }
            }
        }
    }

    fn close(&mut self, i: usize, cx: &mut Cx<Msg>) -> Task<Msg> {
        let Some(t) = self.tabs.get(i) else {
            return Task::none();
        };
        if t.unsaved() {
            let id = t.id;
            cx.dialog(Dialog {
                title: format!("Save {}?", t.name()),
                body: "It has text that is not saved.".into(),
                actions: vec![
                    ("Do not save", Some(Msg::CloseForced(id))),
                    ("Cancel", None),
                    ("Save", Some(Msg::SaveThenClose(id))),
                ],
            });
            self.active = i;
            return Task::none();
        }
        self.close_now(i, cx)
    }

    fn close_now(&mut self, i: usize, cx: &mut Cx<Msg>) -> Task<Msg> {
        let tab = self.tabs.remove(i);
        store().forget(tab.id);
        if let Some(p) = tab.path {
            shared().closed.push(p);
        }
        if self.tabs.is_empty() {
            self.tabs.push(Self::untitled());
            self.active = 0;
            cx.close();
            return Task::none();
        }
        if self.active > i || self.active >= self.tabs.len() {
            self.active -= 1;
        }
        self.cache.clear();
        self.moved()
    }

    fn select(&mut self, i: usize) -> Task<Msg> {
        if i < self.tabs.len() {
            self.active = i;
            self.in_field = false;
            self.tab_mut().column = None;
        }
        Task::batch([self.count(), self.keep_soon()])
    }

    /// Look for the find bar's words again if the text or they changed.
    pub fn count(&mut self) -> Task<Msg> {
        let tab = &self.tabs[self.active];
        let Some(f) = &mut self.find else {
            return Task::none();
        };
        let stamp = {
            use std::hash::{DefaultHasher, Hash, Hasher};
            let mut h = DefaultHasher::new();
            (tab.id, tab.buf.version, &f.query.text).hash(&mut h);
            (f.query.case, f.query.word, f.query.regex).hash(&mut h);
            h.finish()
        };
        if f.stamp == stamp {
            return Task::none();
        }
        f.stamp = stamp;
        f.asked += 1;
        f.error = None;
        if f.query.text.is_empty() {
            f.found = Found::default();
            return Task::none();
        }
        let re = match search::build(&f.query) {
            Ok(re) => re,
            Err(e) => {
                f.found = Found::default();
                f.error = Some(e);
                return Task::none();
            }
        };
        let rope = tab.buf.rope.clone();
        if rope.len_bytes() <= SEARCH_NOW {
            f.found = search::find_all(&rope, &re, || false);
            return Task::none();
        }
        f.found = Found::default();
        let asked = f.asked;
        beside(move || search::find_all(&rope, &re, || false))
            .map(move |found| Msg::Counted(asked, Box::new(found.unwrap_or_default())))
    }

    /// Select the next or previous match from the cursor.
    fn step_match(&mut self, forward: bool, cx: &mut Cx<Msg>) -> Task<Msg> {
        let Some(f) = &self.find else {
            return self.show_find(false);
        };
        let places = &f.found.places;
        if places.is_empty() {
            cx.toast("Nothing found");
            return Task::none();
        }
        let s = self.tab().buf.primary();
        let at = if forward {
            let i = places.partition_point(|p| p.0 < s.end());
            places[i % places.len()]
        } else {
            let i = places.partition_point(|p| p.0 < s.start());
            places[(i + places.len() - 1) % places.len()]
        };
        self.tab_mut().buf.set(Sel {
            anchor: at.0,
            head: at.1,
        });
        self.moved()
    }

    fn show_find(&mut self, replace: bool) -> Task<Msg> {
        let s = self.tab().buf.primary();
        let picked = (!s.is_empty() && s.end() - s.start() < 200)
            .then(|| self.tab().buf.rope.slice(s.start()..s.end()).to_string())
            .filter(|t| !t.contains('\n'));
        let mut query = self
            .find
            .as_ref()
            .map_or_else(|| self.last_find.clone(), |f| f.query.clone());
        if let Some(p) = picked {
            query.text = p;
        }
        let with = replace || self.find.as_ref().is_some_and(|f| f.with_replace);
        let old = self.find.take();
        self.find = Some(FindBar {
            query,
            replace: old.map(|f| f.replace).unwrap_or_default(),
            with_replace: with,
            found: Found::default(),
            error: None,
            stamp: 0,
            asked: 0,
        });
        self.in_field = true;
        Task::batch([
            self.count(),
            operation::focus(FIND_ID),
            operation::select_all(FIND_ID),
        ])
    }

    fn replace(&mut self, all: bool, cx: &mut Cx<Msg>) -> Task<Msg> {
        let Some(f) = &self.find else {
            return Task::none();
        };
        if self.tab().locked.is_some() {
            cx.toast("This file is read only");
            return Task::none();
        }
        let Ok(re) = search::build(&f.query) else {
            return Task::none();
        };
        let s = self.tab().buf.primary();
        let (with, expand) = (f.replace.clone(), f.query.regex);
        let within = (!all).then(|| (s.start(), s.end()));
        if !all && !f.found.places.contains(&(s.start(), s.end())) {
            return self.step_match(true, cx);
        }
        let edits = search::replacements(&self.tab().buf.rope, &re, &with, expand, within);
        let n = edits.len();
        let buf = &mut self.tab_mut().buf;
        let before = buf.primary();
        buf.splice(edits, Kind::Other);
        if all {
            buf.set(Sel::at(before.head.min(buf.rope.len_chars())));
            cx.toast(format!("{n} replaced"));
            self.moved()
        } else {
            let moved = self.moved();
            Task::batch([moved, self.step_match(true, cx)])
        }
    }

    fn edit(&mut self, cx: &mut Cx<Msg>, run: impl FnOnce(&mut Buffer)) -> Task<Msg> {
        match self.tab().locked {
            None => {}
            Some(Locked::Loading) => return Task::none(),
            Some(_) => {
                cx.toast("This file is read only");
                return Task::none();
            }
        }
        let t = self.tab_mut();
        t.column = None;
        run(&mut t.buf);
        self.moved()
    }

    fn go(&mut self, keep: bool, to: impl FnMut(&Rope, Sel) -> usize) -> Task<Msg> {
        let t = self.tab_mut();
        t.column = None;
        t.buf.each(keep, to);
        self.moved()
    }

    /// Up, down and by pages, keeping the wanted column.
    fn vertical(&mut self, down: bool, rows: usize, keep: bool) -> Task<Msg> {
        let head = self.tab().buf.primary().head;
        let x = self
            .tab()
            .column
            .unwrap_or_else(|| self.view_of(|v| v.x_of(head)));
        let single = self.tab().buf.sels.len() == 1;
        let targets: Vec<usize> = self.view_of(|v| {
            self.tab()
                .buf
                .sels
                .iter()
                .map(|s| {
                    let x = if single { x } else { v.x_of(s.head) };
                    (0..rows).fold(s.head, |at, _| v.vertical(at, down, x))
                })
                .collect()
        });
        let mut targets = targets.into_iter();
        let t = self.tab_mut();
        t.buf.each(keep, |_, s| targets.next().unwrap_or(s.head));
        t.column = Some(x);
        self.moved()
    }

    fn copy(&mut self) -> Task<Msg> {
        let text = self.clipboard_form(self.tab().buf.copy());
        clipboard::write(text)
    }

    fn clipboard_form(&self, text: String) -> String {
        if self.tab().eol == Eol::Mixed {
            text.replace('\r', "")
        } else {
            text
        }
    }

    fn pasted(&mut self, text: String, cx: &mut Cx<Msg>) -> Task<Msg> {
        let eol = self.tab().eol.typed();
        let text = text.replace("\r\n", "\n").replace('\n', eol);
        self.edit(cx, |b| b.paste(&text))
    }

    fn key_in_text(&mut self, k: &KeyPress, cx: &mut Cx<Msg>) -> Task<Msg> {
        let shift = k.modifiers.shift();
        let ctrl = k.modifiers.control();
        let alt = k.modifiers.alt();
        if let Key::Named(named) = k.key {
            return match named {
                Named::ArrowLeft | Named::ArrowRight if !alt => {
                    let right = named == Named::ArrowRight;
                    self.go(shift, |r, s| {
                        if !shift && !s.is_empty() && !ctrl {
                            return if right { s.end() } else { s.start() };
                        }
                        match (right, ctrl) {
                            (true, false) => buffer::next_letter(r, s.head),
                            (false, false) => buffer::prev_letter(r, s.head),
                            (true, true) => buffer::next_word(r, s.head),
                            (false, true) => buffer::prev_word(r, s.head),
                        }
                    })
                }
                Named::ArrowUp | Named::ArrowDown => {
                    let down = named == Named::ArrowDown;
                    match (ctrl, alt, shift) {
                        (false, true, false) => self.edit(cx, |b| b.move_lines(down)),
                        (false, true, true) => self.edit(cx, |b| b.copy_lines(down)),
                        (true, true, _) => {
                            self.tab_mut().buf.add_cursor(down);
                            self.moved()
                        }
                        (true, false, _) => {
                            let line = self.metrics.line;
                            self.scroll(0.0, if down { line } else { -line });
                            Task::none()
                        }
                        (false, false, _) => self.vertical(down, 1, shift),
                    }
                }
                Named::PageUp | Named::PageDown if !ctrl => {
                    let rows = (self.bounds.height / self.metrics.line) as usize;
                    self.vertical(
                        named == Named::PageDown,
                        rows.saturating_sub(1).max(1),
                        shift,
                    )
                }
                Named::PageUp | Named::PageDown => {
                    let n = self.tabs.len();
                    let step = if named == Named::PageDown { 1 } else { n - 1 };
                    self.select((self.active + step) % n)
                }
                Named::Home => {
                    self.go(shift, |r, s| if ctrl { 0 } else { Buffer::home(r, s.head) })
                }
                Named::End => self.go(shift, |r, s| {
                    if ctrl {
                        r.len_chars()
                    } else {
                        buffer::line_end(r, r.char_to_line(s.head))
                    }
                }),
                Named::Enter => {
                    let mixed = self.tab().eol == Eol::Mixed;
                    self.edit(cx, |b| if mixed { b.insert("\r\n") } else { b.newline() })
                }
                Named::Backspace => self.edit(cx, |b| b.delete(true, ctrl)),
                Named::Delete if shift && !ctrl => self.cut(cx),
                Named::Delete => self.edit(cx, |b| b.delete(false, ctrl)),
                Named::Tab if ctrl => {
                    let n = self.tabs.len();
                    let step = if shift { n - 1 } else { 1 };
                    self.select((self.active + step) % n)
                }
                Named::Tab if shift => self.edit(cx, |b| b.indent(false)),
                Named::Tab => self.edit(cx, Buffer::tab_key),
                Named::Space if !ctrl && !alt => self.edit(cx, |b| b.insert(" ")),
                Named::Escape => {
                    let buf = &mut self.tab_mut().buf;
                    if buf.sels.len() > 1 || !buf.primary().is_empty() {
                        let head = buf.primary().head;
                        buf.set(Sel::at(head));
                        self.moved()
                    } else {
                        self.find = None;
                        Task::none()
                    }
                }
                _ => Task::none(),
            };
        }
        match k.text.as_deref() {
            Some(t) if !ctrl && !k.modifiers.logo() && !t.chars().any(char::is_control) => {
                let t = t.to_owned();
                self.edit(cx, |b| b.insert(&t))
            }
            _ => Task::none(),
        }
    }

    fn cut(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        if self.tab().locked.is_some() {
            return self.copy();
        }
        let mut text = String::new();
        let moved = self.edit(cx, |b| text = b.cut());
        let text = self.clipboard_form(text);
        Task::batch([moved, clipboard::write(text)])
    }

    fn shortcut(&mut self, k: &KeyPress, cx: &mut Cx<Msg>) -> Option<Task<Msg>> {
        let named = match k.key {
            Key::Named(n) => Some(n),
            _ => None,
        };
        let shift = k.modifiers.shift();
        match named {
            Some(Named::F3) => {
                return Some(self.step_match(!shift, cx));
            }
            Some(Named::F11) => return Some(self.update(Msg::FullScreen, cx)),
            Some(n @ (Named::Tab | Named::PageUp | Named::PageDown)) if k.modifiers.control() => {
                let count = self.tabs.len().max(1);
                let back = n == Named::PageUp || (n == Named::Tab && shift);
                let next = (self.active + if back { count - 1 } else { 1 }) % count;
                return Some(self.update(Msg::Select(next), cx));
            }
            _ => {}
        }
        let Key::Character(c) = &k.key else {
            return None;
        };
        let c = c.to_lowercase();
        if k.modifiers.alt() && !k.modifiers.control() {
            return (c == "z").then(|| self.update(Msg::Wrap, cx));
        }
        if !k.modifiers.control() || k.modifiers.alt() {
            return None;
        }
        // A field in the find bar has its own clipboard and undo.
        if k.captured && matches!(c.as_str(), "c" | "v" | "x" | "a" | "z") {
            return Some(Task::none());
        }
        let msg = match c.as_str() {
            "s" if shift => Msg::SaveAs,
            "s" => Msg::Save,
            "o" => Msg::OpenAsk,
            "t" if shift => Msg::Reopen,
            "t" | "n" => Msg::NewTab,
            "w" => Msg::Close(self.active),
            "z" if shift => Msg::Redo,
            "z" => Msg::Undo,
            "y" => Msg::Redo,
            "x" => Msg::Cut,
            "c" => Msg::Copy,
            "v" => Msg::Paste,
            "a" => Msg::SelectAll,
            "f" => Msg::Find(false),
            "h" => Msg::Find(true),
            "g" => Msg::GotoAsk,
            "p" => Msg::Print,
            "d" => {
                self.tab_mut().buf.next_same();
                return Some(self.moved());
            }
            "l" => {
                let s = self.tab().buf.primary();
                let line = self.tab().buf.line_at(s.end());
                let from = self.tab().buf.line_at(s.start()).anchor;
                self.tab_mut().buf.set(Sel {
                    anchor: from,
                    head: line.head,
                });
                return Some(self.moved());
            }
            "k" if shift => return Some(self.edit(cx, Buffer::delete_lines)),
            "]" => return Some(self.edit(cx, |b| b.indent(true))),
            "[" => return Some(self.edit(cx, |b| b.indent(false))),
            "+" | "=" => Msg::Zoom(1),
            "-" => Msg::Zoom(-1),
            "0" => Msg::Zoom(0),
            _ => return None,
        };
        Some(self.update(msg, cx))
    }

    fn pressed(&mut self, k: &KeyPress, cx: &mut Cx<Msg>) -> Task<Msg> {
        let named = match k.key {
            Key::Named(n) => Some(n),
            _ => None,
        };
        if matches!(self.sheet, Some(Sheet::Choose(_))) {
            return match chooser::key(k) {
                Some(m) => self.update(Msg::Chooser(m), cx),
                None => Task::none(),
            };
        }
        if self.sheet.is_some() {
            return Task::none();
        }
        if let Some(task) = self.shortcut(k, cx) {
            return task;
        }
        if self.in_field && self.find.is_some() {
            return match named {
                Some(Named::Escape) => self.update(Msg::CloseFind, cx),
                Some(Named::Enter) if k.modifiers.shift() => self.step_match(false, cx),
                Some(Named::Enter) if k.modifiers.control() => self.replace(true, cx),
                Some(Named::Tab) => {
                    if k.modifiers.shift() {
                        operation::focus_previous()
                    } else {
                        operation::focus_next()
                    }
                }
                _ => Task::none(),
            };
        }
        if k.captured {
            return Task::none();
        }
        self.key_in_text(k, cx)
    }

    fn scroll(&mut self, dx: f32, dy: f32) {
        let top = self.tab().top;
        let top = self.view_of(|v| {
            v.settle(Anchor {
                off: top.off + dy,
                ..top
            })
        });
        let wrap = self.wrap;
        let t = self.tab_mut();
        t.top = top;
        t.left = if wrap { 0.0 } else { (t.left + dx).max(0.0) };
    }

    fn hit(&self, at: Point) -> usize {
        let t = self.tab();
        self.view_of(|v| v.hit(t.top, t.left, at))
    }

    fn pointer(&mut self, event: Event2, cx: &mut Cx<Msg>) -> Task<Msg> {
        match event {
            Event2::Bounds(b) => {
                let first = self.bounds.width == 0.0;
                self.bounds = b;
                if first {
                    self.reveal();
                } else {
                    let top = self.tab().top;
                    self.tab_mut().top = self.view_of(|v| v.settle(top));
                }
            }
            Event2::Press { at, clicks, keys } => {
                self.in_field = false;
                let at = self.hit(at);
                let buf = &mut self.tab_mut().buf;
                if keys.alt() || keys.control() {
                    buf.sels.push(Sel::at(at));
                    buf.tidy();
                } else {
                    let sel = match clicks {
                        2 => buf.word_at(at),
                        3 => buf.line_at(at),
                        _ if keys.shift() => Sel {
                            anchor: buf.primary().anchor,
                            head: at,
                        },
                        _ => Sel::at(at),
                    };
                    buf.set(sel);
                    self.drag_from = Some((clicks, sel));
                }
                self.tab_mut().column = None;
                return Task::batch([operation::focus("nexus-edit-text"), self.keep_soon()]);
            }
            Event2::Line(at) => {
                self.in_field = false;
                let at = self.hit(Point::new(0.0, at.y));
                let line = self.tab().buf.line_at(at);
                self.tab_mut().buf.set(line);
                self.drag_from = Some((3, line));
            }
            Event2::Drag(to) => {
                let Some((clicks, from)) = self.drag_from else {
                    return Task::none();
                };
                if to.y < 0.0 || to.y > self.bounds.height {
                    let by = if to.y < 0.0 {
                        to.y
                    } else {
                        to.y - self.bounds.height
                    };
                    self.scroll(0.0, by.clamp(-60.0, 60.0));
                }
                let at = self.hit(to);
                let buf = &mut self.tab_mut().buf;
                let piece = match clicks {
                    2 => buf.word_at(at),
                    3 => buf.line_at(at),
                    _ => Sel::at(at),
                };
                buf.set(if at < from.start() {
                    Sel {
                        anchor: from.end(),
                        head: piece.start(),
                    }
                } else {
                    Sel {
                        anchor: from.start(),
                        head: piece.end(),
                    }
                });
            }
            Event2::Release => {
                self.drag_from = None;
                let buf = &self.tab().buf;
                if buf.selected() > 0 && buf.selected() < 1 << 20 {
                    return clipboard::write_primary(self.clipboard_form(buf.copy()));
                }
            }
            Event2::Scroll(dx, dy) => self.scroll(dx, dy),
            Event2::Zoom(step) => return self.update(Msg::Zoom(step), cx),
            Event2::Seek(part) => {
                let lines = self.tab().buf.rope.len_lines();
                let line = (part.clamp(0.0, 1.0) * lines as f32) as usize;
                let top = Anchor {
                    line: line.min(lines - 1),
                    piece: 0,
                    off: 0.0,
                };
                self.tab_mut().top = self.view_of(|v| v.settle(top));
            }
            Event2::Menu(at) => {
                let at = self.hit(at);
                let buf = &mut self.tab_mut().buf;
                if !buf.sels.iter().any(|s| s.start() <= at && at < s.end()) {
                    buf.set(Sel::at(at));
                }
                return self.update(Msg::TextMenu, cx);
            }
            Event2::Middle(at) => {
                let at = self.hit(at);
                self.tab_mut().buf.set(Sel::at(at));
                return clipboard::read_primary().map(Msg::Pasted);
            }
            Event2::Commit(text) => {
                return self.edit(cx, |b| b.insert(&text));
            }
        }
        Task::none()
    }

    fn goto(&mut self) -> Task<Msg> {
        let Some(Sheet::Goto(text)) = &self.sheet else {
            return Task::none();
        };
        let mut parts = text.split([':', ',']);
        let line: Option<usize> = parts.next().and_then(|p| p.trim().parse().ok());
        let column: usize = parts
            .next()
            .and_then(|p| p.trim().parse().ok())
            .unwrap_or(1);
        self.sheet = None;
        let Some(line) = line else {
            return Task::none();
        };
        let buf = &mut self.tab_mut().buf;
        let line = line.saturating_sub(1).min(buf.rope.len_lines() - 1);
        let at = (buf.rope.line_to_char(line) + column.saturating_sub(1)).min(buf.line_end(line));
        buf.set(Sel::at(at));
        self.moved()
    }
}

/// Bring another window of ours forward.
fn show_window(window: window::Id, title: String) -> Task<Msg> {
    std::thread::spawn(move || {
        use nexus_ipc::{Client, Reply, Request};
        let Ok(mut c) = Client::connect() else { return };
        if let Ok(Reply::Windows { windows }) = c.request(&Request::Windows)
            && let Some(w) = windows
                .iter()
                .find(|w| w.app_id == "org.nexusos.TextEditor" && w.title == title)
        {
            let _ = c.request(&Request::Focus { id: w.id });
        }
    });
    window::gain_focus(window)
}

fn read(id: u64, path: PathBuf, encoding: Option<Encoding>) -> Task<Msg> {
    let (tx, rx) = unbounded();
    std::thread::spawn(move || {
        let early = tx.clone();
        let result = file::load(&path, encoding, |s| {
            let _ = early.unbounded_send(Msg::Early(id, s.to_owned()));
        })
        .map(|l| Arced(std::sync::Arc::new(l)))
        .map_err(|e| trouble(&e));
        let _ = tx.unbounded_send(Msg::Loaded(id, Box::new(result)));
    });
    Task::run(rx, |m| m)
}

fn disk(id: u64, path: PathBuf, encoding: Encoding) -> Task<Msg> {
    beside(move || {
        file::load(&path, Some(encoding), |_| {})
            .map(|l| Arced(std::sync::Arc::new(l)))
            .map_err(|e| e.to_string())
    })
    .map(move |r| Msg::Disk(id, Box::new(r.unwrap_or_else(|| Err(String::new())))))
}

/// Files named on a command line.
fn files_of(args: &[String]) -> Vec<PathBuf> {
    args.iter()
        .filter(|a| !a.starts_with("--"))
        .map(|a| match a.strip_prefix("file://") {
            Some(rest) => PathBuf::from(unescape(rest)),
            None => PathBuf::from(a),
        })
        .collect()
}

fn unescape(s: &str) -> std::ffi::OsString {
    use std::os::unix::ffi::OsStringExt;
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%')
            .then(|| s.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(v) => {
                out.push(v);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    std::ffi::OsString::from_vec(out)
}

impl App for Editor {
    type Message = Msg;

    fn new(args: &[String], _: &mut Cx<Msg>) -> Self {
        let mut tear = None;
        if let [flag, id] = args
            && flag == "--adopt"
        {
            tear = id.parse::<u64>().ok();
        }
        let mut editor = Self {
            tabs: Vec::new(),
            active: 0,
            find: None,
            last_find: Query::default(),
            sheet: None,
            cache: Cache::default(),
            metrics: metrics_at(0),
            zoom: 0,
            wrap: true,
            colours: true,
            bounds: Rectangle::default(),
            in_field: false,
            tab_drag: None,
            pointer: Point::ORIGIN,
            drag_from: None,
            full: false,
            keep_asked: 0,
            watched: HashSet::new(),
            watchers: Vec::new(),
            changes: None,
            waiting: if tear.is_some() {
                Vec::new()
            } else {
                files_of(args)
            },
        };
        if let Some(id) = tear
            && let Some((kept, text)) = store().restore().into_iter().find(|t| t.0.id == id)
        {
            let mut t = Tab::empty(kept.number);
            t.id = kept.id;
            t.path = kept.path;
            t.encoding = kept.encoding.unwrap_or(Encoding::Utf8);
            t.eol = kept.eol.unwrap_or(Eol::Lf);
            t.stamp = kept.stamp;
            if let Some(text) = text {
                t.buf = Buffer::new(text);
                t.buf.never_saved();
            } else if let Some(p) = &t.path
                && let Ok(l) = file::load(p, None, |_| {})
            {
                t.buf = Buffer::new(l.rope);
            }
            t.find_language();
            editor.tabs.push(t);
        }
        editor
    }

    fn opened(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        let (tx, rx) = unbounded();
        self.changes = Some(tx);
        let files = std::mem::take(&mut self.waiting);
        let mut tasks = vec![Task::run(rx, Msg::Changed)];
        if self.tabs.is_empty() {
            self.tabs.push(Self::untitled());
            tasks.push(self.restore(cx));
            if self.tabs.len() > 1 || !self.tabs[0].blank() {
                let mut s = shared();
                s.untitled = s.untitled.saturating_sub(1);
            }
        }
        let paths: Vec<PathBuf> = self.tabs.iter().filter_map(|t| t.path.clone()).collect();
        for p in paths {
            self.watch(&p);
        }
        for f in files {
            tasks.push(self.open(f, cx));
        }
        self.publish(cx.window);
        Task::batch(tasks)
    }

    fn update(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        if self.tabs.is_empty() {
            return Task::none();
        }
        let shutting = matches!(message, Msg::Shut);
        let task = self.handle(message, cx);
        if !shutting && !self.tabs.is_empty() {
            self.publish(cx.window);
        }
        task
    }

    fn view<'a>(&'a self, cx: &'a Cx<Msg>) -> iced::Element<'a, Msg> {
        self.page(cx)
    }

    fn title(&self) -> Option<String> {
        (!self.tabs.is_empty()).then(|| self.window_title())
    }

    /// Another document takes this one's place.
    fn page(&self) -> String {
        self.tabs.get(self.active).map(|t| t.id.to_string()).unwrap_or_default()
    }

    fn title_content<'a>(&'a self, cx: &'a Cx<Msg>) -> Option<iced::Element<'a, Msg>> {
        Some(self.tab_strip(cx))
    }

    fn modal<'a>(&'a self, cx: &'a Cx<Msg>) -> Option<(iced::Element<'a, Msg>, Msg)> {
        self.sheet_view(cx).map(|v| (v, Msg::CloseSheet))
    }

    fn claims(&self, press: &KeyPress) -> bool {
        matches!(&press.key, Key::Character(c) if c == "n" || c == "w")
    }

    fn key(&self, press: &KeyPress) -> Option<Msg> {
        Some(Msg::Key(press.clone()))
    }

    fn adopt(&self, args: &[String]) -> Option<Msg> {
        let files = files_of(args);
        (!files.is_empty()).then(|| Msg::Open(files))
    }

    fn may_close(&self) -> Option<Msg> {
        Some(Msg::Shut)
    }

    fn debug(&self) -> Value {
        if self.tabs.is_empty() {
            return Value::Null;
        }
        let t = self.tab();
        let s = t.buf.primary();
        let (line, column) = t.buf.line_col(s.head);
        let head: String = t.buf.rope.chars().take(2000).collect();
        json!({
            "tabs": self.tabs.iter().map(Tab::name).collect::<Vec<_>>(),
            "active": self.active,
            "path": t.path,
            "unsaved": t.unsaved(),
            "line": line + 1,
            "column": column + 1,
            "cursors": t.buf.sels.len(),
            "selected": t.buf.selected(),
            "text": head,
            "chars": t.buf.rope.len_chars(),
            "lines": t.buf.rope.len_lines(),
            "encoding": t.encoding.name(),
            "eol": t.eol.name(),
            "locked": t.locked.map(|l| format!("{l:?}")),
            "language": t.lang.map(|i| syntax::LANGS[i].name),
            "top": t.top.line,
            "wrap": self.wrap,
            "font": self.metrics.size,
            "find": self.find.as_ref().map(|f| json!({
                "text": f.query.text, "count": f.found.count, "error": f.error,
            })),
            "sheet": self.sheet.as_ref().map(|s| match s {
                Sheet::Choose(c) => c.debug(),
                Sheet::Goto(_) => json!("goto"),
                Sheet::Diff(_, lines) => json!({
                    "diff": lines.iter().filter(|l| l.0 != diff::Mark::Same).count(),
                }),
            }),
            "area": [self.bounds.x, self.bounds.y, self.bounds.width, self.bounds.height],
        })
    }
}

impl Editor {
    fn handle(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        match message {
            Msg::Key(k) => return self.pressed(&k, cx),
            Msg::Text(e) => return self.pointer(e, cx),
            Msg::Select(i) => return self.select(i),
            Msg::Close(i) => return self.close(i, cx),
            Msg::CloseForced(id) => {
                if let Some(i) = self.index(id) {
                    return self.close_now(i, cx);
                }
            }
            Msg::SaveThenClose(id) => {
                if let Some(i) = self.index(id) {
                    self.active = i;
                    self.tabs[i].close_after = true;
                    return self.save(cx);
                }
            }
            Msg::NewTab => {
                let tab = Self::untitled();
                self.add(tab);
                self.in_field = false;
                return self.count();
            }
            Msg::TabPress(i) => {
                self.tab_drag = Some(i);
                return self.select(i);
            }
            Msg::TabEnter(i) => {
                if let Some(from) = self.tab_drag
                    && from != i
                    && from < self.tabs.len()
                    && i < self.tabs.len()
                {
                    let t = self.tabs.remove(from);
                    self.tabs.insert(i, t);
                    self.active = i;
                    self.tab_drag = Some(i);
                }
            }
            Msg::TabRelease => {
                // Let go well below the tabs: the tab gets a window of its own.
                if let Some(i) = self.tab_drag.take()
                    && self.pointer.y > nexus_app::BAR + 60.0
                    && self.tabs.len() > 1
                    && i < self.tabs.len()
                    && self.tabs[i].locked != Some(Locked::Loading)
                {
                    let t = self.tabs.remove(i);
                    let id = t.id;
                    let text = t.unsaved().then(|| t.buf.rope.clone());
                    if let Err(e) = store().keep(&t.meta(0, true), text.as_ref()) {
                        cx.toast(trouble(&e));
                        self.tabs.insert(i, t);
                    } else {
                        cx.new_window(vec!["--adopt".into(), id.to_string()]);
                        self.active = self.active.min(self.tabs.len() - 1);
                    }
                    self.cache.clear();
                }
            }
            Msg::Pointer(p) => self.pointer = p,
            Msg::Reopen => {
                let path = shared().closed.pop();
                match path {
                    Some(p) => return self.open(p, cx),
                    None => cx.toast("No closed tab"),
                }
            }
            Msg::Undo | Msg::Redo => {
                let redo = matches!(message, Msg::Redo);
                return self.edit(cx, |b| {
                    if redo {
                        b.redo();
                    } else {
                        b.undo();
                    }
                });
            }
            Msg::Cut => return self.cut(cx),
            Msg::Copy => return self.copy(),
            Msg::Paste => return clipboard::read().map(Msg::Pasted),
            Msg::Pasted(text) => {
                if let Some(t) = text {
                    return self.pasted(t, cx);
                }
            }
            Msg::SelectAll => {
                let buf = &mut self.tab_mut().buf;
                let end = buf.rope.len_chars();
                buf.set(Sel {
                    anchor: 0,
                    head: end,
                });
            }
            Msg::FileMenu => cx.menu(vec![
                Item::new("New tab", Msg::NewTab).detail("Ctrl+T"),
                Item::new("Open…", Msg::OpenAsk).detail("Ctrl+O"),
                Item::new("Reopen closed tab", Msg::Reopen).detail("Ctrl+Shift+T"),
                Item::new("Save", Msg::Save).detail("Ctrl+S"),
                Item::new("Save as…", Msg::SaveAs).detail("Ctrl+Shift+S"),
                Item::new("Print…", Msg::Print).detail("Ctrl+P"),
                Item::new("Close tab", Msg::Close(self.active)).detail("Ctrl+W"),
            ]),
            Msg::EditMenu => cx.menu(vec![
                Item::new("Undo", Msg::Undo).detail("Ctrl+Z"),
                Item::new("Redo", Msg::Redo).detail("Ctrl+Y"),
                Item::new("Cut", Msg::Cut).detail("Ctrl+X"),
                Item::new("Copy", Msg::Copy).detail("Ctrl+C"),
                Item::new("Paste", Msg::Paste).detail("Ctrl+V"),
                Item::new("Select all", Msg::SelectAll).detail("Ctrl+A"),
                Item::new("Find", Msg::Find(false)).detail("Ctrl+F"),
                Item::new("Replace", Msg::Find(true)).detail("Ctrl+H"),
                Item::new("Go to line", Msg::GotoAsk).detail("Ctrl+G"),
            ]),
            Msg::TextMenu => cx.menu(vec![
                Item::new("Cut", Msg::Cut).detail("Ctrl+X"),
                Item::new("Copy", Msg::Copy).detail("Ctrl+C"),
                Item::new("Paste", Msg::Paste).detail("Ctrl+V"),
                Item::new("Select all", Msg::SelectAll).detail("Ctrl+A"),
                Item::new("Undo", Msg::Undo).detail("Ctrl+Z"),
            ]),
            Msg::ViewMenu => cx.menu(vec![
                Item::new("Wrap lines", Msg::Wrap)
                    .detail("Alt+Z")
                    .checked(self.wrap),
                Item::new("Colours", Msg::Colours).checked(self.colours),
                Item::new("Zoom in", Msg::Zoom(1)).detail("Ctrl++"),
                Item::new("Zoom out", Msg::Zoom(-1)).detail("Ctrl+-"),
                Item::new("Normal size", Msg::Zoom(0)).detail("Ctrl+0"),
                Item::new("Full screen", Msg::FullScreen)
                    .detail("F11")
                    .checked(self.full),
            ]),
            Msg::OpenAsk => {
                let dir = self.tab().path.as_ref().and_then(|p| p.parent());
                self.sheet = Some(Sheet::Choose(Chooser::open(dir)));
                return operation::focus(chooser::NAME_ID);
            }
            Msg::Open(files) => {
                let tasks: Vec<_> = files.into_iter().map(|f| self.open(f, cx)).collect();
                return Task::batch(tasks);
            }
            Msg::Early(id, text) => {
                if let Some(i) = self.index(id)
                    && self.tabs[i].locked == Some(Locked::Loading)
                {
                    self.tabs[i].buf = Buffer::new(Rope::from_str(&text));
                }
            }
            Msg::Loaded(id, result) => return self.loaded(id, *result, cx),
            Msg::Save => return self.save(cx),
            Msg::SaveAs => return self.save_as(),
            Msg::SaveTo(path) => {
                self.sheet = None;
                // The new place may be one only the administrator writes.
                let lock = if path.exists() { lock_of(&path) } else { None };
                let t = self.tab_mut();
                if matches!(t.locked, Some(Locked::Unfit(_) | Locked::Loading)) {
                    cx.toast("Pick the encoding first");
                    return Task::none();
                }
                t.root = lock == Some(Locked::Root);
                return self.write(self.active, path, cx);
            }
            Msg::Overwrite(id) => {
                if let Some(i) = self.index(id)
                    && let Some(path) = self.tabs[i].path.clone()
                {
                    self.tabs[i].stamp = None;
                    return self.write(i, path, cx);
                }
            }
            Msg::Saved(id, result) => return self.saved(id, *result, cx),
            Msg::Print => {
                let t = self.tab();
                return super::print::print(t.name(), t.buf.rope.clone(), t.buf.tab)
                    .map(Msg::Printed);
            }
            Msg::Printed(Err(e)) => cx.toast(e),
            Msg::Printed(Ok(())) => {}
            Msg::Find(replace) => return self.show_find(replace),
            Msg::FindText(text) => {
                self.in_field = true;
                if let Some(f) = &mut self.find {
                    f.query.text = text;
                    self.last_find = f.query.clone();
                }
                return self.count();
            }
            Msg::ReplaceText(text) => {
                self.in_field = true;
                if let Some(f) = &mut self.find {
                    f.replace = text;
                }
            }
            Msg::FindNext => return self.step_match(true, cx),
            Msg::FindPrevious => return self.step_match(false, cx),
            Msg::ReplaceOne => return self.replace(false, cx),
            Msg::ReplaceAll => return self.replace(true, cx),
            Msg::FindOption(n) => {
                if let Some(f) = &mut self.find {
                    match n {
                        0 => f.query.case = !f.query.case,
                        1 => f.query.word = !f.query.word,
                        _ => f.query.regex = !f.query.regex,
                    }
                    self.last_find = f.query.clone();
                }
                return self.count();
            }
            Msg::Counted(asked, found) => {
                if let Some(f) = &mut self.find
                    && f.asked == asked
                {
                    f.found = *found;
                }
            }
            Msg::CloseFind => {
                self.find = None;
                self.in_field = false;
                return operation::focus("nexus-edit-text");
            }
            Msg::GotoAsk => {
                self.sheet = Some(Sheet::Goto(String::new()));
                return operation::focus(LINE_ID);
            }
            Msg::GotoText(text) => {
                if let Some(Sheet::Goto(t)) = &mut self.sheet {
                    *t = text;
                }
            }
            Msg::Goto => return self.goto(),
            Msg::Wrap => {
                self.wrap = !self.wrap;
                self.cache.clear();
                let t = self.tab_mut();
                t.left = 0.0;
                t.top.piece = 0;
                t.top.off = 0.0;
                self.reveal();
            }
            Msg::Colours => self.colours = !self.colours,
            Msg::Zoom(step) => {
                self.zoom = if step == 0 {
                    0
                } else {
                    (self.zoom + step).clamp(-5, 12)
                };
                self.metrics = metrics_at(self.zoom);
                self.cache.clear();
                self.reveal();
            }
            Msg::FullScreen => {
                self.full = !self.full;
                let mode = if self.full {
                    window::Mode::Fullscreen
                } else {
                    window::Mode::Windowed
                };
                return window::set_mode(cx.window, mode);
            }
            Msg::LanguageMenu => {
                let now = self.tab().lang;
                let mut items =
                    vec![Item::new("Plain text", Msg::Language(None)).checked(now.is_none())];
                items.extend(syntax::LANGS.iter().enumerate().map(|(i, l)| {
                    Item::new(l.name, Msg::Language(Some(i))).checked(now == Some(i))
                }));
                cx.picker(items);
            }
            Msg::Language(l) => {
                let t = self.tab_mut();
                t.lang = l;
                t.states.borrow_mut().clear();
            }
            Msg::EncodingMenu => {
                let t = self.tab();
                let now = t.encoding;
                cx.menu(
                    Encoding::ALL
                        .iter()
                        .map(|&e| Item::new(e.name(), Msg::Encoding(e)).checked(e == now))
                        .collect(),
                );
            }
            Msg::PickEncoding => {
                let id = self.tab().id;
                cx.menu(
                    Encoding::ALL
                        .iter()
                        .map(|&e| Item::new(format!("Read as {}", e.name()), Msg::Reload(id, e)))
                        .collect(),
                );
            }
            Msg::Encoding(e) => {
                let t = self.tab_mut();
                if let Some(Locked::Unfit(_)) = t.locked {
                    let id = t.id;
                    return self.handle(Msg::Reload(id, e), cx);
                }
                if t.encoding != e && t.locked.is_none() {
                    t.encoding = e;
                    t.buf.never_saved();
                    return self.keep_soon();
                }
            }
            Msg::Reload(id, encoding) => {
                if let Some(i) = self.index(id)
                    && let Some(p) = self.tabs[i].path.clone()
                {
                    self.tabs[i].locked = Some(Locked::Loading);
                    return read(id, p, Some(encoding));
                }
            }
            Msg::EolMenu => {
                let now = self.tab().eol;
                cx.menu(
                    [Eol::Lf, Eol::CrLf, Eol::Cr]
                        .iter()
                        .map(|&e| Item::new(e.name(), Msg::Eol(e)).checked(e == now))
                        .collect(),
                );
            }
            Msg::Eol(e) => {
                let t = self.tab_mut();
                if t.eol != e && t.locked.is_none() {
                    if t.eol == Eol::Mixed {
                        // One kind from now on: the kept returns go.
                        let edits = t
                            .buf
                            .rope
                            .chars()
                            .enumerate()
                            .filter(|&(_, c)| c == '\r')
                            .map(|(i, _)| (i, i + 1, String::new()))
                            .collect();
                        let at = t.buf.primary();
                        t.buf.splice(edits, Kind::Other);
                        t.buf.set(at);
                    }
                    t.eol = e;
                    t.buf.never_saved();
                    return self.moved();
                }
            }
            Msg::SpacesMenu => {
                let (spaces, tab) = (self.tab().buf.spaces, self.tab().buf.tab);
                let mut items: Vec<Item<Msg>> = [2, 4, 8]
                    .iter()
                    .map(|&n| {
                        Item::new(format!("Spaces: {n}"), Msg::Spaces(true, n))
                            .checked(spaces && tab == n)
                    })
                    .collect();
                items.extend([2, 4, 8].iter().map(|&n| {
                    Item::new(format!("Tabs, {n} wide"), Msg::Spaces(false, n))
                        .checked(!spaces && tab == n)
                }));
                cx.menu(items);
            }
            Msg::Spaces(spaces, tab) => {
                let t = self.tab_mut();
                (t.buf.spaces, t.buf.tab) = (spaces, tab);
                self.cache.clear();
            }
            Msg::Unlock => {
                let t = self.tab_mut();
                if t.locked == Some(Locked::Root) {
                    t.root = true;
                    t.locked = None;
                }
            }
            Msg::Chooser(m) => {
                let Some(Sheet::Choose(c)) = &mut self.sheet else {
                    return Task::none();
                };
                match c.update(m) {
                    chooser::Outcome::Stay(task) => return task.map(Msg::Chooser),
                    chooser::Outcome::Close => self.sheet = None,
                    chooser::Outcome::Open(p) => {
                        self.sheet = None;
                        return self.open(p, cx);
                    }
                    chooser::Outcome::Save(p) => {
                        if p.exists() && self.tab().path.as_deref() != Some(&p) {
                            let name = p.file_name().map(nexus_fs::name::shown);
                            cx.dialog(Dialog {
                                title: format!("Replace {}?", name.unwrap_or_default()),
                                body: "A file of that name is already there.".into(),
                                actions: vec![("Cancel", None), ("Replace", Some(Msg::SaveTo(p)))],
                            });
                        } else {
                            return self.handle(Msg::SaveTo(p), cx);
                        }
                    }
                }
            }
            Msg::CloseSheet => {
                if let Some(Sheet::Diff(id, _)) = self.sheet.take() {
                    return self.handle(Msg::KeepMine(id), cx);
                }
                if let Some(t) = self.tabs.get_mut(self.active) {
                    t.close_after = false;
                }
            }
            Msg::Changed(path) => return self.changed(&path, cx),
            Msg::Disk(id, result) => return self.disk_read(id, *result, cx),
            Msg::ShowDiff(id) => {
                if let Some(i) = self.index(id)
                    && let Some(theirs) = &self.tabs[i].theirs
                {
                    let lines = diff::lines(&self.tabs[i].buf.rope, &theirs.0.rope);
                    self.sheet = Some(Sheet::Diff(id, lines));
                }
            }
            Msg::KeepMine(id) => {
                self.sheet = None;
                if let Some(i) = self.index(id)
                    && let Some(theirs) = self.tabs[i].theirs.take()
                {
                    // Seen: saving now replaces it without a second question.
                    self.tabs[i].stamp = Some(theirs.0.stamp.clone());
                    self.tabs[i].buf.never_saved();
                    return self.keep_soon();
                }
            }
            Msg::TakeTheirs(id) => {
                self.sheet = None;
                if let Some(i) = self.index(id)
                    && let Some(theirs) = self.tabs[i].theirs.take()
                {
                    let t = &mut self.tabs[i];
                    t.buf.replace_all_text(&theirs.0.rope);
                    t.encoding = theirs.0.encoding;
                    t.eol = theirs.0.eol;
                    t.stamp = Some(theirs.0.stamp.clone());
                    let mark = t.buf.mark();
                    t.buf.saved_at(mark);
                    t.edited();
                    return self.moved();
                }
            }
            Msg::Keep(asked) => {
                if asked == self.keep_asked {
                    self.keep(false);
                }
            }
            Msg::Shut => {
                for t in &self.tabs {
                    if !t.unsaved() {
                        store().forget(t.id);
                    }
                }
                self.tabs.iter_mut().for_each(|t| {
                    if !t.unsaved() {
                        t.locked = Some(Locked::Loading);
                    }
                });
                self.keep(true);
                shared().open.retain(|o| o.0 != cx.window);
                cx.close();
            }
        }
        Task::none()
    }
}
