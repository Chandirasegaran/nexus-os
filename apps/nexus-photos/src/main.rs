//! Photos: the picture viewer of NexusOS.
#![forbid(unsafe_code)]

mod actions;
mod decode;
mod edit;
mod editview;
mod folder;
mod library;
mod libview;
mod loader;
#[allow(dead_code)]
#[path = "../../nexus-files/src/thumbs.rs"]
mod thumbs;
#[allow(dead_code)]
#[path = "../../nexus-files/src/uri.rs"]
mod uri;
mod view;
mod viewer;

use editview::{EditMsg, Editing};
use iced::{Size, Task, Vector, keyboard::Key, keyboard::key::Named, window};
use libview::{LibMsg, Library, SECTIONS};
use loader::{Cache, Loaded, Pic, beside};
use nexus_app::{App, BarButton, Cx, Info, Item, KeyPress, Tabs};
use nexus_exchange::Exchange;
use nexus_fs::{Record, Report};
use nexus_ui::glyph;
use serde_json::{Value, json};
use shell_core::icons::IconId;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, mpsc};
use std::time::{Duration, Instant};
use viewer::{Gesture, Glide, Place};

const SHOW_FOR: Duration = Duration::from_secs(4);
const UNDO_FOR: Duration = Duration::from_secs(8);
pub const BOTTOM: f32 = 48.0;
pub const SIDE: f32 = 260.0;

const INFO: &str = "M12 3a9 9 0 1 0 .01 0zM12 11v6M12 7.500v.01";
const FULL: &str = "M4 9V4h5M15 4h5v5M20 15v5h-5M9 20H4v-5";
const MORE: &str = "M4.500 12h1.500M11.250 12h1.500M18 12h1.500";

#[derive(Debug, Clone)]
pub enum Msg {
    Loaded(loader::Key, Loaded),
    Gesture(Gesture),
    Key(KeyPress),
    Step(i32),
    Zoom(f32),
    Fit,
    Actual,
    Turn(u8),
    Info,
    Full,
    Show,
    ShowTick(u64),
    Settled(u64),
    Tile(u64, Option<actions::Tile>),
    Delete,
    Deleted(PathBuf, Option<Report>),
    Undo,
    Undone(PathBuf, Option<Report>),
    UndoGone(u64),
    Copy,
    Copied(Result<nexus_exchange::Contents, String>),
    Wallpaper,
    Print,
    Said(Option<Result<&'static str, String>>),
    ShowInFiles,
    Menu,
    Scale(f32),
    Surface,
    Open(Vec<String>),
    Lib(LibMsg),
    Edit(EditMsg),
    Favourite,
    AlbumPicker,
    WheelZooms,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Screen {
    View,
    Library,
    Edit,
}

pub struct Photos {
    pub list: Vec<PathBuf>,
    pub at: usize,
    pub turn: u8,
    pub cache: Cache,
    pub editing: Option<Editing>,
    pub pic: Option<Arc<Pic>>,
    /// Which file `pic` is.
    shown: Option<loader::Key>,
    pub error: Option<String>,
    /// Logical pixels per picture pixel; `None` fits the window.
    pub zoom: Option<f32>,
    pub off: Vector,
    pub glide: Option<Glide>,
    pub tile: Option<actions::Tile>,
    settle: u64,
    pub view_size: Size,
    pub scale: f32,
    pub info: bool,
    pub full: bool,
    pub show: bool,
    show_gen: u64,
    pub near: bool,
    /// What can be taken back: the path and how.
    pub undo: Option<(PathBuf, Record)>,
    undo_gen: u64,
    pub screen: Screen,
    pub lib: Library,
    /// The picture was opened from the grid: Escape goes back.
    from_library: bool,
    notches: f32,
}

type Early = (loader::Key, mpsc::Receiver<Loaded>);
static EXCHANGE: OnceLock<Option<Arc<Exchange>>> = OnceLock::new();
static START: OnceLock<Instant> = OnceLock::new();
/// From the start to the first picture handed to the window.
static READY: OnceLock<u128> = OnceLock::new();
static EARLY: Mutex<Option<Early>> = Mutex::new(None);

fn early() -> Option<Early> {
    EARLY.lock().unwrap_or_else(PoisonError::into_inner).take()
}

/// The file a command line names: a path or a `file://` address.
fn named(args: &[String]) -> Option<PathBuf> {
    let a = args.iter().find(|a| !a.starts_with("--"))?;
    let path = uri::path(a.as_bytes()).unwrap_or_else(|| a.into());
    std::path::absolute(path).ok()
}

fn after(wait: Duration) -> Task<()> {
    beside(move || std::thread::sleep(wait)).map(|_| ())
}

impl Photos {
    pub fn path(&self) -> Option<&Path> {
        self.list.get(self.at).map(PathBuf::as_path)
    }

    pub fn is_favourite(&self) -> bool {
        self.path().is_some_and(|p| self.lib.store.is_favourite(p))
    }

    fn key_of(&self, at: usize) -> Option<loader::Key> {
        let turn = if at == self.at { self.turn } else { 0 };
        self.list.get(at).map(|p| (p.clone(), turn))
    }

    /// The largest picture the view can show, in screen pixels.
    fn box_(&self) -> (u32, u32) {
        let side = |v: f32| (v * self.scale).round().clamp(64.0, 8192.0) as u32;
        (side(self.view_size.width), side(self.view_size.height))
    }

    /// Show what is at `at` if it is here, and read what is missing.
    fn pump(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        let n = self.list.len();
        if n == 0 {
            return Task::none();
        }
        let mut wanted = Vec::new();
        for i in [self.at, (self.at + 1) % n, (self.at + n - 1) % n] {
            if let Some(k) = self.key_of(i)
                && !wanted.contains(&k)
            {
                wanted.push(k);
            }
        }
        let fit = self.box_();
        let next = self.cache.next(&wanted, fit);
        self.take(cx);
        let Some(key) = next else {
            return Task::none();
        };
        let k = key.clone();
        let task = beside(move || loader::open(&k, fit)).map(move |got| {
            Msg::Loaded(
                key.clone(),
                got.unwrap_or_else(|| Err("Opening this picture failed.".into())),
            )
        });
        // A neighbour may follow at once.
        Task::batch([task, self.pump(cx)])
    }

    fn take(&mut self, cx: &mut Cx<Msg>) {
        let Some(key) = self.key_of(self.at) else {
            return;
        };
        match self.cache.get(&key) {
            Some(Ok(pic)) => {
                if self.shown.as_ref() != Some(&key) {
                    let fresh = self.shown.as_ref().is_none_or(|s| s.0 != key.0);
                    self.pic = Some(pic.clone());
                    self.shown = Some(key);
                    self.error = None;
                    READY.get_or_init(|| START.get().map_or(0, |t| t.elapsed().as_millis()));
                    if fresh && !cx.reduce_motion {
                        let to = self.place();
                        self.glide = Some(Glide {
                            began: Instant::now(),
                            from: Place::centred(0.0, 0.0, to.w * 0.97, to.h * 0.97),
                            fade: true,
                        });
                    }
                } else if !self.pic.as_ref().is_some_and(|p| Arc::ptr_eq(p, pic)) {
                    self.pic = Some(pic.clone());
                }
            }
            Some(Err(e)) => {
                self.error = Some(e.clone());
                self.pic = None;
                self.shown = Some(key);
            }
            // The old picture stays until the new one is here.
            None => {}
        }
    }

    /// The scale that shows everything; small pictures are not blown up.
    pub fn fit(&self) -> f32 {
        let Some(p) = &self.pic else {
            return 1.0;
        };
        let k =
            (self.view_size.width / p.full.0 as f32).min(self.view_size.height / p.full.1 as f32);
        if p.vector { k } else { k.min(1.0 / self.scale) }
    }

    pub fn scale_now(&self) -> f32 {
        self.zoom.unwrap_or_else(|| self.fit())
    }

    pub fn place(&self) -> Place {
        let Some(p) = &self.pic else {
            return Place::default();
        };
        let s = self.scale_now();
        Place::centred(
            self.off.x,
            self.off.y,
            p.full.0 as f32 * s,
            p.full.1 as f32 * s,
        )
    }

    fn clamp(&mut self) {
        let p = self.place();
        let most = |len: f32, view: f32| ((len - view) / 2.0).max(0.0);
        let x = most(p.w, self.view_size.width);
        let y = most(p.h, self.view_size.height);
        self.off = Vector::new(self.off.x.clamp(-x, x), self.off.y.clamp(-y, y));
    }

    /// Zoom or move, gliding there, and ask for sharp pixels once still.
    fn moved(&mut self, cx: &Cx<Msg>, glide: bool, change: impl FnOnce(&mut Self)) -> Task<Msg> {
        let from = self.place();
        change(self);
        self.clamp();
        self.glide = (glide && !cx.reduce_motion).then_some(Glide {
            began: Instant::now(),
            from,
            fade: false,
        });
        self.settle()
    }

    fn settle(&mut self) -> Task<Msg> {
        self.settle += 1;
        let n = self.settle;
        if self.zoom.is_none() {
            self.tile = None;
            return Task::none();
        }
        after(Duration::from_millis(160)).map(move |()| Msg::Settled(n))
    }

    fn zoom_at(&mut self, factor: f32, at: Vector, cx: &Cx<Msg>, glide: bool) -> Task<Msg> {
        let (old, fit) = (self.scale_now(), self.fit());
        let one = 1.0 / self.scale;
        let new = (old * factor).clamp(fit.min(one) * 0.5, (16.0 * one).max(fit));
        self.moved(cx, glide, |s| {
            let k = new / old;
            s.off = Vector::new(at.x - (at.x - s.off.x) * k, at.y - (at.y - s.off.y) * k);
            s.zoom = ((new - fit).abs() > fit * 0.001).then_some(new);
        })
    }

    fn go(&mut self, to: usize, cx: &mut Cx<Msg>) -> Task<Msg> {
        self.at = to;
        self.turn = 0;
        self.zoom = None;
        self.off = Vector::ZERO;
        self.tile = None;
        self.glide = None;
        self.error = None;
        self.pump(cx)
    }

    fn step(&mut self, by: i32, cx: &mut Cx<Msg>) -> Task<Msg> {
        let n = self.list.len() as i64;
        if n < 2 || by == 0 {
            return Task::none();
        }
        let to = (self.at as i64 + i64::from(by)).rem_euclid(n);
        self.go(to as usize, cx)
    }

    pub fn open(&mut self, file: PathBuf, cx: &mut Cx<Msg>) -> Task<Msg> {
        self.screen = Screen::View;
        self.from_library = false;
        self.open_in(folder::around(&file), &file, cx)
    }

    pub fn open_in(&mut self, list: Vec<PathBuf>, file: &Path, cx: &mut Cx<Msg>) -> Task<Msg> {
        self.list = list;
        let at = self.list.iter().position(|p| *p == file).unwrap_or(0);
        self.cache.forget(file);
        self.shown = None;
        self.pic = None;
        self.go(at, cx)
    }

    fn show_next(&mut self) -> Task<Msg> {
        self.show_gen += 1;
        let n = self.show_gen;
        after(SHOW_FOR).map(move |()| Msg::ShowTick(n))
    }

    pub fn set_full(&mut self, on: bool, cx: &Cx<Msg>) -> Task<Msg> {
        self.full = on;
        if !on {
            self.show = false;
        }
        window::set_mode(
            cx.window,
            if on {
                window::Mode::Fullscreen
            } else {
                window::Mode::Windowed
            },
        )
    }

    fn typed(&mut self, k: KeyPress, cx: &mut Cx<Msg>) -> Task<Msg> {
        let named = match k.key {
            Key::Named(n) => Some(n),
            _ => None,
        };
        let c = match &k.key {
            Key::Character(c) => c.to_lowercase(),
            _ => String::new(),
        };
        if self.screen == Screen::Edit {
            let m = match named {
                Some(Named::Escape) => Some(EditMsg::Cancel),
                Some(Named::Enter) => Some(EditMsg::SaveCopy),
                _ if k.modifiers.control() && c == "s" => Some(EditMsg::SaveCopy),
                _ if k.text.as_deref() == Some("r") => Some(EditMsg::Turn(1)),
                _ if k.text.as_deref() == Some("R") => Some(EditMsg::Turn(3)),
                _ => None,
            };
            return match m {
                Some(m) => self.edit_update(m, cx),
                None => Task::none(),
            };
        }
        if self.screen == Screen::Library {
            if k.modifiers.control() && c == "z" {
                return self.update(Msg::Undo, cx);
            }
            return self.lib_key(k, cx);
        }
        let msg = if k.modifiers.control() {
            match c.as_str() {
                "c" => Some(Msg::Copy),
                "p" => Some(Msg::Print),
                "z" => Some(Msg::Undo),
                "i" => Some(Msg::Info),
                "l" => Some(Msg::Lib(LibMsg::Show)),
                "d" => Some(Msg::Favourite),
                "+" | "=" => Some(Msg::Zoom(1.25)),
                "-" => Some(Msg::Zoom(0.8)),
                "0" => Some(Msg::Fit),
                _ => None,
            }
        } else if k.modifiers.alt() || k.modifiers.logo() {
            None
        } else {
            match named {
                Some(Named::ArrowRight | Named::PageDown | Named::Space) => Some(Msg::Step(1)),
                Some(Named::ArrowLeft | Named::PageUp | Named::Backspace) => Some(Msg::Step(-1)),
                Some(Named::Home) => Some(Msg::Step(-(self.at as i32))),
                Some(Named::End) => Some(Msg::Step(
                    (self.list.len().saturating_sub(1) - self.at) as i32,
                )),
                Some(Named::Delete) => Some(Msg::Delete),
                Some(Named::F11) => Some(Msg::Full),
                Some(Named::F5) => Some(Msg::Show),
                Some(Named::Escape) if self.show => Some(Msg::Show),
                Some(Named::Escape) if self.full => Some(Msg::Full),
                Some(Named::Escape) if self.zoom.is_some() => Some(Msg::Fit),
                Some(Named::Escape) if self.from_library => Some(Msg::Lib(LibMsg::Show)),
                Some(Named::ArrowUp | Named::ArrowDown) => {
                    let dy = if named == Some(Named::ArrowUp) {
                        60.0
                    } else {
                        -60.0
                    };
                    return self.moved(cx, true, |s| s.off.y += dy);
                }
                _ => match k.text.as_deref() {
                    Some("+" | "=") => Some(Msg::Zoom(1.25)),
                    Some("-") => Some(Msg::Zoom(0.8)),
                    Some("0") => Some(Msg::Fit),
                    Some("1") => Some(Msg::Actual),
                    Some("r") => Some(Msg::Turn(1)),
                    Some("R") => Some(Msg::Turn(3)),
                    Some("i") => Some(Msg::Info),
                    Some("f") => Some(Msg::Favourite),
                    Some("e") => Some(Msg::Edit(EditMsg::Start)),
                    _ => None,
                },
            }
        };
        match msg {
            Some(m) => self.update(m, cx),
            None => Task::none(),
        }
    }

    fn gesture(&mut self, g: Gesture, cx: &mut Cx<Msg>) -> Task<Msg> {
        match g {
            Gesture::Size(s) => {
                if s == self.view_size {
                    return Task::none();
                }
                self.view_size = s;
                self.clamp();
                Task::batch([self.pump(cx), self.settle()])
            }
            Gesture::Wheel { lines, at, ctrl } => {
                if ctrl || self.lib.store.wheel_zooms {
                    self.zoom_at(1.2f32.powf(-lines), at, cx, true)
                } else {
                    // A fine wheel sends parts of a notch.
                    self.notches += lines;
                    let whole = self.notches.trunc();
                    self.notches -= whole;
                    self.step(whole as i32, cx)
                }
            }
            // A touchpad: two fingers move a zoomed picture.
            Gesture::Scroll { by, at, ctrl } => {
                if ctrl || self.lib.store.wheel_zooms {
                    self.zoom_at((by.y / 200.0).exp(), at, cx, false)
                } else if self.zoom.is_some() {
                    self.moved(cx, false, |s| s.off += by)
                } else {
                    Task::none()
                }
            }
            Gesture::Pan(by) => self.moved(cx, false, |s| s.off += by),
            Gesture::Double(at) => {
                if self.zoom.is_some() {
                    self.update(Msg::Fit, cx)
                } else {
                    let k = 1.0 / self.scale / self.fit();
                    self.zoom_at(if k > 1.01 { k } else { 2.0 }, at, cx, true)
                }
            }
            Gesture::Menu => self.update(Msg::Menu, cx),
            Gesture::Near(near) => {
                self.near = near;
                Task::none()
            }
            Gesture::Crop(c) => self.edit_update(EditMsg::Crop(c), cx),
        }
    }
}

impl App for Photos {
    type Message = Msg;

    fn new(args: &[String], cx: &mut Cx<Msg>) -> Self {
        let mut s = Self {
            list: Vec::new(),
            at: 0,
            turn: 0,
            cache: Cache::default(),
            editing: None,
            pic: None,
            shown: None,
            error: None,
            zoom: None,
            off: Vector::ZERO,
            glide: None,
            tile: None,
            settle: 0,
            view_size: Size::new(cx.size.width, cx.size.height - nexus_app::BAR - BOTTOM),
            scale: 1.0,
            info: false,
            full: false,
            show: false,
            show_gen: 0,
            near: false,
            undo: None,
            undo_gen: 0,
            screen: Screen::Library,
            lib: Library {
                store: library::Store::load(&actions::data_dir()),
                width: cx.size.width,
                height: cx.size.height - nexus_app::BAR - libview::TOOLS,
                ..Library::default()
            },
            from_library: false,
            notches: 0.0,
        };
        if let Some(file) = named(args) {
            s.list = folder::around(&file);
            s.at = s.list.iter().position(|p| *p == file).unwrap_or(0);
            s.screen = Screen::View;
        }
        s
    }

    fn opened(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        let exchange = window::run(cx.window, |w| {
            if let Some(e) = EXCHANGE.get_or_init(|| Exchange::new(w, |_| ())) {
                e.register(w);
            }
        })
        .map(|()| Msg::Surface);
        let scale = window::scale_factor(cx.window).map(Msg::Scale);
        // The picture was being read while the window was made.
        let first = match early() {
            Some((key, rx)) if Some(&key) == self.key_of(self.at).as_ref() => {
                self.cache.flying(key.clone());
                beside(move || rx.recv().ok()).map(move |got| {
                    let failed = || Err("Opening this picture failed.".into());
                    Msg::Loaded(key.clone(), got.flatten().unwrap_or_else(failed))
                })
            }
            _ => self.pump(cx),
        };
        let (tx, rx) = iced::futures::channel::mpsc::unbounded();
        self.lib.wants = Some(tx);
        let thumbs = Task::run(rx, |made| Msg::Lib(LibMsg::Thumb(made)));
        let scan = if self.screen == Screen::Library {
            self.scan()
        } else {
            Task::none()
        };
        Task::batch([exchange, scale, first, thumbs, scan])
    }

    fn update(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        match message {
            Msg::Loaded(key, got) => {
                self.cache.put(key, got);
                return self.pump(cx);
            }
            Msg::Gesture(g) => return self.gesture(g, cx),
            Msg::Key(k) => return self.typed(k, cx),
            Msg::Step(by) => {
                let task = self.step(by, cx);
                if self.show {
                    return Task::batch([task, self.show_next()]);
                }
                return task;
            }
            Msg::Zoom(f) => return self.zoom_at(f, Vector::ZERO, cx, true),
            Msg::Fit => {
                return self.moved(cx, true, |s| {
                    s.zoom = None;
                    s.off = Vector::ZERO;
                });
            }
            Msg::Actual => {
                let k = 1.0 / self.scale / self.scale_now();
                return self.zoom_at(k, Vector::ZERO, cx, true);
            }
            Msg::Turn(by) => {
                if self.pic.is_some() {
                    self.turn = (self.turn + by) % 4;
                    self.zoom = None;
                    self.off = Vector::ZERO;
                    self.tile = None;
                    return self.pump(cx);
                }
            }
            Msg::Info => self.info = !self.info,
            Msg::Full => return self.set_full(!self.full, cx),
            Msg::Show => {
                self.show = !self.show;
                let on = self.show;
                let full = self.set_full(on, cx);
                if on {
                    self.show = true;
                    self.zoom = None;
                    self.off = Vector::ZERO;
                    return Task::batch([full, self.show_next()]);
                }
                return full;
            }
            Msg::ShowTick(n) => {
                if self.show && n == self.show_gen {
                    return Task::batch([self.step(1, cx), self.show_next()]);
                }
            }
            Msg::Settled(n) => {
                if n == self.settle {
                    return self.sharpen();
                }
            }
            Msg::Tile(n, tile) => {
                if n == self.settle {
                    self.tile = tile;
                }
            }
            Msg::Delete => return self.delete(),
            Msg::Deleted(path, report) => {
                let failed = report
                    .as_ref()
                    .is_none_or(|r| r.record.is_empty() || !r.errors.is_empty());
                if let Some(report) = report.filter(|_| !failed) {
                    self.cache.forget(&path);
                    self.lib.items.retain(|i| i.path != path);
                    self.arrange();
                    if let Some(i) = self.list.iter().position(|p| *p == path) {
                        self.list.remove(i);
                        let at = if i < self.at { self.at - 1 } else { self.at };
                        self.shown = None;
                        if self.list.is_empty() {
                            self.pic = None;
                        }
                        let task = self.go(at.min(self.list.len().saturating_sub(1)), cx);
                        self.undo = Some((path, report.record));
                        self.undo_gen += 1;
                        let n = self.undo_gen;
                        let gone = after(UNDO_FOR).map(move |()| Msg::UndoGone(n));
                        return Task::batch([task, gone]);
                    }
                } else {
                    cx.toast("Could not move this to the trash");
                }
            }
            Msg::Undo => {
                if let Some((path, record)) = self.undo.take() {
                    return actions::job(nexus_fs::Op::Undo(record))
                        .map(move |r| Msg::Undone(path.clone(), r));
                }
            }
            Msg::Undone(path, report) => {
                if report.is_some_and(|r| r.errors.is_empty()) && path.exists() {
                    if self.screen == Screen::Library {
                        return self.scan();
                    }
                    return self.open(path, cx);
                }
                cx.toast("Could not bring it back");
            }
            Msg::UndoGone(n) => {
                if n == self.undo_gen {
                    self.undo = None;
                }
            }
            Msg::Copy => {
                if let Some(key) = self.key_of(self.at) {
                    return actions::contents(key)
                        .map(|c| Msg::Copied(c.unwrap_or_else(|| Err("Copying failed".into()))));
                }
            }
            Msg::Copied(Ok(c)) => match EXCHANGE.get().and_then(Option::as_ref) {
                Some(e) => {
                    e.copy(c);
                    cx.toast("Copied");
                }
                None => cx.toast("Copying is not possible here"),
            },
            Msg::Copied(Err(e)) => cx.toast(e),
            Msg::Wallpaper => {
                if let Some(path) = self.path() {
                    return actions::wallpaper(path.to_owned()).map(Msg::Said);
                }
            }
            Msg::Print => {
                if let Some(key) = self.key_of(self.at) {
                    return actions::print(key).map(Msg::Said);
                }
            }
            Msg::Said(Some(Ok(words))) if !words.is_empty() => cx.toast(words),
            Msg::Said(Some(Err(e))) => cx.toast(e),
            Msg::Said(_) => {}
            Msg::ShowInFiles => {
                if let Some(path) = self.path()
                    && let Err(e) = actions::show_in_files(path)
                {
                    cx.toast(format!("Files did not start: {e}"));
                }
            }
            Msg::Menu => {
                if self.path().is_some() {
                    cx.menu(vec![
                        Item::new("Edit", Msg::Edit(EditMsg::Start)).detail("E"),
                        Item::new("Copy", Msg::Copy).detail("Ctrl+C"),
                        Item::new("Set as wallpaper", Msg::Wallpaper),
                        Item::new("Show in Files", Msg::ShowInFiles),
                        Item::new("Print…", Msg::Print).detail("Ctrl+P"),
                        Item::new("Information", Msg::Info)
                            .detail("I")
                            .checked(self.info),
                        Item::new("Slide show", Msg::Show).detail("F5"),
                        Item::new("Add to album…", Msg::AlbumPicker),
                        Item::new("Favourite", Msg::Favourite)
                            .detail("F")
                            .checked(self.is_favourite()),
                        Item::new("Mouse wheel zooms", Msg::WheelZooms)
                            .checked(self.lib.store.wheel_zooms),
                        Item::new("Move to trash", Msg::Delete).detail("Delete"),
                    ]);
                }
            }
            Msg::Scale(s) => {
                if s > 0.0 && s != self.scale {
                    self.scale = s;
                    return self.pump(cx);
                }
            }
            Msg::Surface => {}
            Msg::Lib(m) => return self.lib_update(m, cx),
            Msg::Edit(m) => return self.edit_update(m, cx),
            Msg::Favourite => {
                if let Some(path) = self.path().map(Path::to_owned) {
                    return self.lib_update(LibMsg::Favourite(path), cx);
                }
            }
            Msg::AlbumPicker => {
                if let Some(path) = self.path().map(Path::to_owned) {
                    return self.lib_update(LibMsg::AlbumPicker(path), cx);
                }
            }
            Msg::WheelZooms => {
                self.lib.store.wheel_zooms ^= true;
                self.save_store(cx);
            }
            Msg::Open(args) => {
                if let Some(file) = named(&args) {
                    self.editing = None;
                    return self.open(file, cx);
                }
            }
        }
        Task::none()
    }

    fn view<'a>(&'a self, cx: &'a Cx<Msg>) -> iced::Element<'a, Msg> {
        self.page(cx)
    }

    fn title(&self) -> Option<String> {
        match self.screen {
            Screen::Library => None,
            _ => self.path().map(folder::name),
        }
    }

    /// The grid, the picture and the editor take each other's place; the next
    /// picture does not.
    fn page(&self) -> String {
        let section = self.tabs().map_or(0, |t| t.selected);
        format!("{} {section}", self.screen as u8)
    }

    fn tabs(&self) -> Option<Tabs<Msg>> {
        (self.screen == Screen::Library).then(|| Tabs {
            labels: SECTIONS
                .iter()
                .enumerate()
                .map(|(i, s)| ((*s).to_owned(), Msg::Lib(LibMsg::Section(i))))
                .collect(),
            selected: self.lib.section,
        })
    }

    fn modal<'a>(&'a self, cx: &'a Cx<Msg>) -> Option<(iced::Element<'a, Msg>, Msg)> {
        self.sheet(cx.ui).map(|s| (s, Msg::Lib(LibMsg::CloseSheet)))
    }

    fn claims(&self, _press: &KeyPress) -> bool {
        self.lib.sheet.is_some()
    }

    fn buttons(&self) -> Vec<BarButton<Msg>> {
        if self.screen != Screen::View || self.path().is_none() {
            return Vec::new();
        }
        let b = |glyph, label, on, message| BarButton {
            glyph,
            label,
            on,
            message,
        };
        vec![
            b(
                glyph::OVERVIEW,
                "Library (Ctrl+L)",
                false,
                Msg::Lib(LibMsg::Show),
            ),
            b(INFO, "Information", self.info, Msg::Info),
            b(FULL, "Full screen", self.full, Msg::Full),
            b(MORE, "More", false, Msg::Menu),
        ]
    }

    fn bare(&self) -> bool {
        self.full
    }

    fn key(&self, press: &KeyPress) -> Option<Msg> {
        Some(Msg::Key(press.clone()))
    }

    fn adopt(&self, args: &[String]) -> Option<Msg> {
        // Unsaved changes are not thrown away: that file gets its own window.
        if self.screen == Screen::Edit {
            return None;
        }
        named(args).map(|_| Msg::Open(args.to_vec()))
    }

    fn debug(&self) -> Value {
        let p = self.pic.as_deref();
        let place = self.place();
        json!({
            "file": self.path().map(folder::name),
            "shown": self.shown.as_ref().map(|k| folder::name(&k.0)),
            "at": self.at,
            "count": self.list.len(),
            "error": self.error,
            "size": p.map(|p| [p.size.0, p.size.1]),
            "full": p.map(|p| [p.full.0, p.full.1]),
            "frames": p.map(|p| p.frames.len()),
            "zoom": (self.scale_now() * self.scale * 100.0).round() as i64,
            "fit": self.zoom.is_none(),
            "tile": self.tile.is_some(),
            "place": [place.x, place.y, place.w, place.h],
            "view": [self.view_size.width, self.view_size.height],
            "turn": self.turn,
            "info": self.info,
            "camera": p.and_then(|p| p.meta.camera.clone()),
            "taken": p.and_then(|p| p.meta.taken.clone()),
            "where": p.and_then(|p| p.meta.place.clone()),
            "full_screen": self.full,
            "slideshow": self.show,
            "undo": self.undo.is_some(),
            "ready_ms": READY.get(),
            "screen": format!("{:?}", self.screen),
            "edit": self.editing.as_ref().map(|e| json!({
                "size": [e.size.0, e.size.1],
                "crop": e.edit.crop,
                "turn": e.edit.turn,
                "straight": e.edit.straight,
                "light": e.edit.light,
                "busy": e.busy,
            })),
            "library": self.lib.items.len(),
            "grid": self.lib.shown.iter().map(|&i| folder::name(&self.lib.items[i].path)).take(20).collect::<Vec<_>>(),
            "grid_count": self.lib.shown.len(),
            "months": self.lib.rows.iter().filter_map(|r| match r { library::Row::Month(m) => Some(m.clone()), _ => None }).collect::<Vec<_>>(),
            "albums": self.lib.store.albums.iter().map(|a| format!("{}:{}", a.name, a.pictures.len())).collect::<Vec<_>>(),
            "favourite": self.is_favourite(),
            "sheet": self.lib.sheet.is_some(),
        })
    }
}

fn main() -> std::process::ExitCode {
    let _ = START.set(Instant::now());
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|a| a == "--thumbnail") {
        return thumbs::run_helper(&args[1..]);
    }
    if args
        .first()
        .is_some_and(|a| a == "--decode" || a == "--render")
    {
        return decode::run_helper(&args);
    }
    let mut info = Info::new("org.nexusos.Photos", "photos", "Photos");
    info.icon = Some(IconId::Photos);
    info.size = Size::new(1000.0, 700.0);
    info.min_size = Size::new(420.0, 360.0);
    // Read the picture while the window is made.
    let text: Vec<String> = std::env::args().skip(1).collect();
    if let Some(file) = named(&text) {
        let key = (file, 0);
        let fit = (
            info.size.width as u32,
            (info.size.height - nexus_app::BAR - BOTTOM) as u32,
        );
        let (tx, rx) = mpsc::channel();
        *EARLY.lock().unwrap_or_else(PoisonError::into_inner) = Some((key.clone(), rx));
        std::thread::spawn(move || {
            let _ = tx.send(loader::open(&key, fit));
        });
    }
    nexus_app::run::<Photos>(info)
}
