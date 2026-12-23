//! The clock, the user, one field. The lock screen and the login screen draw
//! the same view and differ only in what they do with its [`Act`]s.

#[path = "../../../nexus-shell/src/wall.rs"]
#[allow(dead_code)]
mod wall;

use crate::{look::Look, secret::Secret, wait::Wait};
use iced::{
    Alignment, Background, Border, Color, ContentFit, Element, Length,
    font::Weight,
    keyboard::{Key, Modifiers, key::Named},
    widget::{button, column, container, image, row, space, stack, text},
};
use nexus_ui::{Ui, glyph, weight};
use std::time::Instant;

const EYE: &str = "M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12ZM12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6Z";
const EYE_OFF: &str = "M3 3l18 18M10.6 5.1A10.9 10.9 0 0 1 12 5c6.5 0 10 7 10 7a17.6 17.6 0 0 1-3.2 4.1M6.6 6.6C3.6 8.6 2 12 2 12s3.5 7 10 7a9.7 9.7 0 0 0 4.2-.9M9.9 9.9a3 3 0 0 0 4.2 4.2";
const GO: &str = "M5 12h14M13 6l6 6-6 6";
/// Dots drawn; a longer password shows no more of them.
const DOTS: usize = 24;

/// What the person did that the program has to act on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    Submit,
    ChooseUser(usize),
    Button(usize),
}

#[derive(Debug, Clone)]
pub enum Message {
    Key {
        key: Key,
        modifiers: Modifiers,
        text: Option<String>,
    },
    Eye,
    Act(Act),
}

/// Someone who can sign in.
#[derive(Debug, Clone, Default)]
pub struct Person {
    pub name: String,
    pub full_name: String,
}

impl Person {
    pub fn shown(&self) -> &str {
        if self.full_name.is_empty() {
            &self.name
        } else {
            &self.full_name
        }
    }
}

pub struct Screen {
    pub secret: Secret,
    pub wait: Wait,
    /// PAM is being asked.
    pub checking: bool,
    /// What went wrong, or what PAM said.
    pub note: Option<String>,
    pub revealed: bool,
    pub caps: bool,
    /// Keyboard layout, shown when known.
    pub layout: String,
    pub people: Vec<Person>,
    pub chosen: usize,
    /// Buttons at the bottom, such as "Restart".
    pub buttons: Vec<&'static str>,
    /// Which control Tab has reached; the field is 0.
    focus: usize,
    ui: Ui,
    h24: bool,
    wallpaper: image::Handle,
    face: Option<image::Handle>,
    /// What the field asks for.
    /// A line under the date, such as "3 new messages".
    pub news: String,
    pub prompt: String,
    /// The answer is not secret, so it is shown.
    pub visible: bool,
}

impl Screen {
    pub fn new(look: &Look, people: Vec<Person>) -> Self {
        let appearance = look.appearance();
        Self {
            secret: Secret::default(),
            wait: Wait::default(),
            checking: false,
            note: None,
            revealed: false,
            caps: false,
            layout: String::new(),
            people,
            chosen: 0,
            buttons: Vec::new(),
            focus: 0,
            ui: Ui::new(&appearance),
            h24: look.h24,
            wallpaper: wallpaper(&look.wallpaper),
            face: None,
            news: String::new(),
            prompt: "Password".into(),
            visible: false,
        }
    }

    /// Change colours and wallpaper, as when another user is chosen.
    pub fn set_look(&mut self, look: &Look) {
        self.ui = Ui::new(&look.appearance());
        self.h24 = look.h24;
        self.wallpaper = wallpaper(&look.wallpaper);
    }

    /// A picture of the user, round. Without one their initial is shown.
    pub fn set_face(&mut self, path: Option<&std::path::Path>) {
        self.face = path.and_then(face);
    }

    pub fn person(&self) -> Option<&Person> {
        self.people.get(self.chosen)
    }

    pub fn keyboard(&mut self, news: Keyboard) {
        match news {
            Keyboard::Layout(name) => self.layout = name,
            Keyboard::Caps(on) => self.caps = on,
        }
    }

    /// Ready to take keys: not checking and not in the wait after a mistake.
    pub fn open(&self) -> bool {
        !self.checking && self.wait.left(Instant::now()) == 0
    }

    /// The answer was wrong.
    pub fn wrong(&mut self, note: &str) {
        self.checking = false;
        self.secret.clear();
        self.revealed = false;
        self.wait.wrong(Instant::now());
        self.note = Some(note.into());
    }

    pub fn update(&mut self, message: Message) -> Option<Act> {
        match message {
            Message::Eye => self.revealed = !self.revealed,
            Message::Act(act) => return self.act(act),
            Message::Key {
                key,
                modifiers,
                text,
            } => return self.key(key, modifiers, text.as_deref()),
        }
        None
    }

    fn act(&mut self, act: Act) -> Option<Act> {
        match act {
            Act::Submit => {
                if !self.open() || (self.secret.is_empty() && !self.visible) {
                    return None;
                }
                self.checking = true;
                self.note = None;
                Some(Act::Submit)
            }
            Act::ChooseUser(i) if i < self.people.len() && !self.checking => {
                self.chosen = i;
                self.secret.clear();
                self.note = None;
                Some(Act::ChooseUser(i))
            }
            Act::ChooseUser(_) => None,
            other => Some(other),
        }
    }

    /// Controls Tab goes through: field, eye, other users, buttons.
    fn controls(&self) -> Vec<Message> {
        let mut out = vec![Message::Act(Act::Submit), Message::Eye];
        if self.people.len() > 1 {
            out.extend((0..self.people.len()).map(|i| Message::Act(Act::ChooseUser(i))));
        }
        out.extend((0..self.buttons.len()).map(|i| Message::Act(Act::Button(i))));
        out
    }

    fn key(&mut self, key: Key, modifiers: Modifiers, typed: Option<&str>) -> Option<Act> {
        let controls = self.controls();
        match key.as_ref() {
            Key::Named(Named::Tab) => {
                let n = controls.len();
                let step = if modifiers.shift() { n - 1 } else { 1 };
                self.focus = (self.focus + step) % n;
            }
            Key::Named(Named::CapsLock) => self.caps = !self.caps,
            Key::Named(Named::Escape) => {
                self.secret.clear();
                self.focus = 0;
                self.revealed = false;
            }
            Key::Named(Named::Enter) => {
                let message = controls.get(self.focus).cloned()?;
                return self.update(message);
            }
            Key::Named(Named::Space) if self.focus != 0 => {
                let message = controls.get(self.focus).cloned()?;
                return self.update(message);
            }
            _ if !self.open() => {}
            Key::Named(Named::Backspace) => {
                if modifiers.control() {
                    self.secret.clear();
                } else {
                    self.secret.pop();
                }
            }
            // No pasting here, and no shortcuts typed into the field.
            _ if modifiers.control() && !modifiers.alt() || modifiers.logo() => {}
            _ => {
                if let Some(t) = typed {
                    // A letter's case against Shift tells whether Caps Lock is on.
                    if let Some(c) = t.chars().next()
                        && c.is_ascii_alphabetic()
                    {
                        self.caps = c.is_ascii_uppercase() != modifiers.shift();
                    }
                    self.focus = 0;
                    if !self.secret.push(t) {
                        self.note = Some("That is as long as a password can be".into());
                    }
                }
            }
        }
        None
    }

    /// The wallpaper alone, for monitors that show nothing else.
    pub fn backdrop<'a, M: 'a>(&'a self) -> Element<'a, M> {
        let shade = if self.ui.dark {
            Color::from_rgba(0.0, 0.0, 0.0, 0.55)
        } else {
            Color::from_rgba(1.0, 1.0, 1.0, 0.45)
        };
        stack![
            image(self.wallpaper.clone())
                .content_fit(ContentFit::Cover)
                .width(Length::Fill)
                .height(Length::Fill),
            container(space())
                .width(Length::Fill)
                .height(Length::Fill)
                .style(move |_| container::background(shade)),
        ]
        .into()
    }

    /// Text and accent colours of this look.
    pub fn colours(&self) -> Colours {
        let ui = self.ui;
        let ink = if ui.dark {
            Color::from_rgb8(0xF3, 0xF7, 0xF5)
        } else {
            Color::from_rgb8(0x10, 0x1C, 0x18)
        };
        Colours {
            ink,
            soft: Color { a: 0.75, ..ink },
            surface: if ui.dark {
                Color::from_rgba(0.05, 0.08, 0.07, 0.78)
            } else {
                Color::from_rgba(1.0, 1.0, 1.0, 0.85)
            },
            card: if ui.dark {
                Color::from_rgb8(0x14, 0x1F, 0x1B)
            } else {
                Color::from_rgb8(0xFB, 0xFC, 0xFA)
            },
            accent: ui.accent(),
            on_accent: ui.on_accent(),
        }
    }

    /// The password box with its eye and arrow.
    pub fn field(&self) -> Element<'_, Message> {
        let Colours {
            ink,
            soft,
            surface,
            accent,
            ..
        } = self.colours();
        let typed: Element<'_, Message> = if self.secret.is_empty() {
            text(if self.checking {
                "Checking…".to_owned()
            } else {
                self.prompt.clone()
            })
            .size(16)
            .color(soft)
            .into()
        } else if self.revealed || self.visible {
            text(self.secret.as_str().to_owned())
                .size(16)
                .color(ink)
                .wrapping(text::Wrapping::None)
                .into()
        } else {
            row((0..self.secret.chars().min(DOTS)).map(|_| {
                container(space().width(8).height(8))
                    .style(move |_| container::background(ink).border(Border::default().rounded(4)))
                    .into()
            }))
            .spacing(4)
            .into()
        };
        let ring = move |on: bool| Border {
            color: if on { accent } else { Color { a: 0.25, ..ink } },
            width: if on { 2.0 } else { 1.0 },
            radius: 22.0.into(),
        };
        let small = move |content: Element<'static, Message>, message: Message, on: bool| {
            button(container(content).center(Length::Fill))
                .width(36)
                .height(36)
                .padding(0)
                .on_press(message)
                .style(move |_, status| button::Style {
                    background: (status == button::Status::Hovered)
                        .then_some(Background::Color(Color { a: 0.12, ..ink })),
                    border: Border {
                        color: if on { accent } else { Color::TRANSPARENT },
                        width: 2.0,
                        radius: 18.0.into(),
                    },
                    ..button::Style::default()
                })
        };
        let eye = if self.revealed { EYE_OFF } else { EYE };
        let focus = self.focus;
        container(
            row![
                container(typed).width(Length::Fill).clip(true),
                small(glyph::path_of(eye, 18.0, soft).into(), Message::Eye, focus == 1),
                small(
                    glyph::path_of(GO, 18.0, soft).into(),
                    Message::Act(Act::Submit),
                    false
                ),
            ]
            .spacing(2)
            .align_y(Alignment::Center),
        )
        .padding(iced::Padding {
            top: 4.0,
            bottom: 4.0,
            left: 18.0,
            right: 4.0,
        })
        .width(320)
        .height(46)
        .style(move |_| container::background(surface).border(ring(focus == 0)))
        .into()
    }

    /// The line under the field: the wait, the mistake or Caps Lock.
    pub fn line(&self) -> String {
        let left = self.wait.left(Instant::now());
        if left > 0 {
            format!(
                "{} Try again in {left} s",
                self.note.as_deref().map_or(String::new(), |n| format!("{n}."))
            )
        } else if let Some(note) = &self.note {
            note.clone()
        } else if self.caps {
            "Caps Lock is on".into()
        } else {
            String::new()
        }
    }

    fn chip(&self, label: String, message: Message, on: bool, filled: bool) -> Element<'_, Message> {
        let Colours {
            ink,
            surface,
            accent,
            on_accent,
            ..
        } = self.colours();
        button(text(label).size(14).color(if filled { on_accent } else { ink }))
            .padding([7, 16])
            .on_press(message)
            .style(move |_, status| button::Style {
                background: Some(Background::Color(if filled {
                    accent
                } else if status == button::Status::Hovered {
                    Color { a: 0.18, ..ink }
                } else {
                    surface
                })),
                border: Border {
                    color: if on { ink } else { Color { a: 0.15, ..ink } },
                    width: if on { 2.0 } else { 1.0 },
                    radius: 18.0.into(),
                },
                ..button::Style::default()
            })
            .into()
    }

    /// Button `i` of [`Screen::buttons`], marked when Tab is on it.
    pub fn button(&self, i: usize) -> Element<'_, Message> {
        let first = 2 + if self.people.len() > 1 {
            self.people.len()
        } else {
            0
        };
        self.chip(
            self.buttons.get(i).copied().unwrap_or_default().to_owned(),
            Message::Act(Act::Button(i)),
            self.focus == first + i,
            false,
        )
    }

    pub fn view(&self) -> Element<'_, Message> {
        let Colours {
            ink,
            soft,
            accent,
            on_accent,
            ..
        } = self.colours();
        let now = chrono::Local::now();
        let time = now.format(if self.h24 { "%H:%M" } else { "%-I:%M" });
        let clock = column![
            text(time.to_string()).size(96).color(ink).font(weight(Weight::Light)),
            text(now.format("%A, %-d %B").to_string()).size(22).color(soft),
        ]
        .align_x(Alignment::Center)
        .spacing(2);
        let clock = if self.news.is_empty() {
            clock
        } else {
            clock.push(text(self.news.clone()).size(15).color(ink))
        };

        let person = self.person().cloned().unwrap_or_default();
        let initial: String = person.shown().chars().take(1).flat_map(char::to_uppercase).collect();
        let picture: Element<'_, Message> = match &self.face {
            Some(handle) => image(handle.clone()).width(96).height(96).into(),
            None => container(text(initial).size(40).color(on_accent).font(weight(Weight::Semibold)))
                .center(96)
                .style(move |_| {
                    container::background(accent).border(Border::default().rounded(48))
                })
                .into(),
        };

        let mut middle = column![
            picture,
            text(person.shown().to_owned()).size(24).color(ink).font(weight(Weight::Semibold)),
            self.field(),
            text(self.line()).size(14).color(ink).height(22),
            text(self.layout.clone()).size(13).color(soft).height(20),
        ]
        .align_x(Alignment::Center)
        .spacing(12);

        if self.people.len() > 1 {
            let mut others = row![].spacing(8);
            for (i, p) in self.people.iter().enumerate() {
                others = others.push(self.chip(
                    p.shown().to_owned(),
                    Message::Act(Act::ChooseUser(i)),
                    self.focus == 2 + i,
                    i == self.chosen,
                ));
            }
            middle = middle.push(others.wrap());
        }
        let mut bottom = row![].spacing(10);
        for i in 0..self.buttons.len() {
            bottom = bottom.push(self.button(i));
        }

        let front = column![
            space().height(Length::FillPortion(2)),
            clock,
            space().height(Length::FillPortion(2)),
            middle,
            space().height(Length::FillPortion(3)),
            bottom,
            space().height(24),
        ]
        .width(Length::Fill)
        .align_x(Alignment::Center);
        stack![self.backdrop(), front].into()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Colours {
    pub ink: Color,
    pub soft: Color,
    pub surface: Color,
    /// Behind a window.
    pub card: Color,
    pub accent: Color,
    pub on_accent: Color,
}

/// The keyboard layout and Caps Lock, from the compositor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Keyboard {
    Layout(String),
    Caps(bool),
}

pub fn keyboard() -> iced::Subscription<Keyboard> {
    iced::Subscription::run(|| {
        let (mut send, receive) = iced::futures::channel::mpsc::channel(16);
        std::thread::spawn(move || {
            use nexus_ipc::{Client, Event, Reply, Request};
            let Ok(mut client) = Client::connect() else {
                return;
            };
            if let Ok(Reply::Stats { stats }) = client.request(&Request::Stats) {
                let _ = send.try_send(Keyboard::Layout(stats.layout));
                let _ = send.try_send(Keyboard::Caps(stats.caps));
            }
            if client.send(&Request::Subscribe).is_err() {
                return;
            }
            while let Ok(Some(line)) = client.line() {
                let news = match serde_json::from_str(&line) {
                    Ok(Event::Action { name, .. }) => name
                        .strip_prefix("layout-changed ")
                        .map(|n| Keyboard::Layout(n.to_owned())),
                    Ok(Event::Lock { caps: Some(on), .. }) => Some(Keyboard::Caps(on)),
                    _ => None,
                };
                if let Some(news) = news
                    && send.try_send(news).is_err_and(|e| e.is_disconnected())
                {
                    break;
                }
            }
        });
        receive
    })
}

/// Run `work` on its own thread and hand its result to the program.
pub fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> impl std::future::Future<Output = Option<T>> + Send {
    let (send, receive) = iced::futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let _ = send.send(work());
    });
    async { receive.await.ok() }
}

/// Seconds until the minute changes, for the clock.
pub fn to_next_minute() -> std::time::Duration {
    use chrono::Timelike;
    std::time::Duration::from_secs(60 - u64::from(chrono::Local::now().second().min(59)))
}

/// Ticks when the minute changes, and every second while `counting`.
pub fn ticks(counting: bool) -> iced::Subscription<()> {
    iced::Subscription::run_with(counting, |counting| {
        let counting = *counting;
        let (mut send, receive) = iced::futures::channel::mpsc::channel(1);
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(if counting {
                    std::time::Duration::from_millis(250)
                } else {
                    to_next_minute()
                });
                if let Err(err) = send.try_send(())
                    && err.is_disconnected()
                {
                    break;
                }
            }
        });
        receive
    })
}

/// Key presses, as [`Message::Key`].
pub fn keys(event: iced::Event) -> Option<Message> {
    match event {
        iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
            key,
            modifiers,
            text,
            ..
        }) => Some(Message::Key {
            key,
            modifiers,
            text: text.map(|t| t.to_string()),
        }),
        _ => None,
    }
}

fn wallpaper(choice: &str) -> image::Handle {
    // Large enough for a 2880 pixel wide panel.
    let (w, h) = (2880, 1800);
    match wall::render(choice, w, h).0 {
        Some(p) => image::Handle::from_rgba(w, h, p.take()),
        None => image::Handle::from_rgba(1, 1, vec![0x15, 0x3A, 0x30, 0xFF]),
    }
}

/// The picture at `path`, cut to a circle.
fn face(path: &std::path::Path) -> Option<image::Handle> {
    const SIZE: u32 = 192;
    let mut pixels = wall::picture(path, SIZE, SIZE).ok()?.take();
    let r = SIZE as f32 / 2.0;
    for (i, p) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = ((i as u32 % SIZE) as f32 + 0.5, (i as u32 / SIZE) as f32 + 0.5);
        let inside = (r - ((x - r).hypot(y - r))).clamp(0.0, 1.0);
        p[3] = (inside * 255.0) as u8;
    }
    Some(image::Handle::from_rgba(SIZE, SIZE, pixels))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen() -> Screen {
        Screen::new(&Look::default(), vec![Person::default()])
    }

    fn press(s: &mut Screen, named: Option<Named>, typed: &str) -> Option<Act> {
        s.update(Message::Key {
            key: named.map_or_else(|| Key::Character(typed.into()), Key::Named),
            modifiers: Modifiers::default(),
            text: named.is_none().then(|| typed.to_owned()),
        })
    }

    #[test]
    fn typing_submitting_and_the_wait() {
        let mut s = screen();
        assert_eq!(press(&mut s, Some(Named::Enter), ""), None, "empty");
        press(&mut s, None, "a");
        press(&mut s, None, "b");
        press(&mut s, Some(Named::Backspace), "");
        assert_eq!(s.secret.as_str(), "a");
        assert_eq!(press(&mut s, Some(Named::Enter), ""), Some(Act::Submit));
        assert_eq!(press(&mut s, Some(Named::Enter), ""), None, "one at a time");
        press(&mut s, None, "z");
        assert_eq!(s.secret.as_str(), "a", "no typing while checking");
        for _ in 0..3 {
            s.wrong("Wrong password");
        }
        assert!(s.secret.is_empty() && !s.open());
        press(&mut s, None, "a");
        assert!(s.secret.is_empty());
    }

    #[test]
    fn tab_reaches_the_eye_and_back() {
        let mut s = screen();
        press(&mut s, Some(Named::Tab), "");
        press(&mut s, Some(Named::Space), "");
        assert!(s.revealed);
        press(&mut s, None, "a");
        assert_eq!(s.focus, 0, "typing goes back to the field");
    }
}
