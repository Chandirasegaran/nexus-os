//! The program: every window, its overlays and what the desktop tells it.

use crate::{
    App, Ask, Cx, Dialog, Info, Item, KeyPress, chrome, debug, ipc,
    moves::{self, Moves},
    probe, size,
};
use iced::{
    Element, Point, Size, Subscription, Task,
    advanced::widget::{
        operate,
        operation::focusable::{find_focused, unfocus},
    },
    event,
    futures::channel::{mpsc::UnboundedReceiver, mpsc::UnboundedSender, mpsc::unbounded, oneshot},
    keyboard::{self, Key, Modifiers, key::Named},
    mouse,
    widget::{column, container, operation, stack},
    window,
};
use nexus_config::Appearance;
use nexus_ui::{Ui, marks, nav, tabs};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    process::ExitCode,
    sync::{Mutex, PoisonError},
    time::Duration,
};

/// What reaches the program from its own threads.
#[derive(Debug, Clone)]
pub(crate) enum Outside {
    Open(Vec<String>),
    Quit,
    Config,
    Debug(String, std::sync::mpsc::Sender<String>),
}

static SENDER: Mutex<Option<UnboundedSender<Outside>>> = Mutex::new(None);
static INBOX: Mutex<Option<UnboundedReceiver<Outside>>> = Mutex::new(None);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn send(msg: Outside) {
    if let Some(s) = lock(&SENDER).as_ref() {
        let _ = s.unbounded_send(msg);
    }
}

/// Open or raise a window from a background thread inside this process.
pub fn open(args: Vec<String>) {
    send(Outside::Open(args));
}

/// Exit the process when background work finishes (and close any open windows).
pub fn quit() {
    send(Outside::Quit);
}

#[derive(Debug, Clone)]
pub(crate) enum Msg<M> {
    Outside(Outside),
    App(window::Id, M),
    Bar(window::Id, chrome::Act<M>),
    Key(window::Id, KeyPress),
    Back(window::Id),
    /// A mouse button went down.
    Pressed(window::Id),
    /// Where the control with the keyboard is, for the menu just opened.
    MenuAt(window::Id, Option<iced::Rectangle>),
    Frame(std::time::Instant),
    Opened(window::Id),
    Resized(window::Id, Size),
    Sheet(window::Id),
    Focus(window::Id, bool),
    Pointer(window::Id, Point),
    FileDropped(window::Id, std::path::PathBuf),
    CloseRequested(window::Id),
    Maximized(window::Id, bool),
    Gone(window::Id),
    Pick(window::Id, usize),
    Query(window::Id, String),
    Answer(window::Id, usize),
    Dismiss(window::Id),
    Field(window::Id, iced::widget::Id),
    ToastDone(window::Id, u64),
}

/// What a menu row stands for: the app's own, or the framework's.
#[derive(Debug, Clone)]
enum Choice<M> {
    App(M),
    Window(tabs::Event),
    NewWindow,
    Close,
}

enum Overlay<M> {
    Menu {
        items: Vec<Item<Choice<M>>>,
        search: bool,
        query: String,
        ring: nav::Ring,
        at: Point,
    },
    Dialog(Dialog<M>, usize),
}

struct Window<A: App> {
    app: A,
    cx: Cx<A::Message>,
    overlay: Option<Overlay<A::Message>>,
    /// The field that had the keyboard before the open dialog.
    field: Option<iced::widget::Id>,
    toast: Option<(String, u64)>,
    pointer: Point,
    /// The last thing done was a key, not a click.
    by_key: bool,
    moves: Moves,
    /// What [`App::page`] and [`App::modal`] said last.
    page: String,
    modal: bool,
    /// Whether its size is the one to open at next time.
    keep_size: bool,
}

struct Runtime<A: App> {
    info: Info,
    appearance: Appearance,
    windows: BTreeMap<window::Id, Window<A>>,
    /// The one that had the keyboard last.
    last: Option<window::Id>,
    toasts: u64,
    stay_alive: bool,
    /// Told to end: nothing keeps it alive.
    quitting: bool,
}

fn outside() -> impl iced::futures::Stream<Item = Outside> {
    lock(&INBOX).take().unwrap_or_else(|| unbounded().1)
}

fn events<M>(event: iced::Event, status: event::Status, id: window::Id) -> Option<Msg<M>> {
    match event {
        iced::Event::Keyboard(keyboard::Event::KeyPressed {
            key,
            modified_key,
            text,
            modifiers,
            ..
        }) => Some(Msg::Key(
            id,
            KeyPress {
                key,
                modified: modified_key,
                text: text.map(|t| t.to_string()),
                modifiers,
                captured: status == event::Status::Captured,
            },
        )),
        iced::Event::Mouse(mouse::Event::CursorMoved { position }) => {
            Some(Msg::Pointer(id, position))
        }
        iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Back)) => Some(Msg::Back(id)),
        iced::Event::Mouse(mouse::Event::ButtonPressed(_)) => Some(Msg::Pressed(id)),
        iced::Event::Window(e) => match e {
            window::Event::Resized(size) => Some(Msg::Resized(id, size)),
            window::Event::Focused => Some(Msg::Focus(id, true)),
            window::Event::Unfocused => Some(Msg::Focus(id, false)),
            window::Event::FileDropped(path) => Some(Msg::FileDropped(id, path)),
            _ => None,
        },
        _ => None,
    }
}

/// A task that ends after `wait`, without any timer running before or after.
fn after(wait: Duration) -> Task<()> {
    let (tx, rx) = oneshot::channel();
    std::thread::spawn(move || {
        std::thread::sleep(wait);
        let _ = tx.send(());
    });
    Task::perform(rx, |_| ())
}

impl<A: App> Runtime<A> {
    fn ui(&self) -> Ui {
        Ui::new(&self.appearance)
    }

    fn cx(&self, window: window::Id, size: Size) -> Cx<A::Message> {
        Cx {
            window,
            ui: self.ui(),
            size,
            focused: true,
            reduce_motion: self.appearance.reduce_motion,
            asks: Vec::new(),
            page: std::cell::Cell::new(1.0),
            placed: Default::default(),
        }
    }

    fn open(&mut self, args: &[String]) -> Task<Msg<A::Message>> {
        let info = self.info;
        let fixed = A::window_size(args);
        let size = fixed
            .or_else(|| size::load(info.slug, info.min_size))
            .unwrap_or(info.size);
        let (id, task) = window::open(window::Settings {
            size,
            min_size: Some(info.min_size),
            decorations: false,
            exit_on_close_request: false,
            platform_specific: window::settings::PlatformSpecific {
                application_id: info.app_id.into(),
                ..Default::default()
            },
            ..window::Settings::default()
        });
        let mut cx = self.cx(id, size);
        let app = A::new(args, &mut cx);
        let page = app.page();
        let modal = app.modal(&cx).is_some();
        self.windows.insert(
            id,
            Window {
                app,
                cx,
                overlay: None,
                field: None,
                toast: None,
                pointer: Point::new(8.0, chrome::BAR),
                by_key: false,
                moves: Moves::default(),
                page,
                modal,
                keep_size: fixed.is_none(),
            },
        );
        let asks = self.asked(id);
        Task::batch([task.map(Msg::Opened), asks])
    }

    /// Bring a window that is already open before the others.
    fn front(&self, id: window::Id) -> Task<Msg<A::Message>> {
        nexus_ipc::present(self.title(id));
        window::gain_focus(id)
    }

    /// Do what the app asked through its `Cx`.
    fn asked(&mut self, id: window::Id) -> Task<Msg<A::Message>> {
        let Some(w) = self.windows.get_mut(&id) else {
            return Task::none();
        };
        let asks = std::mem::take(&mut w.cx.asks);
        let reduce = w.cx.reduce_motion;
        let page = w.app.page();
        if page != w.page {
            w.page = page;
            w.moves.page.start(moves::PAGE, reduce);
        }
        let modal = w.app.modal(&w.cx).is_some();
        if modal && !w.modal {
            w.moves.sheet.start(moves::SHEET, reduce);
        }
        w.modal = modal;
        let mut tasks = Vec::new();
        let mut open = Vec::new();
        for ask in asks {
            let Some(w) = self.windows.get_mut(&id) else {
                break;
            };
            match ask {
                Ask::Toast(words) => {
                    self.toasts += 1;
                    let n = self.toasts;
                    w.toast = Some((words, n));
                    w.moves.toast.start(moves::TOAST, reduce);
                    tasks.push(after(Duration::from_secs(2)).map(move |()| Msg::ToastDone(id, n)));
                }
                Ask::Menu { items, search } => {
                    let ring = nav::Ring {
                        at: items.iter().position(|i| i.checked),
                    };
                    let items = items
                        .into_iter()
                        .map(|i| Item {
                            label: i.label,
                            detail: i.detail,
                            checked: i.checked,
                            message: Choice::App(i.message),
                        })
                        .collect();
                    w.overlay = Some(Overlay::Menu {
                        items,
                        search,
                        query: String::new(),
                        ring,
                        at: w.pointer,
                    });
                    w.moves.menu.start(moves::MENU, reduce);
                    if search {
                        tasks.push(operation::focus(chrome::SEARCH_ID));
                    }
                    if w.by_key {
                        tasks.push(marks::find(id).map(move |at| Msg::MenuAt(id, at)));
                    }
                }
                Ask::Dialog(d) => {
                    let focus = d.actions.len().saturating_sub(1);
                    w.overlay = Some(Overlay::Dialog(d, focus));
                    w.moves.sheet.start(moves::SHEET, reduce);
                    w.field = None;
                    // No field below the dialog takes its keys meanwhile.
                    tasks.push(
                        operate(find_focused())
                            .map(move |field| Msg::Field(id, field))
                            .chain(operate(unfocus())),
                    );
                }
                // The app has decided: no second question.
                Ask::Close => {
                    tasks.push(window::is_maximized(id).map(move |m| Msg::Maximized(id, m)))
                }
                Ask::NewWindow(args) => open.push(args),
            }
        }
        for args in open {
            tasks.push(self.open(&args));
        }
        Task::batch(tasks)
    }

    fn request_close(&mut self, id: window::Id) -> Task<Msg<A::Message>> {
        if let Some(m) = self.windows.get(&id).and_then(|w| w.app.may_close()) {
            return self.app(id, m);
        }
        window::is_maximized(id).map(move |m| Msg::Maximized(id, m))
    }

    fn app(&mut self, id: window::Id, message: A::Message) -> Task<Msg<A::Message>> {
        let Some(w) = self.windows.get_mut(&id) else {
            return Task::none();
        };
        let task = w
            .app
            .update(message, &mut w.cx)
            .map(move |m| Msg::App(id, m));
        Task::batch([task, self.asked(id)])
    }

    /// Take the overlay away for nothing: a field that was typed in before a
    /// dialog is typed in again.
    fn dismiss(&mut self, id: window::Id) -> Task<Msg<A::Message>> {
        let Some(w) = self.windows.get_mut(&id) else {
            return Task::none();
        };
        w.overlay = None;
        w.field.take().map_or_else(Task::none, operation::focus)
    }

    /// Take the overlay away and run what its row or button stood for.
    fn choose(&mut self, id: window::Id, at: usize) -> Task<Msg<A::Message>> {
        let Some(w) = self.windows.get_mut(&id) else {
            return Task::none();
        };
        let choice = match w.overlay.take() {
            Some(Overlay::Menu { items, query, .. }) => chrome::matching(&items, &query)
                .get(at)
                .map(|i| i.message.clone()),
            Some(Overlay::Dialog(d, _)) => {
                d.actions.get(at).and_then(|a| a.1.clone()).map(Choice::App)
            }
            None => None,
        };
        match choice {
            Some(Choice::App(m)) => self.app(id, m),
            Some(Choice::Window(e)) => tabs::window_task(e, id),
            Some(Choice::NewWindow) => self.open(&[]),
            Some(Choice::Close) => self.request_close(id),
            None => self.dismiss(id),
        }
    }

    /// Right click on the title line, or F10.
    fn window_menu(&mut self, id: window::Id) {
        let Some(w) = self.windows.get_mut(&id) else {
            return;
        };
        let items = vec![
            Item::new("Minimise", Choice::Window(tabs::Event::Minimize)),
            Item::new(
                "Maximise or restore",
                Choice::Window(tabs::Event::ToggleMaximize),
            ),
            Item::new("New window", Choice::NewWindow).detail("Ctrl+N"),
            Item::new("Close", Choice::Close).detail("Ctrl+W"),
        ];
        w.overlay = Some(Overlay::Menu {
            items,
            search: false,
            query: String::new(),
            ring: nav::Ring::default(),
            at: w.pointer,
        });
        w.moves.menu.start(moves::MENU, w.cx.reduce_motion);
    }

    fn key(&mut self, id: window::Id, press: KeyPress) -> Task<Msg<A::Message>> {
        let Some(w) = self.windows.get_mut(&id) else {
            return Task::none();
        };
        w.by_key = true;
        let named = match press.key {
            Key::Named(n) => Some(n),
            _ => None,
        };
        if let Some(overlay) = &mut w.overlay {
            let chosen = match overlay {
                Overlay::Menu {
                    items,
                    query,
                    ring,
                    search,
                    ..
                } => {
                    let len = chrome::matching(items, query).len();
                    // Space and the side arrows belong to the search field.
                    let typing = *search
                        && matches!(
                            named,
                            Some(
                                Named::Space
                                    | Named::ArrowLeft
                                    | Named::ArrowRight
                                    | Named::Home
                                    | Named::End
                            )
                        );
                    if typing {
                        None
                    } else {
                        match ring.key(&press.key, press.modifiers, len, 1) {
                            nav::Act::Activate(i) => Some(Some(i)),
                            nav::Act::Cancel => Some(None),
                            _ if named == Some(Named::Enter) && len > 0 => Some(Some(0)),
                            _ => None,
                        }
                    }
                }
                // The Enter that made a field open the dialog is not its answer.
                Overlay::Dialog(..) if press.captured && named == Some(Named::Enter) => None,
                Overlay::Dialog(d, focus) => {
                    let mut ring = nav::Ring { at: Some(*focus) };
                    let act = ring.key(&press.key, press.modifiers, d.actions.len(), 1);
                    *focus = ring.at.unwrap_or(0);
                    match act {
                        nav::Act::Activate(i) => Some(Some(i)),
                        nav::Act::Cancel => Some(None),
                        _ => None,
                    }
                }
            };
            return match chosen {
                Some(Some(i)) => self.choose(id, i),
                Some(None) => self.dismiss(id),
                None => Task::none(),
            };
        }
        let claimed = w.app.claims(&press);
        if !claimed
            && press.modifiers == Modifiers::CTRL
            && let Key::Character(c) = &press.key
        {
            match c.as_str() {
                "n" => return self.open(&[]),
                "w" => return self.request_close(id),
                "q" => {
                    let ids: Vec<_> = self.windows.keys().copied().collect();
                    return Task::batch(ids.into_iter().map(|id| self.request_close(id)));
                }
                _ => {}
            }
        }
        if named == Some(Named::F10) && !claimed {
            w.pointer = Point::new(8.0, chrome::BAR);
            self.window_menu(id);
            return Task::none();
        }
        if named == Some(Named::Escape) {
            let dismiss = w.app.modal(&w.cx).map(|m| m.1);
            if let Some(dismiss) = dismiss {
                return self.app(id, dismiss);
            }
        }
        match w.app.key(&press) {
            Some(m) => self.app(id, m),
            None => Task::none(),
        }
    }

    fn update(&mut self, msg: Msg<A::Message>) -> Task<Msg<A::Message>> {
        match msg {
            Msg::Outside(Outside::Open(mut args)) => {
                let ids: Vec<_> = self.windows.keys().copied().collect();
                for id in ids {
                    let Some(w) = self.windows.get_mut(&id) else {
                        continue;
                    };
                    if let Some(task) = w.app.reuse(&args, &mut w.cx) {
                        let asks = self.asked(id);
                        return Task::batch([
                            self.front(id),
                            task.map(move |m| Msg::App(id, m)),
                            asks,
                        ]);
                    }
                }
                let new = args.iter().any(|a| a == "--new-window");
                args.retain(|a| a != "--new-window");
                // The window in use, or else the newest, may take it.
                let taker = self
                    .windows
                    .iter()
                    .rev()
                    .max_by_key(|(id, w)| (w.cx.focused, self.last == Some(**id)))
                    .filter(|_| !new)
                    .and_then(|(&id, w)| Some((id, w.app.adopt(&args)?)));
                return match taker {
                    Some((id, m)) => Task::batch([self.front(id), self.app(id, m)]),
                    None => self.open(&args),
                };
            }
            Msg::Outside(Outside::Quit) => {
                self.quitting = true;
                if self.windows.is_empty() {
                    if let Some(path) = ipc::socket_path(self.info.slug) {
                        let _ = std::fs::remove_file(path);
                    }
                    nexus_exchange::stop();
                    return iced::exit();
                }
                let ids: Vec<_> = self.windows.keys().copied().collect();
                return Task::batch(ids.into_iter().map(window::close));
            }
            Msg::Outside(Outside::Config) => {
                self.appearance = nexus_config::load().settings.appearance;
                let ui = self.ui();
                let mut tasks = Vec::new();
                let ids: Vec<_> = self.windows.keys().copied().collect();
                for id in ids {
                    let Some(w) = self.windows.get_mut(&id) else {
                        continue;
                    };
                    w.cx.ui = ui;
                    w.cx.reduce_motion = self.appearance.reduce_motion;
                    let task = w.app.settings_changed(&mut w.cx);
                    tasks.push(task.map(move |m| Msg::App(id, m)));
                    tasks.push(self.asked(id));
                }
                return Task::batch(tasks);
            }
            Msg::Outside(Outside::Debug(command, reply)) => {
                let _ = reply.send(self.debug(&command));
            }
            Msg::App(id, m) => return self.app(id, m),
            Msg::Bar(id, chrome::Act::App(m)) => return self.app(id, m),
            Msg::Bar(id, chrome::Act::Window(tabs::Event::CloseWindow)) => {
                return self.request_close(id);
            }
            Msg::Bar(id, chrome::Act::Window(e)) => return tabs::window_task(e, id),
            Msg::Bar(id, chrome::Act::TabMenu) => {
                if let Some(w) = self.windows.get_mut(&id)
                    && let Some(t) = w.app.tabs()
                {
                    let items = t
                        .labels
                        .into_iter()
                        .enumerate()
                        .map(|(i, (l, m))| Item::new(l, m).checked(i == t.selected))
                        .collect();
                    w.cx.menu(items);
                    return self.asked(id);
                }
            }
            Msg::Bar(id, chrome::Act::WindowMenu) => self.window_menu(id),
            Msg::Key(id, press) => return self.key(id, press),
            Msg::Back(id) => {
                let back = self
                    .windows
                    .get(&id)
                    .filter(|w| w.overlay.is_none())
                    .and_then(|w| w.app.back());
                return match back {
                    Some(m) => self.app(id, m),
                    None => Task::none(),
                };
            }
            Msg::Pressed(id) => {
                if let Some(w) = self.windows.get_mut(&id) {
                    w.by_key = false;
                }
            }
            Msg::MenuAt(id, found) => {
                // Below the control, a little in from its edge.
                if let Some(w) = self.windows.get_mut(&id)
                    && let Some(Overlay::Menu { at, .. }) = &mut w.overlay
                    && let Some(control) = found
                {
                    *at = Point::new(control.x + 12.0, control.y + control.height + 2.0);
                }
            }
            Msg::Frame(now) => {
                for w in self.windows.values_mut() {
                    w.moves.tick(now);
                }
                let moving: Vec<_> = self
                    .windows
                    .iter()
                    .filter(|(_, w)| w.app.animating())
                    .filter_map(|(id, w)| Some((*id, w.app.frame(now)?)))
                    .collect();
                return Task::batch(moving.into_iter().map(|(id, m)| self.app(id, m)));
            }
            Msg::Opened(id) => {
                let Some(w) = self.windows.get_mut(&id) else {
                    return Task::none();
                };
                let task = w.app.opened(&mut w.cx).map(move |m| Msg::App(id, m));
                return Task::batch([window::gain_focus(id), task, self.asked(id)]);
            }
            Msg::Sheet(id) => {
                let dismiss = self
                    .windows
                    .get(&id)
                    .and_then(|w| w.app.modal(&w.cx).map(|m| m.1));
                if let Some(dismiss) = dismiss {
                    return self.app(id, dismiss);
                }
            }
            Msg::Resized(id, size) => {
                if let Some(w) = self.windows.get_mut(&id) {
                    w.cx.size = size;
                    w.app.resized(size);
                }
            }
            Msg::Focus(id, on) => {
                if let Some(w) = self.windows.get_mut(&id) {
                    w.cx.focused = on;
                    if on {
                        self.last = Some(id);
                    }
                }
            }
            Msg::Pointer(id, at) => {
                if let Some(w) = self.windows.get_mut(&id)
                    && w.overlay.is_none()
                {
                    w.pointer = at;
                }
            }
            Msg::FileDropped(id, path) => {
                let msg = self.windows.get(&id).and_then(|w| w.app.file_dropped(path));
                if let Some(m) = msg {
                    return self.app(id, m);
                }
            }
            Msg::CloseRequested(id) => return self.request_close(id),
            Msg::Maximized(id, maximized) => {
                if let Some(w) = self.windows.get(&id) {
                    if !maximized && w.keep_size {
                        size::save(self.info.slug, w.cx.size);
                    }
                    self.stay_alive = self.windows.len() == 1 && w.app.keep_alive();
                }
                return window::close(id);
            }
            Msg::Gone(id) => {
                let keep =
                    self.windows.remove(&id).is_some_and(|w| w.app.keep_alive()) || self.stay_alive;
                let keep = keep && !self.quitting;
                self.stay_alive = false;
                if self.windows.is_empty() && !keep {
                    if let Some(path) = ipc::socket_path(self.info.slug) {
                        let _ = std::fs::remove_file(path);
                    }
                    nexus_exchange::stop();
                    return iced::exit();
                }
            }
            Msg::Pick(id, i) | Msg::Answer(id, i) => return self.choose(id, i),
            Msg::Query(id, q) => {
                if let Some(w) = self.windows.get_mut(&id)
                    && let Some(Overlay::Menu { query, ring, .. }) = &mut w.overlay
                {
                    *query = q;
                    ring.at = Some(0);
                }
            }
            Msg::Dismiss(id) => return self.dismiss(id),
            Msg::Field(id, field) => {
                if let Some(w) = self.windows.get_mut(&id)
                    && matches!(w.overlay, Some(Overlay::Dialog(..)))
                {
                    w.field = Some(field);
                }
            }
            Msg::ToastDone(id, n) => {
                if let Some(w) = self.windows.get_mut(&id)
                    && w.toast.as_ref().is_some_and(|t| t.1 == n)
                {
                    w.toast = None;
                }
            }
        }
        Task::none()
    }

    fn debug(&self, command: &str) -> String {
        match command {
            "state" => {
                let windows: Vec<Value> = self
                    .windows
                    .values()
                    .map(|w| {
                        let (overlay, rows) = match &w.overlay {
                            None => ("", Vec::new()),
                            Some(Overlay::Menu { items, query, .. }) => (
                                "menu",
                                chrome::matching(items, query)
                                    .iter()
                                    .map(|i| i.label.clone())
                                    .collect(),
                            ),
                            Some(Overlay::Dialog(d, _)) => {
                                ("dialog", d.actions.iter().map(|a| a.0.to_owned()).collect())
                            }
                        };
                        json!({
                            "width": w.cx.size.width,
                            "height": w.cx.size.height,
                            "focused": w.cx.focused,
                            "overlay": overlay,
                            "rows": rows,
                            "toast": w.toast.as_ref().map(|t| t.0.clone()),
                            "moving": w.moves.moving(),
                            "menu_at": match &w.overlay {
                                Some(Overlay::Menu { at, .. }) => Some([at.x, at.y]),
                                _ => None,
                            },
                            "app": w.app.debug(),
                        })
                    })
                    .collect();
                json!({
                    "dark": self.appearance.dark,
                    "accent": self.appearance.accent,
                    "windows": windows,
                })
                .to_string()
            }
            "stats" => json!({
                "draws": probe::draws(),
                "first_draw_ms": probe::first_draw_ms(),
                "pss_kb": debug::pss_kb(),
            })
            .to_string(),
            _ => "unknown".into(),
        }
    }

    /// What the window shows. The layer around it keeps clicks where they were made.
    fn view(&self, id: window::Id) -> Element<'_, Msg<A::Message>> {
        let reduce = self.appearance.reduce_motion;
        nexus_ui::steady(nexus_ui::glide(self.parts(id), reduce))
    }

    fn parts(&self, id: window::Id) -> Element<'_, Msg<A::Message>> {
        let Some(w) = self.windows.get(&id) else {
            return iced::widget::Space::new().into();
        };
        let ui = w.cx.ui;
        let title = w.app.title().unwrap_or_else(|| self.info.name.into());
        let own = w.app.title_content(&w.cx).map(|e| e.map(chrome::Act::App));
        let bar = chrome::title_line(
            ui,
            &self.info,
            title,
            own,
            w.app.tabs(),
            w.app.buttons(),
            w.cx.size.width,
        )
        .map(move |a| Msg::Bar(id, a));
        // The view may say which part of it arrives; else all of it does.
        let progress = w.moves.page.progress();
        w.cx.page.set(progress);
        w.cx.placed.set(false);
        let view = w.app.view(&w.cx);
        let whole = if w.cx.placed.get() { 1.0 } else { progress };
        let body = crate::arriving(&ui, view, whole).map(move |m| Msg::App(id, m));
        let surface = ui.surface();
        let top = (!w.app.bare()).then_some(bar);
        let page = container(column![].push(top).push(body))
            .width(iced::Length::Fill)
            .height(iced::Length::Fill)
            .style(move |_| container::Style {
                background: Some(surface.into()),
                text_color: Some(ui.ink()),
                ..container::Style::default()
            });
        let mut layers = stack![tabs::resize_edges(page, move |e| {
            Msg::Bar(id, chrome::Act::Window(e))
        })];
        if let Some((sheet, _)) = w.app.modal(&w.cx) {
            layers = layers.push(chrome::sheet(
                ui,
                sheet.map(move |m| Msg::App(id, m)),
                w.moves.sheet.progress(),
                Msg::Sheet(id),
            ));
        }
        if let Some((words, _)) = &w.toast {
            layers = layers.push(chrome::toast(ui, words, w.moves.toast.progress()));
        }
        // Menus and dialogs have rings of their own, which do not count.
        let under: Element<'_, Msg<A::Message>> = layers.into();
        let mut layers = stack![
            marks::mark(marks::Mark::Window(id), under),
            marks::mark(marks::Mark::Over, iced::widget::Space::new()),
        ];
        match &w.overlay {
            None => {}
            Some(Overlay::Menu {
                items,
                search,
                query,
                ring,
                at,
            }) => {
                let found = chrome::matching(items, query);
                let typed: Option<chrome::Typed<'_, Msg<A::Message>>> = search.then(|| {
                    let typed: Box<dyn Fn(String) -> Msg<A::Message>> =
                        Box::new(move |q| Msg::Query(id, q));
                    (query.as_str(), typed)
                });
                layers = layers.push(chrome::menu(
                    ui,
                    &found,
                    typed,
                    ring.at,
                    *at,
                    w.cx.size,
                    w.moves.menu.progress(),
                    move |i| Msg::Pick(id, i),
                    Msg::Dismiss(id),
                ));
            }
            Some(Overlay::Dialog(d, focus)) => {
                let actions = d
                    .actions
                    .iter()
                    .enumerate()
                    .map(|(i, a)| (a.0, Msg::Answer(id, i)))
                    .collect();
                layers = layers.push(chrome::dialog(
                    ui,
                    &d.title,
                    &d.body,
                    actions,
                    *focus,
                    w.moves.sheet.progress(),
                    Msg::Dismiss(id),
                ));
            }
        }
        layers = layers.push(probe::Probe);
        layers.into()
    }

    fn title(&self, id: window::Id) -> String {
        self.windows
            .get(&id)
            .and_then(|w| w.app.title())
            .unwrap_or_else(|| self.info.name.into())
    }

    fn subscription(&self) -> Subscription<Msg<A::Message>> {
        let moving = |w: &Window<A>| w.app.animating() || w.moves.moving();
        let frames = if self.windows.values().any(moving) {
            window::frames().map(Msg::Frame)
        } else {
            Subscription::none()
        };
        Subscription::batch([
            frames,
            Subscription::run(outside).map(Msg::Outside),
            event::listen_with(events),
            window::close_requests().map(Msg::CloseRequested),
            window::close_events().map(Msg::Gone),
        ])
    }
}

/// Run the program: its first window here, or in the instance already running.
/// `--standalone` keeps to itself.
pub fn run<A: App>(info: Info) -> ExitCode {
    probe::start();
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let alone = args.iter().any(|a| a == "--standalone");
    args.retain(|a| a != "--standalone");
    let path = ipc::socket_path(info.slug).filter(|_| !alone);
    let listener = match ipc::claim(path, &args) {
        ipc::Start::Sent => return ExitCode::SUCCESS,
        ipc::Start::Listen(l) => Some(l),
        ipc::Start::Alone => None,
    };
    args.retain(|a| a != "--new-window");
    let (tx, rx) = unbounded();
    *lock(&SENDER) = Some(tx);
    *lock(&INBOX) = Some(rx);
    if let Some(l) = listener {
        ipc::serve(l, |args| send(Outside::Open(args)));
    }
    if let Err(e) = nexus_config::watch(|| send(Outside::Config)) {
        eprintln!("{}: settings are not watched: {e}", info.slug);
    }
    if let Some(path) = debug::path(info.slug) {
        debug::serve(path, |c, reply| send(Outside::Debug(c, reply)));
    }
    let boot = move || {
        let mut runtime: Runtime<A> = Runtime {
            info,
            appearance: nexus_config::load().settings.appearance,
            windows: BTreeMap::new(),
            last: None,
            toasts: 0,
            stay_alive: false,
            quitting: false,
        };
        let task = runtime.open(&args);
        (runtime, task)
    };
    let result = iced::daemon(boot, Runtime::update, Runtime::view)
        .title(Runtime::title)
        .subscription(Runtime::subscription)
        .scale_factor(|runtime: &Runtime<A>, _| runtime.appearance.text_factor() as f32)
        .font(nexus_ui::FONT_UI)
        .font(nexus_ui::FONT_MONO)
        .default_font(nexus_ui::ui_font())
        .antialiasing(true)
        .run();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{}: {e}", info.slug);
            ExitCode::FAILURE
        }
    }
}
