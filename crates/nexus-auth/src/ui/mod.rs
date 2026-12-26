//! The clock, the user, one field. The lock screen and the login screen draw
//! the same view and differ only in what they do with its [`Act`]s. The lock
//! screen has a cover before it.

mod back;
pub mod corner;
pub mod cover;
pub mod ground;
pub mod osk;
mod print;
pub mod sign;

pub use corner::{Access, Power, Signs};
pub use cover::{Cover, Media, Music, plain};
use corner::{Kind, Menu};
use sign::{Sensor, Sign, State};

use crate::{look::Look, pin::Reply, secret::Secret, wait::Wait};
use iced::{
    Alignment, Background, Border, Color, ContentFit, Element, Length,
    font::Weight,
    keyboard::{
        Key, Modifiers,
        key::{Code, Named, Physical},
    },
    widget::{button, column, container, image, mouse_area, responsive, row, space, stack, text},
};
use nexus_ui::{Ui, glyph, weight};
use std::time::{Duration, Instant};

const EYE: &str = "M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12ZM12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6Z";
const EYE_OFF: &str = "M3 3l18 18M10.6 5.1A10.9 10.9 0 0 1 12 5c6.5 0 10 7 10 7a17.6 17.6 0 0 1-3.2 4.1M6.6 6.6C3.6 8.6 2 12 2 12s3.5 7 10 7a9.7 9.7 0 0 0 4.2-.9M9.9 9.9a3 3 0 0 0 4.2 4.2";
const GO: &str = "M5 12h14M13 6l6 6-6 6";
/// Dots drawn; a longer password shows no more of them.
const DOTS: usize = 24;
/// From the cover to the password and back.
const TURN: Duration = Duration::from_millis(220);
/// [`TURN`], which the tests stretch to take pictures in the middle of it.
fn turn() -> Duration {
    static SET: std::sync::OnceLock<Duration> = std::sync::OnceLock::new();
    *SET.get_or_init(|| {
        std::env::var("NEXUS_TURN_MS")
            .ok()
            .and_then(|s| s.parse().ok())
            .map_or(TURN, |ms: u64| Duration::from_millis(ms.max(1)))
    })
}
/// Without a key for this long the password step goes back to the cover.
pub const IDLE: Duration = Duration::from_secs(30);
/// "Larger text" draws everything this much bigger.
pub const LARGER: f32 = 1.25;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Step {
    Cover,
    #[default]
    Password,
}

/// Something Tab can reach beside the field, the eye, people and buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Control {
    Field,
    Eye,
    /// Between the PIN and the password.
    Switch,
    Person(usize),
    Button(usize),
    Media(Media),
    Menu(Kind),
}

/// What the person did that the program has to act on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    Submit,
    ChooseUser(usize),
    /// Handled here: the programs have nothing to do.
    Switch,
    Button(usize),
    /// A button of the music card.
    Media(Media),
    /// Sleep, restart or shut down, already confirmed where that is asked.
    Power(Power),
    /// An accessibility choice changed, to be kept.
    Access,
    /// Look for the face once more.
    LookAgain,
}

#[derive(Debug, Clone)]
pub enum Message {
    Key {
        /// Where on the keyboard, to tell a repeat from a second tap.
        code: Physical,
        key: Key,
        modifiers: Modifiers,
        text: Option<String>,
    },
    /// A key was let go; `None`: all of them.
    KeyUp(Option<Physical>),
    Eye,
    Act(Act),
    /// A button of the mouse or a finger went down or up outside any button.
    Pressed,
    Released,
    /// Open or close a corner menu.
    Toggle(Kind),
    /// The face sign was clicked: look again.
    LookAgain,
    /// An entry of the open menu.
    Pick(usize),
    Dismiss,
    /// A key of the on-screen keyboard, named by its place only.
    Osk(osk::Key),
    /// The next picture of something that moves.
    Frame,
    Nothing,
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
    /// What the PIN service said of this person.
    offered: Option<Reply>,
    /// The box takes the PIN, and nothing else.
    pin: bool,
    /// The password was the last way used here.
    by_password: bool,
    /// The check began with the PIN's last character, not with Enter.
    by_itself: bool,
    /// The keys held down.
    down: Vec<Physical>,
    /// PAM is being asked.
    pub checking: bool,
    /// Enter was pressed while the answer before was still checked or waited
    /// for: what is in the field is sent as soon as that is over.
    ahead: bool,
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
    /// The button that is filled with the accent: the one Enter stands for.
    pub main: Option<&'static str>,
    /// The field is as wide as its place, not a fixed width.
    pub wide: bool,
    /// Which control Tab has reached. On the password step the field is 0.
    focus: Option<usize>,
    pub step: Step,
    /// There is a cover to go back to: the lock screen.
    pub has_cover: bool,
    pub cover: Cover,
    /// The corner buttons are shown.
    pub corner: bool,
    pub signs: Signs,
    pub access: Access,
    /// Restart and shut down ask first.
    pub someone: bool,
    menu: Option<Menu>,
    osk: osk::Osk,
    pub sign: Option<Sign>,
    /// When the step last changed, while that still moves.
    turn: Option<Instant>,
    /// The last key or touch.
    pub touched: Instant,
    pressed: bool,
    ui: Ui,
    h24: bool,
    wallpaper: image::Handle,
    blurred: image::Handle,
    face: Option<image::Handle>,
    /// What the field asks for.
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
            offered: None,
            pin: false,
            by_password: false,
            by_itself: false,
            down: Vec::new(),
            checking: false,
            ahead: false,
            note: None,
            revealed: false,
            caps: false,
            layout: String::new(),
            people,
            chosen: 0,
            buttons: Vec::new(),
            main: None,
            wide: false,
            focus: Some(0),
            step: Step::Password,
            has_cover: false,
            cover: Cover::default(),
            corner: false,
            signs: Signs::default(),
            access: Access::default(),
            someone: true,
            menu: None,
            osk: osk::Osk::default(),
            sign: None,
            turn: None,
            touched: Instant::now(),
            pressed: false,
            ui: Ui::new(&appearance),
            h24: look.h24,
            wallpaper: image::Handle::from_rgba(1, 1, vec![0, 0, 0, 255]),
            blurred: image::Handle::from_rgba(1, 1, vec![0, 0, 0, 255]),
            face: None,
            prompt: "Password".into(),
            visible: false,
        }
        .with_wallpaper(&look.wallpaper)
    }

    fn with_wallpaper(mut self, choice: &str) -> Self {
        (self.wallpaper, self.blurred) = back::wallpaper(choice);
        self
    }

    /// Change colours and wallpaper, as when another user is chosen.
    pub fn set_look(&mut self, look: &Look) {
        self.ui = Ui::new(&look.appearance());
        self.h24 = look.h24;
        (self.wallpaper, self.blurred) = back::wallpaper(&look.wallpaper);
    }

    /// A picture of the user, round. Without one their initial is shown.
    pub fn set_face(&mut self, path: Option<&std::path::Path>) {
        self.face = path.and_then(back::face);
    }

    pub fn person(&self) -> Option<&Person> {
        self.people.get(self.chosen)
    }

    pub fn keyboard(&mut self, news: Keyboard) {
        match news {
            Keyboard::Layout(name) => {
                self.layout = name;
                if self.access.keyboard {
                    self.osk.follow(&self.layout);
                }
            }
            Keyboard::Caps(on) => self.caps = on,
        }
    }

    /// What the PIN service says now. A PIN that works is what the box starts
    /// with, unless the password was used last or something is typed already;
    /// one that stops working leaves the password.
    pub fn offer(&mut self, offered: Option<Reply>) {
        let usable = matches!(offered, Some(Reply::Ok | Reply::Ready(_)));
        if self.pin && !usable {
            self.turn_to(false);
        } else if usable && !self.by_password && self.secret.is_empty() {
            self.pin = true;
        }
        self.offered = offered;
    }

    fn has_pin(&self) -> bool {
        matches!(self.offered, Some(Reply::Ok | Reply::Ready(_)))
    }

    /// Whether more keys may be on their way: after a PIN that went by itself
    /// the program keeps the keyboard until nothing was typed for a moment, so
    /// that what follows reaches neither the desktop nor another field.
    pub fn still_typing(&self) -> bool {
        self.by_itself && self.touched.elapsed() < QUIET
    }

    /// Someone else was chosen.
    pub fn another_person(&mut self) {
        self.turn_to(false);
        self.offered = None;
        self.by_password = false;
    }

    /// The box takes a PIN.
    pub fn takes_pin(&self) -> bool {
        self.pin
    }

    /// The box is emptied: what was typed for one way is not for the other.
    fn turn_to(&mut self, pin: bool) {
        self.pin = pin;
        self.secret.clear();
        self.ahead = false;
        self.revealed = false;
        self.note = None;
    }

    /// What was typed, to be checked; marked when it is a PIN.
    pub fn take_secret(&mut self) -> Secret {
        self.by_password = !self.pin;
        let secret = std::mem::take(&mut self.secret);
        if self.pin { secret.as_pin() } else { secret }
    }

    /// What to say when the answer was wrong.
    pub fn refused(&self) -> &'static str {
        if self.pin { "Wrong PIN" } else { "Wrong password" }
    }

    /// The words in the empty box.
    fn asks(&self) -> String {
        if self.pin {
            self.prompt.replacen("Password", "PIN", 1)
        } else {
            self.prompt.clone()
        }
    }

    /// The button below the box, while there is a PIN to change to or from.
    pub fn switch_button(&self) -> Option<Element<'_, Message>> {
        self.has_pin().then(|| {
            let label = if self.pin { "Use password instead" } else { "Use PIN instead" };
            let on = self.focused(Control::Switch);
            self.chip(label.to_owned(), Message::Act(Act::Switch), on, false)
        })
    }

    /// Ready to take keys: not checking and not in the wait after a mistake.
    pub fn open(&self) -> bool {
        !self.checking && self.wait.left(Instant::now()) == 0
    }

    /// The answer was wrong. What was typed since it was sent stays: losing
    /// its first letters would make the next answer wrong too.
    pub fn wrong(&mut self, note: &str) {
        self.checking = false;
        self.revealed = false;
        self.wait.wrong(Instant::now());
        self.note = Some(note.into());
    }

    /// Another question is asked: nothing typed for the one before goes there.
    pub fn asked(&mut self) {
        self.checking = false;
        self.ahead = false;
        self.revealed = false;
        self.secret.clear();
    }

    /// Whether an answer typed ahead is to be sent now, as for `Act::Submit`.
    pub fn send_ahead(&mut self) -> bool {
        self.open() && std::mem::take(&mut self.ahead) && self.act(Act::Submit).is_some()
    }

    pub fn update(&mut self, message: Message) -> Option<Act> {
        match message {
            Message::Eye => self.revealed = !self.revealed,
            Message::Act(act) => return self.act(act),
            Message::Key {
                code,
                key,
                modifiers,
                text,
            } => {
                let held = self.down.contains(&code);
                if held && !may_repeat(&key) {
                    return None;
                }
                if !held {
                    self.down.push(code);
                }
                self.stirred();
                return self.key(key, modifiers, text.as_deref());
            }
            Message::KeyUp(Some(code)) => self.down.retain(|d| *d != code),
            Message::KeyUp(None) => self.down.clear(),
            Message::Pressed => {
                self.stirred();
                self.pressed = true;
            }
            // A click or a swipe up, anywhere but on a button.
            Message::Released => {
                if std::mem::take(&mut self.pressed) && self.menu.is_none() {
                    self.advance();
                }
            }
            Message::LookAgain => {
                self.stirred();
                return Some(Act::LookAgain);
            }
            Message::Toggle(kind) => {
                self.stirred();
                self.toggle(kind);
            }
            Message::Pick(i) => {
                self.stirred();
                return self.pick(i);
            }
            Message::Dismiss => self.menu = None,
            Message::Osk(key) => {
                self.stirred();
                return self.tap(key);
            }
            Message::Frame => self.frame(Instant::now()),
            Message::Nothing => {}
        }
        None
    }

    /// Someone is there: start the idle time again, and the search with it.
    fn stirred(&mut self) {
        let now = Instant::now();
        self.touched = now;
        if let Some(sign) = self.sign
            && sign.resting
            && sign.state == State::No
            && sign.sensor == Sensor::Finger
        {
            let mut again = Sign::new(sign.sensor, State::Looking, now);
            // A finger's lines are not drawn a second time.
            again.resting = true;
            self.sign = Some(again);
        }
    }

    /// Begin at the cover, as the lock screen does, with nothing focused.
    pub fn cover_first(&mut self) {
        self.has_cover = true;
        self.step = Step::Cover;
        self.focus = None;
    }

    /// From the cover to the password.
    pub fn advance(&mut self) {
        if self.step == Step::Cover {
            self.step = Step::Password;
            self.focus = Some(0);
            self.touched = Instant::now();
            if self.access.keyboard {
                self.osk.follow(&self.layout);
            }
            self.begin_turn();
        }
    }

    /// Back to the cover; what was typed is wiped.
    pub fn back(&mut self) {
        if self.has_cover && self.step == Step::Password && !self.checking {
            self.ahead = false;
            self.secret.clear();
            self.revealed = false;
            self.menu = None;
            self.focus = None;
            self.step = Step::Cover;
            self.begin_turn();
        }
    }

    fn begin_turn(&mut self) {
        self.turn = (!self.access.less_motion).then(Instant::now);
    }

    /// Show the sign of a reader or camera in `state`.
    pub fn show_sign(&mut self, sensor: Sensor, state: State) {
        let mut sign = Sign::new(sensor, state, Instant::now());
        sign.resting = self.access.less_motion;
        self.sign = Some(sign);
    }

    /// Something is moving: frames are needed.
    pub fn animating(&self) -> bool {
        self.turn.is_some() || self.sign.is_some_and(|s| !s.resting)
    }

    fn frame(&mut self, now: Instant) {
        if self.turn.is_some_and(|t| now.duration_since(t) >= turn()) {
            self.turn = None;
        }
        if let Some(sign) = &mut self.sign {
            sign.advance(now);
        }
    }

    /// How much of the password step is there: 0 the cover, 1 all of it.
    fn shown(&self) -> f32 {
        let p = self
            .turn
            .map_or(1.0, |t| (t.elapsed().as_secs_f32() / turn().as_secs_f32()).min(1.0));
        let eased = 1.0 - (1.0 - p).powi(3);
        match self.step {
            Step::Password => eased,
            Step::Cover => 1.0 - eased,
        }
    }

    fn act(&mut self, act: Act) -> Option<Act> {
        match act {
            Act::Submit => {
                if !self.open() {
                    self.ahead = !self.secret.is_empty();
                    return None;
                }
                if self.secret.is_empty() && !self.visible {
                    return None;
                }
                self.ahead = false;
                self.by_itself = false;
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
            Act::LookAgain => Some(Act::LookAgain),
            Act::Switch => {
                self.stirred();
                if !self.checking && self.has_pin() {
                    self.turn_to(!self.pin);
                    self.by_password = !self.pin;
                    self.focus = Some(0);
                }
                None
            }
            other => {
                self.stirred();
                Some(other)
            }
        }
    }

    /// Controls Tab goes through, in order.
    fn controls(&self) -> Vec<Control> {
        let mut out = Vec::new();
        if self.step == Step::Password {
            out.extend([Control::Field, Control::Eye]);
            if self.has_pin() {
                out.push(Control::Switch);
            }
            if self.people.len() > 1 {
                out.extend((0..self.people.len()).map(Control::Person));
            }
            out.extend((0..self.buttons.len()).map(Control::Button));
        } else if self.cover.music.is_some() {
            out.extend([Media::Previous, Media::PlayPause, Media::Next].map(Control::Media));
        }
        if self.corner {
            out.extend([Control::Menu(Kind::Access), Control::Menu(Kind::Power)]);
        }
        out
    }

    fn focused(&self, control: Control) -> bool {
        self.focus.and_then(|i| self.controls().get(i).copied()) == Some(control)
    }

    fn activate(&mut self, control: Control) -> Option<Act> {
        match control {
            Control::Field => self.act(Act::Submit),
            Control::Eye => self.update(Message::Eye),
            Control::Switch => self.act(Act::Switch),
            Control::Person(i) => self.act(Act::ChooseUser(i)),
            Control::Button(i) => self.act(Act::Button(i)),
            Control::Media(m) => self.act(Act::Media(m)),
            Control::Menu(kind) => {
                self.toggle(kind);
                None
            }
        }
    }

    fn toggle(&mut self, kind: Kind) {
        self.menu = match self.menu {
            Some(m) if m.kind == kind => None,
            _ => Some(Menu {
                kind,
                at: 0,
                confirm: None,
            }),
        };
    }

    fn pick(&mut self, i: usize) -> Option<Act> {
        let menu = self.menu?;
        if let Some(power) = menu.confirm {
            self.menu = None;
            return (i == 1).then_some(Act::Power(power));
        }
        match menu.kind {
            Kind::Access => {
                if i >= self.access.listed().len() {
                    return None;
                }
                self.access.flip(i);
                self.menu = Some(Menu { at: i, ..menu });
                self.accessed();
                Some(Act::Access)
            }
            Kind::Power => {
                let power = *Power::ALL.get(i)?;
                if power != Power::Sleep && self.someone {
                    // Cancel is where Enter lands.
                    self.menu = Some(Menu {
                        at: 0,
                        confirm: Some(power),
                        ..menu
                    });
                    None
                } else {
                    self.menu = None;
                    Some(Act::Power(power))
                }
            }
        }
    }

    /// Follow a change of the accessibility choices.
    pub fn accessed(&mut self) {
        if self.access.keyboard {
            self.osk.follow(&self.layout);
            // The keyboard types the password: bring its field.
            self.advance();
        }
        if self.access.less_motion {
            self.turn = None;
            if let Some(sign) = &mut self.sign {
                sign.resting = true;
            }
        }
    }

    fn menu_key(&mut self, menu: Menu, key: &Key, modifiers: Modifiers) -> Option<Act> {
        let n = match (menu.confirm, menu.kind) {
            (Some(_), _) => 2,
            (None, Kind::Access) => self.access.listed().len(),
            (None, Kind::Power) => Power::ALL.len(),
        };
        let step = match key.as_ref() {
            Key::Named(Named::ArrowDown | Named::ArrowRight) => 1,
            Key::Named(Named::ArrowUp | Named::ArrowLeft) => n - 1,
            Key::Named(Named::Tab) => {
                if modifiers.shift() {
                    n - 1
                } else {
                    1
                }
            }
            Key::Named(Named::Enter | Named::Space) => return self.pick(menu.at),
            Key::Named(Named::Escape) => {
                self.menu = None;
                return None;
            }
            _ => return None,
        };
        self.menu = Some(Menu {
            at: (menu.at + step) % n,
            ..menu
        });
        None
    }

    fn key(&mut self, key: Key, modifiers: Modifiers, typed: Option<&str>) -> Option<Act> {
        if let Some(menu) = self.menu {
            return self.menu_key(menu, &key, modifiers);
        }
        let controls = self.controls();
        let n = controls.len();
        if key.as_ref() == Key::Named(Named::Tab) {
            self.focus = match self.focus {
                _ if n == 0 => None,
                None => Some(if modifiers.shift() { n - 1 } else { 0 }),
                Some(i) => Some((i + if modifiers.shift() { n - 1 } else { 1 }) % n),
            };
            return None;
        }
        let at = self.focus.and_then(|i| controls.get(i).copied());
        if self.step == Step::Cover {
            match key.as_ref() {
                Key::Named(Named::Escape) => {
                    self.focus = None;
                    return None;
                }
                Key::Named(Named::Enter | Named::Space) => {
                    if let Some(control) = at {
                        return self.activate(control);
                    }
                    self.advance();
                    return None;
                }
                // Held for another key, such as Shift+Tab: that one decides.
                Key::Named(
                    Named::Shift
                    | Named::Control
                    | Named::Alt
                    | Named::AltGraph
                    | Named::Super
                    | Named::Meta
                    | Named::CapsLock,
                ) => {
                    if key.as_ref() == Key::Named(Named::CapsLock) {
                        self.caps = !self.caps;
                    }
                    return None;
                }
                // Any other key goes on, and what it types is not lost.
                _ => self.advance(),
            }
        }
        let at = self.focus.and_then(|i| self.controls().get(i).copied());
        match key.as_ref() {
            Key::Named(Named::CapsLock) => self.caps = !self.caps,
            Key::Named(Named::Escape) => {
                if self.has_cover {
                    self.back();
                } else {
                    self.secret.clear();
                    self.ahead = false;
                    self.focus = Some(0);
                    self.revealed = false;
                }
            }
            Key::Named(Named::Enter) => return self.activate(at?),
            Key::Named(Named::Space) if at != Some(Control::Field) && at.is_some() => {
                return self.activate(at?);
            }
            Key::Named(Named::Backspace) => {
                self.ahead = false;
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
                    return self.enter_text(t);
                }
            }
        }
        None
    }

    fn enter_text(&mut self, text: &str) -> Option<Act> {
        // Keys pressed while a PIN is checked are not kept.
        if self.pin && self.checking {
            return None;
        }
        self.focus = Some(0);
        if std::mem::take(&mut self.ahead) {
            // One answer was finished with Enter: this starts another.
            self.secret.clear();
        }
        if !self.secret.push(text) {
            self.note = Some("That is as long as a password can be".into());
        }
        // As many characters as the PIN has: tried once, without Enter.
        let whole = self.offered == Some(Reply::Ready(self.secret.chars()));
        if !(self.pin && whole && self.open()) {
            return None;
        }
        let act = self.act(Act::Submit);
        self.by_itself = act.is_some();
        act
    }

    fn tap(&mut self, key: osk::Key) -> Option<Act> {
        match key {
            osk::Key::Char(row, at) => {
                if let Some(t) = self.osk.typed(row, at) {
                    self.osk.consume_oneshot();
                    return self.enter_text(&t);
                }
            }
            osk::Key::Space => return self.enter_text(" "),
            osk::Key::Back => {
                self.ahead = false;
                self.secret.pop();
            }
            osk::Key::Shift => self.osk.tap_shift(),
            osk::Key::Symbols => self.osk.symbols = !self.osk.symbols,
            osk::Key::Enter => return self.act(Act::Submit),
            osk::Key::Hide => {
                self.access.keyboard = false;
                return Some(Act::Access);
            }
            _ => {}
        }
        None
    }

    /// The colour over the wallpaper, and how much of it over the sharp and
    /// the blurred one.
    fn shade(&self) -> (Color, f32, f32) {
        let (tone, sharp, soft) = if self.ui.dark {
            (Color::BLACK, 0.28, 0.55)
        } else {
            (Color::WHITE, 0.35, 0.5)
        };
        if self.access.contrast {
            (tone, 0.8, 0.8)
        } else {
            (tone, sharp, soft)
        }
    }

    /// The wallpaper, `t` of the way from sharp to blurred, under a shade that
    /// keeps the words readable.
    fn wall<'a, M: 'a>(&'a self, t: f32) -> Element<'a, M> {
        let (tone, sharp, soft) = self.shade();
        let shade = Color {
            a: sharp + (soft - sharp) * t,
            ..tone
        };
        let picture = |handle: &image::Handle, opacity: f32| {
            image(handle.clone())
                .content_fit(ContentFit::Cover)
                .width(Length::Fill)
                .height(Length::Fill)
                .opacity(opacity)
        };
        let mut all = stack![].width(Length::Fill).height(Length::Fill);
        if t < 1.0 {
            all = all.push(picture(&self.wallpaper, 1.0));
        }
        if t > 0.0 {
            all = all.push(picture(&self.blurred, t));
        }
        all.push(
            container(space())
                .width(Length::Fill)
                .height(Length::Fill)
                .style(move |_| container::background(shade)),
        )
        .into()
    }

    /// The wallpaper alone, for monitors that show nothing else.
    pub fn backdrop<'a, M: 'a>(&'a self) -> Element<'a, M> {
        self.wall(1.0)
    }

    /// Text and accent colours of this look.
    pub fn colours(&self) -> Colours {
        let ui = self.ui;
        let strong = self.access.contrast;
        // The ground follows the accent, as everywhere.
        let ground = |rgb| ui.in_hue(rgb);
        let ink = match (ui.dark, strong) {
            (true, false) => Color::from_rgb8(0xF3, 0xF7, 0xF5),
            (true, true) => Color::WHITE,
            (false, false) => ground(0x101C18),
            (false, true) => Color::BLACK,
        };
        let card = match (ui.dark, strong) {
            (true, false) => ground(0x141F1B),
            (true, true) => Color::BLACK,
            (false, false) => Color::from_rgb8(0xFB, 0xFC, 0xFA),
            (false, true) => Color::WHITE,
        };
        let surface = Color {
            a: match (strong, ui.dark) {
                (true, _) => 1.0,
                (false, true) => 0.78,
                (false, false) => 0.85,
            },
            ..if ui.dark { ground(0x0D1412) } else { Color::WHITE }
        };
        Colours {
            ink,
            soft: Color {
                a: if strong { 1.0 } else { 0.78 },
                ..ink
            },
            surface,
            card,
            key: if ui.dark {
                Color::from_rgba(1.0, 1.0, 1.0, if strong { 0.04 } else { 0.10 })
            } else {
                Color::WHITE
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
                self.asks()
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
        let focus = self.focused(Control::Field);
        let on_eye = self.focused(Control::Eye);
        container(
            row![
                container(typed).width(Length::Fill).clip(true),
                small(glyph::path_of(eye, 18.0, soft).into(), Message::Eye, on_eye),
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
        .width(if self.wide { Length::Fill } else { 320.into() })
        .height(46)
        .style(move |_| container::background(surface).border(ring(focus)))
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
            match self.offered {
                Some(Reply::Off { .. }) => "PIN off after wrong tries. Use your password".into(),
                Some(Reply::PasswordFirst) => "PIN works after your password, once per start".into(),
                _ => String::new(),
            }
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
        let label = self.buttons.get(i).copied().unwrap_or_default();
        self.chip(
            label.to_owned(),
            Message::Act(Act::Button(i)),
            self.focused(Control::Button(i)),
            self.main == Some(label),
        )
    }

    fn time(&self) -> String {
        chrono::Local::now()
            .format(if self.h24 { "%H:%M" } else { "%-I:%M" })
            .to_string()
    }

    fn date() -> String {
        chrono::Local::now().format("%A, %-d %B").to_string()
    }

    /// The whole screen.
    pub fn view(&self) -> Element<'_, Message> {
        let t = self.shown();
        // The graphics card's wallpaper lies under the window, where it can.
        let under = ground::active();
        if under {
            let (tone, sharp, soft) = self.shade();
            let [r, g, b, _] = tone.into_rgba8();
            ground::show(
                ground::Want {
                    sharp: self.wallpaper.clone(),
                    soft: self.blurred.clone(),
                    tone: [r, g, b],
                    shade: (sharp, soft),
                },
                t,
            );
        }
        responsive(move |size| {
            let body = match self.step {
                Step::Cover => self.cover_view(size),
                Step::Password => self.password_view(size, t),
            };
            let tight = self.tight(size);
            let behind: Element<'_, Message> = if under {
                space().width(Length::Fill).height(Length::Fill).into()
            } else {
                self.wall(t)
            };
            let mut all = stack![behind, body]
                .width(Length::Fill)
                .height(Length::Fill);
            if self.corner {
                let at = container(self.corner_view(!tight))
                    .align_right(Length::Fill)
                    .padding(iced::Padding {
                        top: if tight { 12.0 } else { 0.0 },
                        right: 20.0,
                        bottom: if tight { 0.0 } else { 18.0 },
                        left: 0.0,
                    });
                all = all.push(if tight { at } else { at.align_bottom(Length::Fill) });
            }
            if let Some(menu) = self.menu_view(tight) {
                all = all.push(menu);
            }
            all.into()
        })
        .into()
    }

    /// The keyboard leaves so little room that the corner buttons move to the
    /// top, so that the name and the field stay in view.
    fn tight(&self, size: iced::Size) -> bool {
        let beside = (size.width - keyboard_width(size.width)) / 2.0 >= 250.0;
        self.step == Step::Password && self.access.keyboard && size.height < 600.0 && !beside
    }

    /// The person, the field and, when chosen, the keyboard. `t` rises from 0
    /// to 1 as it comes in.
    fn password_view(&self, size: iced::Size, t: f32) -> Element<'_, Message> {
        let Colours {
            ink,
            soft,
            accent,
            on_accent,
            ..
        } = self.colours();
        let keys = self.access.keyboard;
        let high: f32 = if size.height < 700.0 { 44.0 } else { 48.0 };
        // What is left above the keyboard decides what fits.
        let tight = self.tight(size);
        let room = size.height - if keys { osk::Osk::height(high) } else { 0.0 };
        let (clock, picture) = match room {
            r if r >= 620.0 => (60.0, 96.0),
            r if r >= 480.0 => (44.0, 72.0),
            r if r >= 340.0 => (32.0, 56.0),
            _ => (0.0, 0.0),
        };
        let mut all = column![].width(Length::Fill).align_x(Alignment::Center);
        if clock > 0.0 {
            // The clock moves up from the cover's place and gets smaller.
            let from = (size.height * 0.15).clamp(56.0, 128.0);
            let top = 24.0_f32.min(size.height * 0.04);
            let cover_top = size.height * 0.11;
            all = all
                .push(space().height(cover_top + (top - cover_top) * t))
                .push(
                    text(self.time())
                        .size(from + (clock - from) * t)
                        .color(ink)
                        .font(weight(Weight::Light)),
                )
                .push(text(Self::date()).size(16).color(soft));
        }
        all = all
            .push(space().height(Length::FillPortion(2)))
            .push(space().height((1.0 - t) * 90.0));

        let person = self.person().cloned().unwrap_or_default();
        let name = person.shown().to_owned();
        let mut middle = column![]
            .align_x(Alignment::Center)
            .spacing(if tight { 4 } else { 10 });
        if picture > 0.0 {
            let first = name.split_whitespace().next().unwrap_or_default();
            if let Some(sign) = self.sign {
                let mut shown = column![
                    sign.view(Instant::now(), self.access.less_motion, ink, accent),
                    text(sign.words(first)).size(14).color(ink)
                ]
                .align_x(Alignment::Center)
                .spacing(if tight { 4 } else { 10 });
                // A click on the face sign looks again.
                middle = if sign.sensor == Sensor::Face {
                    if matches!(sign.state, State::No | State::Blind(_)) {
                        shown = shown.push(text("Click to try again").size(12).color(soft));
                    }
                    middle.push(mouse_area(shown).on_press(Message::LookAgain))
                } else {
                    middle.push(shown)
                };
            } else if let Some(handle) = &self.face {
                middle = middle.push(image(handle.clone()).width(picture).height(picture));
            } else {
                let initial: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
                middle = middle.push(
                    container(text(initial).size(picture * 0.42).color(on_accent).font(weight(Weight::Semibold)))
                        .center(picture)
                        .style(move |_| {
                            container::background(accent).border(Border::default().rounded(picture / 2.0))
                        }),
                );
            }
        } else if let Some(sign) = self.sign {
            let words = text(sign.words(&name)).size(14).color(ink);
            middle = if sign.sensor == Sensor::Face {
                middle.push(mouse_area(words).on_press(Message::LookAgain))
            } else {
                middle.push(words)
            };
        }
        if room >= 110.0 {
            middle = middle.push(text(name).size(if tight { 18 } else { 22 }).color(ink).font(weight(Weight::Semibold)));
        }
        middle = middle
            .push(self.field())
            .push(text(self.line()).size(14).color(ink).height(20));
        if let Some(switch) = self.switch_button() {
            middle = middle.push(switch);
        }
        if room >= 240.0 {
            middle = middle.push(text(self.layout.clone()).size(13).color(soft).height(18));
        }
        if self.people.len() > 1 {
            let mut others = row![].spacing(8);
            for (i, p) in self.people.iter().enumerate() {
                others = others.push(self.chip(
                    p.shown().to_owned(),
                    Message::Act(Act::ChooseUser(i)),
                    self.focused(Control::Person(i)),
                    i == self.chosen,
                ));
            }
            middle = middle.push(others.wrap());
        }
        if !self.buttons.is_empty() {
            let mut bottom = row![].spacing(10);
            for i in 0..self.buttons.len() {
                bottom = bottom.push(self.button(i));
            }
            middle = middle.push(bottom);
        }
        all = all.push(middle).push(space().height(Length::FillPortion(3)));
        if keys {
            let width = keyboard_width(size.width);
            all = all.push(self.keyboard_view(width, high));
            // Beside the corner where there is room, else above it.
            let beside = (size.width - width) / 2.0 >= 250.0;
            all = all.push(space().height(if beside {
                16.0
            } else if tight {
                8.0
            } else {
                70.0
            }));
        } else {
            all = all.push(space().height(24));
        }
        all.into()
    }
}

fn keyboard_width(screen: f32) -> f32 {
    (screen - 16.0).min(780.0)
}

#[derive(Debug, Clone, Copy)]
pub struct Colours {
    pub ink: Color,
    pub soft: Color,
    pub surface: Color,
    /// Behind a window.
    pub card: Color,
    /// A key of the on-screen keyboard.
    pub key: Color,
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

/// How long nothing may be typed before a PIN that went by itself lets go.
const QUIET: std::time::Duration = std::time::Duration::from_millis(500);

/// A short wait off the screen's thread, to look again after.
pub fn moment() -> impl std::future::Future<Output = Option<()>> + Send {
    blocking(|| std::thread::sleep(std::time::Duration::from_millis(100)))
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

/// About sixty pictures a second, subscribed to only while something moves.
pub fn frames() -> iced::Subscription<()> {
    iced::Subscription::run(|| {
        let (mut send, receive) = iced::futures::channel::mpsc::channel(1);
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_millis(16));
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

/// Keys, and clicks or touches that no button took.
pub fn events(event: iced::Event, status: iced::event::Status) -> Option<Message> {
    use iced::{mouse, touch};
    let free = status == iced::event::Status::Ignored;
    match event {
        iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
        | iced::Event::Touch(touch::Event::FingerPressed { .. })
            if free => Some(Message::Pressed),
        iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
        | iced::Event::Touch(touch::Event::FingerLifted { .. })
            if free => Some(Message::Released),
        other => keys(other),
    }
}

/// A held key repeats only where that is of use. The toolkit repeats by its own
/// clock without saying so, and on a busy computer it may read the release of a
/// short tap too late: a letter would come twice, and a right password or PIN
/// be refused. So a key that comes again before it was let go counts once.
fn may_repeat(key: &Key) -> bool {
    matches!(
        key,
        Key::Named(
            Named::Backspace | Named::Tab | Named::ArrowLeft | Named::ArrowRight | Named::ArrowUp | Named::ArrowDown
        )
    )
}

/// Key presses, as [`Message::Key`].
pub fn keys(event: iced::Event) -> Option<Message> {
    match event {
        iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
            key,
            physical_key,
            modifiers,
            text,
            ..
        }) => Some(Message::Key {
            code: physical_key,
            // Shift+Tab arrives under another name; it is still Tab.
            key: if physical_key == Physical::Code(Code::Tab) {
                Key::Named(Named::Tab)
            } else {
                key
            },
            modifiers,
            text: text.map(|t| t.to_string()),
        }),
        iced::Event::Keyboard(iced::keyboard::Event::KeyReleased { physical_key, .. }) => {
            Some(Message::KeyUp(Some(physical_key)))
        }
        // Releases are not told to a window without the keyboard.
        iced::Event::Window(iced::window::Event::Unfocused) => Some(Message::KeyUp(None)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen() -> Screen {
        Screen::new(&Look::default(), vec![Person::default()])
    }

    fn press(s: &mut Screen, named: Option<Named>, typed: &str) -> Option<Act> {
        let act = s.update(Message::Key {
            code: Physical::Code(Code::KeyA),
            key: named.map_or_else(|| Key::Character(typed.into()), Key::Named),
            modifiers: Modifiers::default(),
            text: named.is_none().then(|| typed.to_owned()),
        });
        s.update(Message::KeyUp(None));
        act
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
        drop(std::mem::take(&mut s.secret));
        assert_eq!(press(&mut s, Some(Named::Enter), ""), None);
        s.wrong("Wrong password");
        assert!(!s.send_ahead(), "Enter alone sends nothing");
        for _ in 0..2 {
            s.wrong("Wrong password");
        }
        assert!(s.secret.is_empty() && !s.open());
    }

    #[test]
    fn an_answer_typed_while_the_last_is_checked_is_kept_whole() {
        let mut s = screen();
        press(&mut s, None, "x");
        assert_eq!(press(&mut s, Some(Named::Enter), ""), Some(Act::Submit));
        // The program takes what is sent.
        drop(std::mem::take(&mut s.secret));
        press(&mut s, None, "a");
        s.wrong("Wrong password");
        press(&mut s, None, "b");
        assert_eq!(s.secret.as_str(), "ab");
        assert!(!s.send_ahead(), "not before Enter");
        assert_eq!(press(&mut s, Some(Named::Enter), ""), Some(Act::Submit));
        drop(std::mem::take(&mut s.secret));
        press(&mut s, None, "c");
        assert_eq!(press(&mut s, Some(Named::Enter), ""), None, "one at a time");
        press(&mut s, None, "d");
        assert_eq!(s.secret.as_str(), "d", "a finished answer and more is a new one");
        assert_eq!(press(&mut s, Some(Named::Enter), ""), None);
        assert!(!s.send_ahead(), "still checking");
        s.wrong("Wrong password");
        assert!(s.send_ahead() && s.checking);
        s.asked();
        assert!(s.secret.is_empty() && !s.send_ahead());
    }

    #[test]
    fn tab_reaches_the_eye_and_back() {
        let mut s = screen();
        press(&mut s, Some(Named::Tab), "");
        press(&mut s, Some(Named::Space), "");
        assert!(s.revealed);
        press(&mut s, None, "a");
        assert_eq!(s.focus, Some(0), "typing goes back to the field");
    }

    #[test]
    fn a_letter_read_twice_by_a_busy_computer_counts_once() {
        let mut s = screen();
        let two = Physical::Code(Code::Digit2);
        let down = |key: Key, code, text: &str| Message::Key {
            code,
            key,
            modifiers: Modifiers::default(),
            text: Some(text.into()),
        };
        let tap = || down(Key::Character("2".into()), two, "2");
        s.update(tap());
        s.update(tap());
        assert_eq!(s.secret.as_str(), "2", "again without a release: the toolkit's repeat");
        s.update(Message::KeyUp(Some(two)));
        s.update(tap());
        assert_eq!(s.secret.as_str(), "22", "typed twice");
        // A release that went elsewhere does not leave the key dead.
        s.update(Message::KeyUp(None));
        s.update(tap());
        assert_eq!(s.secret.as_str(), "222");
        // Held Backspace goes on.
        let back = Physical::Code(Code::Backspace);
        for _ in 0..3 {
            s.update(down(Key::Named(Named::Backspace), back, ""));
        }
        assert!(s.secret.is_empty());
    }

    #[test]
    fn the_box_takes_the_pin_or_the_password_and_never_both() {
        let mut s = screen();
        assert!(!s.takes_pin() && s.switch_button().is_none(), "no PIN, no button");
        s.offer(Some(Reply::Ok));
        assert!(s.takes_pin());
        assert_eq!(s.asks(), "PIN");
        press(&mut s, None, "2468");
        assert_eq!(s.take_secret().as_bytes(), b"\x012468");
        // Changing the way empties the box, and the choice stays.
        press(&mut s, None, "24");
        s.update(Message::Act(Act::Switch));
        assert!(!s.takes_pin() && s.secret.is_empty());
        press(&mut s, None, "2468");
        assert_eq!(s.take_secret().as_bytes(), b"2468");
        s.offer(Some(Reply::Ok));
        assert!(!s.takes_pin(), "the password was used last");
        // By keyboard: Tab, Tab to the button under the box.
        press(&mut s, Some(Named::Tab), "");
        press(&mut s, Some(Named::Tab), "");
        press(&mut s, Some(Named::Enter), "");
        assert!(s.takes_pin() && s.focus == Some(0));
        // Five wrong ones: the password, by itself, with the reason.
        press(&mut s, None, "12");
        s.offer(Some(Reply::Off { at_start: false }));
        assert!(!s.takes_pin() && s.secret.is_empty() && s.switch_button().is_none());
        assert_eq!(s.line(), "PIN off after wrong tries. Use your password");
        // Nobody answered: the password, and nothing said.
        s.offer(None);
        assert!(!s.takes_pin() && s.line().is_empty());
        // Typed already when the answer comes: it stays a password.
        let mut s = screen();
        press(&mut s, None, "se");
        s.offer(Some(Reply::Ok));
        assert!(!s.takes_pin() && s.secret.as_str() == "se");
    }

    #[test]
    fn a_whole_pin_goes_by_itself_and_only_once() {
        let mut s = screen();
        s.offer(Some(Reply::Ready(4)));
        assert_eq!(press(&mut s, None, "2"), None);
        assert_eq!(press(&mut s, None, "4"), None);
        assert_eq!(press(&mut s, None, "6"), None, "a shorter one waits");
        assert_eq!(press(&mut s, None, "8"), Some(Act::Submit));
        assert!(s.still_typing());
        assert_eq!(s.take_secret().as_bytes(), b"\x012468");
        // Typed past the end: nothing of it is kept, and no second try.
        for key in ["1", "2", "3", "4"] {
            assert_eq!(press(&mut s, None, key), None);
        }
        assert_eq!(press(&mut s, Some(Named::Enter), ""), None);
        assert!(s.secret.is_empty());
        s.wrong("Wrong PIN");
        assert!(!s.send_ahead() && s.secret.is_empty());
        // Enter still sends fewer, and the program need not wait then.
        press(&mut s, None, "24");
        assert_eq!(press(&mut s, Some(Named::Enter), ""), Some(Act::Submit));
        assert!(!s.still_typing());
        // Never a password, however long.
        let mut s = screen();
        s.offer(Some(Reply::Ready(4)));
        s.update(Message::Act(Act::Switch));
        for key in ["2", "4", "6", "8", "9"] {
            assert_eq!(press(&mut s, None, key), None);
        }
        // A PIN whose length is not known yet needs Enter.
        let mut s = screen();
        s.offer(Some(Reply::Ok));
        for key in ["2", "4", "6", "8"] {
            assert_eq!(press(&mut s, None, key), None);
        }
    }

    fn lock_screen() -> Screen {
        let mut s = screen();
        s.cover_first();
        s.corner = true;
        s
    }

    #[test]
    fn a_letter_on_the_cover_is_the_first_of_the_password() {
        let mut s = lock_screen();
        assert_eq!(press(&mut s, None, "k"), None);
        assert_eq!(s.step, Step::Password);
        assert_eq!(s.secret.as_str(), "k");
        press(&mut s, Some(Named::Escape), "");
        assert_eq!(s.step, Step::Cover);
        assert!(s.secret.is_empty(), "going back wipes");
        press(&mut s, Some(Named::Shift), "");
        assert_eq!(s.step, Step::Cover, "Shift alone is held for another key");
        for wake in [Named::Enter, Named::Space, Named::ArrowUp] {
            press(&mut s, Some(wake), "");
            assert_eq!(s.step, Step::Password, "{wake:?}");
            assert!(s.secret.is_empty());
            s.back();
        }
        s.update(Message::Released);
        assert_eq!(s.step, Step::Cover, "a release nobody pressed");
        s.update(Message::Pressed);
        s.update(Message::Released);
        assert_eq!(s.step, Step::Password);
    }

    #[test]
    fn the_menus_work_by_keyboard_alone() {
        let mut s = lock_screen();
        // Tab, Tab: the power button.
        press(&mut s, Some(Named::Tab), "");
        press(&mut s, Some(Named::Tab), "");
        press(&mut s, Some(Named::Enter), "");
        assert_eq!(s.step, Step::Cover);
        press(&mut s, Some(Named::ArrowDown), "");
        assert_eq!(press(&mut s, Some(Named::Enter), ""), None, "restart asks first");
        assert_eq!(press(&mut s, Some(Named::Enter), ""), None, "Enter cancels");
        assert!(s.menu.is_none());
        press(&mut s, Some(Named::Enter), "");
        press(&mut s, Some(Named::ArrowUp), "");
        press(&mut s, Some(Named::Enter), "");
        press(&mut s, Some(Named::Tab), "");
        assert_eq!(press(&mut s, Some(Named::Enter), ""), Some(Act::Power(Power::ShutDown)));
        press(&mut s, Some(Named::Enter), "");
        assert_eq!(press(&mut s, Some(Named::Enter), ""), Some(Act::Power(Power::Sleep)));
        // Accessibility.
        press(&mut s, Some(Named::Tab), "");
        assert!(s.focused(Control::Menu(Kind::Access)));
        press(&mut s, Some(Named::Enter), "");
        press(&mut s, Some(Named::ArrowDown), "");
        press(&mut s, Some(Named::ArrowDown), "");
        assert_eq!(press(&mut s, Some(Named::Enter), ""), Some(Act::Access));
        assert!(s.access.less_motion && !s.animating());
        press(&mut s, None, "z");
        assert_eq!(s.step, Step::Cover, "a menu takes the keys");
        press(&mut s, Some(Named::Escape), "");
        assert!(s.menu.is_none());
    }

    #[test]
    fn nobody_signed_in_is_not_asked() {
        let mut s = screen();
        s.corner = true;
        s.someone = false;
        s.update(Message::Toggle(Kind::Power));
        assert_eq!(s.update(Message::Pick(2)), Some(Act::Power(Power::ShutDown)));
    }

    #[test]
    fn the_on_screen_keyboard_types_into_the_field() {
        let mut s = lock_screen();
        s.layout = "English (US)".into();
        s.access.keyboard = true;
        s.accessed();
        assert_eq!(s.step, Step::Password);
        s.update(Message::Osk(osk::Key::Shift));
        s.update(Message::Osk(osk::Key::Char(1, 0)));
        s.update(Message::Osk(osk::Key::Char(1, 0)));
        s.update(Message::Osk(osk::Key::Back));
        s.update(Message::Osk(osk::Key::Char(1, 1)));
        assert_eq!(s.secret.as_str(), "Qw");
        assert_eq!(s.update(Message::Osk(osk::Key::Enter)), Some(Act::Submit));
    }
}
