//! What every NexusOS app window needs: the one-line title bar, resize edges,
//! live theme, menus, dialogs, toasts, the saved window size, one process for
//! all windows and a socket for tests.
//!
//! One value of your [`App`] type is one window. Give [`run`] an [`Info`]:
//!
//! ```no_run
//! use nexus_app::{App, Cx, Info};
//! use iced::{Element, Task, widget::button};
//!
//! struct Hello(u32);
//! impl App for Hello {
//!     type Message = ();
//!     fn new(_args: &[String], _: &mut Cx<()>) -> Self { Hello(0) }
//!     fn update(&mut self, (): (), cx: &mut Cx<()>) -> Task<()> {
//!         self.0 += 1;
//!         cx.toast("Hello");
//!         Task::none()
//!     }
//!     fn view<'a>(&'a self, cx: &'a Cx<()>) -> Element<'a, ()> {
//!         cx.ui.button(format!("{}", self.0), nexus_app::Kind::Solid, Some(()), false).into()
//!     }
//! }
//!
//! fn main() -> std::process::ExitCode {
//!     nexus_app::run::<Hello>(Info::new("org.nexusos.Hello", "hello", "Hello"))
//! }
//! ```
#![forbid(unsafe_code)]

mod chrome;
pub use chrome::BAR;
mod debug;
mod ipc;
mod moves;
mod probe;
mod run;
mod size;
mod widgets;

use iced::{Element, Size, Task, keyboard};
pub use nexus_ui::{Kind, Ui};
pub use probe::draws;
pub use run::{open, quit, run};
use shell_core::icons::IconId;
pub use widgets::{search, sidebar};

/// What the program is. `app_id` matches the name of its `.desktop` file.
#[derive(Debug, Clone, Copy)]
pub struct Info {
    pub app_id: &'static str,
    /// The program's name, for files and the socket: `calculator`.
    pub slug: &'static str,
    pub name: &'static str,
    pub icon: Option<IconId>,
    /// Size of a first window; later ones open as the last was closed.
    pub size: Size,
    pub min_size: Size,
}

impl Info {
    pub fn new(app_id: &'static str, slug: &'static str, name: &'static str) -> Self {
        Self {
            app_id,
            slug,
            name,
            icon: None,
            size: Size::new(640.0, 600.0),
            min_size: Size::new(320.0, 400.0),
        }
    }
}

/// A button on the title line, before minimize.
pub struct BarButton<M> {
    /// An SVG path in a 24 by 24 box, as in `nexus_ui::glyph`.
    pub glyph: &'static str,
    pub label: &'static str,
    pub on: bool,
    pub message: M,
}

/// The tabs on the title line; they fold into one menu button when narrow.
pub struct Tabs<M> {
    pub labels: Vec<(String, M)>,
    pub selected: usize,
}

/// A row of a menu.
#[derive(Debug, Clone)]
pub struct Item<M> {
    pub label: String,
    /// Shown at the right: a shortcut or a short note.
    pub detail: String,
    pub checked: bool,
    pub message: M,
}

impl<M> Item<M> {
    pub fn new(label: impl Into<String>, message: M) -> Self {
        Self {
            label: label.into(),
            detail: String::new(),
            checked: false,
            message,
        }
    }

    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }
}

/// A question; the last action is the default. Escape closes it.
pub struct Dialog<M> {
    pub title: String,
    pub body: String,
    pub actions: Vec<(&'static str, Option<M>)>,
}

/// A key the framework did not use itself.
#[derive(Debug, Clone)]
pub struct KeyPress {
    pub key: keyboard::Key,
    /// With Shift and the like applied.
    pub modified: keyboard::Key,
    pub text: Option<String>,
    pub modifiers: keyboard::Modifiers,
    /// A text field has already used it.
    pub captured: bool,
}

/// The window, as the app sees and steers it.
pub struct Cx<M> {
    /// The window this is, for tasks that need it.
    pub window: iced::window::Id,
    pub ui: Ui,
    pub size: Size,
    pub focused: bool,
    pub reduce_motion: bool,
    pub(crate) asks: Vec<Ask<M>>,
    /// How far the page on screen has arrived, and whether the app says which
    /// part of it does.
    pub(crate) page: std::cell::Cell<f32>,
    pub(crate) placed: std::cell::Cell<bool>,
}

pub(crate) enum Ask<M> {
    Toast(String),
    Menu { items: Vec<Item<M>>, search: bool },
    Dialog(Dialog<M>),
    Close,
    NewWindow(Vec<String>),
}

impl<M> Cx<M> {
    /// The part of the view that is new when [`App::page`] changes. Without
    /// this all of it moves in.
    pub fn arrive<'a, T: 'a>(&self, content: impl Into<Element<'a, T>>) -> Element<'a, T> {
        self.placed.set(true);
        arriving(&self.ui, content, self.page.get())
    }

    /// Words at the bottom of the window for a moment.
    pub fn toast(&mut self, text: impl Into<String>) {
        self.asks.push(Ask::Toast(text.into()));
    }

    /// A menu at the pointer.
    pub fn menu(&mut self, items: Vec<Item<M>>) {
        self.asks.push(Ask::Menu {
            items,
            search: false,
        });
    }

    /// A long menu with a search field above it.
    pub fn picker(&mut self, items: Vec<Item<M>>) {
        self.asks.push(Ask::Menu {
            items,
            search: true,
        });
    }

    pub fn dialog(&mut self, dialog: Dialog<M>) {
        self.asks.push(Ask::Dialog(dialog));
    }

    pub fn close(&mut self) {
        self.asks.push(Ask::Close);
    }

    pub fn new_window(&mut self, args: Vec<String>) {
        self.asks.push(Ask::NewWindow(args));
    }
}

/// One window of a program.
pub trait App: Sized + 'static {
    type Message: Clone + std::fmt::Debug + Send + 'static;

    /// `args` are the command line of whoever asked for the window.
    fn new(args: &[String], cx: &mut Cx<Self::Message>) -> Self;
    fn update(&mut self, message: Self::Message, cx: &mut Cx<Self::Message>)
    -> Task<Self::Message>;
    /// Everything below the title line.
    fn view<'a>(&'a self, cx: &'a Cx<Self::Message>) -> Element<'a, Self::Message>;

    /// The window's name in the task bar, and on the title line without tabs.
    fn title(&self) -> Option<String> {
        None
    }
    fn tabs(&self) -> Option<Tabs<Self::Message>> {
        None
    }
    fn buttons(&self) -> Vec<BarButton<Self::Message>> {
        Vec::new()
    }
    /// Keys nothing else took. Ctrl+N, Ctrl+W, Ctrl+Q and Escape in an open
    /// menu or dialog are the framework's.
    fn key(&self, _press: &KeyPress) -> Option<Self::Message> {
        None
    }
    /// What is on screen, in a word or two. When it changes, the content
    /// moves in. The tabs on the title line are enough for most.
    fn page(&self) -> String {
        self.tabs()
            .map(|t| t.selected.to_string())
            .unwrap_or_default()
    }
    /// The window has another size now; the view is drawn again after this.
    fn resized(&mut self, _size: iced::Size) {}
    /// A file was dropped onto this window.
    fn file_dropped(&self, _path: std::path::PathBuf) -> Option<Self::Message> {
        None
    }
    /// Once the window exists, for work that begins with it.
    fn opened(&mut self, _cx: &mut Cx<Self::Message>) -> Task<Self::Message> {
        Task::none()
    }
    /// The settings file was written; `cx.ui` already shows the new look.
    fn settings_changed(&mut self, _cx: &mut Cx<Self::Message>) -> Task<Self::Message> {
        Task::none()
    }
    /// The program was started again with `args`. An app with one window
    /// takes them and returns `Some`; otherwise a new window opens.
    fn reuse(
        &mut self,
        _args: &[String],
        _cx: &mut Cx<Self::Message>,
    ) -> Option<Task<Self::Message>> {
        None
    }
    /// The app's own content for the title line, in place of title and tabs.
    /// The window buttons and room to drag by stay.
    fn title_content<'a>(
        &'a self,
        _cx: &'a Cx<Self::Message>,
    ) -> Option<Element<'a, Self::Message>> {
        None
    }
    /// A sheet of the app's own over the window, and what Escape or a click
    /// beside it sends. While it is up, keys go to [`App::key`].
    fn modal<'a>(
        &'a self,
        _cx: &'a Cx<Self::Message>,
    ) -> Option<(Element<'a, Self::Message>, Self::Message)> {
        None
    }
    /// No title line, for a full screen view.
    fn bare(&self) -> bool {
        false
    }
    /// Shortcuts of the framework that the app handles itself this time.
    fn claims(&self, _press: &KeyPress) -> bool {
        false
    }
    /// A later start of the program, with its command line: `Some` hands it to
    /// this window (which comes forward) in place of a new window.
    fn adopt(&self, _args: &[String]) -> Option<Self::Message> {
        None
    }
    /// Asked before the window closes: `Some` is sent to the app instead.
    fn may_close(&self) -> Option<Self::Message> {
        None
    }
    /// The mouse's back button.
    fn back(&self) -> Option<Self::Message> {
        None
    }
    /// While true, [`App::frame`] is called for each frame drawn. An app that
    /// is at rest says no, and then nothing is drawn at all.
    fn animating(&self) -> bool {
        false
    }
    /// A frame's time, while [`App::animating`].
    fn frame(&self, _now: std::time::Instant) -> Option<Self::Message> {
        None
    }
    /// The size a window made with these arguments opens at, in place of the
    /// kept one; such a window's size is not kept.
    fn window_size(_args: &[String]) -> Option<Size> {
        None
    }
    /// Stay alive after the last window closes, for background playback.
    fn keep_alive(&self) -> bool {
        false
    }
    /// What the tests read through the debug socket.
    fn debug(&self) -> serde_json::Value {
        serde_json::Value::Null
    }
}

fn arriving<'a, M: 'a>(
    ui: &Ui,
    content: impl Into<Element<'a, M>>,
    progress: f32,
) -> Element<'a, M> {
    let rise = moves::PAGE.rise as f32;
    nexus_ui::motion::arrive(content, progress, rise, ui.surface(), 0.0)
}
