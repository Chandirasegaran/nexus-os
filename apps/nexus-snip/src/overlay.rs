//! The frozen screen with the bar, and choosing what to take.

use crate::{
    draw::{Paintbox, Rgb, Text, rounded},
    icons,
    ops::{self, COLOURS, Op, Tool},
    places::Settings,
    take::{Area, Shot},
    wl::{Cursor, Event, Place, Result, Wl},
};
use image::RgbaImage;
use nexus_ipc::WindowInfo;
use serde::{Deserialize, Serialize};
use shell_core::theme::{Appearance, Theme};
use std::{
    io::Write,
    time::{Duration, Instant},
};
use tiny_skia::{PathBuilder, Pixmap, PixmapMut, PixmapPaint, Rect, Transform};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Shape {
    #[default]
    Rect,
    Window,
    Full,
    Free,
}

pub struct Start {
    pub record: bool,
    pub shape: Shape,
    /// The screen the pointer was on when asked.
    pub on: Option<String>,
}

pub struct Chosen {
    pub area: Area,
    /// The freehand outline, on the desktop.
    pub path: Option<Vec<(f64, f64)>>,
    pub window: Option<WindowInfo>,
    /// The whole of this screen.
    pub screen: Option<String>,
    pub delay: u32,
    pub record: bool,
    pub shape: Shape,
    /// Quick markup, on the desktop.
    pub marks: Vec<Op>,
    pub finish: Finish,
}

/// How a marked up picture was finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Finish {
    #[default]
    Usual,
    Copy,
    Save,
    Editor,
}

#[allow(clippy::large_enum_variant)] // one, moved once
pub enum Outcome {
    Take(Chosen),
    /// The colour under the pointer, to copy.
    Colour([u8; 3]),
}

/// Quick markup of a chosen area.
struct Marking {
    chosen: Chosen,
    tool: Tool,
    colour: usize,
    drawing: bool,
}

pub struct Look {
    pub panel: Rgb,
    pub ink: Rgb,
    pub line: Rgb,
    pub accent: Rgb,
    pub on_accent: Rgb,
    pub reduce_motion: bool,
}

impl Look {
    pub fn load() -> Self {
        let a = nexus_config::load().settings.appearance;
        let look = if a.dark {
            Appearance::Dark
        } else {
            Appearance::Light
        };
        let t = Theme::with_accent(look, shell_core::theme::Color::rgb(a.accent_rgb()));
        let rgb = |c: shell_core::theme::Color| [c.r, c.g, c.b];
        Self {
            panel: rgb(t.surface),
            ink: rgb(t.ink),
            line: rgb(t.line),
            accent: rgb(t.accent),
            on_accent: rgb(t.on_accent),
            reduce_motion: a.reduce_motion,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    Snip,
    Record,
    Line,
    Shape(Shape),
    Delay,
    Sound,
    Mic,
    Pointer,
    Markup,
    Colour,
    Close,
    /// Take the rectangle as it is now, or record it.
    Take,
    /// Quick markup.
    Tool(Tool),
    Undo,
    Copy,
    Save,
    Editor,
}

const BUTTON: f64 = 36.0;
const GAP: f64 = 2.0;
const PAD: f64 = 6.0;
const DELAYS: [u32; 4] = [0, 3, 5, 10];
const SLIDE: f32 = 0.15;
/// Two presses this close together are a double click.
const DOUBLE: Duration = Duration::from_millis(400);

fn near(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).hypot(a.1 - b.1) < 5.0
}

mod key {
    pub const ESC: u32 = 1;
    pub const TAB: u32 = 15;
    pub const R: u32 = 19;
    pub const ENTER: u32 = 28;
    pub const D: u32 = 32;
    pub const F: u32 = 33;
    pub const H: u32 = 35;
    pub const W: u32 = 17;
    pub const V: u32 = 47;
    pub const Q: u32 = 16;
    pub const E: u32 = 18;
    pub const P: u32 = 25;
    pub const A: u32 = 30;
    pub const S: u32 = 31;
    pub const Z: u32 = 44;
    pub const C: u32 = 46;
    pub const B: u32 = 48;
    pub const SPACE: u32 = 57;
    pub const KP_ENTER: u32 = 96;
    pub const UP: u32 = 103;
    pub const LEFT: u32 = 105;
    pub const RIGHT: u32 = 106;
    pub const DOWN: u32 = 108;
}

enum Drag {
    None,
    /// A new rectangle from here.
    New((f64, f64)),
    /// The held rectangle, from where it was taken hold of.
    Move((f64, f64), Area),
    /// Its sides that follow the pointer: left, top, right, bottom.
    /// It is resized from what it was, so that a side can pass its opposite.
    Resize([bool; 4], Area),
    Free,
    Bar((f64, f64)),
}

struct Screen {
    surface: usize,
    dim: Vec<u8>,
    dirty: bool,
}

struct Picker<'a> {
    shots: &'a [Shot],
    windows: &'a [WindowInfo],
    settings: &'a mut Settings,
    look: Look,
    screens: Vec<Screen>,
    shape: Shape,
    record: bool,
    delay: u32,
    /// The screen with the bar.
    active: usize,
    placed: bool,
    /// How far the bar was dragged from the top centre.
    bar_moved: (f64, f64),
    opened: Option<Instant>,
    pointer: Option<(f64, f64)>,
    on: usize,
    /// When and where the button last went down, for a double click.
    pressed: Option<(Instant, (f64, f64))>,
    sel: Option<Area>,
    free: Vec<(f64, f64)>,
    drag: Drag,
    hover: Option<Item>,
    focus: Option<usize>,
    window: usize,
    text: Option<Text>,
    marking: Option<Marking>,
    /// Picking a colour: the magnifier shows.
    picking: bool,
}

/// The bar beside a rectangle that can still be moved and sized.
fn held_items(record: bool) -> Vec<Item> {
    let mut all = vec![Item::Take, Item::Line];
    if !record {
        all.push(Item::Markup);
    }
    all.extend([Item::Delay, Item::Line, Item::Close]);
    all
}

fn items(record: bool, marking: bool) -> Vec<Item> {
    if marking {
        return vec![
            Item::Tool(Tool::Pen),
            Item::Tool(Tool::Highlighter),
            Item::Tool(Tool::Box),
            Item::Tool(Tool::Arrow),
            Item::Tool(Tool::Blur),
            Item::Undo,
            Item::Line,
            Item::Copy,
            Item::Save,
            Item::Editor,
            Item::Line,
            Item::Close,
        ];
    }
    let mut all = vec![
        Item::Snip,
        Item::Record,
        Item::Line,
        Item::Shape(Shape::Rect),
        Item::Shape(Shape::Window),
        Item::Shape(Shape::Full),
    ];
    if record {
        all.extend([
            Item::Line,
            Item::Sound,
            Item::Mic,
            Item::Pointer,
            Item::Delay,
        ]);
    } else {
        all.extend([
            Item::Shape(Shape::Free),
            Item::Delay,
            Item::Markup,
            Item::Colour,
        ]);
    }
    all.extend([Item::Line, Item::Close]);
    all
}

fn width_of(item: Item) -> f64 {
    match item {
        Item::Line => 9.0,
        Item::Take => 92.0,
        _ => BUTTON,
    }
}

fn icon(item: Item) -> &'static str {
    match item {
        Item::Snip => icons::SNIP,
        Item::Record => icons::RECORD,
        Item::Line | Item::Take => "",
        Item::Shape(Shape::Rect) => icons::RECT,
        Item::Shape(Shape::Window) => icons::WINDOW,
        Item::Shape(Shape::Full) => icons::FULL,
        Item::Shape(Shape::Free) => icons::FREE,
        Item::Delay => icons::DELAY,
        Item::Sound => icons::SPEAKER,
        Item::Mic => icons::MIC,
        Item::Pointer => icons::POINTER,
        Item::Markup => icons::MARKUP,
        Item::Colour => icons::COLOUR,
        Item::Close => icons::CLOSE,
        Item::Tool(Tool::Highlighter) => icons::HIGHLIGHT,
        Item::Tool(Tool::Box) => icons::BOX,
        Item::Tool(Tool::Arrow) => icons::ARROW,
        Item::Tool(Tool::Blur) => icons::BLUR,
        Item::Tool(_) => icons::PEN,
        Item::Undo => icons::UNDO,
        Item::Copy => icons::COPY,
        Item::Save => icons::SAVE,
        Item::Editor => icons::EDIT,
    }
}

impl Picker<'_> {
    fn tip(&self, item: Item) -> String {
        let on = |v: bool| if v { "on" } else { "off" };
        match item {
            Item::Snip => "Snip (V)".into(),
            Item::Record => "Record (V)".into(),
            Item::Line => String::new(),
            Item::Shape(Shape::Rect) => "Rectangle (R)".into(),
            Item::Shape(Shape::Window) => "Window (W)".into(),
            Item::Shape(Shape::Full) => "Full screen (F)".into(),
            Item::Shape(Shape::Free) => "Freehand (H)".into(),
            Item::Delay if self.delay == 0 => "Delay: none (D)".into(),
            Item::Delay => format!("Delay: {} s (D)", self.delay),
            Item::Sound => format!("System sound: {}", on(self.settings.system_sound)),
            Item::Mic => format!("Microphone: {}", on(self.settings.microphone)),
            Item::Pointer => format!("Pointer: {}", on(self.settings.pointer)),
            Item::Markup => format!("Quick markup: {} (Q)", on(self.settings.markup)),
            Item::Colour => "Colour picker (C)".into(),
            Item::Take => "Enter, or a double click. Arrows move, Shift+arrows size".into(),
            Item::Close => "Close (Esc)".into(),
            Item::Tool(Tool::Highlighter) => "Highlighter (H)".into(),
            Item::Tool(Tool::Box) => "Rectangle (R)".into(),
            Item::Tool(Tool::Arrow) => "Arrow (A)".into(),
            Item::Tool(Tool::Blur) => "Blur (B)".into(),
            Item::Tool(_) => "Pen (P)".into(),
            Item::Undo => "Undo (Z)".into(),
            Item::Copy => "Copy (C)".into(),
            Item::Save => "Save (S)".into(),
            Item::Editor => "Open in editor (E)".into(),
        }
    }

    fn chosen_item(&self, item: Item) -> bool {
        match item {
            Item::Snip => !self.record,
            Item::Record => self.record,
            Item::Shape(s) => s == self.shape,
            Item::Delay => self.delay > 0,
            Item::Sound => self.settings.system_sound,
            Item::Mic => self.settings.microphone,
            Item::Pointer => self.settings.pointer,
            Item::Markup => self.settings.markup,
            Item::Colour => self.picking,
            Item::Tool(t) => self.marking.as_ref().is_some_and(|m| m.tool == t),
            Item::Take => true,
            Item::Line | Item::Close | Item::Undo | Item::Copy | Item::Save | Item::Editor => false,
        }
    }

    /// A rectangle was drawn and waits: it can be moved, sized or taken.
    fn held(&self) -> bool {
        self.shape == Shape::Rect
            && self.sel.is_some()
            && self.marking.is_none()
            && !self.picking
            && !matches!(self.drag, Drag::New(_))
    }

    fn items(&self) -> Vec<Item> {
        if self.held() {
            return held_items(self.record);
        }
        items(self.record, self.marking.is_some())
    }

    /// The bar on the active screen, in desktop coordinates.
    fn bar(&self) -> Area {
        let all = self.items();
        let w = all.iter().map(|i| width_of(*i) + GAP).sum::<f64>() - GAP + 2.0 * PAD;
        let h = BUTTON + 2.0 * PAD;
        let screen = self.shots[self.active].area;
        let (mut x, mut y) = (screen.x + (screen.w - w) / 2.0, screen.y + 16.0);
        // Beside the area being marked up: under it, above it, or in it.
        let held = self.sel.filter(|_| self.held());
        if let Some(a) = self.marking.as_ref().map(|m| m.chosen.area).or(held) {
            x = a.x + (a.w - w) / 2.0;
            // Under the size, which stands at the corner.
            y = a.y + a.h + if held.is_some() { 32.0 } else { 10.0 };
            if y + h > screen.y + screen.h {
                y = a.y - h - 10.0;
            }
            if y < screen.y {
                y = a.y + a.h - h - 10.0;
            }
        }
        Area {
            x: x + self.bar_moved.0,
            y: y + self.bar_moved.1,
            w,
            h,
        }
        .inside(&screen)
    }

    fn item_at(&self, p: (f64, f64)) -> Option<(Item, usize)> {
        let bar = self.bar();
        if !bar.contains(p) {
            return None;
        }
        let mut x = bar.x + PAD;
        for (n, item) in self.items().into_iter().enumerate() {
            let w = width_of(item);
            if item != Item::Line && p.0 >= x && p.0 < x + w {
                return Some((item, n));
            }
            x += w + GAP;
        }
        None
    }

    fn dirty(&mut self) {
        for s in &mut self.screens {
            s.dirty = true;
        }
    }

    fn window_at(&self, p: (f64, f64)) -> Option<usize> {
        self.windows.iter().position(|w| area_of(w).contains(p))
    }

    /// What is lit on the frozen screen now.
    fn lit(&self) -> Option<Area> {
        if let Some(m) = &self.marking {
            return Some(m.chosen.area);
        }
        match self.shape {
            Shape::Rect => self.sel,
            Shape::Window => self.windows.get(self.window).map(area_of),
            Shape::Full => Some(self.shots[self.on].area),
            Shape::Free => None,
        }
    }

    fn choose(&self, area: Area) -> Chosen {
        Chosen {
            area,
            path: None,
            window: None,
            screen: None,
            delay: self.delay,
            record: self.record,
            shape: self.shape,
            marks: Vec::new(),
            finish: Finish::Usual,
        }
    }

    /// Something was chosen: take it, or mark it up first.
    fn done(&mut self, chosen: Chosen) -> Option<Outcome> {
        if !self.settings.markup || chosen.record || chosen.delay > 0 {
            return Some(Outcome::Take(chosen));
        }
        self.marking = Some(Marking {
            chosen,
            tool: Tool::Pen,
            colour: 0,
            drawing: false,
        });
        self.bar_moved = (0.0, 0.0);
        self.focus = None;
        self.hover = None;
        trace_bar(self);
        None
    }

    fn finish(&mut self, finish: Finish) -> Option<Outcome> {
        let mut m = self.marking.take()?;
        m.chosen.finish = finish;
        Some(Outcome::Take(m.chosen))
    }

    /// Enter, or a finished drag.
    fn take(&mut self) -> Option<Chosen> {
        match self.shape {
            Shape::Rect => match self.sel {
                Some(a) => Some(self.choose(a)),
                None => {
                    self.sel = Some(self.starting());
                    None
                }
            },
            Shape::Window => {
                let w = self.windows.get(self.window)?.clone();
                let mut c = self.choose(area_of(&w));
                c.window = Some(w);
                Some(c)
            }
            Shape::Full => {
                let shot = &self.shots[self.on];
                let mut c = self.choose(shot.area);
                c.screen = Some(shot.name.clone());
                Some(c)
            }
            Shape::Free => {
                let first = *self.free.first()?;
                let (mut lo, mut hi) = (first, first);
                for p in &self.free {
                    lo = (lo.0.min(p.0), lo.1.min(p.1));
                    hi = (hi.0.max(p.0), hi.1.max(p.1));
                }
                let area = Area::between(lo, hi);
                if area.w < 3.0 || area.h < 3.0 {
                    return None;
                }
                let mut c = self.choose(area);
                c.path = Some(self.free.clone());
                Some(c)
            }
        }
    }

    /// Where the keyboard's rectangle starts: the middle of the screen.
    fn starting(&self) -> Area {
        let s = self.shots[self.on].area;
        Area {
            x: (s.x + s.w / 4.0).round(),
            y: (s.y + s.h / 4.0).round(),
            w: (s.w / 2.0).round(),
            h: (s.h / 2.0).round(),
        }
    }

    fn desktop(&self) -> Area {
        let mut all = self.shots[0].area;
        for s in self.shots {
            let a = s.area;
            let x = all.x.min(a.x);
            let y = all.y.min(a.y);
            all = Area {
                x,
                y,
                w: (all.x + all.w).max(a.x + a.w) - x,
                h: (all.y + all.h).max(a.y + a.h) - y,
            };
        }
        all
    }

    fn arrow(&mut self, dx: f64, dy: f64, resize: bool) {
        self.focus = None;
        if self.picking {
            // One pixel at a time, ten with Shift.
            let step = if resize { 10.0 } else { 1.0 } / self.shots[self.on].scale();
            let s = self.shots[self.on].area;
            let p = self.pointer.unwrap_or((s.x + s.w / 2.0, s.y + s.h / 2.0));
            self.pointer = Some((p.0 + dx * step, p.1 + dy * step));
            return;
        }
        if let Some(m) = &mut self.marking {
            let step = 10.0;
            let desktop = self.shots[self.on].area;
            let mut a = m.chosen.area;
            if resize {
                a.w = (a.w + dx * step).max(8.0);
                a.h = (a.h + dy * step).max(8.0);
            } else {
                a.x += dx * step;
                a.y += dy * step;
            }
            m.chosen.area = a.inside(&desktop);
            return;
        }
        match self.shape {
            Shape::Rect => {
                let Some(mut a) = self.sel else {
                    self.sel = Some(self.starting());
                    return;
                };
                if resize {
                    a.w = (a.w + dx * 10.0).max(1.0);
                    a.h = (a.h + dy * 10.0).max(1.0);
                } else {
                    a.x += dx * 10.0;
                    a.y += dy * 10.0;
                }
                self.sel = Some(a.inside(&self.desktop()));
            }
            Shape::Window => {
                let n = self.windows.len().max(1);
                let step = if dx + dy > 0.0 { 1 } else { n - 1 };
                self.window = (self.window + step) % n;
            }
            Shape::Full => {
                let n = self.shots.len();
                let step = if dx + dy > 0.0 { 1 } else { n - 1 };
                self.on = (self.on + step) % n;
            }
            Shape::Free => {}
        }
    }

    fn set_shape(&mut self, shape: Shape) {
        if self.record && shape == Shape::Free {
            return;
        }
        self.shape = shape;
        self.sel = None;
        self.free.clear();
    }

    fn set_record(&mut self, record: bool) {
        self.record = record;
        if record && self.shape == Shape::Free {
            self.set_shape(Shape::Rect);
        }
        self.focus = None;
    }

    /// `Some(None)` leaves.
    fn press(&mut self, item: Item) -> Option<Option<Outcome>> {
        match item {
            Item::Snip => self.set_record(false),
            Item::Record => self.set_record(true),
            Item::Shape(s) => self.set_shape(s),
            Item::Delay => {
                let at = DELAYS.iter().position(|d| *d == self.delay).unwrap_or(0);
                self.delay = DELAYS[(at + 1) % DELAYS.len()];
            }
            Item::Sound => self.settings.system_sound ^= true,
            Item::Mic => self.settings.microphone ^= true,
            Item::Pointer => self.settings.pointer ^= true,
            Item::Take => return self.take().and_then(|c| self.done(c)).map(Some),
            Item::Markup if self.held() => {
                self.settings.markup = true;
                return self.take().and_then(|c| self.done(c)).map(Some);
            }
            Item::Markup => self.settings.markup ^= true,
            Item::Colour => self.picking ^= true,
            Item::Close => return Some(None),
            Item::Tool(t) => {
                if let Some(m) = &mut self.marking {
                    m.tool = t;
                }
            }
            Item::Undo => {
                if let Some(m) = &mut self.marking {
                    m.chosen.marks.pop();
                }
            }
            Item::Copy => return self.finish(Finish::Copy).map(Some),
            Item::Save => return self.finish(Finish::Save).map(Some),
            Item::Editor => return self.finish(Finish::Editor).map(Some),
            Item::Line => {}
        }
        None
    }

    /// The colour under `p`.
    fn colour_at(&self, p: (f64, f64)) -> Option<Outcome> {
        let shot = self.shots.iter().find(|s| s.area.contains(p))?;
        let (x, y) = (
            (p.0 - shot.area.x) * shot.scale(),
            (p.1 - shot.area.y) * shot.scale(),
        );
        Some(Outcome::Colour(shot.pixel(x as u32, y as u32)))
    }

    /// `Some(None)` leaves without taking.
    fn key(&mut self, code: u32, shift: bool) -> Option<Option<Outcome>> {
        match code {
            key::ESC if self.picking => self.picking = false,
            key::ESC => return Some(None),
            key::TAB => {
                let all = self.items();
                let mut at = self.focus.unwrap_or(if shift { 0 } else { all.len() - 1 });
                loop {
                    at = (at + if shift { all.len() - 1 } else { 1 }) % all.len();
                    if all[at] != Item::Line {
                        break;
                    }
                }
                self.focus = Some(at);
            }
            key::ENTER | key::KP_ENTER | key::SPACE => {
                if let Some(at) = self.focus {
                    let item = self.items().get(at).copied()?;
                    return self.press(item);
                }
                if self.picking {
                    return self.colour_at(self.pointer?).map(Some);
                }
                if self.marking.is_some() {
                    return self.finish(Finish::Usual).map(Some);
                }
                let chosen = self.take()?;
                return self.done(chosen).map(Some);
            }
            key::LEFT => self.arrow(-1.0, 0.0, shift),
            key::RIGHT => self.arrow(1.0, 0.0, shift),
            key::UP => self.arrow(0.0, -1.0, shift),
            key::DOWN => self.arrow(0.0, 1.0, shift),
            _ if self.marking.is_some() => {
                let item = match code {
                    key::P => Item::Tool(Tool::Pen),
                    key::H => Item::Tool(Tool::Highlighter),
                    key::R => Item::Tool(Tool::Box),
                    key::A => Item::Tool(Tool::Arrow),
                    key::B => Item::Tool(Tool::Blur),
                    key::Z => Item::Undo,
                    key::C => Item::Copy,
                    key::S => Item::Save,
                    key::E => Item::Editor,
                    _ => return None,
                };
                return self.press(item);
            }
            key::R => self.set_shape(Shape::Rect),
            key::W => self.set_shape(Shape::Window),
            key::F => self.set_shape(Shape::Full),
            key::H => self.set_shape(Shape::Free),
            key::D => return self.press(Item::Delay),
            key::Q if !self.record => return self.press(Item::Markup),
            key::C if !self.record => return self.press(Item::Colour),
            key::V => self.set_record(!self.record),
            _ => {}
        }
        None
    }

    fn down(&mut self) -> Option<Option<Outcome>> {
        let p = self.pointer?;
        let again = self
            .pressed
            .replace((Instant::now(), p))
            .is_some_and(|(at, q)| at.elapsed() < DOUBLE && near(p, q));
        if let Some((item, _)) = self.item_at(p) {
            return self.press(item);
        }
        if self.bar().contains(p) {
            self.drag = Drag::Bar(p);
            return None;
        }
        self.focus = None;
        if self.picking {
            return self.colour_at(p).map(Some);
        }
        if let Some(m) = &mut self.marking {
            let a = m.chosen.area;
            let sides = handles(&a, p);
            if sides.contains(&true) {
                self.drag = Drag::Resize(sides, a);
            } else if a.contains(p) {
                let at = (p.0 as f32, p.1 as f32);
                m.chosen
                    .marks
                    .push(Op::new(m.tool, at, COLOURS[m.colour], 3.0));
                m.drawing = true;
            }
            return None;
        }
        match self.shape {
            Shape::Rect => {
                if again && self.sel.is_some_and(|a| a.contains(p)) {
                    let chosen = self.take()?;
                    return self.done(chosen).map(Some);
                }
                self.drag = match self.sel {
                    Some(a) => {
                        let sides = handles(&a, p);
                        if sides.contains(&true) {
                            Drag::Resize(sides, a)
                        } else if a.contains(p) {
                            Drag::Move(p, a)
                        } else {
                            Drag::New(p)
                        }
                    }
                    None => Drag::New(p),
                };
                if matches!(self.drag, Drag::New(_)) {
                    self.sel = None;
                }
            }
            Shape::Free => {
                self.free = vec![p];
                self.drag = Drag::Free;
            }
            Shape::Window => {
                self.window = self.window_at(p)?;
                let chosen = self.take()?;
                return self.done(chosen).map(Some);
            }
            Shape::Full => {
                let chosen = self.take()?;
                return self.done(chosen).map(Some);
            }
        }
        None
    }

    fn moved(&mut self, p: (f64, f64)) {
        let before = self.pointer.replace(p);
        if let Some(m) = &mut self.marking
            && m.drawing
        {
            if let Some(op) = m.chosen.marks.last_mut() {
                op.drag((p.0 as f32, p.1 as f32));
            }
            self.dirty();
            return;
        }
        match self.drag {
            Drag::New(from) => self.sel = Some(Area::between(from, p)),
            Drag::Move(from, a) => {
                self.sel = Some(
                    Area {
                        x: a.x + p.0 - from.0,
                        y: a.y + p.1 - from.1,
                        ..a
                    }
                    .inside(&self.desktop()),
                );
            }
            Drag::Resize(sides, a) => {
                let l = if sides[0] { p.0 } else { a.x };
                let t = if sides[1] { p.1 } else { a.y };
                let r = if sides[2] { p.0 } else { a.x + a.w };
                let b = if sides[3] { p.1 } else { a.y + a.h };
                let new = Area::between((l, t), (r, b));
                match &mut self.marking {
                    Some(m) => m.chosen.area = new,
                    None => self.sel = Some(new),
                }
            }
            Drag::Free => self.free.push(p),
            Drag::Bar(from) => {
                let now = self.bar();
                let screen = self.shots[self.active].area;
                let home_x = screen.x + (screen.w - now.w) / 2.0;
                self.bar_moved = (
                    now.x + p.0 - from.0 - home_x,
                    now.y + p.1 - from.1 - screen.y - 16.0,
                );
                self.drag = Drag::Bar(p);
            }
            Drag::None => {
                let hover = self.item_at(p).map(|h| h.0);
                let window = self.window_at(p).filter(|_| self.shape == Shape::Window);
                let changed = hover != self.hover
                    || window.is_some_and(|w| w != self.window)
                    || before.is_none();
                self.hover = hover;
                self.window = window.unwrap_or(self.window);
                if !changed && !self.picking {
                    return;
                }
            }
        }
        self.dirty();
    }

    fn up(&mut self) -> Option<Outcome> {
        let drag = std::mem::replace(&mut self.drag, Drag::None);
        if let Some(m) = &mut self.marking {
            if m.drawing && m.chosen.marks.last().is_some_and(Op::empty) {
                m.chosen.marks.pop();
            }
            m.drawing = false;
            return None;
        }
        let chosen = match drag {
            Drag::New(_) if self.sel.is_some_and(|a| a.w < 3.0 || a.h < 3.0) => {
                self.sel = None;
                None
            }
            // With quick markup on it can be sized there.
            Drag::New(_) if self.settings.markup && !self.record && self.delay == 0 => self.take(),
            Drag::New(_) => {
                self.bar_moved = (0.0, 0.0);
                self.focus = None;
                trace_bar(self);
                None
            }
            // Made so flat that nothing is left: as it was before.
            Drag::Resize(_, a) if self.sel.is_some_and(|s| s.w < 3.0 || s.h < 3.0) => {
                self.sel = Some(a);
                trace_bar(self);
                None
            }
            Drag::Move(..) | Drag::Resize(..) => {
                trace_bar(self);
                None
            }
            Drag::Free => {
                let chosen = self.take();
                if chosen.is_none() {
                    self.free.clear();
                }
                chosen
            }
            _ => None,
        };
        chosen.and_then(|c| self.done(c))
    }

    /// What the pointer looks like where it is now.
    fn cursor(&self) -> Cursor {
        let Some(p) = self.pointer else {
            return Cursor::Crosshair;
        };
        let sides = match &self.drag {
            Drag::Resize(sides, _) => *sides,
            Drag::Move(..) => return Cursor::Move,
            Drag::None if self.bar().contains(p) => return Cursor::Default,
            Drag::None => {
                let held = self.sel.filter(|_| self.held());
                let marked = self.marking.as_ref().map(|m| m.chosen.area);
                match held.or(marked) {
                    Some(a) if handles(&a, p).contains(&true) => handles(&a, p),
                    Some(a) if held.is_some() && a.contains(p) => return Cursor::Move,
                    _ => return Cursor::Crosshair,
                }
            }
            _ => return Cursor::Crosshair,
        };
        match sides {
            [true, true, ..] | [_, _, true, true] => Cursor::NwseResize,
            [true, _, _, true] | [_, true, true, _] => Cursor::NeswResize,
            [_, true, ..] | [_, _, _, true] => Cursor::NsResize,
            _ => Cursor::EwResize,
        }
    }

    /// Draw screen `n` into its buffer. `bar` is false for the very first
    /// frame, so that it does not wait for the fonts.
    fn paint(&mut self, n: usize, data: &mut [u8], w: u32, h: u32) {
        data.copy_from_slice(&self.screens[n].dim);
        let shot = &self.shots[n];
        let k = shot.scale();
        let lit = self.lit().filter(|_| self.opened.is_some());
        let local = |p: (f64, f64)| {
            (
                ((p.0 - shot.area.x) * k) as f32,
                ((p.1 - shot.area.y) * k) as f32,
            )
        };
        if let Some((x, y, lw, lh)) = lit.and_then(|a| shot.pixels(&a)) {
            for row in y..y + lh {
                let at = (row * w + x) as usize * 4;
                let end = at + lw as usize * 4;
                data[at..end].copy_from_slice(&shot.bgrx[at..end]);
            }
        }
        if self.opened.is_none() {
            return;
        }
        if let Some(m) = &self.marking
            && !m.chosen.marks.is_empty()
            && let Some((x, y, lw, lh)) = shot.pixels(&m.chosen.area)
        {
            // The marks on this screen's own pixels.
            let mut part = RgbaImage::from_fn(lw, lh, |px, py| {
                let [r, g, b] = shot.pixel(x + px, y + py);
                image::Rgba([r, g, b, 255])
            });
            let origin = (
                (shot.area.x + f64::from(x) / k) as f32,
                (shot.area.y + f64::from(y) / k) as f32,
            );
            let marks: Vec<Op> = m
                .chosen
                .marks
                .iter()
                .map(|o| o.mapped(origin, k as f32))
                .collect();
            let text = self.text.get_or_insert_with(Text::new);
            ops::apply(&mut part, &marks, text, k as f32);
            for (py, row) in part.chunks_exact(lw as usize * 4).enumerate() {
                let at = ((y as usize + py) * w as usize + x as usize) * 4;
                let to = data[at..at + row.len()].as_chunks_mut::<4>().0;
                for (to, p) in to.iter_mut().zip(row.as_chunks::<4>().0) {
                    *to = [p[2], p[1], p[0], 255];
                }
            }
        }
        let ink = Paintbox { swap: true };
        let k32 = k as f32;
        let size_label = lit.map(|a| {
            let (pw, ph) = crate::take::size(self.shots, &a);
            (a, format!("{pw} × {ph}"))
        });
        let text = self.text.get_or_insert_with(Text::new);
        let Some(mut map) = PixmapMut::from_bytes(data, w, h) else {
            return;
        };
        if let Some(a) = lit {
            let (x, y) = local((a.x, a.y));
            if let Some(r) = Rect::from_xywh(x, y, (a.w * k) as f32, (a.h * k) as f32) {
                ink.outline(&mut map, r, 0.0, 2.0 * k32, self.look.accent);
                if self.shape == Shape::Rect || self.marking.is_some() {
                    for hx in [r.left(), r.x() + r.width() / 2.0, r.right()] {
                        for hy in [r.top(), r.y() + r.height() / 2.0, r.bottom()] {
                            let middle =
                                hx == r.x() + r.width() / 2.0 && hy == r.y() + r.height() / 2.0;
                            let q = 4.0 * k32;
                            if !middle
                                && let Some(dot) = Rect::from_xywh(hx - q, hy - q, 2.0 * q, 2.0 * q)
                            {
                                ink.fill(&mut map, dot, q, self.look.accent, 255);
                            }
                        }
                    }
                }
            }
        }
        if self.shape == Shape::Free && self.free.len() > 1 {
            let mut path = PathBuilder::new();
            for (i, p) in self.free.iter().enumerate() {
                let (x, y) = local(*p);
                if i == 0 {
                    path.move_to(x, y);
                } else {
                    path.line_to(x, y);
                }
            }
            if let Some(path) = path.finish() {
                ink.stroke(&mut map, &path, 2.0 * k32, self.look.accent, 255);
            }
        }
        // The size, under the selection's corner, on the screen that has it.
        if let Some((a, label)) = size_label.filter(|_| self.marking.is_none()) {
            let corner = (a.x + a.w - 1.0, a.y + a.h - 1.0);
            if shot.area.contains(corner) || self.shape == Shape::Full && n == self.on {
                let size = 13.0 * k32;
                let (tw, th) = text.measure(&label, size);
                let (cx, cy) = local((a.x + a.w, a.y + a.h));
                let x = (cx - tw - 16.0 * k32).max(4.0);
                let mut y = cy + 6.0 * k32;
                if y + th + 8.0 * k32 > h as f32 {
                    y = cy - th - 14.0 * k32;
                }
                if let Some(r) = Rect::from_xywh(x, y, tw + 12.0 * k32, th + 4.0 * k32) {
                    ink.fill(&mut map, r, 6.0 * k32, self.look.panel, 255);
                    let c = ink.order(self.look.ink);
                    text.draw(&mut map, &label, size, x + 6.0 * k32, y + 2.0 * k32, c);
                }
            }
        }
        if self.picking {
            self.paint_magnifier(n, &mut map);
        }
        if n == self.active {
            self.paint_bar(&mut map, k);
        }
    }

    /// The pixels around the pointer, large, with the colour's number.
    fn paint_magnifier(&mut self, n: usize, map: &mut PixmapMut) {
        const HALF: i32 = 5;
        let shot = &self.shots[n];
        let Some(p) = self.pointer.filter(|p| shot.area.contains(*p)) else {
            return;
        };
        let k = shot.scale() as f32;
        let (px, py) = (
            ((p.0 - shot.area.x) * shot.scale()) as i32,
            ((p.1 - shot.area.y) * shot.scale()) as i32,
        );
        let cell = (11.0 * k).round();
        let side = cell * (2 * HALF + 1) as f32;
        let tall = side + 28.0 * k;
        let mut x = px as f32 + 24.0 * k;
        let mut y = py as f32 + 24.0 * k;
        if x + side > shot.width as f32 {
            x = px as f32 - 24.0 * k - side;
        }
        if y + tall > shot.height as f32 {
            y = py as f32 - 24.0 * k - tall;
        }
        let ink = Paintbox { swap: true };
        if let Some(r) = Rect::from_xywh(x - 3.0, y - 3.0, side + 6.0, tall + 6.0) {
            ink.fill(map, r, 10.0 * k, self.look.panel, 255);
        }
        for dy in -HALF..=HALF {
            for dx in -HALF..=HALF {
                let c = shot.pixel((px + dx).max(0) as u32, (py + dy).max(0) as u32);
                let at = Rect::from_xywh(
                    x + (dx + HALF) as f32 * cell,
                    y + (dy + HALF) as f32 * cell,
                    cell,
                    cell,
                );
                if let Some(r) = at {
                    ink.fill(map, r, 0.0, c, 255);
                }
            }
        }
        if let Some(r) = Rect::from_xywh(x + HALF as f32 * cell, y + HALF as f32 * cell, cell, cell)
        {
            ink.outline(map, r, 0.0, 2.0 * k, self.look.accent);
        }
        let words = hex(shot.pixel(px as u32, py as u32));
        let text = self.text.get_or_insert_with(Text::new);
        let (tw, _) = text.measure(&words, 14.0 * k);
        let c = ink.order(self.look.ink);
        text.draw(
            map,
            &words,
            14.0 * k,
            x + (side - tw) / 2.0,
            y + side + 4.0 * k,
            c,
        );
    }

    fn paint_bar(&mut self, map: &mut PixmapMut, k: f64) {
        let bar = self.bar();
        let origin = self.shots[self.active].area;
        let k32 = k as f32;
        let t = if self.look.reduce_motion {
            1.0
        } else {
            self.opened
                .map_or(0.0, |o| (o.elapsed().as_secs_f32() / SLIDE).min(1.0))
        };
        let eased = 1.0 - (1.0 - t) * (1.0 - t);
        let margin = 4.0;
        let tip_h = 32.0;
        let Some(mut own) = Pixmap::new(
            ((bar.w + 2.0 * margin) * k).ceil() as u32,
            ((bar.h + tip_h + 2.0 * margin) * k).ceil() as u32,
        ) else {
            return;
        };
        let ink = Paintbox { swap: true };
        let look = &self.look;
        let m = margin as f32 * k32;
        let Some(back) = Rect::from_xywh(m, m, bar.w as f32 * k32, bar.h as f32 * k32) else {
            return;
        };
        {
            let mut p = own.as_mut();
            ink.fill(&mut p, back, 14.0 * k32, look.panel, 255);
            ink.outline(&mut p, back, 14.0 * k32, k32, look.line);
        }
        let mut x = PAD;
        for (n, item) in self.items().into_iter().enumerate() {
            let w = width_of(item);
            let (ix, iy) = (m + x as f32 * k32, m + PAD as f32 * k32);
            x += w + GAP;
            let mut p = own.as_mut();
            if item == Item::Line {
                if let Some(r) = Rect::from_xywh(
                    ix + 4.0 * k32,
                    iy + 6.0 * k32,
                    k32,
                    (BUTTON - 12.0) as f32 * k32,
                ) {
                    ink.fill(&mut p, r, 0.0, look.line, 255);
                }
                continue;
            }
            let side = BUTTON as f32 * k32;
            let Some(r) = Rect::from_xywh(ix, iy, w as f32 * k32, side) else {
                continue;
            };
            let chosen = self.chosen_item(item);
            if chosen {
                ink.fill(&mut p, r, 9.0 * k32, look.accent, 255);
            } else if self.hover == Some(item) {
                ink.fill(&mut p, r, 9.0 * k32, look.ink, 24);
            }
            if self.focus == Some(n)
                && let Some(ring) = rounded(r, 9.0 * k32)
            {
                ink.stroke(&mut p, &ring, 2.0 * k32, look.ink, 255);
            }
            let colour = if chosen { look.on_accent } else { look.ink };
            if item == Item::Take {
                let words = if self.record { "Record" } else { "Take" };
                let size = 14.0 * k32;
                let text = self.text.get_or_insert_with(Text::new);
                let (tw, th) = text.measure(words, size);
                let c = ink.order(colour);
                let (tx, ty) = (r.x() + (r.width() - tw) / 2.0, r.y() + (side - th) / 2.0);
                text.draw(&mut p, words, size, tx, ty, c);
                continue;
            }
            if let Some(path) = icons::path(icon(item), ix + 8.0 * k32, iy + 8.0 * k32, 20.0 * k32)
            {
                ink.stroke(&mut p, &path, 1.7 * k32, colour, 255);
            }
        }
        let named = self
            .focus
            .and_then(|n| self.items().get(n).copied())
            .or(self.hover);
        if let Some(item) = named {
            let tip = self.tip(item);
            let size = 12.0 * k32;
            let text = self.text.get_or_insert_with(Text::new);
            let (tw, th) = text.measure(&tip, size);
            let w = tw + 16.0 * k32;
            let x = (own.width() as f32 - w) / 2.0;
            let y = m + (bar.h as f32 + 4.0) * k32;
            if let Some(r) = Rect::from_xywh(x.max(0.0), y, w, th + 6.0 * k32) {
                let mut p = own.as_mut();
                ink.fill(&mut p, r, 7.0 * k32, look.ink, 255);
                let c = ink.order(look.panel);
                text.draw(&mut p, &tip, size, r.x() + 8.0 * k32, y + 3.0 * k32, c);
            }
        }
        let paint = PixmapPaint {
            opacity: eased,
            ..PixmapPaint::default()
        };
        map.draw_pixmap(
            ((bar.x - origin.x - margin) * k).round() as i32,
            ((bar.y - origin.y - margin - f64::from(1.0 - eased) * 12.0) * k).round() as i32,
            own.as_ref(),
            &paint,
            Transform::identity(),
            None,
        );
    }

    fn animating(&self) -> bool {
        !self.look.reduce_motion
            && self
                .opened
                .is_some_and(|o| o.elapsed().as_secs_f32() < SLIDE)
    }
}

fn area_of(w: &WindowInfo) -> Area {
    Area {
        x: w.rect.x.into(),
        y: w.rect.y.into(),
        w: w.rect.w.into(),
        h: w.rect.h.into(),
    }
}

fn dimmed(bgrx: &[u8]) -> Vec<u8> {
    let mut out = vec![0; bgrx.len()];
    // A part each for a few threads: the first frame waits for this.
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
    let part = (bgrx.len() / 4).div_ceil(threads).max(1) * 4;
    std::thread::scope(|scope| {
        for (to, from) in out.chunks_mut(part).zip(bgrx.chunks(part)) {
            scope.spawn(move || {
                let pixels = to.as_chunks_mut::<4>().0.iter_mut();
                for (to, p) in pixels.zip(from.as_chunks::<4>().0) {
                    let dim = |v: u8| ((u16::from(v) * 158) >> 8) as u8;
                    *to = [dim(p[0]), dim(p[1]), dim(p[2]), 255];
                }
            });
        }
    });
    out
}

/// What the tests wait for: a line in the file named by `NEXUS_SNIP_TRACE`.
/// Words only; nothing can be asked or done through it.
pub fn trace(words: &str) {
    if let Some(path) = std::env::var_os("NEXUS_SNIP_TRACE")
        && let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
    {
        let _ = writeln!(f, "{words}");
    }
}

fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn handles(a: &Area, p: (f64, f64)) -> [bool; 4] {
    let near = |v: f64, e: f64| (v - e).abs() <= 8.0;
    let in_x = p.0 > a.x - 8.0 && p.0 < a.x + a.w + 8.0;
    let in_y = p.1 > a.y - 8.0 && p.1 < a.y + a.h + 8.0;
    [
        in_y && near(p.0, a.x),
        in_x && near(p.1, a.y),
        in_y && near(p.0, a.x + a.w),
        in_x && near(p.1, a.y + a.h),
    ]
}

/// Where the bar's buttons are, for the tests.
fn trace_bar(p: &Picker<'_>) {
    let bar = p.bar();
    let spots: Vec<String> = p
        .items()
        .iter()
        .scan(bar.x + PAD, |x, item| {
            let at = *x + width_of(*item) / 2.0;
            *x += width_of(*item) + GAP;
            let y = (bar.y + bar.h / 2.0) as i32;
            Some((*item != Item::Line).then(|| format!("{item:?}={},{y}", at as i32)))
        })
        .flatten()
        .collect();
    let what = if p.marking.is_some() {
        "marking"
    } else if p.held() {
        "held"
    } else {
        "ready"
    };
    trace(&format!("{what} {}", spots.join(" ")));
}

/// Show the frozen screens until something is chosen, or nothing.
pub fn run(
    wl: &mut Wl,
    shots: &[Shot],
    windows: &[WindowInfo],
    settings: &mut Settings,
    start: &Start,
    since: Instant,
) -> Result<Option<Outcome>> {
    trace(&format!("captured {} ms", since.elapsed().as_millis()));
    let screens: Vec<Screen> = shots
        .iter()
        .map(|s| Screen {
            surface: wl.surface(&s.name, &Place::Cover, (s.width, s.height)),
            dim: dimmed(&s.bgrx),
            dirty: false,
        })
        .collect();
    let named = start
        .on
        .as_ref()
        .and_then(|n| shots.iter().position(|s| &s.name == n));
    let mut p = Picker {
        shots,
        windows,
        settings,
        look: Look::load(),
        screens,
        shape: start.shape,
        record: start.record,
        delay: 0,
        active: named.unwrap_or(0),
        placed: named.is_some(),
        bar_moved: (0.0, 0.0),
        opened: None,
        pointer: None,
        on: named.unwrap_or(0),
        pressed: None,
        sel: None,
        free: Vec::new(),
        drag: Drag::None,
        hover: None,
        focus: None,
        window: 0,
        text: None,
        marking: None,
        picking: false,
    };
    if p.record && p.shape == Shape::Free {
        p.shape = Shape::Rect;
    }
    let mut surface = 0;
    let mut first = true;
    let mut shape = None;
    let chosen = loop {
        if p.pointer.is_some() && shape != Some(p.cursor()) {
            shape = Some(p.cursor());
            wl.cursor(p.cursor());
        }
        for n in 0..p.screens.len() {
            let s = &p.screens[n];
            let at = s.surface;
            if s.dirty && wl.get(at).is_some_and(|s| !s.frame_pending) {
                p.screens[n].dirty = !wl.present(at, |d, w, h| p.paint(n, d, w, h));
            }
        }
        let Some(event) = wl.next(None)? else {
            continue;
        };
        match event {
            Event::Configured(i) => {
                if first {
                    trace(&format!("configured {} ms", since.elapsed().as_millis()));
                }
                if let Some(s) = p.screens.iter_mut().find(|s| s.surface == i) {
                    s.dirty = true;
                }
            }
            Event::Frame => {
                if first {
                    first = false;
                    trace(&format!("dimmed {} ms", since.elapsed().as_millis()));
                    // Now the bar, the words and the lit part.
                    p.opened = Some(Instant::now());
                    p.dirty();
                } else if p.animating() {
                    p.screens[p.active].dirty = true;
                } else if p
                    .opened
                    .is_some_and(|o| o.elapsed() < Duration::from_millis(400))
                {
                    // The end of the slide, drawn once.
                    p.screens[p.active].dirty = true;
                    p.opened = Instant::now().checked_sub(Duration::from_secs(1));
                    trace_bar(&p);
                }
            }
            Event::Enter(i, x, y) => {
                surface = i;
                shape = None;
                if let Some(n) = p.screens.iter().position(|s| s.surface == i) {
                    p.on = n;
                    if !p.placed {
                        p.active = n;
                        p.placed = true;
                    }
                    let o = p.shots[n].area;
                    p.moved((o.x + x, o.y + y));
                    p.dirty();
                }
            }
            Event::Motion(x, y) => {
                if let Some(n) = p.screens.iter().position(|s| s.surface == surface) {
                    let o = p.shots[n].area;
                    let at = (o.x + x, o.y + y);
                    if matches!(p.drag, Drag::None)
                        && let Some(on) = p.shots.iter().position(|s| s.area.contains(at))
                        && on != p.on
                    {
                        p.on = on;
                        p.dirty();
                    }
                    p.moved(at);
                }
            }
            Event::Button(true) => {
                if let Some(done) = p.down() {
                    break done;
                }
                p.dirty();
            }
            Event::Button(false) => {
                if let Some(done) = p.up() {
                    break Some(done);
                }
                p.dirty();
            }
            Event::Key { code, shift, .. } => {
                if let Some(done) = p.key(code, shift) {
                    break done;
                }
                p.dirty();
            }
            Event::Closed => break None,
        }
    };
    wl.close_all();
    Ok(chosen)
}

/// Count down in the middle of a screen. False when Escape was pressed, which
/// is only heard with `keyboard`.
pub fn countdown(wl: &mut Wl, screen: &str, seconds: u32, keyboard: bool) -> Result<bool> {
    const SIDE: u32 = 120;
    let look = Look::load();
    let mut text = Text::new();
    let surface = wl.surface(
        screen,
        &Place::Middle {
            side: SIDE,
            keyboard,
        },
        (SIDE, SIDE),
    );
    let start = Instant::now();
    let mut shown = 0;
    let done = loop {
        let left = Duration::from_secs(seconds.into()).saturating_sub(start.elapsed());
        if left.is_zero() {
            break true;
        }
        let number = left.as_secs() as u32 + 1;
        if number != shown && wl.get(surface).is_some_and(|s| s.size.0 > 0) {
            let drawn = wl.present(surface, |data, w, h| {
                data.fill(0);
                let Some(mut map) = PixmapMut::from_bytes(data, w, h) else {
                    return;
                };
                let ink = Paintbox { swap: true };
                if let Some(r) = Rect::from_xywh(0.0, 0.0, w as f32, h as f32) {
                    ink.fill(&mut map, r, 0.0, look.panel, 255);
                    ink.outline(&mut map, r, 0.0, 4.0, look.accent);
                }
                let words = number.to_string();
                let (tw, th) = text.measure(&words, 64.0);
                let c = ink.order(look.ink);
                text.draw(
                    &mut map,
                    &words,
                    64.0,
                    (w as f32 - tw) / 2.0,
                    (h as f32 - th) / 2.0,
                    c,
                );
            });
            if drawn {
                shown = number;
                trace(&format!("count {number}"));
            }
        }
        // Until the next number.
        let next = Duration::from_nanos(u64::from(left.subsec_nanos()).max(1_000_000));
        match wl.next(Some(next))? {
            Some(Event::Key { code: key::ESC, .. }) | Some(Event::Closed) => break false,
            _ => {}
        }
    };
    wl.close_all();
    Ok(done)
}
