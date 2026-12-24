//! `nexus-lock`: the lock screen. `nexus-comp` owns the locked state and starts
//! this; if it dies, the screens stay covered and another is started.

mod notices;

use iced::{Element, Subscription, Task, window};
use iced_sessionlock::{application, to_session_message};
use nexus_auth::{
    look::Look,
    pam::{self, Answer},
    secret::Secret,
    ui::{self, Act, Keyboard, Person, Screen},
    user,
};
use std::{
    path::Path,
    time::{Duration, Instant},
};

const SERVICE: &str = "nexus-lock";
/// The fingerprint reader, a conversation of its own beside the password's.
const TOUCH: &str = "nexus-lock-touch";
/// PAM may wait a few seconds after a wrong password; longer is a fault.
const PAM_LIMIT: Duration = Duration::from_secs(30);

#[to_session_message]
#[derive(Debug, Clone)]
enum Message {
    Screen(ui::Message),
    Keyboard(Keyboard),
    Checked(Option<Answer>),
    Tick,
    Notice,
    /// The reader answered.
    Touched(Option<Answer>),
    /// The reader has been waiting a moment: it is there.
    Hint,
}

struct Lock {
    screen: Screen,
    user: String,
    /// Notices since the screen locked.
    unread: u32,
    reader: Reader,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reader {
    Waiting,
    /// Three misses, or not set up: the password only.
    Done,
    /// It went away, as over a sleep: a key press tries it again.
    Gone(Instant),
}

impl Lock {
    fn boot() -> (Self, Task<Message>) {
        let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
        let me = user::current(&passwd);
        let (name, full_name, home) = me.map_or_else(
            || (std::env::var("USER").unwrap_or_default(), String::new(), String::new()),
            |u| (u.name, u.full_name, u.home),
        );
        let mut screen = Screen::new(
            &Look::own(),
            vec![Person {
                name: name.clone(),
                full_name,
            }],
        );
        screen.set_face(Some(&Path::new(&home).join(".face")));
        // Ending this program does not end the wait after wrong passwords.
        if let Ok(failures) = nexus_auth::kept().parse() {
            screen.wait.restore(failures, Instant::now());
        }
        let mut lock = Self {
            screen,
            user: name,
            unread: 0,
            reader: Reader::Done,
        };
        let task = lock.touch();
        (lock, task)
    }

    /// Wait for a finger, where there is a reader with one enrolled.
    fn touch(&mut self) -> Task<Message> {
        self.reader = Reader::Waiting;
        let user = self.user.clone();
        let wait = Task::perform(
            ui::blocking(move || pam::touch(Path::new("/proc/self/exe"), TOUCH, &user)),
            Message::Touched,
        );
        let hint = Task::perform(
            ui::blocking(|| std::thread::sleep(Duration::from_millis(1500))),
            |_| Message::Hint,
        );
        Task::batch([wait, hint])
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Screen(m) => {
                let again = matches!(&m, ui::Message::Key { .. })
                    && matches!(self.reader, Reader::Gone(at) if at.elapsed() > Duration::from_secs(5));
                let reader = if again { self.touch() } else { Task::none() };
                if self.screen.update(m) == Some(Act::Submit) {
                    return Task::batch([reader, self.check()]);
                }
                return reader;
            }
            Message::Touched(Some(Answer::Yes | Answer::Expired)) => {
                nexus_auth::keep("0");
                return Task::done(Message::UnLock);
            }
            Message::Touched(answer) => {
                self.screen.prompt = "Password".into();
                self.reader = match answer {
                    Some(Answer::Gone) => Reader::Gone(Instant::now()),
                    _ => Reader::Done,
                };
            }
            Message::Hint => {
                if self.reader == Reader::Waiting {
                    self.screen.prompt = "Password or finger".into();
                }
            }
            Message::Keyboard(news) => self.screen.keyboard(news),
            Message::Checked(answer) => match answer {
                // The password is right. One that has expired still opens the
                // user's own running session, where it can be changed.
                Some(Answer::Yes | Answer::Expired) => {
                    nexus_auth::keep("0");
                    return Task::done(Message::UnLock);
                }
                _ => self.screen.wrong("Wrong password"),
            },
            Message::Notice => {
                self.unread = self.unread.saturating_add(1);
                self.screen.news = notices::line(self.unread);
            }
            Message::Tick | Message::UnLock => {}
        }
        Task::none()
    }

    fn check(&mut self) -> Task<Message> {
        // The buffer itself moves to the checking thread and is wiped there.
        let password: Secret = std::mem::take(&mut self.screen.secret);
        let user = self.user.clone();
        // Counted as wrong before it is checked: ending this program during the
        // check must not give a free try.
        nexus_auth::keep(&(self.screen.wait.failures() + 1).to_string());
        Task::perform(
            ui::blocking(move || {
                let me = Path::new("/proc/self/exe");
                pam::check(me, SERVICE, &user, &password, PAM_LIMIT)
            }),
            Message::Checked,
        )
    }

    fn view(&self, _: window::Id) -> Element<'_, Message> {
        self.screen.view().map(Message::Screen)
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            iced::event::listen_with(|event, _, _| ui::keys(event).map(Message::Screen)),
            ui::keyboard().map(Message::Keyboard),
            notices::arrivals().map(|()| Message::Notice),
            ui::ticks(!self.screen.open()).map(|()| Message::Tick),
        ])
    }
}

fn main() -> iced_sessionlock::Result {
    pam::serve_if_helper();
    nexus_auth::private_memory();
    // Nothing is pasted here.
    iced_sessionlock::disable_clipboard();
    application(Lock::boot, Lock::update, Lock::view)
        .subscription(Lock::subscription)
        .font(nexus_ui::FONT_UI)
        .default_font(nexus_ui::ui_font())
        .antialiasing(true)
        .run()
}
