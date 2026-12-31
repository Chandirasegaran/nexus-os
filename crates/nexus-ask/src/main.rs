//! `nexus-ask`: the password window for administrator actions. `nexus-comp`
//! starts it, and only its window is shown as the secure prompt.

mod agent;
mod helper;
mod names;

use agent::{Ask, News, Reply};
use helper::{Finger, Outcome, Waiting};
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
    face,
    look::Look,
    pin,
    secret::Secret,
    ui::{self, Act, Keyboard, Person, Screen},
    user,
};
use nexus_ui::{glyph, icons::Icons, weight};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

/// The most room the card may take; it is only as tall as what it says.
const SIZE: (u32, u32) = (460, 480);
/// A fingerprint, as on the lock screen but with fewer ridges.
const FINGER: &str = "M12 11.500v2c0 3 .600 5 1.500 7M9.300 18c-.500-2-.700-3.500-.700-6a3.400 3.400 0 0 1 6.800 0v1c0 2.500 .600 4.300 1.500 6M6 17.500c-.800-2-1-3.700-1-5.500a7 7 0 0 1 11-5.700M18.300 9.300c.500 1 .700 1.800 .700 2.700 0 1.800 .200 3 .800 4.500M7 3.600a10 10 0 0 1 10 0";
const DETAILS: &str = "Details";
const LESS: &str = "Less";
const BLOCK: &str = "Block for now";
const CANCEL: &str = "Cancel";
const ALLOW: &str = "Allow";
const FACE: &str = "Use face unlock";
/// Adding or allowing a face or a finger takes the password and nothing else:
/// with the PIN, someone who saw it could leave their own finger behind.
const PASSWORD_ONLY: [&str; 2] = ["org.nexusos.face.", "net.reactivated.fprint.device.enroll"];

fn password_only(action: &str) -> bool {
    PASSWORD_ONLY.iter().any(|p| action.starts_with(p))
}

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
    /// The camera, for the request with this cookie.
    Faced(Option<(String, Outcome)>),
    /// The fingerprint reader, for the request with this cookie.
    Finger(String, Finger),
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
    /// The installed application this program is, by name.
    app: Option<String>,
    details: bool,
    /// What the reader last said, and the helper that asks it.
    finger: Option<Finger>,
    waiting: Waiting,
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

/// Text from outside, on one line, in the order it was written and not too long.
fn plain(text: &str, limit: usize) -> String {
    // Signs that draw what follows in another order, or start a new line.
    let hides =
        |c: char| c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    let mut out: String = text
        .chars()
        .map(|c| if hides(c) { ' ' } else { c })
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
        self.waiting.end();
        self.finger = None;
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
        // Its name and icon as an application, only if the system knows it.
        let app = (!self.claimed)
            .then(|| names::application(&self.program))
            .flatten();
        let icon = app.as_ref().map_or("", |a| a.icon.as_str());
        self.icons.set_dark(Look::own().dark);
        self.icons.learn(&self.program, icon);
        self.app = app.map(|a| a.name);
        self.details = false;
        let mut screen = Screen::new(
            &Look::own(),
            vec![Person {
                name: account,
                full_name: String::new(),
            }],
        );
        screen.buttons = vec![DETAILS, CANCEL, ALLOW];
        screen.main = Some(ALLOW);
        screen.wide = true;
        if self
            .refused
            .get(&self.program)
            .is_some_and(|r| r.count >= 3)
        {
            screen.buttons.insert(1, BLOCK);
        }
        screen.prompt = format!("Password of {}", self.account);
        let password_only = password_only(&ask.action);
        if !password_only {
            // The service answers only about the person who asks.
            screen.offer(pin::offer(&self.account));
            // A button and no more: nothing is allowed by merely sitting here.
            let status = face::status(std::path::Path::new(face::SOCKET), &self.account);
            if status.enrolled && status.admin {
                screen.buttons.insert(1, FACE);
            }
        }
        self.screen = Some(screen);
        let cookie = ask.cookie.clone();
        self.waiting = Waiting::default();
        let reader = if password_only {
            Task::none()
        } else {
            self.reader(cookie)
        };
        if self.window.is_some() {
            return reader;
        }
        let id = window::Id::unique();
        self.window = Some(id);
        let open = Task::done(Message::NewLayerShell {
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
        });
        Task::batch([open, reader])
    }

    /// Let the person use the fingerprint reader instead of typing.
    fn reader(&self, cookie: String) -> Task<Message> {
        let (account, waiting) = (self.account.clone(), self.waiting.clone());
        let (send, receive) = iced::futures::channel::mpsc::unbounded();
        std::thread::spawn(move || {
            let tell = |f| {
                let _ = send.unbounded_send(Message::Finger(cookie.clone(), f));
            };
            // Three misses for the whole window, however often it is asked.
            let mut misses = 0;
            loop {
                let end = helper::finger(&account, &cookie, &waiting, |f| {
                    misses += u8::from(f == Finger::Missed);
                    tell(f);
                });
                if end != Finger::Again || misses >= 3 {
                    return tell(if end == Finger::Again {
                        Finger::Over
                    } else {
                        end
                    });
                }
            }
        });
        Task::run(receive, |m| m)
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
        let password: Secret = screen.take_secret();
        let (account, cookie) = (self.account.clone(), ask.cookie.clone());
        Task::perform(
            ui::blocking(move || {
                let outcome = helper::run(&account, &cookie, &password);
                (cookie, outcome)
            }),
            Message::Checked,
        )
    }

    /// The camera, asked by the button: a conversation of its own, as the
    /// fingerprint reader has.
    fn look(&mut self) -> Task<Message> {
        let (Some(screen), Some((ask, _))) = (&mut self.screen, self.queue.front()) else {
            return Task::none();
        };
        screen.note = Some("Looking for you\u{2026}".into());
        let (account, cookie) = (self.account.clone(), ask.cookie.clone());
        Task::perform(
            ui::blocking(move || {
                let outcome = helper::run(&account, &cookie, &Secret::face());
                (cookie, outcome)
            }),
            Message::Faced,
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
                let mut act = screen.update(m);
                let pressed = match act {
                    Some(Act::Button(i)) => screen.buttons.get(i).copied(),
                    _ => None,
                };
                if pressed == Some(ALLOW) {
                    // Nothing happens while the field is empty.
                    act = screen.update(ui::Message::Act(Act::Submit));
                }
                self.typed |= !screen.secret.is_empty();
                match act {
                    Some(Act::Submit) => return self.check(),
                    Some(Act::Button(_)) if pressed == Some(CANCEL) => return self.cancel(false),
                    Some(Act::Button(_)) if pressed == Some(BLOCK) => return self.cancel(true),
                    Some(Act::Button(_)) if pressed == Some(FACE) => return self.look(),
                    Some(Act::Button(i)) if matches!(pressed, Some(DETAILS | LESS)) => {
                        self.details = !self.details;
                        screen.buttons[i] = if self.details { LESS } else { DETAILS };
                    }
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
                    if outcome == Outcome::Yes
                        && self.screen.as_ref().is_some_and(ui::Screen::still_typing)
                    {
                        let again = Message::Checked(Some((cookie, outcome)));
                        return Task::perform(ui::moment(), move |_| again.clone());
                    }
                    match outcome {
                        Outcome::Yes => {
                            self.refused.remove(&self.program);
                            return self.finish(true);
                        }
                        Outcome::No(why) => {
                            if let Some(screen) = &mut self.screen {
                                let said = if why == helper::WRONG {
                                    screen.refused()
                                } else {
                                    &why
                                };
                                screen.wrong(said);
                                // The PIN may be switched off now.
                                screen.offer(pin::offer(&self.account));
                                if screen.send_ahead() {
                                    return self.check();
                                }
                            }
                        }
                    }
                }
            }
            Message::Faced(Some((cookie, outcome)))
                if self.queue.front().is_some_and(|q| q.0.cookie == cookie) =>
            {
                if outcome == Outcome::Yes {
                    self.refused.remove(&self.program);
                    return self.finish(true);
                }
                if let Some(screen) = &mut self.screen {
                    screen.note = Some("Face not recognised".into());
                }
            }
            // Of a request that has gone: dropped.
            Message::Finger(cookie, news)
                if self.queue.front().is_some_and(|q| q.0.cookie == cookie) =>
            {
                if news == Finger::Yes {
                    self.refused.remove(&self.program);
                    return self.finish(true);
                }
                // A miss stays readable; the reader says "ready" right after it.
                if !(news == Finger::Ready && self.finger == Some(Finger::Missed)) {
                    self.finger = Some(news);
                }
            }
            Message::Checked(None) => return self.cancel(false),
            Message::Tick => {
                if self.screen.as_mut().is_some_and(ui::Screen::send_ahead) {
                    return self.check();
                }
            }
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
        let who = match &self.app {
            Some(name) => plain(name, 60),
            None if self.program.is_empty() => "A program".into(),
            None if !self.claimed && names::runs_scripts(&self.program) => "A script".into(),
            None if self.claimed => format!("{} (its own words)", plain(&self.program, 90)),
            None => plain(&self.program, 90),
        };
        let head = row![
            self.icons.get(&self.program).view(44.0, 1.0),
            column![
                text(names::heading(&plain(&ask.message, 200)))
                    .size(18)
                    .color(c.ink)
                    .font(weight(Weight::Semibold))
                    .width(Length::Fill),
                small(format!("{who} asks for this")).width(Length::Fill),
            ]
            .spacing(4),
        ]
        .spacing(16)
        .align_y(Alignment::Center);
        let mut card = column![
            row![
                glyph::line(glyph::SHIELD, 16.0, c.accent),
                small("Administrator approval needed".into()),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            head,
        ]
        .spacing(16);
        if self.details {
            let mut more = column![
                small(format!("Request: {}", plain(&ask.message, 200))),
                small(format!("Program: {}", plain(&self.program, 90))),
                small(format!("Account: {}", self.account)),
                small(format!("Action: {}", plain(&ask.action, 120))),
            ]
            .spacing(4);
            if let Some(command) = ask.details.get("command_line") {
                more = more.push(small(format!(
                    "The program says it will run: {}",
                    plain(command, 160)
                )));
            }
            card = card.push(more);
        }
        // One line that is always there, so that nothing moves when it speaks.
        let line = screen.line();
        let below: Element<'_, Message> = match self.finger {
            _ if !line.is_empty() => text(line).size(14).color(c.ink).into(),
            Some(news @ (Finger::Ready | Finger::Missed)) => row![
                glyph::line(FINGER, 18.0, c.accent),
                text(if news == Finger::Missed {
                    "Finger not recognised, try again"
                } else {
                    "Or touch the fingerprint reader"
                })
                .size(14)
                .color(c.ink)
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .into(),
            _ => space().into(),
        };
        let entry = column![
            screen.field().map(Message::Screen),
            container(below).height(20).padding([0, 18]),
        ]
        .spacing(8);
        let mut buttons = row![].spacing(8);
        for (i, label) in screen.buttons.iter().enumerate() {
            if *label == CANCEL {
                buttons = buttons.push(space().width(Length::Fill));
            }
            buttons = buttons.push(screen.button(i).map(Message::Screen));
        }
        let mut card = card.push(entry);
        if let Some(switch) = screen.switch_button() {
            card = card.push(container(switch.map(Message::Screen)).center_x(Length::Fill));
        }
        let card = container(card.push(buttons))
            .padding(24)
            .width(Length::Fill)
            .style(move |_| {
                container::background(c.card).border(Border {
                    color: c.accent,
                    width: 1.0,
                    radius: 16.0.into(),
                })
            });
        container(card).center_y(Length::Fill).into()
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

    #[test]
    fn text_from_a_program_cannot_reorder_or_break_the_line() {
        let shown = plain(
            "rm \u{202e}fdp.exe\u{202c} \u{2066}a\u{2069}\u{2028}ok",
            160,
        );
        assert_eq!(shown, "rm  fdp.exe   a  ok");
        // Letters of right-to-left languages stay as they are.
        assert_eq!(plain("\u{5e9}\u{5dc}", 160), "\u{5e9}\u{5dc}");
    }

    #[test]
    fn adding_a_way_to_sign_in_takes_the_password() {
        for action in [
            "org.nexusos.face.enroll",
            "org.nexusos.face.admin",
            "net.reactivated.fprint.device.enroll",
        ] {
            assert!(password_only(action), "{action}");
        }
        assert!(!password_only("org.nexusos.apps.change"));
    }
}
