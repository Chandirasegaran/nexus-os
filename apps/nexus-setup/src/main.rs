//! The installer's window. It runs as the live user; the engine does the work
//! through `pkexec`. One question per screen, nothing is written before the
//! last one.

mod art;
mod byhand;
mod engine;
mod model;
mod session;
mod view;

use iced::keyboard::{Key, key::Named};
use iced::widget::{Id, operation};
use iced::{Element, Size, Task};
use model::KEYBOARDS;
use nexus_app::{App, Cx, Dialog, Info, KeyPress};
use nexus_installer::answers::{self, Answers, Fs, Keyboard, Manual, Mode, Nvidia, Use};
use nexus_installer::plan::{self, Choice, Plan, Why};
use nexus_installer::probe::{Disk, Probe};
use nexus_system::{Secret, Update, network};
use nexus_ui::anim_icon::Motion;
use serde_json::json;
use std::sync::Arc;
use std::time::Instant;

fn main() -> std::process::ExitCode {
    let mut info = Info::new("org.nexusos.Setup", "setup", "Install NexusOS");
    // Fits above the task bar of a 1280x800 and a 1366x768 screen.
    info.size = Size::new(1100.0, 660.0);
    info.min_size = Size::new(760.0, 540.0);
    nexus_app::run::<Setup>(info)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Screen {
    Welcome,
    Keyboard,
    Network,
    Where,
    /// Partitions by hand, part of the step "Where".
    Hand,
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
    /// A piece of the disk, in the picture and the list.
    Part(usize),
    HandSize,
    /// 0 leaves it as it is.
    HandUse(usize),
    HandFs(usize),
    HandTyped,
    HandApply,
    HandCreate,
    HandFormat,
    HandDelete,
    Undo,
    Reset,
    Suggest,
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
                | At::HandSize
                | At::HandTyped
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
    /// A frame of something that moves.
    Tick(Instant),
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
    pub hand: byhand::Hand,
    pub motion: Motion,
    pub wall: Option<iced::widget::image::Handle>,
    /// The clock of the things that move.
    now_at: Instant,
    opened_at: Option<Instant>,
    /// The disk after the install on "Where", and the widths it moves from.
    after: Vec<model::Segment>,
    from: Vec<f32>,
    slid_at: Option<Instant>,
    reduce: bool,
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
        if !disk.table.is_empty() {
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

    /// What the by-hand page stands on.
    pub fn ground(&self) -> Option<byhand::Ground<'_>> {
        match &self.probe {
            Some(Ok(probe)) => Some(byhand::Ground {
                probe,
                disk: self.chosen_disk()?,
                encrypt: self.encrypt,
                username: &self.username,
            }),
            _ => None,
        }
    }

    pub fn offered(&self, fs: Fs) -> bool {
        fs == Fs::Ext4
            || matches!(&self.probe, Some(Ok(p)) if p.filesystems.iter().any(|f| f == fs.name()))
    }

    /// Is the chosen piece going to be formatted?
    pub fn formats(&self, g: byhand::Ground, item: &plan::hand::Item) -> bool {
        let chosen = match g.part(item) {
            Some(p) => self.hand.format || byhand::must_format(self.hand.mount, p),
            None => true,
        };
        chosen && !matches!(self.hand.mount, Some(Use::Swap | Use::Boot))
    }

    /// The partition's name is asked: to delete it, or to format what holds
    /// something.
    pub fn asks_name(&self, g: byhand::Ground, item: &plan::hand::Item) -> bool {
        g.part(item).is_some_and(|p| {
            let format = self.hand.format || byhand::must_format(self.hand.mount, p);
            self.hand.asking || (format && byhand::holds_something(p))
        })
    }

    /// How far the wallpaper has opened.
    pub fn opening(&self) -> f32 {
        self.opened_at
            .map_or(1.0, |from| art::eased(from, self.now_at, art::OPENING))
    }

    /// The disk after the install and the widths to draw it with now.
    pub fn after_shown(&self) -> (Vec<model::Segment>, Vec<f32>) {
        let to = view::shares(&self.after);
        let t = self
            .slid_at
            .map_or(1.0, |from| art::eased(from, self.now_at, art::SLIDE));
        let widths = to
            .iter()
            .enumerate()
            .map(|(i, to)| {
                let from = self.from.get(i).copied().unwrap_or(0.0);
                from + (to - from) * t
            })
            .collect();
        (self.after.clone(), widths)
    }

    pub fn after_of(&self, plan: &Plan) -> Vec<model::Segment> {
        let (Some(disk), Some(g)) = (self.chosen_disk(), self.ground()) else {
            return Vec::new();
        };
        if plan.layout.hand.is_some() {
            model::by_hand(disk, &self.hand.preview(g).items)
        } else {
            model::after(disk, &plan.layout)
        }
    }

    pub fn keeps_others(&self) -> bool {
        matches!(&self.plan, Some(Ok(p)) if !p.keeps.is_empty())
    }

    /// Works out the picture "After" of the page "Where", and moves to it.
    fn retarget(&mut self) -> Task<Message> {
        if self.screen != Screen::Where {
            return Task::none();
        }
        let manual = self.chosen_row().is_some_and(|r| r.mode() == Mode::Manual);
        let mut after = Vec::new();
        if let (Some(mut a), Some(Ok(probe)), Some(disk), false) =
            (self.answers(), &self.probe, self.chosen_disk(), manual)
        {
            // Stand-ins for what the next pages ask.
            a.full_name = "A".into();
            (a.username, a.hostname) = ("a".into(), "a".into());
            a.locale = "en_US.UTF-8".into();
            a.encrypt = self.encrypt;
            if let Ok(plan) = plan::plan(probe, &a) {
                after = model::after(disk, &plan.layout);
            }
        }
        if after == self.after {
            return Task::none();
        }
        let widths = self.after_shown().1;
        // A new part grows from nothing where it appears.
        self.from = after
            .iter()
            .map(|new| {
                self.after
                    .iter()
                    .position(|old| old.look == new.look && old.name == new.name)
                    .and_then(|i| widths.get(i).copied())
                    .unwrap_or(0.0)
            })
            .collect();
        self.after = after;
        if self.reduce {
            self.from = view::shares(&self.after);
            return Task::none();
        }
        self.now_at = Instant::now();
        self.slid_at = Some(self.now_at);
        art::frames(art::SLIDE)
    }

    /// The icons move once.
    fn wave(&mut self) -> Task<Message> {
        self.motion.play(Instant::now());
        if self.motion.moving() {
            art::frames(nexus_ui::anim_icon::LONGEST)
        } else {
            Task::none()
        }
    }

    fn answers(&self) -> Option<Answers> {
        let disk = self.chosen_disk()?;
        let row = self.chosen_row()?;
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
            manual: Manual {
                changes: if manual {
                    self.hand.changes.clone()
                } else {
                    Vec::new()
                },
                ..Manual::default()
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
    pub fn missing(&self) -> Option<String> {
        if let (Screen::Hand | Screen::You, Some(g)) = (self.screen, self.ground())
            && self.chosen_row().is_some_and(|r| r.mode() == Mode::Manual)
        {
            let found = self.hand.preview(g);
            let problem = found
                .missing
                .iter()
                .find(|r| self.screen == Screen::Hand || r.code == "home-owner");
            if let Some(r) = problem {
                return Some(byhand::why(r.code, &r.message, self.lang));
            }
        }
        self.unanswered().map(String::from)
    }

    fn unanswered(&self) -> Option<&'static str> {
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
                if self.chosen_row().map(|r| r.mode()) == Some(Mode::EraseDisk) {
                    list.push(At::EraseWord);
                }
                if self.row.is_some() {
                    list.push(At::Encrypt);
                    if self.encrypt {
                        list.extend([At::Passphrase, At::Passphrase2]);
                    }
                }
            }
            Screen::Hand => list.extend(self.hand_items()),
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
                    list.extend([At::Restart, At::Try]);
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

    /// The by-hand page's controls, in the order they are drawn.
    fn hand_items(&self) -> Vec<At> {
        let Some(g) = self.ground() else {
            return Vec::new();
        };
        let found = self.hand.preview(g);
        let mut list: Vec<At> = (0..byhand::shown(&found, g.disk).len())
            .map(At::Part)
            .collect();
        let Some(item) = self.hand.chosen(&found) else {
            return list;
        };
        let part = g.part(item);
        let locked = part.is_some_and(|p| plan::hand::protected(g.disk, p).is_some());
        if !locked && item.auto.is_none() {
            if item.free || part.is_some_and(|p| plan::hand::smallest(g.disk, p).is_ok()) {
                list.push(At::HandSize);
            }
            if part.is_some() {
                list.push(At::HandUse(0));
            }
            list.extend((1..=byhand::USES.len()).map(At::HandUse));
            if self.formats(g, item) {
                let systems = byhand::FILE_SYSTEMS.into_iter().enumerate();
                list.extend(
                    systems
                        .filter(|(_, f)| self.offered(*f))
                        .map(|(i, _)| At::HandFs(i)),
                );
            }
            if self.asks_name(g, item) {
                list.push(At::HandTyped);
            }
            if item.free {
                list.push(At::HandCreate);
            } else {
                list.push(At::HandApply);
                if part.is_some_and(|p| !byhand::must_format(self.hand.mount, p)) {
                    list.push(At::HandFormat);
                }
                list.push(At::HandDelete);
            }
        }
        if self.hand.can_undo() {
            list.push(At::Undo);
        }
        if !self.hand.changes.is_empty() {
            list.push(At::Reset);
        }
        list.push(At::Suggest);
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
        // A page longer than the window goes along with the focus.
        let along = next as f32 / (n - 1).max(1) as f32;
        Task::batch([
            operation::snap_to(
                Id::new(view::PAGE),
                iced::widget::scrollable::RelativeOffset { x: 0.0, y: along },
            ),
            self.focus_on(items[next as usize]),
        ])
    }

    fn enter(&mut self, screen: Screen, cx: &mut Cx<Message>) -> Task<Message> {
        self.screen = screen;
        let first = match screen {
            Screen::Welcome => At::Start,
            Screen::Keyboard => At::Layout(self.layout),
            Screen::Network => At::Next,
            Screen::Where => self.row.map_or(At::Next, At::Row),
            Screen::Hand => At::Suggest,
            Screen::You => At::Name,
            Screen::Extras => At::Next,
            Screen::Check => At::Next,
            Screen::Installing => At::Log,
            Screen::Done if matches!(self.outcome, Some(Outcome::Installed { .. })) => At::Restart,
            Screen::Done => At::SaveLog,
        };
        let mut tasks = vec![
            operation::snap_to(
                Id::new(view::PAGE),
                iced::widget::scrollable::RelativeOffset { x: 0.0, y: 0.0 },
            ),
            self.focus_on(first),
            self.wave(),
        ];
        if screen == Screen::Hand {
            let mut hand = std::mem::take(&mut self.hand);
            if let Some(g) = self.ground() {
                hand.select(g, hand.sel);
            }
            self.hand = hand;
        }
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
        self.hand = byhand::Hand::default();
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
            Screen::Where if self.chosen_row().is_some_and(|r| r.mode() == Mode::Manual) => {
                Screen::Hand
            }
            Screen::Where | Screen::Hand => Screen::You,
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
            Screen::Hand => Screen::Where,
            Screen::You if self.chosen_row().is_some_and(|r| r.mode() == Mode::Manual) => {
                Screen::Hand
            }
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
            At::Row(i) => {
                self.pick_row(i);
                return self.wave();
            }
            At::Encrypt => self.encrypt = !self.encrypt,
            At::Part(_)
            | At::HandUse(_)
            | At::HandFs(_)
            | At::HandApply
            | At::HandCreate
            | At::HandFormat
            | At::HandDelete
            | At::Undo
            | At::Reset
            | At::Suggest => return self.by_hand(at),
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

    fn by_hand(&mut self, at: At) -> Task<Message> {
        let mut hand = std::mem::take(&mut self.hand);
        if let Some(g) = self.ground() {
            match at {
                At::Part(i) => {
                    let found = hand.preview(g);
                    if let Some(start) = byhand::shown(&found, g.disk).get(i).map(|x| x.start) {
                        hand.select(g, start);
                    }
                }
                At::HandUse(i) => {
                    hand.mount = i.checked_sub(1).and_then(|i| byhand::USES.get(i).copied());
                    hand.asking = false;
                }
                At::HandFs(i) => hand.fs = byhand::FILE_SYSTEMS[i.min(2)],
                At::HandFormat => {
                    hand.format = !hand.format;
                    hand.asking = false;
                }
                At::HandApply => hand.apply(g),
                At::HandCreate => hand.create(g),
                At::HandDelete => hand.delete(g),
                At::Undo => hand.undo(g),
                At::Reset => hand.start_again(g),
                At::Suggest => hand.suggest(g),
                _ => {}
            }
        }
        let asking = hand.asking;
        self.hand = hand;
        if at == At::HandDelete && asking {
            return self.focus_on(At::HandTyped);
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
            At::HandSize => self.hand.size = text,
            At::HandTyped => self.hand.typed = text,
            _ => {}
        }
    }

    fn react(&mut self, message: Message, cx: &mut Cx<Message>) -> Task<Message> {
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
                self.after.clear();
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
            Message::Tick(_) => {}
        }
        Task::none()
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
            hand: byhand::Hand::default(),
            motion: Motion::new(false),
            wall: None,
            now_at: Instant::now(),
            opened_at: None,
            after: Vec::new(),
            from: Vec::new(),
            slid_at: None,
            reduce: false,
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
    fn opened(&mut self, cx: &mut Cx<Message>) -> Task<Message> {
        self.reduce = !matches!(
            nexus_ui::motion::policy(cx.reduce_motion),
            nexus_motion::Policy::Full
        );
        self.motion = Motion::new(cx.reduce_motion);
        self.wall = art::wallpaper();
        let mut tasks = vec![blocking(|| engine::probe().map(Arc::new), Message::Probed)];
        if !self.reduce {
            self.now_at = Instant::now();
            self.opened_at = Some(self.now_at);
            tasks.push(art::frames(art::OPENING));
        }
        Task::batch(tasks)
    }

    fn update(&mut self, message: Message, cx: &mut Cx<Message>) -> Task<Message> {
        if let Message::Tick(now) = message {
            self.now_at = now;
            self.motion.tick(now);
            return Task::none();
        }
        let task = self.react(message, cx);
        Task::batch([task, self.retarget()])
    }

    fn view<'a>(&'a self, cx: &'a Cx<Message>) -> Element<'a, Message> {
        nexus_ui::steady(nexus_ui::glide(view::page(self, cx.ui), cx.reduce_motion))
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
            "hand": self.ground().filter(|_| self.screen == Screen::Hand).map(|g| {
                let found = self.hand.preview(g);
                let items: Vec<_> = byhand::shown(&found, g.disk)
                    .iter()
                    .map(|i| json!({
                        "path": i.path, "start": i.start, "sectors": i.sectors, "free": i.free,
                        "new": i.new, "mount": i.mount, "format": i.format,
                    }))
                    .collect();
                json!({
                    "items": items,
                    "sel": self.hand.sel,
                    "changes": self.hand.changes.len(),
                    "size": self.hand.size,
                    "lines": found.lines.iter().map(plan::hand::What::english).collect::<Vec<_>>(),
                    "missing": found.missing.iter().map(|r| r.code).collect::<Vec<_>>(),
                    "note": self.hand.note.as_ref().map(|n| n.0),
                })
            }),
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
