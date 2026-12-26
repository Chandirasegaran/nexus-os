//! `nexus-lock`: the lock screen. `nexus-comp` owns the locked state and starts
//! this; if it dies, the screens stay covered and another is started.

mod media;
mod notices;
mod wake;
mod weather;

use iced::{Element, Subscription, Task, window};
use iced_sessionlock::{application, to_session_message};
use nexus_auth::{
    look::Look,
    pam::{self, Answer},
    face, pin,
    secret::Secret,
    ui::{self, Act, Keyboard, Music, Person, Screen, Step, sign},
    user,
};
use nexus_config::LockScreen;
use nexus_ui::icons::Icons;
use std::{
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

const SERVICE: &str = "nexus-lock";
/// The fingerprint reader, a conversation of its own beside the password's.
const TOUCH: &str = "nexus-lock-touch";
/// Face unlock, a conversation of its own too.
const FACE: &str = "nexus-lock-face";
/// PAM may wait a few seconds after a wrong password; longer is a fault.
const PAM_LIMIT: Duration = Duration::from_secs(30);

#[to_session_message]
#[derive(Debug, Clone)]
enum Message {
    Screen(ui::Message),
    Keyboard(Keyboard),
    Checked(Option<Answer>),
    /// What the PIN service offers.
    Offered(Option<Option<pin::Reply>>),
    Tick,
    Notice(notices::Notice),
    /// The reader answered.
    Touched(Option<Answer>),
    /// A finger it did not know.
    Missed,
    /// The reader has been waiting a moment: it is there.
    Hint,
    Music(Option<media::Now>),
    /// Whether the face service wants to look now.
    FaceOffered(Option<bool>),
    /// The camera answered.
    Faced(Option<Answer>),
    /// Why the look failed.
    FaceWhy(Option<face::Verdict>),
    /// The computer woke from sleep.
    Woke,
    /// The shell has had time to write the picture.
    Art,
    /// Time for the welcome to be seen.
    Welcomed,
    /// Nothing was pressed for a while.
    Idle,
    Powered(Option<Result<(), String>>),
    Sent,
}

struct Lock {
    screen: Screen,
    user: String,
    reader: Reader,
    /// A look for the face is under way.
    looking: bool,
    /// What the user allows on the cover.
    shows: LockScreen,
    /// Names of the programs whose icons are shown.
    from: Vec<String>,
    icons: Icons,
    now: Option<media::Now>,
    /// How much "Larger text" draws larger.
    larger: f32,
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
        let loaded = nexus_config::load();
        let shows = LockScreen::of(&loaded.table);
        let appearance = loaded.settings.appearance;
        screen.cover_first();
        screen.corner = true;
        screen.signs = ui::Signs::read();
        screen.access = ui::Access {
            larger: appearance.text_factor() > 1.0,
            contrast: appearance.contrast,
            less_motion: appearance.reduce_motion,
            keyboard: shows.keyboard,
            hide_keys: shows.hide_keys,
        };
        if shows.weather {
            screen.cover.weather = weather::now();
        }
        // Ending this program does not end the wait after wrong passwords.
        if let Ok(failures) = nexus_auth::kept().parse() {
            screen.wait.restore(failures, Instant::now());
        }
        let mut lock = Self {
            screen,
            user: name,
            reader: Reader::Done,
            looking: false,
            shows,
            from: Vec::new(),
            icons: Icons::default(),
            now: None,
            larger: (appearance.text_factor() as f32).max(ui::LARGER),
        };
        let task = Task::batch([lock.touch(), lock.offered()]);
        (lock, task)
    }

    /// Ask whether the PIN can be used, without holding up the screen.
    fn offered(&self) -> Task<Message> {
        let user = self.user.clone();
        Task::perform(ui::blocking(move || pin::offer(&user)), Message::Offered)
    }

    /// Ask whether to look for the face. `woke`: the computer just woke.
    fn look(&mut self) -> Task<Message> {
        if self.looking {
            return Task::none();
        }
        self.looking = true;
        let user = self.user.clone();
        Task::perform(
            ui::blocking(move || face::offer(Path::new(face::SOCKET), &user)),
            Message::FaceOffered,
        )
    }

    /// Wait for a finger, where there is a reader with one enrolled.
    fn touch(&mut self) -> Task<Message> {
        self.reader = Reader::Waiting;
        let user = self.user.clone();
        let (send, receive) = iced::futures::channel::mpsc::unbounded();
        let heard = send.clone();
        std::thread::spawn(move || {
            let answer = pam::touch(Path::new("/proc/self/exe"), TOUCH, &user, move || {
                let _ = heard.unbounded_send(Message::Missed);
            });
            let _ = send.unbounded_send(Message::Touched(Some(answer)));
        });
        let wait = Task::run(receive, |m| m);
        let hint = Task::perform(
            ui::blocking(|| std::thread::sleep(Duration::from_millis(1500))),
            |_| Message::Hint,
        );
        Task::batch([wait, hint])
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Screen(m) => {
                let again = matches!(&m, ui::Message::Key { .. } | ui::Message::Pressed)
                    && matches!(self.reader, Reader::Gone(at) if at.elapsed() > Duration::from_secs(5));
                let reader = if again { self.touch() } else { Task::none() };
                let covered = self.screen.step == Step::Cover;
                let act = self.screen.update(m);
                // The person is here: look for them.
                let face = if covered && self.screen.step == Step::Password {
                    self.look()
                } else {
                    Task::none()
                };
                return Task::batch([reader, face, self.act(act)]);
            }
            Message::Touched(Some(Answer::Yes | Answer::Expired)) => {
                nexus_auth::keep("0");
                if self.screen.access.less_motion {
                    return Task::done(Message::UnLock);
                }
                // The greeting, for a third of a second.
                self.screen.advance();
                self.screen.show_sign(sign::Sensor::Finger, sign::State::Yes);
                return Task::perform(ui::blocking(|| std::thread::sleep(sign::WELCOME)), |_| {
                    Message::Welcomed
                });
            }
            Message::Welcomed => return Task::done(Message::UnLock),
            Message::Woke => return self.look(),
            Message::FaceOffered(Some(true)) => {
                self.screen.advance();
                self.screen.show_sign(sign::Sensor::Face, sign::State::Looking);
                let user = self.user.clone();
                return Task::perform(
                    ui::blocking(move || {
                        pam::touch(Path::new("/proc/self/exe"), FACE, &user, || ())
                    }),
                    Message::Faced,
                );
            }
            Message::FaceOffered(_) => {
                // Not now, such as after three failures: no sign stays.
                self.looking = false;
                if self.screen.sign.is_some_and(|s| s.sensor == sign::Sensor::Face) {
                    self.screen.sign = None;
                }
            }
            Message::Faced(answer) => {
                self.looking = false;
                // Gone back to the cover meanwhile: the person did not want it.
                if self.screen.step != Step::Password {
                    self.screen.sign = None;
                } else if matches!(answer, Some(Answer::Yes | Answer::Expired)) {
                    nexus_auth::keep("0");
                    if self.screen.access.less_motion {
                        return Task::done(Message::UnLock);
                    }
                    self.screen.show_sign(sign::Sensor::Face, sign::State::Yes);
                    return Task::perform(ui::blocking(|| std::thread::sleep(sign::WELCOME)), |_| {
                        Message::Welcomed
                    });
                } else {
                    self.screen.show_sign(sign::Sensor::Face, sign::State::No);
                    let user = self.user.clone();
                    return Task::perform(
                        ui::blocking(move || face::last(Path::new(face::SOCKET), &user)),
                        |why| Message::FaceWhy(why.flatten()),
                    );
                }
            }
            Message::FaceWhy(why) => {
                let why = match why {
                    Some(face::Verdict::Dark) => "Too dark",
                    Some(face::Verdict::Far) => "Come closer",
                    _ => return Task::none(),
                };
                // Only where "Not recognised" still stands.
                let stands = |s: sign::Sign| s.sensor == sign::Sensor::Face && s.state == sign::State::No;
                if !self.looking && self.screen.sign.is_some_and(stands) {
                    self.screen.show_sign(sign::Sensor::Face, sign::State::Blind(why));
                }
            }
            Message::Touched(answer) => {
                // Three misses fold the sign into the field.
                self.screen.sign = None;
                self.reader = match answer {
                    Some(Answer::Gone) => Reader::Gone(Instant::now()),
                    _ => Reader::Done,
                };
            }
            Message::Missed => self.screen.show_sign(sign::Sensor::Finger, sign::State::No),
            Message::Hint => {
                if self.reader == Reader::Waiting && self.screen.sign.is_none() {
                    self.screen.show_sign(sign::Sensor::Finger, sign::State::Looking);
                }
            }
            Message::Keyboard(news) => self.screen.keyboard(news),
            Message::Checked(answer) => match answer {
                Some(Answer::Yes | Answer::Expired) if self.screen.still_typing() => {
                    return Task::perform(ui::moment(), move |_| Message::Checked(answer));
                }
                // The password is right. One that has expired still opens the
                // user's own running session, where it can be changed.
                Some(Answer::Yes | Answer::Expired) => {
                    nexus_auth::keep("0");
                    return Task::done(Message::UnLock);
                }
                _ => {
                    self.screen.wrong(self.screen.refused());
                    // The PIN may be switched off now.
                    let offered = self.offered();
                    if self.screen.send_ahead() {
                        return Task::batch([offered, self.check()]);
                    }
                    return offered;
                }
            },
            Message::Offered(offered) => self.screen.offer(offered.flatten()),
            Message::Notice(notice) if self.shows.notices => self.notice(notice),
            Message::Music(now) => {
                self.now = now;
                self.music();
                // The shell may still be writing this track's picture.
                return Task::perform(
                    ui::blocking(|| std::thread::sleep(Duration::from_secs(1))),
                    |_| Message::Art,
                );
            }
            Message::Art => self.music(),
            Message::Idle => self.screen.back(),
            Message::Powered(Some(Err(why))) => {
                self.screen.advance();
                self.screen.note = Some(why);
            }
            Message::Tick => {
                if self.screen.send_ahead() {
                    return self.check();
                }
                self.screen.signs = ui::Signs::read();
                if self.shows.weather {
                    self.screen.cover.weather = weather::now();
                }
            }
            Message::Notice(_) | Message::Powered(_) | Message::Sent | Message::UnLock => {}
        }
        Task::none()
    }

    fn act(&mut self, act: Option<Act>) -> Task<Message> {
        match act {
            Some(Act::Submit) => self.check(),
            Some(Act::LookAgain) => self.look(),
            Some(Act::Media(what)) => match &self.now {
                Some(now) => Task::perform(media::send(now.owner.clone(), what), |()| Message::Sent),
                None => Task::none(),
            },
            Some(Act::Power(power)) => Task::perform(ui::blocking(move || power.perform()), Message::Powered),
            Some(Act::Access) => {
                self.screen.accessed();
                keep_choices(self.screen.access);
                Task::none()
            }
            _ => Task::none(),
        }
    }

    fn notice(&mut self, notice: notices::Notice) {
        let cover = &mut self.screen.cover;
        cover.notices = cover.notices.saturating_add(1);
        if self.from.len() < 5 && !self.from.contains(&notice.from) {
            cover.from.push(self.icons.get(&notice.from));
            self.from.push(notice.from);
        }
        if self.shows.notice_text {
            cover.lines.push(notice.line);
            if cover.lines.len() > 3 {
                cover.lines.remove(0);
            }
        }
    }

    fn music(&mut self) {
        self.screen.cover.music = self.now.as_ref().map(|now| Music {
            title: now.title.clone(),
            artist: now.artist.clone(),
            playing: now.playing,
            art: art_file().and_then(|path| media::art(&path, now.track)),
        });
    }

    fn check(&mut self) -> Task<Message> {
        // The buffer itself moves to the checking thread and is wiped there.
        let password: Secret = self.screen.take_secret();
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
        // Clicks stay where they were made.
        nexus_ui::steady(self.screen.view().map(Message::Screen))
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut all = vec![
            iced::event::listen_with(|event, status, _| {
                ui::events(event, status).map(Message::Screen)
            }),
            ui::keyboard().map(Message::Keyboard),
            notices::arrivals().map(Message::Notice),
            wake::woke().map(|()| Message::Woke),
            ui::ticks(!self.screen.open()).map(|()| Message::Tick),
        ];
        if self.shows.music {
            all.push(media::watch().map(Message::Music));
        }
        // Frames only while something moves.
        if self.screen.animating() {
            all.push(ui::frames().map(|()| Message::Screen(ui::Message::Frame)));
        }
        if self.screen.step == Step::Password && !self.screen.checking {
            if let Ok(mut at) = TOUCHED.lock() {
                *at = Some(self.screen.touched);
            }
            all.push(idle().map(|()| Message::Idle));
        }
        Subscription::batch(all)
    }
}

/// The last key or touch, for the one sleeper of [`idle`].
static TOUCHED: Mutex<Option<Instant>> = Mutex::new(None);

/// How long without a key until the cover returns. The tests shorten it.
fn idle_limit() -> Duration {
    std::env::var("NEXUS_LOCK_IDLE_S")
        .ok()
        .and_then(|s| s.parse().ok())
        .map_or(ui::IDLE, Duration::from_secs)
}

/// Says when nothing was pressed for [`idle_limit`]. It sleeps until then, so
/// it wakes nothing in between.
fn idle() -> Subscription<()> {
    Subscription::run(|| {
        let (mut send, receive) = iced::futures::channel::mpsc::channel(1);
        std::thread::spawn(move || {
            let limit = idle_limit();
            loop {
                let last = TOUCHED.lock().ok().and_then(|t| *t).unwrap_or_else(Instant::now);
                let left = limit.saturating_sub(last.elapsed());
                if !left.is_zero() {
                    std::thread::sleep(left);
                } else if send.try_send(()).is_err_and(|e| e.is_disconnected()) {
                    break;
                } else {
                    std::thread::sleep(limit);
                }
            }
        });
        receive
    })
}

/// Where the shell leaves the music's picture.
fn art_file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("nexus-cover"))
}

/// What is chosen here holds in this person's desktop too. Only what changed
/// is written.
fn keep_choices(access: ui::Access) {
    let loaded = nexus_config::load();
    let old = loaded.settings.appearance;
    let new_table = !loaded.table.contains_key("appearance");
    let result = nexus_config::edit(|table| {
        let mut set = |section: &str, key: &str, value: toml::Value| {
            if let Some(t) = table
                .entry(section)
                .or_insert_with(|| toml::Value::Table(Default::default()))
                .as_table_mut()
            {
                t.insert(key.into(), value);
            }
        };
        // Dark is what an unwritten section means; keep it so.
        if new_table {
            set("appearance", "dark", true.into());
        }
        if (old.text_factor() > 1.0) != access.larger {
            let scale = if access.larger { f64::from(ui::LARGER) } else { 1.0 };
            set("appearance", "text_scale", scale.into());
        }
        set("appearance", "contrast", access.contrast.into());
        set("appearance", "reduce_motion", access.less_motion.into());
        set("lock", "keyboard", access.keyboard.into());
        set("lock", "hide_keys", access.hide_keys.into());
    });
    if let Err(err) = result {
        eprintln!("nexus-lock: the choice is not kept: {err}");
    }
}

fn main() -> iced_sessionlock::Result {
    pam::serve_if_helper();
    nexus_auth::private_memory();
    // The graphics card fades the wallpaper, where the window manager lets it.
    ui::ground::install();
    // Nothing is pasted here.
    iced_sessionlock::disable_clipboard();
    application(Lock::boot, Lock::update, Lock::view)
        .subscription(Lock::subscription)
        .scale_factor(|lock: &Lock, _| {
            let factor = if lock.screen.access.larger {
                lock.larger
            } else {
                1.0
            };
            ui::ground::scale(factor);
            factor
        })
        // See-through: the wallpaper may lie below, and under all of it the
        // window manager's own opaque ground.
        .style(|_, theme| iced::theme::Style {
            background_color: iced::Color::TRANSPARENT,
            text_color: theme.palette().text,
        })
        .font(nexus_ui::FONT_UI)
        .default_font(nexus_ui::ui_font())
        .antialiasing(true)
        .run()
}
