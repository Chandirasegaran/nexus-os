//! The one window the portal shows: "which screen or window?", or a yes or no.
//! Its argument is a [`Question`]; the answer is one line on standard output.

use iced::{
    Alignment, Element, Length, Subscription, Task, keyboard,
    keyboard::{Key, key::Named},
    widget::{Space, column, container, image, mouse_area, row, text},
    window,
};
use nexus_portal::{
    Answer, Question, Target,
    capture::{Client, Event},
};
use nexus_ui::{Kind, Ui, glyph, nav::Ring};
use std::{io::Write, sync::OnceLock, time::Duration};

const APP_ID: &str = "org.nexusos.portal";
const COLUMNS: usize = 3;
const THUMB: (u32, u32) = (184, 115);

static QUESTION: OnceLock<Question> = OnceLock::new();

#[derive(Debug, Clone)]
struct Item {
    target: Target,
    label: String,
}

#[derive(Debug, Clone)]
enum Message {
    Items(Vec<Item>),
    Picture(Target, image::Handle),
    Tab(usize),
    Pick(usize),
    Confirm,
    Cancel,
    Remember,
    Key(Key, keyboard::Modifiers),
    Look,
    Drag,
}

struct App {
    ui: Ui,
    reduce_motion: bool,
    question: Question,
    items: Vec<Item>,
    pictures: Vec<(Target, image::Handle)>,
    tab: usize,
    picked: Option<Target>,
    remember: bool,
    ring: Ring,
}

fn key(t: &Target) -> (&'static str, &str) {
    match t {
        Target::Screen { name } => ("screen", name),
        Target::Window { id, .. } => ("window", id),
    }
}

impl App {
    fn new() -> (Self, Task<Message>) {
        let question = QUESTION.get().cloned().unwrap_or(Question::Permission {
            name: String::new(),
            title: String::new(),
            subtitle: String::new(),
            body: String::new(),
            grant: "Allow".into(),
            deny: "Don't allow".into(),
        });
        let tab = usize::from(matches!(question, Question::Source { screens: false, .. }));
        let app = Self {
            ui: Ui::new(&nexus_config::load().settings.appearance),
            reduce_motion: nexus_config::load().settings.appearance.reduce_motion,
            question,
            items: Vec::new(),
            pictures: Vec::new(),
            tab,
            picked: None,
            remember: false,
            ring: Ring::default(),
        };
        (app, Task::none())
    }

    /// The items on the open tab.
    fn shown(&self) -> Vec<&Item> {
        self.items
            .iter()
            .filter(|i| matches!(i.target, Target::Window { .. }) == (self.tab == 1))
            .collect()
    }

    fn answer(&self, answer: &Answer) -> Task<Message> {
        if let Ok(line) = serde_json::to_string(answer) {
            let mut out = std::io::stdout();
            let _ = writeln!(out, "{line}");
            let _ = out.flush();
        }
        iced::exit()
    }

    fn confirm(&self) -> Task<Message> {
        match (&self.question, &self.picked) {
            (Question::Permission { .. }, _) => self.answer(&Answer::Yes),
            (Question::Source { .. }, Some(target)) => self.answer(&Answer::Source {
                target: target.clone(),
                remember: self.remember,
            }),
            _ => Task::none(),
        }
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Items(items) => {
                if !self
                    .picked
                    .as_ref()
                    .is_some_and(|p| items.iter().any(|i| key(&i.target) == key(p)))
                {
                    self.picked = None;
                }
                self.items = items;
                // With one screen there is nothing to choose between.
                if self.picked.is_none() && self.tab == 0 && self.shown().len() == 1 {
                    self.picked = self.shown().first().map(|i| i.target.clone());
                }
            }
            Message::Picture(target, picture) => {
                self.pictures.retain(|p| key(&p.0) != key(&target));
                self.pictures.push((target, picture));
            }
            Message::Tab(tab) => {
                self.tab = tab;
                self.picked = None;
                // The keyboard stays on the tab it chose.
                if self.ring.at.is_some() {
                    self.ring.at = Some(tab);
                }
            }
            Message::Pick(i) => self.picked = self.shown().get(i).map(|i| i.target.clone()),
            Message::Confirm => return self.confirm(),
            Message::Cancel => return iced::exit(),
            Message::Remember => self.remember = !self.remember,
            Message::Look => {
                let appearance = nexus_config::load().settings.appearance;
                self.ui = Ui::new(&appearance);
                self.reduce_motion = appearance.reduce_motion;
            }
            Message::Drag => return window::latest().and_then(window::drag),
            Message::Key(k, modifiers) => return self.key(&k, modifiers),
        }
        Task::none()
    }

    /// The things the keyboard can reach, in order.
    fn controls(&self) -> Vec<Message> {
        let mut all = Vec::new();
        match &self.question {
            Question::Permission { .. } => {}
            Question::Source {
                screens,
                windows,
                remember,
                ..
            } => {
                if *screens && *windows {
                    all.extend([Message::Tab(0), Message::Tab(1)]);
                }
                all.extend((0..self.shown().len()).map(Message::Pick));
                if *remember {
                    all.push(Message::Remember);
                }
            }
        }
        all.extend([Message::Cancel, Message::Confirm]);
        all
    }

    fn key(&mut self, k: &Key, modifiers: keyboard::Modifiers) -> Task<Message> {
        let controls = self.controls();
        match k {
            Key::Named(Named::Escape) => return iced::exit(),
            Key::Named(Named::Enter | Named::Space) => {
                let at = self.ring.at.and_then(|i| controls.get(i).cloned());
                return match at {
                    // On a picture, Enter is the choice itself.
                    Some(Message::Pick(i)) => {
                        self.picked = self.shown().get(i).map(|i| i.target.clone());
                        self.confirm()
                    }
                    Some(m) => self.update(m),
                    // Enter alone shares what is picked; a yes must be reached.
                    None if matches!(self.question, Question::Source { .. }) => self.confirm(),
                    None => Task::none(),
                };
            }
            _ => {
                self.ring.key(k, modifiers, controls.len(), 1);
                if let Some(Message::Pick(i)) = self.ring.at.and_then(|i| controls.get(i)) {
                    self.picked = self.shown().get(*i).map(|i| i.target.clone());
                }
            }
        }
        Task::none()
    }

    fn focused(&self, message: &Message) -> bool {
        let controls = self.controls();
        self.ring.at.and_then(|i| controls.get(i)).is_some_and(|m| {
            std::mem::discriminant(m) == std::mem::discriminant(message)
                && match (m, message) {
                    (Message::Pick(a), Message::Pick(b)) | (Message::Tab(a), Message::Tab(b)) => {
                        a == b
                    }
                    _ => true,
                }
        })
    }

    fn header<'a>(&'a self, title: &'a str) -> Element<'a, Message> {
        let ui = self.ui;
        let mut bar = row![text(title).size(15).font(nexus_ui::bold()).color(ui.ink())]
            .spacing(14)
            .align_y(Alignment::Center);
        if matches!(
            self.question,
            Question::Source {
                screens: true,
                windows: true,
                ..
            }
        ) {
            let focused = (0..2).find(|i| self.focused(&Message::Tab(*i)));
            bar = bar.push(ui.segmented(&["Screens", "Windows"], self.tab, Message::Tab, focused));
        }
        bar = bar.push(
            mouse_area(Space::new().width(Length::Fill).height(Length::Fill))
                .on_press(Message::Drag),
        );
        bar = bar.push(ui.icon_button(
            glyph::line(glyph::CLOSE, 16.0, ui.ink()),
            Some(Message::Cancel),
            false,
            false,
        ));
        container(bar.padding([0, 8]).height(44))
            .padding(iced::Padding {
                left: 8.0,
                ..iced::Padding::ZERO
            })
            .width(Length::Fill)
            .into()
    }

    fn tile<'a>(&'a self, i: usize, item: &'a Item) -> Element<'a, Message> {
        let ui = self.ui;
        let picked = self
            .picked
            .as_ref()
            .is_some_and(|p| key(p) == key(&item.target));
        let picture: Element<'a, Message> = match self
            .pictures
            .iter()
            .find(|p| key(&p.0) == key(&item.target))
        {
            Some((_, handle)) => image(handle.clone()).into(),
            None => glyph::line(glyph::MONITOR, 32.0, ui.mute()).into(),
        };
        let label = text(&item.label)
            .size(13)
            .wrapping(text::Wrapping::None)
            .color(if picked { ui.on_accent() } else { ui.ink() });
        let content = column![
            container(picture)
                .center_x(THUMB.0 as f32)
                .center_y(THUMB.1 as f32),
            container(label)
                .center_x(THUMB.0 as f32)
                .height(18)
                .clip(true),
        ]
        .spacing(6);
        ui.tile_button(
            content,
            Some(Message::Pick(i)),
            picked,
            self.focused(&Message::Pick(i)),
        )
        .padding(6)
        .into()
    }

    /// What the window shows. The layer around it keeps clicks where they were made.
    fn view(&self) -> Element<'_, Message> {
        nexus_ui::steady(nexus_ui::glide(self.parts(), self.reduce_motion))
    }

    fn parts(&self) -> Element<'_, Message> {
        let ui = self.ui;
        let button = |label: &'static str, kind, message: Message, enabled: bool| {
            let focused = self.focused(&message);
            ui.button(label, kind, enabled.then_some(message), focused)
        };
        let content: Element<'_, Message> = match &self.question {
            Question::Permission {
                title,
                subtitle,
                body,
                grant,
                deny,
                ..
            } => {
                let cancel = self.focused(&Message::Cancel);
                let yes = self.focused(&Message::Confirm);
                column![
                    self.header(title),
                    container(
                        column![
                            text(subtitle).size(14).color(ui.ink()),
                            ui.muted(body.as_str()),
                        ]
                        .spacing(8)
                    )
                    .padding([4, 20])
                    .height(Length::Fill),
                    row![
                        Space::new().width(Length::Fill),
                        ui.button(deny.as_str(), Kind::Plain, Some(Message::Cancel), cancel),
                        ui.button(grant.as_str(), Kind::Solid, Some(Message::Confirm), yes),
                    ]
                    .spacing(8)
                    .padding(16),
                ]
                .into()
            }
            Question::Source {
                name,
                remember,
                picture,
                ..
            } => {
                let title = if *picture {
                    "Take a picture"
                } else {
                    "Share your screen"
                };
                let asks = if *picture {
                    format!("{name} asks for a picture. Choose what is in it.")
                } else {
                    format!("{name} asks to see your screen. Choose what to share.")
                };
                let shown = self.shown();
                let mut grid = column![].spacing(8);
                for (r, chunk) in shown.chunks(COLUMNS).enumerate() {
                    let mut line = row![].spacing(8);
                    for (c, item) in chunk.iter().enumerate() {
                        line = line.push(self.tile(r * COLUMNS + c, item));
                    }
                    grid = grid.push(line);
                }
                let list: Element<'_, Message> = if shown.is_empty() {
                    container(ui.muted(if self.tab == 1 {
                        "No windows are open."
                    } else {
                        "No screen found."
                    }))
                    .center(Length::Fill)
                    .into()
                } else {
                    // In the middle while they fit, scrolling when they do not.
                    container(ui.scroll(container(grid).center_x(Length::Fill)))
                        .center_y(Length::Fill)
                        .into()
                };
                let mut bottom = row![].spacing(8).align_y(Alignment::Center);
                if *remember {
                    bottom = bottom
                        .push(ui.toggle(
                            self.remember,
                            Some(Message::Remember),
                            self.focused(&Message::Remember),
                        ))
                        .push(ui.muted("Don't ask again"));
                }
                bottom = bottom
                    .push(Space::new().width(Length::Fill))
                    .push(button("Cancel", Kind::Plain, Message::Cancel, true))
                    .push(button(
                        if *picture { "Take" } else { "Share" },
                        Kind::Solid,
                        Message::Confirm,
                        self.picked.is_some(),
                    ));
                column![
                    self.header(title),
                    container(ui.muted(asks)).padding([2, 20]),
                    container(list).padding([10, 12]).height(Length::Fill),
                    bottom.padding(16),
                ]
                .into()
            }
        };
        container(content)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| container::Style {
                background: Some(ui.surface().into()),
                ..container::Style::default()
            })
            .into()
    }

    fn subscription(&self) -> Subscription<Message> {
        let keys = keyboard::listen().filter_map(|e| match e {
            keyboard::Event::KeyPressed { key, modifiers, .. } => {
                Some(Message::Key(key, modifiers))
            }
            _ => None,
        });
        let mut all = vec![keys, Subscription::run(settings_changes)];
        if matches!(self.question, Question::Source { .. }) {
            all.push(Subscription::run(previews));
        }
        Subscription::batch(all)
    }
}

fn settings_changes() -> impl iced::futures::Stream<Item = Message> {
    use iced::futures::{SinkExt, channel::mpsc::Sender};
    iced::stream::channel(4, async move |mut out: Sender<Message>| {
        let (tx, mut rx) = iced::futures::channel::mpsc::unbounded();
        let _ = nexus_config::watch(move || {
            let _ = tx.unbounded_send(());
        });
        while iced::futures::StreamExt::next(&mut rx).await.is_some() {
            if out.send(Message::Look).await.is_err() {
                return;
            }
        }
        std::future::pending::<()>().await;
    })
}

/// The list of screens and windows and their pictures, from a thread of their
/// own: a new picture only when something changed, and no more than a few a
/// second.
fn previews() -> impl iced::futures::Stream<Item = Message> {
    use iced::futures::{SinkExt, StreamExt, channel::mpsc};
    iced::stream::channel(32, async move |mut out: mpsc::Sender<Message>| {
        let (tx, mut rx) = mpsc::unbounded();
        std::thread::spawn(move || {
            if let Err(err) = watch_sources(&|m| tx.unbounded_send(m).is_ok()) {
                eprintln!("no previews: {err}");
            }
        });
        while let Some(message) = rx.next().await {
            if out.send(message).await.is_err() {
                return;
            }
        }
        std::future::pending::<()>().await;
    })
}

fn watch_sources(send: &dyn Fn(Message) -> bool) -> nexus_portal::capture::Result<()> {
    let question = QUESTION.get().ok_or("no question")?;
    let Question::Source {
        screens, windows, ..
    } = question
    else {
        return Ok(());
    };
    let dirs = nexus_launcher::data_dirs();
    let mut client = Client::connect()?;
    let mut streams: Vec<(usize, Target)> = Vec::new();
    let mut listed = true;
    loop {
        if std::mem::take(&mut listed) {
            let mut items = Vec::new();
            if *screens {
                let all = client.screens();
                let many = all.len() > 1;
                for (n, s) in all.into_iter().enumerate() {
                    items.push(Item {
                        label: if many {
                            format!("Screen {} ({})", n + 1, s.name)
                        } else {
                            "Whole screen".into()
                        },
                        target: Target::Screen { name: s.name },
                    });
                }
            }
            if *windows {
                for w in client.windows().into_iter().filter(|w| w.app_id != APP_ID) {
                    let app = nexus_launcher::app_of(&dirs, &w.app_id)
                        .map_or_else(|| w.app_id.clone(), |a| a.1.name);
                    items.push(Item {
                        label: if w.title.is_empty() {
                            app
                        } else {
                            w.title.clone()
                        },
                        target: Target::Window {
                            id: w.id,
                            app_id: w.app_id,
                            title: w.title,
                        },
                    });
                }
            }
            for item in &items {
                if !streams.iter().any(|s| key(&s.1) == key(&item.target))
                    && let Ok(stream) = client.open(&item.target, false)
                {
                    client.request(stream);
                    streams.push((stream, item.target.clone()));
                }
            }
            streams.retain(|(stream, target)| {
                let keep = items.iter().any(|i| key(&i.target) == key(target));
                if !keep {
                    client.close(*stream);
                }
                keep
            });
            if !send(Message::Items(items)) {
                return Ok(());
            }
        }
        let mut ready = Vec::new();
        for event in client.wait(None)? {
            match event {
                Event::Ready(i) => ready.push(i),
                Event::Windows | Event::Stopped(_) => listed = true,
                Event::Cancelled => return Ok(()),
            }
        }
        for &i in &ready {
            let Some((_, target)) = streams.iter().find(|s| s.0 == i) else {
                continue;
            };
            if let Some((w, h, bgrx)) = client.picture(i)
                && !send(Message::Picture(
                    target.clone(),
                    thumbnail(w as u32, h as u32, bgrx),
                ))
            {
                return Ok(());
            }
        }
        if !ready.is_empty() {
            // Changes come as fast as the screen draws; a preview need not.
            std::thread::sleep(Duration::from_millis(400));
            for i in ready {
                client.request(i);
            }
        }
    }
}

/// Shrink to fit [`THUMB`], each pixel the average of the block it stands for.
fn thumbnail(w: u32, h: u32, bgrx: &[u8]) -> image::Handle {
    let scale = (f64::from(THUMB.0) / f64::from(w))
        .min(f64::from(THUMB.1) / f64::from(h))
        .min(1.0);
    let tw = ((f64::from(w) * scale) as u32).max(1);
    let th = ((f64::from(h) * scale) as u32).max(1);
    let mut out = Vec::with_capacity((tw * th * 4) as usize);
    for y in 0..th {
        for x in 0..tw {
            let (x0, x1) = (x * w / tw, ((x + 1) * w / tw).max(x * w / tw + 1));
            let (y0, y1) = (y * h / th, ((y + 1) * h / th).max(y * h / th + 1));
            let mut sum = [0u32; 3];
            for yy in y0..y1 {
                for xx in x0..x1 {
                    let at = ((yy * w + xx) * 4) as usize;
                    for (c, v) in sum.iter_mut().enumerate() {
                        *v += u32::from(bgrx[at + c]);
                    }
                }
            }
            let n = (x1 - x0) * (y1 - y0);
            out.extend([
                (sum[2] / n) as u8,
                (sum[1] / n) as u8,
                (sum[0] / n) as u8,
                255,
            ]);
        }
    }
    image::Handle::from_rgba(tw, th, out)
}

fn main() -> iced::Result {
    let Some(question) = std::env::args()
        .nth(1)
        .and_then(|a| serde_json::from_str::<Question>(&a).ok())
    else {
        eprintln!("this window is opened by the desktop portal");
        std::process::exit(2);
    };
    let size = match question {
        Question::Source { .. } => iced::Size::new(640.0, 460.0),
        Question::Permission { .. } => iced::Size::new(440.0, 220.0),
    };
    let _ = QUESTION.set(question);
    let settings = window::Settings {
        size,
        min_size: Some(size),
        position: window::Position::Centered,
        decorations: false,
        platform_specific: window::settings::PlatformSpecific {
            application_id: APP_ID.into(),
            ..Default::default()
        },
        ..Default::default()
    };
    iced::application(App::new, App::update, App::view)
        .subscription(App::subscription)
        .window(settings)
        .title("Share your screen")
        .default_font(nexus_ui::ui_font())
        .font(nexus_ui::FONT_UI)
        .run()
}
