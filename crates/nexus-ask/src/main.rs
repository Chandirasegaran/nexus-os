//! `nexus-ask`: the password window for administrator actions. `nexus-comp`
//! starts it, and only its window is shown as the secure prompt.

mod agent;
mod helper;

use agent::{Ask, News, Reply};
use helper::Outcome;
use iced::{
    Alignment, Border, Element, Length, Subscription, Task,
    font::Weight,
    keyboard::{Key, key::Named},
    widget::{column, container, row, space, text},
    window,
};
use iced_layershell::{
    reexport::{Anchor, KeyboardInteractivity, Layer, NewLayerShellSettings},
    settings::{LayerShellSettings, Settings, StartMode},
    to_layer_message,
};
use nexus_auth::{
    look::Look,
    secret::Secret,
    ui::{self, Act, Keyboard, Person, Screen},
    user,
};
use nexus_ui::{icons::Icons, weight};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

const SIZE: (u32, u32) = (460, 440);
const CANCEL: usize = 0;
const DETAILS: usize = 1;
const BLOCK: usize = 2;

type Receiver = iced::futures::channel::mpsc::UnboundedReceiver<News>;
static NEWS: OnceLock<Mutex<Option<Receiver>>> = OnceLock::new();

#[to_layer_message(multi)]
#[derive(Debug, Clone)]
enum Message {
    Agent(News),
    Screen(ui::Message),
    Keyboard(Keyboard),
    Pasted(Option<String>),
    Checked(Option<(String, Outcome)>),
    Leave,
    Tick,
}

/// How often a program has been cancelled.
#[derive(Default)]
struct Refused {
    count: u32,
    last: Option<Instant>,
    blocked: bool,
}

/// Programs remembered over a restart.
const KEPT: usize = 16;
/// Time for polkit's answer to leave before this program ends.
const LEAVE_AFTER: Duration = Duration::from_millis(400);

/// The cancelled programs as one line, so that a restart does not forget them.
fn pack(refused: &HashMap<String, Refused>, now: Instant) -> String {
    let mut all: Vec<_> = refused
        .iter()
        .filter(|(_, r)| r.count > 0 || r.blocked)
        .collect();
    // Blocked ones first, then the latest.
    all.sort_by_key(|(_, r)| {
        (
            !r.blocked,
            r.last.map_or(u128::MAX, |t| (now - t).as_millis()),
        )
    });
    all.iter()
        .take(KEPT)
        .map(|(program, r)| {
            let ago = r
                .last
                .map_or(u128::from(u64::MAX), |t| (now - t).as_millis());
            format!(
                "{} {} {ago} {}",
                r.count,
                u8::from(r.blocked),
                plain(program, 500)
            )
        })
        .collect::<Vec<_>>()
        .join("\u{1f}")
}

fn unpack(line: &str, now: Instant) -> HashMap<String, Refused> {
    line.split('\u{1f}')
        .filter_map(|entry| {
            let mut f = entry.splitn(4, ' ');
            let count = f.next()?.parse().ok()?;
            let blocked = f.next()? == "1";
            let ago = Duration::from_millis(f.next()?.parse().ok()?);
            let refused = Refused {
                count,
                blocked,
                last: now.checked_sub(ago),
            };
            Some((f.next()?.to_owned(), refused))
        })
        .collect()
}

#[derive(Default)]
struct Asker {
    queue: VecDeque<(Ask, Reply)>,
    window: Option<window::Id>,
    screen: Option<Screen>,
    /// Account whose password is asked, and the program that asks.
    account: String,
    program: String,
    /// The path is what the program says about itself.
    claimed: bool,
    details: bool,
    icons: Icons,
    refused: HashMap<String, Refused>,
    /// Something was typed. Copies of it may be left in the memory of the
    /// drawing code, so this program ends once no window is open.
    typed: bool,
}

/// The program behind a request: its file if we may see it, else the name it
/// gives itself.
fn program(ask: &Ask) -> (String, bool) {
    let pid = ask
        .details
        .get("polkit.subject-pid")
        .or_else(|| ask.details.get("polkit.caller-pid"))
        .and_then(|p| p.parse::<u32>().ok());
    let Some(pid) = pid else {
        return (String::new(), false);
    };
    if let Ok(path) = std::fs::read_link(format!("/proc/{pid}/exe")) {
        return (path.to_string_lossy().into_owned(), false);
    }
    let line = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    let first = line.split(|b| *b == 0).next().unwrap_or_default();
    (
        String::from_utf8_lossy(first).chars().take(200).collect(),
        true,
    )
}

/// Text from outside, on one line and not too long.
fn plain(text: &str, limit: usize) -> String {
    let mut out: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(limit)
        .collect();
    if text.chars().count() > limit {
        out.push('…');
    }
    out
}

impl Asker {
    fn begin(&mut self, ask: Ask, reply: Reply) -> Task<Message> {
        let refused = self.refused.entry(program(&ask).0).or_default();
        // Blocked, or asking again straight after a cancel.
        if refused.blocked
            || refused
                .last
                .is_some_and(|t| t.elapsed() < Duration::from_secs(1))
        {
            agent::reply(&reply, false);
            return Task::none();
        }
        self.queue.push_back((ask, reply));
        if self.queue.len() == 1 {
            self.show()
        } else {
            Task::none()
        }
    }

    /// Open the window for the first request, or close it when none is left.
    fn show(&mut self) -> Task<Message> {
        let Some((ask, _)) = self.queue.front() else {
            self.screen = None;
            let Some(id) = self.window.take() else {
                return Task::none();
            };
            let close = Task::done(Message::RemoveWindow(id));
            if !self.typed {
                return close;
            }
            let leave = Task::perform(ui::blocking(|| std::thread::sleep(LEAVE_AFTER)), |_| {
                Message::Leave
            });
            return Task::batch([close, leave]);
        };
        let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
        let me = user::current(&passwd).map(|u| u.uid);
        let people = user::people(&passwd);
        // The person at the screen if polkit accepts them, else another admin.
        let uid = me
            .filter(|uid| ask.uids.contains(uid))
            .or_else(|| ask.uids.first().copied());
        let account = people
            .iter()
            .find(|u| Some(u.uid) == uid)
            .map(|u| u.name.clone())
            .or_else(|| (uid == Some(0)).then(|| "root".to_owned()))
            .unwrap_or_default();
        (self.program, self.claimed) = program(ask);
        self.account = account.clone();
        // The icon that goes with the program's name, where there is one.
        let name = self
            .program
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_owned();
        self.icons.set_dark(Look::own().dark);
        self.icons.learn(&name, &name);
        self.details = false;
        let mut screen = Screen::new(
            &Look::own(),
            vec![Person {
                name: account,
                full_name: String::new(),
            }],
        );
        screen.buttons = vec!["Cancel", "Details"];
        if self
            .refused
            .get(&self.program)
            .is_some_and(|r| r.count >= 3)
        {
            screen.buttons.push("Block for now");
        }
        screen.prompt = format!("Password of {}", self.account);
        self.screen = Some(screen);
        if self.window.is_some() {
            return Task::none();
        }
        let id = window::Id::unique();
        self.window = Some(id);
        Task::done(Message::NewLayerShell {
            id,
            settings: NewLayerShellSettings {
                size: Some(SIZE),
                layer: Layer::Overlay,
                anchor: Anchor::empty(),
                keyboard_interactivity: KeyboardInteractivity::Exclusive,
                exclusive_zone: Some(-1),
                namespace: Some("nexus-ask".into()),
                ..NewLayerShellSettings::default()
            },
        })
    }

    fn finish(&mut self, yes: bool) -> Task<Message> {
        if let Some((_, reply)) = self.queue.pop_front() {
            agent::reply(&reply, yes);
        }
        self.show()
    }

    fn cancel(&mut self, block: bool) -> Task<Message> {
        let refused = self.refused.entry(self.program.clone()).or_default();
        refused.count += 1;
        refused.last = Some(Instant::now());
        refused.blocked |= block;
        self.finish(false)
    }

    fn check(&mut self) -> Task<Message> {
        let (Some(screen), Some((ask, _))) = (&mut self.screen, self.queue.front()) else {
            return Task::none();
        };
        let password: Secret = std::mem::take(&mut screen.secret);
        let (account, cookie) = (self.account.clone(), ask.cookie.clone());
        Task::perform(
            ui::blocking(move || {
                let outcome = helper::run(&account, &cookie, &password);
                (cookie, outcome)
            }),
            Message::Checked,
        )
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Agent(News::Begin(ask, reply)) => return self.begin(ask, reply),
            Message::Agent(News::Cancel(cookie)) => {
                let front = self.queue.front().is_some_and(|q| q.0.cookie == cookie);
                if front {
                    return self.finish(false);
                }
                self.queue.retain(|(ask, reply)| {
                    let keep = ask.cookie != cookie;
                    if !keep {
                        agent::reply(reply, false);
                    }
                    keep
                });
            }
            Message::Screen(m) => {
                if let ui::Message::Key { key, modifiers, .. } = &m {
                    match key.as_ref() {
                        Key::Named(Named::Escape) => return self.cancel(false),
                        Key::Character("v") if modifiers.control() => {
                            return iced::clipboard::read().map(Message::Pasted);
                        }
                        _ => {}
                    }
                }
                let Some(screen) = &mut self.screen else {
                    return Task::none();
                };
                let act = screen.update(m);
                self.typed |= !screen.secret.is_empty();
                match act {
                    Some(Act::Submit) => return self.check(),
                    Some(Act::Button(CANCEL)) => return self.cancel(false),
                    Some(Act::Button(DETAILS)) => self.details = !self.details,
                    Some(Act::Button(BLOCK)) => return self.cancel(true),
                    _ => {}
                }
            }
            Message::Pasted(Some(pasted)) => {
                if let Some(screen) = &mut self.screen
                    && screen.open()
                {
                    screen.secret.push(pasted.trim_end_matches(['\n', '\r']));
                    self.typed = true;
                }
            }
            Message::Keyboard(news) => {
                if let Some(screen) = &mut self.screen {
                    screen.keyboard(news);
                }
            }
            Message::Checked(Some((cookie, outcome))) => {
                // An answer for a request that has gone is dropped.
                if self.queue.front().is_some_and(|q| q.0.cookie == cookie) {
                    match outcome {
                        Outcome::Yes => {
                            self.refused.remove(&self.program);
                            return self.finish(true);
                        }
                        Outcome::No(why) => {
                            if let Some(screen) = &mut self.screen {
                                screen.wrong(&why);
                            }
                        }
                    }
                }
            }
            Message::Checked(None) => return self.cancel(false),
            // A new request may have come in the meantime: then later.
            Message::Leave if self.queue.is_empty() => {
                nexus_auth::keep(&pack(&self.refused, Instant::now()));
                std::process::exit(0);
            }
            _ => {}
        }
        Task::none()
    }

    /// What the window shows. The layer around it keeps clicks where they were made.
    fn view(&self, _: window::Id) -> Element<'_, Message> {
        nexus_ui::steady(self.parts())
    }

    fn parts(&self) -> Element<'_, Message> {
        let (Some(screen), Some((ask, _))) = (&self.screen, self.queue.front()) else {
            return space().into();
        };
        let c = screen.colours();
        let small = |t: String| text(t).size(13).color(c.soft);
        let mut content = column![
            text("Administrator password").size(13).color(c.soft),
            text(plain(&ask.message, 200))
                .size(18)
                .color(c.ink)
                .font(weight(Weight::Semibold))
                .width(Length::Fill),
        ]
        .spacing(8)
        .align_x(Alignment::Start);
        if !self.program.is_empty() {
            let label = if self.claimed {
                "Asked by (its own words)"
            } else {
                "Asked by"
            };
            let name = self.program.rsplit('/').next().unwrap_or_default();
            content = content.push(
                row![
                    self.icons.get(name).view(24.0, 1.0),
                    small(format!("{label}: {}", plain(&self.program, 90))).width(Length::Fill),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        content = content.push(small(format!("Account: {}", self.account)));
        if self.details {
            content = content.push(small(format!("Action: {}", plain(&ask.action, 120))));
            if let Some(command) = ask.details.get("command_line") {
                content = content.push(small(format!(
                    "The program says it will run: {}",
                    plain(command, 160)
                )));
            }
        }
        let buttons = (0..screen.buttons.len()).fold(row![].spacing(10), |r, i| {
            r.push(screen.button(i).map(Message::Screen))
        });
        let card = column![
            content,
            space().height(Length::Fill),
            container(screen.field().map(Message::Screen)).center_x(Length::Fill),
            container(text(screen.line()).size(14).color(c.ink).height(20)).center_x(Length::Fill),
            row![space().width(Length::Fill), buttons],
        ]
        .spacing(10);
        container(card)
            .padding(24)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| {
                container::background(c.card).border(Border {
                    color: c.accent,
                    width: 1.0,
                    radius: 16.0.into(),
                })
            })
            .into()
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut all = vec![
            Subscription::run(|| {
                NEWS.get()
                    .and_then(|m| m.lock().ok()?.take())
                    .unwrap_or_else(|| iced::futures::channel::mpsc::unbounded().1)
            })
            .map(Message::Agent),
        ];
        // Nothing wakes while no window is open.
        if let Some(screen) = &self.screen {
            all.push(iced::event::listen_with(|event, _, _| {
                ui::keys(event).map(Message::Screen)
            }));
            all.push(ui::keyboard().map(Message::Keyboard));
            if !screen.open() {
                all.push(ui::ticks(true).map(|()| Message::Tick));
            }
        }
        Subscription::batch(all)
    }
}

fn demo(send: &iced::futures::channel::mpsc::UnboundedSender<News>) {
    let (yes, _) = iced::futures::channel::oneshot::channel();
    let _ = send.unbounded_send(News::Begin(
        Ask {
            action: "org.freedesktop.policykit.exec".into(),
            message: "Authentication is needed to run `/usr/bin/true' as the super user".into(),
            details: HashMap::from([("polkit.subject-pid".into(), std::process::id().to_string())]),
            cookie: "demo".into(),
            uids: vec![0],
        },
        std::sync::Arc::new(Mutex::new(Some(yes))),
    ));
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    nexus_auth::private_memory();
    let (send, receive) = iced::futures::channel::mpsc::unbounded();
    // For screen pictures and the compositor's tests: one made-up request, and
    // no registering with polkit.
    let _connection = if std::env::var_os("NEXUS_ASK_DEMO").is_some() {
        demo(&send);
        None
    } else {
        Some(agent::register(send.clone())?)
    };
    let _ = NEWS.set(Mutex::new(Some(receive)));
    iced_layershell::daemon(
        || Asker {
            refused: unpack(&nexus_auth::kept(), Instant::now()),
            ..Asker::default()
        },
        || "nexus-ask".to_owned(),
        Asker::update,
        Asker::view,
    )
    .subscription(Asker::subscription)
    .style(|_: &Asker, _: &iced::Theme| iced::theme::Style {
        background_color: iced::Color::TRANSPARENT,
        text_color: iced::Color::WHITE,
    })
    .settings(Settings {
        layer_settings: LayerShellSettings {
            start_mode: StartMode::Background,
            ..LayerShellSettings::default()
        },
        fonts: vec![nexus_ui::FONT_UI.into()],
        default_font: nexus_ui::ui_font(),
        antialiasing: true,
        ..Settings::default()
    })
    .run()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_programs_are_remembered_over_a_restart() {
        let now = Instant::now();
        let mut refused = HashMap::new();
        refused.insert(
            "/usr/bin/a b".to_owned(),
            Refused {
                count: 3,
                last: Some(now),
                blocked: true,
            },
        );
        refused.insert("ran".to_owned(), Refused::default());
        let line = pack(&refused, now);
        assert!(!line.contains('\n'));
        let again = unpack(&line, now);
        assert_eq!(again.len(), 1);
        let r = &again["/usr/bin/a b"];
        assert!(r.blocked && r.count == 3 && r.last == Some(now));
        assert!(unpack("rubbish", now).is_empty() && unpack("", now).is_empty());
    }
}
