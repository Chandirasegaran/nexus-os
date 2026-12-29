//! The panels that open from the bars and shortcuts. One is open at a time,
//! on an overlay covering the free part of its screen; a click outside or
//! Escape closes it.
//!
//! A panel that panics is closed; the bars carry on.

pub mod calendar;
pub mod cast;
pub mod clipboard;
pub mod emoji;
pub mod find;
pub mod menus;
pub mod more;
pub mod project;
pub mod quick;
pub mod run;
pub mod snap;
pub mod spot;
pub mod start;
pub mod strip;
pub mod tiles;
pub mod tray;
pub mod widgets;

use crate::{app::Data, app::Message, effect::Effect, session::Verb};
use iced::{
    Alignment, Element, Length,
    keyboard::{Key, Modifiers, key::Named},
    widget::{container, mouse_area, opaque},
};
use nexus_motion::{Spec, motion};
use nexus_ui::{MenuItem, Ui};
use std::panic::{AssertUnwindSafe, catch_unwind};

#[derive(Debug, Clone)]
pub enum Kind {
    Start,
    /// The centred search.
    Search,
    /// Search from the task bar.
    Find,
    Quick,
    /// Win+K; with a file, the one to be played.
    Cast(Option<std::path::PathBuf>),
    /// Win+P.
    Project,
    /// Keep the new screen layout?
    Keep,
    Calendar,
    /// A context menu at this place in the overlay; `None` hugs the bottom.
    Menu {
        items: Vec<MenuItem<Effect>>,
        x: f32,
        y: Option<f32>,
    },
    Run,
    Power,
    Clipboard,
    Emoji,
    Snap,
    Widgets,
    Confirm(Verb, Vec<String>),
    /// The apps behind the tray's arrow.
    Tray,
    /// The programs behind the task bar's "More" arrow, at this place.
    MoreTasks { x: f32, ids: Vec<String> },
    /// A tray program's menu, at this place.
    TrayMenu(f32),
}

impl Kind {
    /// Whether asking for `other` while this is open closes it.
    pub fn same(&self, other: &Kind) -> bool {
        !matches!(self, Kind::Menu { .. } | Kind::Confirm(..))
            && std::mem::discriminant(self) == std::mem::discriminant(other)
    }

    pub fn spec(&self) -> Spec {
        match self {
            Kind::Search => motion::SEARCH,
            Kind::Find => motion::PANEL,
            _ => motion::MENU,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Kind::Start => "start",
            Kind::Search => "search",
            Kind::Find => "find",
            Kind::Quick => "quick",
            Kind::Cast(_) => "cast",
            Kind::Project => "project",
            Kind::Keep => "keep",
            Kind::Calendar => "calendar",
            Kind::Menu { .. } => "menu",
            Kind::Run => "run",
            Kind::Power => "power",
            Kind::Clipboard => "clipboard",
            Kind::Emoji => "emoji",
            Kind::Snap => "snap",
            Kind::Widgets => "widgets",
            Kind::Confirm(..) => "confirm",
            Kind::Tray => "tray",
            Kind::MoreTasks { .. } => "more-tasks",
            Kind::TrayMenu(_) => "tray-menu",
        }
    }
}

/// A key press as the panels see it.
#[derive(Debug, Clone)]
pub struct Press {
    pub key: Key,
    pub modifiers: Modifiers,
}

impl Press {
    pub fn is(&self, named: Named) -> bool {
        self.key == Key::Named(named)
    }
}

/// What a panel's own controls report.
#[derive(Debug, Clone)]
pub enum Input {
    Text(String),
    /// A category, month or page button.
    Tab(i32),
    Activate(usize),
    /// The "more" list of a row.
    More(usize),
    /// A day of the month shown.
    Day(chrono::NaiveDate),
    /// The button that does what Enter does.
    Go,
    /// Typed before the field had the keyboard.
    Early(String),
    /// Win+P again while Win is still held: on to the next way.
    Cycle,
    /// Win let go after that.
    Release,
    Cities(Result<Vec<nexus_config::City>, String>),
    Quick(quick::Do),
}

/// Where the panel sits in the overlay.
#[derive(Debug, Clone, Copy)]
pub struct Place {
    pub x: Alignment,
    pub y: Alignment,
    /// Distance from the edges named by `x` and `y`.
    pub margin: (f32, f32),
}

impl Place {
    pub const fn bottom(x: Alignment, margin: f32) -> Self {
        Self {
            x,
            y: Alignment::End,
            margin: (margin, 10.0),
        }
    }

    pub const fn top_right() -> Self {
        Self {
            x: Alignment::End,
            y: Alignment::Start,
            margin: (8.0, 8.0),
        }
    }

    pub const fn centre(y: f32) -> Self {
        Self {
            x: Alignment::Center,
            y: Alignment::Start,
            margin: (0.0, y),
        }
    }
}

/// The free area the overlay covers.
#[derive(Debug, Clone, Copy)]
pub struct Room {
    pub width: f32,
    pub height: f32,
}

pub trait Panel {
    fn view<'a>(&'a self, data: &'a Data, ui: Ui, room: Room) -> Element<'a, Message>;
    fn place(&self, data: &Data, room: Room) -> Place;
    fn key(&mut self, press: &Press, data: &Data) -> Vec<Effect>;
    fn input(&mut self, _input: Input, _data: &Data) -> Vec<Effect> {
        Vec::new()
    }
    /// What the panel shows has changed underneath it.
    fn refresh(&mut self, _data: &Data) {}
    /// The text field to give the keyboard to.
    fn field(&self) -> Option<&'static str> {
        None
    }
    /// Whether a part of it is still moving.
    fn animating(&self) -> bool {
        false
    }
    /// It is being closed: start moving away and say for how long, in ms.
    fn leave(&mut self) -> Option<u64> {
        None
    }
    /// Escape was pressed: go back one step, or `None` to close.
    fn back(&mut self, _data: &Data) -> Option<Vec<Effect>> {
        None
    }
}

pub fn build(kind: &Kind, data: &Data) -> Box<dyn Panel> {
    match kind {
        Kind::Start => Box::new(start::Start::new(data)),
        Kind::Search => Box::new(spot::Spot::new(data)),
        Kind::Find => Box::new(find::Find::new(data)),
        Kind::Quick => Box::new(quick::Quick::new(data)),
        Kind::Cast(file) => Box::new(cast::Cast::new(file.clone())),
        Kind::Project => Box::new(project::Project::new(data)),
        Kind::Keep => Box::new(project::Keep::default()),
        Kind::Calendar => Box::new(calendar::Calendar::new(data)),
        Kind::Menu { items, x, y } => Box::new(menus::Menu::new(items.clone(), *x, *y)),
        Kind::Run => Box::new(run::Run::default()),
        Kind::Power => Box::new(menus::Menu::power(data.update_waiting)),
        Kind::Clipboard => Box::new(clipboard::Clipboard::default()),
        Kind::Emoji => Box::new(emoji::Emoji::new(data)),
        Kind::Snap => Box::new(snap::Layouts::default()),
        Kind::Widgets => Box::new(widgets::Widgets::default()),
        Kind::Tray => Box::new(tray::More::default()),
        Kind::MoreTasks { x, ids } => Box::new(more::More::new(*x, ids.clone())),
        Kind::TrayMenu(x) => Box::new(tray::Menu::new(*x)),
        Kind::Confirm(verb, blockers) => Box::new(menus::Confirm::new(*verb, blockers.clone())),
    }
}

/// `NEXUS_SHELL_PANIC=<panel>` breaks that panel, for the tests.
fn sabotage(name: &str) {
    if std::env::var("NEXUS_SHELL_PANIC").is_ok_and(|v| v == name) {
        panic!("asked to break the {name} panel");
    }
}

/// Run a panel's code; `None` if it panicked.
pub fn guard<T>(run: impl FnOnce() -> T) -> Option<T> {
    catch_unwind(AssertUnwindSafe(run)).ok()
}

/// The overlay's content: the panel in its place, rising and fading in.
pub fn overlay<'a>(
    panel: &'a dyn Panel,
    name: &'static str,
    data: &'a Data,
    appear: &nexus_ui::motion::Appear,
    room: Room,
) -> Element<'a, Message> {
    let ui = data.ui.faded(appear.alpha());
    let built = guard(|| {
        sabotage(name);
        (panel.view(data, ui, room), panel.place(data, room))
    });
    let (content, place) = built.unwrap_or_else(|| {
        let note = ui
            .panel(ui.text("This panel stopped working. Press Escape."), 12.0)
            .padding(16);
        (note.into(), Place::centre(80.0))
    });
    let rise = appear.rise();
    let (mx, my) = place.margin;
    let mut pad = iced::Padding::default();
    match place.y {
        Alignment::Start => pad.top = my + rise,
        _ => pad.bottom = (my - rise).max(0.0),
    }
    match place.x {
        Alignment::Start => pad.left = mx,
        Alignment::End => pad.right = mx,
        Alignment::Center => pad.left = mx,
    }
    let placed = container(opaque(content))
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(place.x)
        .align_y(place.y)
        .padding(pad);
    mouse_area(placed)
        .on_press(Message::CloseFlyout)
        .on_right_press(Message::CloseFlyout)
        .into()
}
