//! `nexus-greeter`: the login screen, the only program of `nexus-comp --greeter`.
//! It exits with success only when greetd has a session to start.

mod greetd;

use greetd::Step;
use iced::{Element, Subscription, Task, window};
use iced_layershell::{
    reexport::{Anchor, KeyboardInteractivity, Layer},
    settings::{LayerShellSettings, Settings, StartMode},
    to_layer_message,
};
use nexus_auth::{
    look::{self, Look, SHARED},
    pin,
    secret::Secret,
    ui::{self, Act, Keyboard, Person, Screen, corner, sign},
    user::{self, User},
};
use std::{os::unix::net::UnixStream, path::Path};

/// What greetd runs once signed in.
const SESSION: &str = "/usr/libexec/nexus/start-session";

#[to_layer_message]
#[derive(Debug, Clone)]
enum Message {
    Screen(ui::Message),
    Keyboard(Keyboard),
    Answered(Option<(Step, bool)>),
    /// What the PIN service offers the person named.
    Offered(Option<(String, Option<pin::Reply>)>),
    /// Whether the face service wants to look for the person named.
    FaceOffered(Option<(String, bool)>),
    /// How the sign-in by face of the person named went.
    Faced(Option<(String, Step)>),
    Tick,
    Powered(Option<Result<(), String>>),
}

struct Greeter {
    screen: Screen,
    users: Vec<User>,
    /// greetd is waiting at a prompt of the current user.
    asked: bool,
    /// A look for a face is under way.
    looking: bool,
}

/// The shared copy of a user's look, or the default.
fn look(uid: u32) -> Look {
    Look::published(Path::new(SHARED), uid).unwrap_or_default()
}

fn face(screen: &mut Screen, uid: u32) {
    let path = Look::face_of(Path::new(SHARED), uid);
    screen.set_face(look(uid).face.then_some(path.as_path()));
}

/// Who signed in last, as written here by the greeter itself.
fn last_user() -> Option<String> {
    // SAFETY: getuid cannot fail.
    look::last_user(Path::new(SHARED), unsafe { libc::getuid() })
}

impl Greeter {
    fn boot() -> (Self, Task<Message>) {
        let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
        let users = user::people(&passwd);
        if users.is_empty() {
            eprintln!("nexus-greeter: nobody can sign in here");
            std::process::exit(1);
        }
        let chosen = last_user()
            .and_then(|name| users.iter().position(|u| u.name == name))
            .unwrap_or(0);
        let people = users
            .iter()
            .map(|u| Person {
                name: u.name.clone(),
                full_name: u.full_name.clone(),
            })
            .collect();
        let mut screen = Screen::new(&look(users[chosen].uid), people);
        screen.chosen = chosen;
        screen.corner = true;
        screen.signs = ui::Signs::read();
        screen.someone = corner::someone_signed_in(Path::new("/run/systemd/sessions"));
        face(&mut screen, users[chosen].uid);
        let greeter = Self {
            screen,
            users,
            asked: false,
            looking: false,
        };
        let mut greeter = greeter;
        let task = Task::batch([greeter.offered(), greeter.look()]);
        (greeter, task)
    }

    /// Ask whether the chosen person can use a PIN.
    fn offered(&self) -> Task<Message> {
        let user = self.users[self.screen.chosen].name.clone();
        Task::perform(
            ui::blocking(move || {
                let offered = pin::offer(&user);
                (user, offered)
            }),
            Message::Offered,
        )
    }

    /// Ask whether to look for the chosen person's face. The service says no
    /// until their password was used since the computer started.
    fn look(&mut self) -> Task<Message> {
        if self.looking {
            return Task::none();
        }
        self.looking = true;
        let user = self.users[self.screen.chosen].name.clone();
        Task::perform(
            ui::blocking(move || {
                let socket = Path::new(nexus_auth::face::SOCKET);
                let offered = nexus_auth::face::offer(socket, &user);
                (user, offered)
            }),
            Message::FaceOffered,
        )
    }

    fn started(&self, name: &str) -> Task<Message> {
        let _ = look::keep_last_user(Path::new(SHARED), name);
        iced::exit()
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Screen(m) => match self.screen.update(m) {
                Some(Act::Submit) => return self.submit(),
                Some(Act::ChooseUser(i)) => {
                    let uid = self.users[i].uid;
                    if std::mem::take(&mut self.asked) {
                        cancel();
                    }
                    self.screen.prompt = "Password".into();
                    self.screen.visible = false;
                    self.screen.set_look(&look(uid));
                    face(&mut self.screen, uid);
                    self.screen.another_person();
                    self.screen.sign = None;
                    return Task::batch([self.offered(), self.look()]);
                }
                Some(Act::LookAgain) => return self.look(),
                Some(Act::Power(power)) => {
                    return Task::perform(ui::blocking(move || power.perform()), Message::Powered);
                }
                // What is chosen here holds for this screen only.
                Some(Act::Access) => self.screen.accessed(),
                _ => {}
            },
            Message::Keyboard(news) => self.screen.keyboard(news),
            Message::Offered(Some((user, offered))) => {
                // Someone else may have been chosen meanwhile.
                if self.users[self.screen.chosen].name == user {
                    self.screen.offer(offered);
                }
            }
            Message::FaceOffered(answer) => {
                self.looking = false;
                let Some((user, offered)) = answer else {
                    return Task::none();
                };
                // Someone else may have been chosen meanwhile; a question of
                // greetd that is open is left alone.
                if self.users[self.screen.chosen].name != user {
                    return self.look();
                }
                if !offered || self.asked {
                    self.screen.sign = None;
                    return Task::none();
                }
                self.looking = true;
                self.screen.show_sign(sign::Sensor::Face, sign::State::Looking);
                return Task::perform(
                    ui::blocking(move || {
                        let step = match socket() {
                            Some(mut s) => greetd::converse(
                                &mut *s,
                                &user,
                                Some(Secret::face()),
                                false,
                                SESSION,
                            ),
                            None => Step::Broken,
                        };
                        // A further question, such as a new password, is for
                        // the person to start: drop this conversation.
                        if matches!(step, Step::Ask { .. }) {
                            cancel();
                        }
                        (user, step)
                    }),
                    Message::Faced,
                );
            }
            Message::Faced(answer) => {
                self.looking = false;
                match answer {
                    Some((user, Step::Started)) => return self.started(&user),
                    // Not a wrong password: no wait, no words about one.
                    Some((user, _)) if self.users[self.screen.chosen].name == user => {
                        self.screen.show_sign(sign::Sensor::Face, sign::State::No);
                    }
                    _ => return self.look(),
                }
            }
            Message::Powered(Some(Err(why))) => self.screen.note = Some(why),
            Message::Tick => {
                if self.screen.send_ahead() {
                    return self.submit();
                }
                self.screen.signs = ui::Signs::read();
                self.screen.someone = corner::someone_signed_in(Path::new("/run/systemd/sessions"));
            }
            Message::Answered(answer) => {
                let (step, waiting) = answer.unwrap_or((Step::Broken, false));
                if step == Step::Started && self.screen.still_typing() {
                    let again = Message::Answered(Some((step, waiting)));
                    return Task::perform(ui::moment(), move |_| again.clone());
                }
                self.asked = waiting;
                match step {
                    Step::Started => {
                        return self.started(&self.users[self.screen.chosen].name);
                    }
                    Step::Ask { text, visible } => {
                        // A further question is never for the PIN.
                        self.screen.another_person();
                        self.screen.asked();
                        self.screen.prompt = text.trim_end_matches([':', ' ']).to_owned();
                        self.screen.visible = visible;
                    }
                    Step::Refused { note } => {
                        self.screen.prompt = "Password".into();
                        self.screen.visible = false;
                        let said = if self.screen.takes_pin() {
                            "Wrong PIN".into()
                        } else {
                            note.unwrap_or_else(|| "Sign-in failed. Check the password".into())
                        };
                        self.screen.wrong(&said);
                        let offered = self.offered();
                        if self.screen.send_ahead() {
                            return Task::batch([offered, self.submit()]);
                        }
                        return offered;
                    }
                    Step::Broken => {
                        // Leave: the start script then offers the text login.
                        eprintln!("nexus-greeter: greetd does not answer");
                        std::process::exit(1);
                    }
                }
            }
            _ => {}
        }
        Task::none()
    }

    fn submit(&mut self) -> Task<Message> {
        let secret = self.screen.take_secret();
        let user = self.users[self.screen.chosen].name.clone();
        let waiting = self.asked;
        Task::perform(
            ui::blocking(move || {
                let step = match socket() {
                    Some(mut s) => greetd::converse(&mut *s, &user, Some(secret), waiting, SESSION),
                    None => Step::Broken,
                };
                let waiting = matches!(step, Step::Ask { .. });
                (step, waiting)
            }),
            Message::Answered,
        )
    }

    fn view(&self, _: window::Id) -> Element<'_, Message> {
        // Clicks stay where they were made.
        nexus_ui::steady(self.screen.view().map(Message::Screen))
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut all = vec![
            iced::event::listen_with(|event, status, _: window::Id| {
                ui::events(event, status).map(Message::Screen)
            }),
            ui::keyboard().map(Message::Keyboard),
            ui::ticks(!self.screen.open()).map(|()| Message::Tick),
        ];
        if self.screen.animating() {
            all.push(ui::frames().map(|()| Message::Screen(ui::Message::Frame)));
        }
        Subscription::batch(all)
    }
}

/// The one connection to greetd, kept for the whole conversation.
fn socket() -> Option<std::sync::MutexGuard<'static, UnixStream>> {
    static SOCKET: std::sync::OnceLock<Option<std::sync::Mutex<UnixStream>>> =
        std::sync::OnceLock::new();
    SOCKET
        .get_or_init(|| {
            let path = std::env::var_os("GREETD_SOCK")?;
            let stream = UnixStream::connect(path).ok()?;
            // PAM may wait after a mistake; longer than this is a fault.
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(60)))
                .ok()?;
            Some(std::sync::Mutex::new(stream))
        })
        .as_ref()?
        .lock()
        .ok()
}

/// Drop a half-finished conversation when another user is picked.
fn cancel() {
    if let Some(mut s) = socket()
        && greetd::send(&mut *s, br#"{"type":"cancel_session"}"#).is_ok()
    {
        let _ = greetd::read(&mut *s);
    }
}

fn main() -> Result<(), iced_layershell::Error> {
    nexus_auth::private_memory();
    ui::ground::install();
    // A daemon, so that there is one surface on every monitor.
    iced_layershell::daemon(Greeter::boot, || "nexus-greeter".into(), Greeter::update, Greeter::view)
        .subscription(Greeter::subscription)
        .scale_factor(|greeter: &Greeter, _| {
            let factor = if greeter.screen.access.larger {
                ui::LARGER
            } else {
                1.0
            };
            ui::ground::scale(factor);
            factor
        })
        .style(|_, theme| iced::theme::Style {
            background_color: iced::Color::TRANSPARENT,
            text_color: theme.palette().text,
        })
        .settings(Settings {
            layer_settings: LayerShellSettings {
                anchor: Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right,
                layer: Layer::Overlay,
                exclusive_zone: -1,
                keyboard_interactivity: KeyboardInteractivity::Exclusive,
                size: Some((0, 0)),
                start_mode: StartMode::AllScreens,
                ..LayerShellSettings::default()
            },
            fonts: vec![nexus_ui::FONT_UI.into()],
            default_font: nexus_ui::ui_font(),
            antialiasing: true,
            ..Settings::default()
        })
        .run()
}
