//! The window's state and what each message does to it.

use crate::{
    engine::{self, Command, End, Event, Link, Target, Trust},
    rdpfile,
    store::{self, Book, Computer},
    surface::{Input, Tiles},
    view,
};
use iced::{
    Element, Size, Task,
    futures::channel::oneshot,
    keyboard::{Key, key::Named},
    widget::{image, operation},
    window,
};
use nexus_app::{App, BarButton, Cx, KeyPress};
use serde_json::{Value, json};
use std::{collections::HashMap, path::Path, time::Duration};

pub const SEARCH: &str = "search";
pub const FIRST_FIELD: &str = "first-field";
pub const PASSWORD: &str = "password";

/// How long the window keeps one size before the other side is asked for it.
const SETTLE: Duration = Duration::from_millis(400);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Name,
    Address,
    User,
    Domain,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Search(String),
    SearchDone,
    Add,
    Edit(u64),
    Typed(Field, String),
    Sound(bool),
    Clipboard(bool),
    Save,
    Remove,
    Cancel,
    Open(u64),
    User(String),
    Password(String),
    Connect,
    Accept,
    Link(u64, Event),
    Lost(u64),
    Picture(Input),
    Settled(u64),
    Copied(Option<String>),
    Scale(f32),
    FullScreen,
    Disconnect,
    File(std::path::PathBuf),
    Key(KeyPress),
}

/// The editing form; the address is as typed.
#[derive(Clone)]
pub struct Form {
    pub computer: Computer,
    pub address: String,
    pub wrong: bool,
}

/// What was typed to sign in. No `Debug`: it holds the password.
#[derive(Clone)]
pub struct SignIn {
    pub id: u64,
    pub user: String,
    pub password: String,
    /// Said above the fields.
    pub note: &'static str,
}

pub enum Sheet {
    Edit(Form),
    SignIn(SignIn),
    Certificate {
        sign_in: SignIn,
        seen: Trust,
        changed: bool,
    },
}

pub struct Session {
    /// Tells this connection's messages from an older one's.
    pub number: u64,
    pub link: Link,
    pub sign_in: SignIn,
    pub connected: bool,
    pub tiles: Tiles,
    pub full: bool,
    room: Size,
    /// Counts the sizes seen, so that only the last one is asked for.
    sized: u64,
}

pub struct Remote {
    pub book: Book,
    pub pictures: HashMap<u64, image::Handle>,
    pub search: String,
    pub sheet: Option<Sheet>,
    pub session: Option<Session>,
    /// Why the last attempt or connection ended.
    pub message: String,
    pub scale: f32,
    connections: u64,
    /// A list that could not be read must not be written over.
    frozen: bool,
}

fn after(wait: Duration, then: Msg) -> Task<Msg> {
    let (tx, rx) = oneshot::channel();
    std::thread::spawn(move || {
        std::thread::sleep(wait);
        // Nobody waits once the window has closed.
        let _ = tx.send(());
    });
    Task::perform(rx, move |_| then.clone())
}

fn picture(rgba: Vec<u8>) -> image::Handle {
    image::Handle::from_rgba(u32::from(store::THUMB.0), u32::from(store::THUMB.1), rgba)
}

impl Remote {
    fn save(&mut self) {
        if !self.frozen
            && let Err(e) = self.book.save()
        {
            self.message = format!("The list could not be saved: {e}");
        }
    }

    /// Add what a `.rdp` file names, or find it in the list, and ask to sign in.
    fn file(&mut self, path: &Path) -> Task<Msg> {
        let mut computer = match rdpfile::open(path) {
            Ok(c) => c,
            Err(e) => {
                self.message = e;
                return Task::none();
            }
        };
        let known = self.book.computers.iter().find(|c| {
            c.host == computer.host && c.port == computer.port && c.user == computer.user
        });
        let id = match known {
            Some(c) => c.id,
            None => {
                computer.id = self.book.next_id();
                let id = computer.id;
                self.book.put(computer);
                self.save();
                id
            }
        };
        self.ask(id, "")
    }

    fn ask(&mut self, id: u64, note: &'static str) -> Task<Msg> {
        let Some(c) = self.book.get(id) else {
            return Task::none();
        };
        let user = c.user.clone();
        let next = if user.is_empty() {
            FIRST_FIELD
        } else {
            PASSWORD
        };
        self.sheet = Some(Sheet::SignIn(SignIn {
            id,
            user,
            password: String::new(),
            note,
        }));
        operation::focus(next)
    }

    fn connect(&mut self, sign_in: SignIn, cx: &Cx<Msg>) -> Task<Msg> {
        let Some(c) = self.book.get(sign_in.id) else {
            return Task::none();
        };
        // `DOMAIN\name` as Windows writes it.
        let (domain, user) = match sign_in.user.split_once('\\') {
            Some((d, u)) => (d.to_owned(), u.to_owned()),
            None => (c.domain.clone(), sign_in.user.clone()),
        };
        let room = Size::new(cx.size.width, (cx.size.height - nexus_app::BAR).max(1.0));
        let (width, height) = pixels(room, self.scale);
        let (link, events) = engine::connect(Target {
            host: c.host.clone(),
            port: c.port,
            user,
            domain: (!domain.is_empty()).then_some(domain),
            password: sign_in.password.clone(),
            width,
            height,
            scale: (self.scale * 100.0).round() as u32,
            sound: c.sound,
            clipboard: c.clipboard,
            trust: c.trust.clone(),
        });
        self.connections += 1;
        let number = self.connections;
        self.session = Some(Session {
            number,
            link,
            sign_in,
            connected: false,
            tiles: Tiles::default(),
            full: false,
            room,
            sized: 0,
        });
        self.sheet = None;
        self.message.clear();
        Task::run(events, move |e| Msg::Link(number, e)).chain(Task::done(Msg::Lost(number)))
    }

    /// Back to the list, keeping the last picture.
    fn leave(&mut self, cx: &Cx<Msg>) -> Task<Msg> {
        let Some(session) = self.session.take() else {
            return Task::none();
        };
        let small = session
            .link
            .screen
            .lock()
            .ok()
            .and_then(|s| store::shrink(&s));
        if let Some(small) = small {
            store::save_picture(session.sign_in.id, &small);
            self.pictures.insert(session.sign_in.id, picture(small));
        }
        if session.full {
            window::set_mode(cx.window, window::Mode::Windowed)
        } else {
            Task::none()
        }
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) -> Task<Msg> {
        let Some(session) = &mut self.session else {
            return Task::none();
        };
        match event {
            Event::Connected => {
                session.connected = true;
                let id = session.sign_in.id;
                let user = session.sign_in.user.clone();
                if let Some(mut c) = self.book.get(id).cloned() {
                    c.user = user;
                    self.book.put(c);
                    self.book.first(id);
                    self.save();
                }
                iced::clipboard::read().map(Msg::Copied)
            }
            Event::Picture => {
                if let Ok(mut screen) = session.link.screen.lock() {
                    session.tiles.update(&mut screen);
                }
                Task::none()
            }
            Event::Clipboard(text) => iced::clipboard::write(text),
            Event::Ended(end) => self.ended(end, cx),
        }
    }

    fn ended(&mut self, end: End, cx: &mut Cx<Msg>) -> Task<Msg> {
        let Some(sign_in) = self.session.as_ref().map(|s| s.sign_in.clone()) else {
            return Task::none();
        };
        let back = self.leave(cx);
        let next = match end {
            End::Certificate { seen, changed } => {
                self.sheet = Some(Sheet::Certificate {
                    sign_in,
                    seen,
                    changed,
                });
                Task::none()
            }
            End::Refused => self.ask(sign_in.id, "That name or password was not accepted."),
            End::Unreachable(why) => {
                self.message = format!("Could not connect. {why}");
                Task::none()
            }
            End::Closed(why) => {
                self.message = format!("The connection ended. {why}");
                Task::none()
            }
            End::Left => Task::none(),
        };
        Task::batch([back, next])
    }

    fn input(&mut self, input: Input, cx: &mut Cx<Msg>) -> Task<Msg> {
        let Some(session) = &mut self.session else {
            return Task::none();
        };
        match input {
            Input::Send(o) => session.link.send(Command::Input(o)),
            Input::Release => session.link.send(Command::Release),
            Input::Focus => return iced::clipboard::read().map(Msg::Copied),
            Input::FullScreen => return self.full_screen(cx),
            Input::Room(room) => {
                session.room = room;
                session.sized += 1;
                return after(SETTLE, Msg::Settled(session.sized));
            }
        }
        Task::none()
    }

    fn full_screen(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        let Some(session) = &mut self.session else {
            return Task::none();
        };
        session.full = !session.full;
        session.link.send(Command::Release);
        if session.full {
            cx.toast("Ctrl+Alt+Enter leaves full screen");
            window::set_mode(cx.window, window::Mode::Fullscreen)
        } else {
            window::set_mode(cx.window, window::Mode::Windowed)
        }
    }

    fn key_in_list(&mut self, press: &KeyPress) -> Task<Msg> {
        if press.captured || self.session.is_some() || self.sheet.is_some() {
            return Task::none();
        }
        if press.key == Key::Named(Named::Escape) {
            self.search.clear();
            return Task::none();
        }
        // Search by typing, from anywhere.
        match &press.text {
            Some(t)
                if !press.modifiers.control()
                    && !press.modifiers.alt()
                    && t.chars().all(|c| !c.is_control() && !c.is_whitespace()) =>
            {
                self.search.push_str(t);
                Task::batch([
                    operation::focus(SEARCH),
                    operation::move_cursor_to_end(SEARCH),
                ])
            }
            _ => Task::none(),
        }
    }
}

/// Room in window units as a picture size.
fn pixels(room: Size, scale: f32) -> (u16, u16) {
    let side = |v: f32| {
        (v * scale)
            .round()
            .clamp(f32::from(engine::MIN_SIDE), f32::from(engine::MAX_SIDE)) as u16
    };
    (side(room.width), side(room.height))
}

impl App for Remote {
    type Message = Msg;

    fn new(args: &[String], cx: &mut Cx<Msg>) -> Self {
        let (book, message, frozen) = match Book::load() {
            Ok(b) => (b, String::new(), false),
            Err(e) => (Book::default(), e, true),
        };
        let pictures = book
            .computers
            .iter()
            .filter_map(|c| Some((c.id, picture(store::load_picture(c.id)?))))
            .collect();
        let mut app = Self {
            book,
            pictures,
            search: String::new(),
            sheet: None,
            session: None,
            message,
            scale: 1.0,
            connections: 0,
            frozen,
        };
        if let Some(path) = args.first() {
            // The focus waits for `opened`.
            let _ = app.file(Path::new(path));
        }
        let _ = cx;
        app
    }

    fn opened(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        let focus = match &self.sheet {
            Some(Sheet::SignIn(s)) if s.user.is_empty() => operation::focus(FIRST_FIELD),
            Some(Sheet::SignIn(_)) => operation::focus(PASSWORD),
            _ => Task::none(),
        };
        Task::batch([focus, window::scale_factor(cx.window).map(Msg::Scale)])
    }

    fn update(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        match message {
            Msg::Search(s) => self.search = s,
            Msg::SearchDone => {
                let first = self
                    .book
                    .computers
                    .iter()
                    .find(|c| c.matches(&self.search))
                    .map(|c| c.id);
                if let Some(id) = first {
                    return self.ask(id, "");
                }
            }
            Msg::Add => {
                self.sheet = Some(Sheet::Edit(Form {
                    computer: Computer::new(self.book.next_id()),
                    address: String::new(),
                    wrong: false,
                }));
                return operation::focus(FIRST_FIELD);
            }
            Msg::Edit(id) => {
                if let Some(c) = self.book.get(id) {
                    self.sheet = Some(Sheet::Edit(Form {
                        address: c.address(),
                        computer: c.clone(),
                        wrong: false,
                    }));
                    return operation::focus(FIRST_FIELD);
                }
            }
            Msg::Typed(field, value) => {
                if let Some(Sheet::Edit(f)) = &mut self.sheet {
                    match field {
                        Field::Name => f.computer.name = value,
                        Field::Address => {
                            f.address = value;
                            f.wrong = false;
                        }
                        Field::User => f.computer.user = value,
                        Field::Domain => f.computer.domain = value,
                    }
                }
            }
            Msg::Sound(on) => {
                if let Some(Sheet::Edit(f)) = &mut self.sheet {
                    f.computer.sound = on;
                }
            }
            Msg::Clipboard(on) => {
                if let Some(Sheet::Edit(f)) = &mut self.sheet {
                    f.computer.clipboard = on;
                }
            }
            Msg::Save => {
                if let Some(Sheet::Edit(f)) = &mut self.sheet {
                    let Some((host, port)) = store::address(&f.address) else {
                        f.wrong = true;
                        return Task::none();
                    };
                    let mut c = f.computer.clone();
                    // Another address is another computer to be sure of.
                    if (&c.host, c.port) != (&host, port) {
                        c.trust = None;
                    }
                    (c.host, c.port) = (host, port);
                    self.book.put(c);
                    self.save();
                    self.sheet = None;
                }
            }
            Msg::Remove => {
                if let Some(Sheet::Edit(f)) = self.sheet.take() {
                    self.book.remove(f.computer.id);
                    self.pictures.remove(&f.computer.id);
                    self.save();
                }
            }
            Msg::Cancel => self.sheet = None,
            Msg::Open(id) => return self.ask(id, ""),
            Msg::User(u) => {
                if let Some(Sheet::SignIn(s)) = &mut self.sheet {
                    s.user = u;
                }
            }
            Msg::Password(p) => {
                if let Some(Sheet::SignIn(s)) = &mut self.sheet {
                    s.password = p;
                }
            }
            Msg::Connect => {
                if let Some(Sheet::SignIn(s)) = &self.sheet
                    && !s.user.is_empty()
                {
                    let s = s.clone();
                    return self.connect(s, cx);
                }
            }
            Msg::Accept => {
                if let Some(Sheet::Certificate { sign_in, seen, .. }) = self.sheet.take()
                    && let Some(mut c) = self.book.get(sign_in.id).cloned()
                {
                    c.trust = Some(seen);
                    self.book.put(c);
                    self.save();
                    return self.connect(sign_in, cx);
                }
            }
            Msg::Link(number, event) => {
                if self.session.as_ref().is_some_and(|s| s.number == number) {
                    return self.event(event, cx);
                }
            }
            Msg::Lost(number) => {
                if self.session.as_ref().is_some_and(|s| s.number == number) {
                    return self.ended(End::Closed("Something went wrong inside.".into()), cx);
                }
            }
            Msg::Picture(input) => return self.input(input, cx),
            Msg::Settled(sized) => {
                if let Some(s) = &self.session
                    && s.connected
                    && s.sized == sized
                {
                    let (width, height) = pixels(s.room, self.scale);
                    s.link.send(Command::Resize {
                        width,
                        height,
                        scale: (self.scale * 100.0).round() as u32,
                    });
                }
            }
            Msg::Copied(text) => {
                if let (Some(s), Some(text)) = (&self.session, text) {
                    s.link.send(Command::Clipboard(text));
                }
            }
            Msg::Scale(s) => self.scale = s.clamp(1.0, 4.0),
            Msg::FullScreen => return self.full_screen(cx),
            Msg::Disconnect => return self.leave(cx),
            Msg::File(path) => {
                if self.session.is_none() {
                    return self.file(&path);
                }
                cx.new_window(vec![path.to_string_lossy().into_owned()]);
            }
            Msg::Key(press) => return self.key_in_list(&press),
        }
        Task::none()
    }

    fn view<'a>(&'a self, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
        view::page(self, cx.ui)
    }

    fn modal<'a>(&'a self, cx: &'a Cx<Msg>) -> Option<(Element<'a, Msg>, Msg)> {
        Some((view::sheet(self, cx.ui)?, Msg::Cancel))
    }

    fn title(&self) -> Option<String> {
        let id = self.session.as_ref()?.sign_in.id;
        Some(self.book.get(id)?.title().to_owned())
    }

    fn buttons(&self) -> Vec<BarButton<Msg>> {
        if self.session.is_none() {
            return Vec::new();
        }
        vec![
            BarButton {
                glyph: view::FULL_SCREEN,
                label: "Full screen",
                on: false,
                message: Msg::FullScreen,
            },
            BarButton {
                glyph: view::LEAVE,
                label: "Disconnect",
                on: false,
                message: Msg::Disconnect,
            },
        ]
    }

    fn bare(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.full)
    }

    /// In a connection every key is the other side's.
    fn claims(&self, _: &KeyPress) -> bool {
        self.sheet.is_none() && self.session.as_ref().is_some_and(|s| s.connected)
    }

    fn key(&self, press: &KeyPress) -> Option<Msg> {
        self.session.is_none().then(|| Msg::Key(press.clone()))
    }

    fn file_dropped(&self, path: std::path::PathBuf) -> Option<Msg> {
        path.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("rdp"))
            .then_some(Msg::File(path))
    }

    fn page(&self) -> String {
        if self.session.is_some() {
            "session".into()
        } else {
            "list".into()
        }
    }

    /// The tests read this; no password is in it.
    fn debug(&self) -> Value {
        json!({
            "page": self.page(),
            "computers": self.book.computers.iter().map(Computer::title).collect::<Vec<_>>(),
            "sheet": match &self.sheet {
                None => "",
                Some(Sheet::Edit(_)) => "edit",
                Some(Sheet::SignIn(_)) => "sign-in",
                Some(Sheet::Certificate { changed: false, .. }) => "certificate",
                Some(Sheet::Certificate { changed: true, .. }) => "certificate-changed",
            },
            "message": self.message,
            "connected": self.session.as_ref().is_some_and(|s| s.connected),
            "size": self.session.as_ref().map(|s| (s.tiles.width, s.tiles.height)),
        })
    }
}
