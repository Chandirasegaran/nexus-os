//! The installer's window. It runs as the live user; the engine does the work
//! through `pkexec`. One question per screen, nothing is written before the
//! last one.

mod engine;
mod model;
mod session;
mod view;

use iced::keyboard::{Key, key::Named};
use iced::widget::{Id, operation};
use iced::{Element, Size, Task};
use model::KEYBOARDS;
use nexus_app::{App, Cx, Dialog, Info, KeyPress};
use nexus_installer::answers::{self, Answers, Keyboard, Manual, Mode, Nvidia};
use nexus_installer::plan::{Choice, Plan, Why};
use nexus_installer::probe::{Disk, Probe};
use nexus_system::{Secret, Update, network};
use serde_json::json;
use std::sync::Arc;

fn main() -> std::process::ExitCode {
    let mut info = Info::new("org.nexusos.Setup", "setup", "Install NexusOS");
    info.size = Size::new(960.0, 680.0);
    info.min_size = Size::new(760.0, 540.0);
    nexus_app::run::<Setup>(info)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Screen {
    Welcome,
    Keyboard,
    Network,
    Where,
    You,
    Extras,
    Check,
    Installing,
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    English,
    Tamil,
}

/// Everything the keyboard can reach, in the order of the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum At {
    Lang(usize),
    Try,
    Start,
    Layout(usize),
    TryField,
    Net(usize),
    NetPassword,
    NetConnect,
    NetScan,
    Disk(usize),
    Row(usize),
    Size,
    Encrypt,
    Passphrase,
    Passphrase2,
    EraseWord,
    Root(usize),
    Esp(usize),
    Boot(usize),
    Name,
    User,
    Host,
    Password,
    Password2,
    ZoneSearch,
    Zone(usize),
    Hour(usize),
    Fonts,
    Nvidia,
    Log,
    Back,
    Next,
    Restart,
    SaveLog,
}

impl At {
    fn is_field(self) -> bool {
        matches!(
            self,
            At::TryField
                | At::NetPassword
                | At::Passphrase
                | At::Passphrase2
                | At::EraseWord
                | At::Name
                | At::User
                | At::Host
                | At::Password
                | At::Password2
                | At::ZoneSearch
        )
    }

    pub fn id(self) -> Id {
        Id::from(format!("{self:?}"))
    }
}

/// What a row of the Where screen is: one of the engine's choices, or by hand.
#[derive(Debug, Clone)]
pub enum Row {
    Choice(Choice),
    Manual,
}

impl Row {
    pub fn mode(&self) -> Mode {
        match self {
            Row::Choice(c) => c.mode,
            Row::Manual => Mode::Manual,
        }
    }

    pub fn refusal(&self) -> Option<&Why> {
        match self {
            Row::Choice(c) => c.refusal.as_ref(),
            Row::Manual => None,
        }
    }
}

pub enum Outcome {
    Installed {
        warnings: Vec<String>,
        others: Vec<String>,
    },
    Failed {
        message: String,
        disk_state: String,
    },
}

#[derive(Debug, Clone)]
pub enum Message {
    Go(At),
    Typed(At, String),
    SizeTo(u32),
    Probed(Result<Arc<Probe>, String>),
    Planned(u64, Result<Arc<Plan>, Why>),
    Engine(engine::Event),
    Net(Box<Update<network::State, network::Event>>),
    Step(isize),
    Closing,
    KeepOpen,
    CloseAnyway,
}

pub struct Setup {
    pub lang: Lang,
    pub screen: Screen,
    pub focus: At,
    pub layout: usize,
    pub try_text: String,
    wifi: Option<nexus_system::Handle<network::State, network::Command, network::Event>>,
    pub net: Arc<network::State>,
    pub net_pick: Option<String>,
    pub net_password: String,
    pub net_note: String,
    pub probe: Option<Result<Arc<Probe>, String>>,
    pub disk: usize,
    pub row: Option<usize>,
    pub size: u64,
    pub encrypt: bool,
    pub passphrase: String,
    pub passphrase2: String,
    pub erase_word: String,
    pub root: Option<usize>,
    pub esp: Option<usize>,
    pub boot: Option<usize>,
    pub full_name: String,
    pub username: String,
    user_edited: bool,
    pub hostname: String,
    pub password: String,
    pub password2: String,
    pub zones: Vec<String>,
    pub zone: String,
    pub zone_search: String,
    pub h12: bool,
    pub fonts: bool,
    pub nvidia: bool,
    pub plan: Option<Result<Arc<Plan>, Why>>,
    asked: u64,
    pub percent: u8,
    pub now: String,
    pub show_log: bool,
    pub log: String,
    pub outcome: Option<Outcome>,
    pub saved: Option<String>,
    awake: Option<session::Awake>,
}

/// Runs a blocking call on a thread and hands the result back.
fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    then: impl Fn(T) -> Message + Send + 'static,
) -> Task<Message> {
    let (tx, rx) = async_channel::bounded(1);
    std::thread::spawn(move || {
        let _ = tx.send_blocking(work());
    });
    Task::run(rx, then)
}

fn wipe(secret: &mut String) {
    // Not proof against every copy, but the field's own text goes.
    let mut bytes = std::mem::take(secret).into_bytes();
    bytes.fill(0);
}

impl Setup {
    pub fn t<'a>(&self, english: &'a str, tamil: &'a str) -> &'a str {
        match self.lang {
            Lang::English => english,
            Lang::Tamil => tamil,
        }
    }

    pub fn disks(&self) -> Vec<&Disk> {
        match &self.probe {
            Some(Ok(p)) => model::targets(p),
            _ => Vec::new(),
        }
    }

    pub fn chosen_disk(&self) -> Option<&Disk> {
        self.disks().get(self.disk).copied()
    }

    pub fn rows(&self) -> Vec<Row> {
        let Some(disk) = self.chosen_disk() else {
            return Vec::new();
        };
        let mut rows: Vec<Row> = disk.choices.iter().cloned().map(Row::Choice).collect();
        if !disk.partitions.is_empty() {
            rows.push(Row::Manual);
        }
        rows
    }

    pub fn chosen_row(&self) -> Option<Row> {
        self.rows().into_iter().nth(self.row?)
    }

    /// The limits of the size slider, when the chosen way has one.
    pub fn slider(&self) -> Option<(u64, u64)> {
        match self.chosen_row()? {
            Row::Choice(c)
                if c.refusal.is_none() && c.mode != Mode::EraseDisk && c.max_gib > c.min_gib =>
            {
                Some((c.min_gib, c.max_gib))
            }
            _ => None,
        }
    }

    pub fn has_nvidia(&self) -> bool {
        matches!(&self.probe, Some(Ok(p)) if p.nvidia_gpu)
    }

    /// The time zones that match what is typed, the chosen one first.
    pub fn found_zones(&self) -> Vec<&String> {
        let wanted = self.zone_search.to_lowercase().replace(' ', "_");
        let mut found: Vec<&String> = self
            .zones
            .iter()
            .filter(|z| !wanted.is_empty() && z.to_lowercase().contains(&wanted))
            .take(4)
            .collect();
        if found.is_empty() {
            found.extend(self.zones.iter().find(|z| **z == self.zone));
        }
        found
    }

    fn answers(&self) -> Option<Answers> {
        let disk = self.chosen_disk()?;
        let row = self.chosen_row()?;
        let part = |i: Option<usize>| {
            i.and_then(|i| disk.partitions.get(i))
                .map(|p| p.path.clone())
        };
        let (_, layout, variant) = KEYBOARDS[self.layout];
        let locale = match self.lang {
            Lang::Tamil => "ta_IN.UTF-8",
            Lang::English if self.zone == "Asia/Kolkata" => "en_IN.UTF-8",
            Lang::English => "en_US.UTF-8",
        };
        let manual = row.mode() == Mode::Manual;
        Some(Answers {
            mode: row.mode(),
            disk: disk.path.clone(),
            from: match &row {
                Row::Choice(c) => c.from.clone(),
                Row::Manual => None,
            },
            size_gib: self.slider().map(|_| self.size),
            manual: if manual {
                Manual {
                    root: part(self.root).unwrap_or_default(),
                    esp: part(self.esp),
                    boot: part(self.boot),
                    changes: Vec::new(),
                }
            } else {
                Manual::default()
            },
            encrypt: self.encrypt,
            full_name: self.full_name.trim().to_string(),
            username: self.username.clone(),
            hostname: self.hostname.clone(),
            locale: locale.into(),
            keyboard: Keyboard {
                layout: layout.into(),
                variant: variant.into(),
            },
            timezone: self.zone.clone(),
            nvidia: if self.nvidia && self.has_nvidia() {
                Nvidia::Proprietary
            } else {
                Nvidia::Nouveau
            },
            clock_12h: self.h12,
            microsoft_fonts: self.fonts,
        })
    }

    /// Why Next is not yet possible, in words; `None` when it is.
    pub fn missing(&self) -> Option<&'static str> {
        match self.screen {
            Screen::Where => {
                let Some(row) = self.chosen_row() else {
                    return Some(self.t(
                        "Choose where to install.",
                        "எங்கு நிறுவுவது என்று தேர்ந்தெடுக்கவும்.",
                    ));
                };
                if row.refusal().is_some() {
                    return Some(self.t(
                        "That choice is not possible here.",
                        "இந்தத் தேர்வு இங்கு இயலாது.",
                    ));
                }
                if self.encrypt && self.passphrase.chars().count() < 8 {
                    return Some(self.t(
                        "The passphrase needs 8 characters.",
                        "கடவுச்சொற்றொடருக்கு 8 எழுத்துகள் தேவை.",
                    ));
                }
                if self.encrypt && self.passphrase != self.passphrase2 {
                    return Some(self.t("The passphrases differ.", "கடவுச்சொற்றொடர்கள் பொருந்தவில்லை."));
                }
                let disk = self.chosen_disk()?;
                if row.mode() == Mode::EraseDisk
                    && self.erase_word.trim() != model::short_name(disk)
                {
                    return Some(self.t(
                        "Type the disk's name to erase it.",
                        "அழிக்க வட்டின் பெயரைத் தட்டச்சு செய்யவும்.",
                    ));
                }
                if row.mode() == Mode::Manual && self.root.is_none() {
                    return Some(self.t(
                        "Choose a partition for NexusOS.",
                        "NexusOS-க்கு ஒரு பகிர்வைத் தேர்ந்தெடுக்கவும்.",
                    ));
                }
                None
            }
            Screen::You => {
                if self.full_name.trim().is_empty() || !answers::valid_full_name(&self.full_name) {
                    Some(self.t(
                        "Type your name (no ':' or ',').",
                        "உங்கள் பெயரைத் தட்டச்சு செய்யவும்.",
                    ))
                } else if !answers::valid_username(&self.username) {
                    Some(self.t(
                        "Account name: small letters and digits, starting with a letter.",
                        "கணக்குப் பெயர்: சிறிய ஆங்கில எழுத்துகள், எண்கள்.",
                    ))
                } else if !answers::valid_hostname(&self.hostname) {
                    Some(self.t(
                        "Computer name: letters, digits and '-'.",
                        "கணினிப் பெயர்: எழுத்துகள், எண்கள், '-'.",
                    ))
                } else if self.password.is_empty() {
                    Some(self.t("Type a password.", "கடவுச்சொல்லைத் தட்டச்சு செய்யவும்."))
                } else if self.password != self.password2 {
                    Some(self.t("The passwords differ.", "கடவுச்சொற்கள் பொருந்தவில்லை."))
                } else {
                    None
                }
            }
            Screen::Check => match &self.plan {
                Some(Ok(_)) => None,
                _ => Some(""),
            },
            _ => None,
        }
    }

    /// The focusable things of this screen, in order.
    pub fn items(&self) -> Vec<At> {
        let mut list = Vec::new();
        match self.screen {
            Screen::Welcome => list.extend([At::Lang(0), At::Lang(1), At::Try, At::Start]),
            Screen::Keyboard => {
                list.extend((0..KEYBOARDS.len()).map(At::Layout));
                list.push(At::TryField);
            }
            Screen::Network => {
                list.extend((0..self.net.networks.len().min(6)).map(At::Net));
                if self.net_pick.is_some() {
                    list.extend([At::NetPassword, At::NetConnect]);
                }
                if self.net.has_wifi {
                    list.push(At::NetScan);
                }
            }
            Screen::Where => {
                let disks = self.disks().len();
                if disks > 1 {
                    list.extend((0..disks).map(At::Disk));
                }
                let rows = self.rows();
                for (i, row) in rows.iter().enumerate() {
                    if row.refusal().is_none() {
                        list.push(At::Row(i));
                    }
                }
                if self.slider().is_some() {
                    list.push(At::Size);
                }
                match self.chosen_row().map(|r| r.mode()) {
                    Some(Mode::EraseDisk) => list.push(At::EraseWord),
                    Some(Mode::Manual) => {
                        let n = self.chosen_disk().map_or(0, |d| d.partitions.len());
                        list.extend((0..n).map(At::Root));
                        list.extend((0..n).map(At::Esp));
                        if self.encrypt {
                            list.extend((0..n).map(At::Boot));
                        }
                    }
                    _ => {}
                }
                if self.row.is_some() {
                    list.push(At::Encrypt);
                    if self.encrypt {
                        list.extend([At::Passphrase, At::Passphrase2]);
                    }
                }
            }
            Screen::You => {
                list.extend([
                    At::Name,
                    At::User,
                    At::Host,
                    At::Password,
                    At::Password2,
                    At::ZoneSearch,
                ]);
                list.extend((0..self.found_zones().len()).map(At::Zone));
                list.extend([At::Hour(0), At::Hour(1)]);
            }
            Screen::Extras => {
                list.push(At::Fonts);
                if self.has_nvidia() {
                    list.push(At::Nvidia);
                }
            }
            Screen::Check => {}
            Screen::Installing => list.push(At::Log),
            Screen::Done => {
                if matches!(self.outcome, Some(Outcome::Installed { .. })) {
                    list.push(At::Restart);
                }
                list.extend([At::Log, At::SaveLog]);
            }
        }
        if !matches!(
            self.screen,
            Screen::Welcome | Screen::Installing | Screen::Done
        ) {
            list.extend([At::Back, At::Next]);
        }
        list
    }

    fn focus_on(&mut self, at: At) -> Task<Message> {
        self.focus = at;
        // Focusing also takes the keyboard from every other field.
        operation::focus(at.id())
    }

    fn step_focus(&mut self, step: isize) -> Task<Message> {
        let items = self.items();
        if items.is_empty() {
            return Task::none();
        }
        let n = items.len() as isize;
        let at = items.iter().position(|a| *a == self.focus);
        let next = match at {
            Some(i) => (i as isize + step).rem_euclid(n),
            None if step > 0 => 0,
            None => n - 1,
        };
        self.focus_on(items[next as usize])
    }

    fn enter(&mut self, screen: Screen, cx: &mut Cx<Message>) -> Task<Message> {
        self.screen = screen;
        let first = match screen {
            Screen::Welcome => At::Start,
            Screen::Keyboard => At::Layout(self.layout),
            Screen::Network => At::Next,
            Screen::Where => self.row.map_or(At::Next, At::Row),
            Screen::You => At::Name,
            Screen::Extras => At::Next,
            Screen::Check => At::Next,
            Screen::Installing => At::Log,
            Screen::Done if matches!(self.outcome, Some(Outcome::Installed { .. })) => At::Restart,
            Screen::Done => At::SaveLog,
        };
        let mut tasks = vec![self.focus_on(first)];
        match screen {
            Screen::Network if self.wifi.is_none() => {
                let handle = network::start();
                self.net = handle.state();
                tasks.push(Task::run(handle.updates(), |u| Message::Net(Box::new(u))));
                handle.send(network::Command::Scan);
                self.wifi = Some(handle);
            }
            Screen::Check => {
                self.plan = None;
                self.asked += 1;
                let n = self.asked;
                match self.answers() {
                    Some(a) => tasks.push(blocking(
                        move || engine::plan(&a).map(Arc::new),
                        move |r| Message::Planned(n, r),
                    )),
                    None => cx.toast("Choose where to install."),
                }
            }
            _ => {}
        }
        Task::batch(tasks)
    }

    fn pick_row(&mut self, i: usize) {
        let rows = self.rows();
        let Some(row) = rows.get(i).filter(|r| r.refusal().is_none()) else {
            return;
        };
        if let Row::Choice(c) = row {
            self.size = c.default_gib;
        }
        self.row = Some(i);
        self.erase_word.clear();
    }

    /// The first choice that is possible and harms nothing.
    fn suggest(&mut self) {
        self.row = None;
        self.root = None;
        self.esp = None;
        self.boot = None;
        let found = self.rows().iter().position(|r| {
            r.refusal().is_none() && !matches!(r.mode(), Mode::EraseDisk | Mode::Manual)
        });
        if let Some(i) = found {
            self.pick_row(i);
        }
    }

    fn install(&mut self, cx: &mut Cx<Message>) -> Task<Message> {
        let Some(Ok(plan)) = &self.plan else {
            return Task::none();
        };
        let events = engine::apply(
            plan,
            &self.password,
            self.encrypt.then_some(self.passphrase.as_str()),
        );
        self.awake = Some(session::Awake::new());
        for secret in [
            &mut self.password,
            &mut self.password2,
            &mut self.passphrase,
            &mut self.passphrase2,
        ] {
            wipe(secret);
        }
        self.percent = 0;
        self.now = self.t("Starting", "தொடங்குகிறது").into();
        let enter = self.enter(Screen::Installing, cx);
        Task::batch([enter, Task::run(events, Message::Engine)])
    }

    fn next(&mut self, cx: &mut Cx<Message>) -> Task<Message> {
        // The reason stands beside the button already.
        if self.missing().is_some() {
            return Task::none();
        }
        let to = match self.screen {
            Screen::Welcome => Screen::Keyboard,
            Screen::Keyboard => Screen::Network,
            Screen::Network => Screen::Where,
            Screen::Where => Screen::You,
            Screen::You => Screen::Extras,
            Screen::Extras => Screen::Check,
            Screen::Check => return self.install(cx),
            Screen::Installing | Screen::Done => return Task::none(),
        };
        self.enter(to, cx)
    }

    fn back(&mut self, cx: &mut Cx<Message>) -> Task<Message> {
        let to = match self.screen {
            Screen::Keyboard => Screen::Welcome,
            Screen::Network => Screen::Keyboard,
            Screen::Where => Screen::Network,
            Screen::You => Screen::Where,
            Screen::Extras => Screen::You,
            Screen::Check => Screen::Extras,
            _ => return Task::none(),
        };
        self.enter(to, cx)
    }

    fn connect(&mut self) {
        let (Some(wifi), Some(ssid)) = (&self.wifi, &self.net_pick) else {
            return;
        };
        let password = (!self.net_password.is_empty()).then(|| Secret(self.net_password.clone()));
        wifi.send(network::Command::Connect {
            ssid: ssid.clone(),
            password,
            hidden: false,
            security: None,
        });
        self.net_note = self.t("Connecting…", "இணைக்கிறது…").into();
        wipe(&mut self.net_password);
        self.net_pick = None;
    }

    fn go(&mut self, at: At, cx: &mut Cx<Message>) -> Task<Message> {
        if at.is_field() {
            return self.focus_on(at);
        }
        self.focus = at;
        match at {
            At::Lang(i) => self.lang = [Lang::English, Lang::Tamil][i.min(1)],
            At::Try => cx.close(),
            At::Start => return self.next(cx),
            At::Layout(i) => {
                self.layout = i.min(KEYBOARDS.len() - 1);
                let (_, layout, variant) = KEYBOARDS[self.layout];
                session::keyboard(layout, variant);
            }
            At::Net(i) => {
                if let Some(n) = self.net.networks.get(i).cloned() {
                    self.net_pick = Some(n.ssid);
                    self.net_note.clear();
                    if n.security.needs_password() && n.saved.is_none() {
                        return self.focus_on(At::NetPassword);
                    }
                    self.connect();
                }
            }
            At::NetConnect => self.connect(),
            At::NetScan => {
                if let Some(w) = &self.wifi {
                    w.send(network::Command::Scan);
                }
            }
            At::Disk(i) => {
                if i != self.disk {
                    self.disk = i;
                    self.suggest();
                }
            }
            At::Row(i) => self.pick_row(i),
            At::Encrypt => self.encrypt = !self.encrypt,
            At::Root(i) => self.root = Some(i),
            At::Esp(i) => self.esp = Some(i),
            At::Boot(i) => self.boot = Some(i),
            At::Zone(i) => {
                if let Some(z) = self.found_zones().get(i).map(|z| (*z).clone()) {
                    self.zone = z;
                    self.zone_search.clear();
                    self.focus = At::Zone(0);
                }
            }
            At::Hour(i) => self.h12 = i == 1,
            At::Fonts => self.fonts = !self.fonts,
            At::Nvidia => self.nvidia = !self.nvidia,
            At::Log => {
                self.show_log = !self.show_log;
                self.log = session::log_tail(200);
            }
            At::Back => return self.back(cx),
            At::Next => return self.next(cx),
            At::Restart => session::restart(),
            At::SaveLog => {
                self.saved = Some(match session::save_log() {
                    Ok(path) => format!("{} {}", self.t("Saved to", "சேமித்தது:"), path.display()),
                    Err(e) => e,
                });
            }
            _ => {}
        }
        Task::none()
    }

    fn typed(&mut self, at: At, text: String) {
        self.focus = at;
        match at {
            At::TryField => self.try_text = text,
            At::NetPassword => self.net_password = text,
            At::Passphrase => self.passphrase = text,
            At::Passphrase2 => self.passphrase2 = text,
            At::EraseWord => self.erase_word = text,
            At::Name => {
                self.full_name = text;
                if !self.user_edited {
                    self.username = model::account_name(&self.full_name);
                    self.hostname = if self.username.is_empty() {
                        "nexus".into()
                    } else {
                        format!("{}-pc", self.username.replace('_', "-"))
                    };
                }
            }
            At::User => {
                self.username = text;
                self.user_edited = true;
            }
            At::Host => {
                self.hostname = text;
                self.user_edited = true;
            }
            At::Password => self.password = text,
            At::Password2 => self.password2 = text,
            At::ZoneSearch => self.zone_search = text,
            _ => {}
        }
    }

    fn event(&mut self, event: engine::Event, cx: &mut Cx<Message>) -> Task<Message> {
        match event {
            engine::Event::Progress {
                percent, message, ..
            } => {
                self.percent = percent.max(self.percent);
                self.now = message;
                if self.show_log {
                    self.log = session::log_tail(200);
                }
                return Task::none();
            }
            engine::Event::Done { warnings, others } => {
                self.outcome = Some(Outcome::Installed { warnings, others });
            }
            engine::Event::Failed {
                message,
                disk_state,
            } => {
                self.outcome = Some(Outcome::Failed {
                    message,
                    disk_state,
                });
            }
        }
        self.awake = None;
        self.show_log = false;
        self.enter(Screen::Done, cx)
    }
}

impl App for Setup {
    type Message = Message;

    fn new(_args: &[String], _cx: &mut Cx<Message>) -> Self {
        let read = |p: &str| std::fs::read_to_string(p).unwrap_or_default();
        let zones = model::zones(&read("/usr/share/zoneinfo/zone1970.tab"));
        let current = read("/etc/timezone").trim().to_string();
        let zone = if zones.contains(&current) && !current.ends_with("UTC") {
            current
        } else {
            "Asia/Kolkata".into()
        };
        Self {
            lang: Lang::English,
            screen: Screen::Welcome,
            focus: At::Start,
            layout: 0,
            try_text: String::new(),
            wifi: None,
            net: Arc::default(),
            net_pick: None,
            net_password: String::new(),
            net_note: String::new(),
            probe: None,
            disk: 0,
            row: None,
            size: 0,
            encrypt: false,
            passphrase: String::new(),
            passphrase2: String::new(),
            erase_word: String::new(),
            root: None,
            esp: None,
            boot: None,
            full_name: String::new(),
            username: String::new(),
            user_edited: false,
            hostname: "nexus".into(),
            password: String::new(),
            password2: String::new(),
            zones,
            zone,
            zone_search: String::new(),
            h12: false,
            fonts: false,
            nvidia: false,
            plan: None,
            asked: 0,
            percent: 0,
            now: String::new(),
            show_log: false,
            log: String::new(),
            outcome: None,
            saved: None,
            awake: None,
        }
    }

    /// The disks are read while the first questions are answered.
    fn opened(&mut self, _cx: &mut Cx<Message>) -> Task<Message> {
        blocking(|| engine::probe().map(Arc::new), Message::Probed)
    }

    fn update(&mut self, message: Message, cx: &mut Cx<Message>) -> Task<Message> {
        match message {
            Message::Go(at) => return self.go(at, cx),
            Message::Typed(at, text) => self.typed(at, text),
            Message::SizeTo(v) => {
                self.size = v.into();
                self.focus = At::Size;
            }
            Message::Probed(found) => {
                self.probe = Some(found);
                self.disk = 0;
                self.suggest();
                if self.screen == Screen::Where
                    && self.focus == At::Next
                    && let Some(i) = self.row
                {
                    return self.focus_on(At::Row(i));
                }
            }
            Message::Planned(n, plan) => {
                if n == self.asked && self.screen == Screen::Check {
                    self.plan = Some(plan);
                }
            }
            Message::Engine(e) => return self.event(e, cx),
            Message::Net(update) => match *update {
                Update::State(s) => self.net = s,
                Update::Event(network::Event::Connected { name }) => {
                    self.net_note = format!("{} {name}", self.t("Connected to", "இணைந்தது:"));
                }
                Update::Event(network::Event::ConnectFailed { name, .. }) => {
                    self.net_note = format!(
                        "{} {name}. {}",
                        self.t("Could not connect to", "இணைக்க முடியவில்லை:"),
                        self.t("Check the password.", "கடவுச்சொல்லைச் சரிபார்க்கவும்.")
                    );
                }
                Update::Event(_) => {}
            },
            Message::Step(step) => return self.step_focus(step),
            Message::Closing => cx.dialog(Dialog {
                title: self.t("The installation is running", "நிறுவல் நடைபெறுகிறது").into(),
                body: self
                    .t(
                        "It goes on even if this window is closed, but you will not see how it ends.",
                        "சாளரத்தை மூடினாலும் நிறுவல் தொடரும்; ஆனால் முடிவைக் காண இயலாது.",
                    )
                    .into(),
                actions: vec![
                    ("Close anyway", Some(Message::CloseAnyway)),
                    ("Keep open", Some(Message::KeepOpen)),
                ],
            }),
            Message::KeepOpen => {}
            Message::CloseAnyway => cx.close(),
        }
        Task::none()
    }

    fn view<'a>(&'a self, cx: &'a Cx<Message>) -> Element<'a, Message> {
        view::page(self, cx.ui)
    }

    fn key(&self, press: &KeyPress) -> Option<Message> {
        let Key::Named(named) = press.key else {
            return None;
        };
        let at = self.focus;
        let go = |a: At| Some(Message::Go(a));
        match named {
            Named::Tab => Some(Message::Step(if press.modifiers.shift() { -1 } else { 1 })),
            Named::ArrowUp if !at.is_field() => Some(Message::Step(-1)),
            Named::ArrowDown if !at.is_field() => Some(Message::Step(1)),
            // A field's own Enter is its `on_submit`.
            Named::Enter if press.captured => None,
            Named::Enter | Named::Space if !at.is_field() => go(at),
            Named::ArrowLeft | Named::ArrowRight if at == At::Size => {
                let (min, max) = self.slider()?;
                let step = if named == Named::ArrowLeft { -1 } else { 1 };
                let v = self.size.saturating_add_signed(step).clamp(min, max);
                Some(Message::SizeTo(v as u32))
            }
            _ => None,
        }
    }

    fn claims(&self, press: &KeyPress) -> bool {
        // One window: there is nothing a second one could do.
        matches!(&press.key, Key::Character(c) if c.as_str() == "n" && press.modifiers.control())
    }

    fn reuse(&mut self, _args: &[String], _cx: &mut Cx<Message>) -> Option<Task<Message>> {
        Some(Task::none())
    }

    fn may_close(&self) -> Option<Message> {
        (self.screen == Screen::Installing).then_some(Message::Closing)
    }

    fn debug(&self) -> serde_json::Value {
        let rows: Vec<_> = self
            .rows()
            .iter()
            .map(|r| {
                json!({
                    "mode": r.mode(),
                    "name": match r { Row::Choice(c) => c.name.clone(), Row::Manual => String::new() },
                    "refused": r.refusal().map(|w| w.code.clone()),
                })
            })
            .collect();
        json!({
            "screen": format!("{:?}", self.screen),
            "focus": format!("{:?}", self.focus),
            "missing": self.missing(),
            "probed": matches!(self.probe, Some(Ok(_))),
            "rows": rows,
            "row": self.row,
            "size": self.size,
            "username": self.username,
            "hostname": self.hostname,
            "zone": self.zone,
            "layout": self.layout,
            "plan": match &self.plan {
                None => json!(null),
                Some(Ok(p)) => json!({
                    "changes": p.changes,
                    "keeps": p.keeps,
                    "warnings": p.warnings,
                    "button": view::install_button(self),
                }),
                Some(Err(e)) => json!({ "refused": e.code, "message": e.message }),
            },
            "percent": self.percent,
            "now": self.now,
            "outcome": match &self.outcome {
                None => json!(null),
                Some(Outcome::Installed { warnings, others }) =>
                    json!({ "installed": true, "warnings": warnings, "others": others }),
                Some(Outcome::Failed { message, disk_state }) =>
                    json!({ "installed": false, "message": message, "disk_state": disk_state }),
            },
            "saved": self.saved,
        })
    }
}
