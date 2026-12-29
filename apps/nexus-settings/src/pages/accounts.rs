//! Your account (name and password) and the ways to sign in (PIN,
//! fingerprint, face). Nothing here runs as root or checks a password itself:
//! the name goes to AccountsService, the password to `passwd`, the PIN to
//! `nexus-authd` and the finger to `fprintd`. Passwords and PINs are held in
//! wiped buffers and written to no log.

use super::{Fx, Msg, State as Shared, Then, system};
use crate::{
    rows::{Control, Group, Row, Value, group},
    sheet::{Field, Form, Sheet, wipe},
};
use futures_lite::{FutureExt, StreamExt};
use iced::{Task, widget::image};
use nexus_auth::{
    face,
    pin::{self, Reply},
    secret::Secret,
    user,
};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use zbus::zvariant::OwnedObjectPath;

const FPRINT: &str = "net.reactivated.Fprint";
const ACCOUNTS: &str = "org.freedesktop.Accounts";
/// The fingers offered, in order.
const FINGERS: [&str; 4] = [
    "right-index-finger",
    "left-index-finger",
    "right-thumb",
    "left-thumb",
];

/// The person who is signed in.
#[derive(Debug, Clone, Default)]
pub struct Me {
    pub login: String,
    pub full: String,
    pub admin: bool,
    pub picture: Option<image::Handle>,
}

impl Me {
    pub fn name(&self) -> &str {
        if self.full.is_empty() {
            &self.login
        } else {
            &self.full
        }
    }

    pub fn kind(&self) -> &'static str {
        if self.admin {
            "Administrator"
        } else {
            "Standard account"
        }
    }
}

/// What the services say about the account.
#[derive(Debug, Clone, Default)]
pub struct Accounts {
    pub me: Me,
    /// AccountsService answered, so the name can be changed.
    pub rename: bool,
    /// `None`: no PIN service here.
    pub pin: Option<Reply>,
    /// The PIN opens with its last character, without Enter.
    pub pin_auto: bool,
    /// The fingers saved; `None` without a reader.
    pub fingers: Option<Vec<String>>,
    /// The camera and what is saved; without the service, nothing.
    pub face: face::Status,
}

fn face_socket() -> &'static Path {
    Path::new(face::SOCKET)
}

/// Where setting up face unlock is.
#[derive(Debug, Clone)]
pub enum FaceStep {
    /// The password window is up.
    Password,
    Welcome,
    /// Which camera, with what the chosen one sees.
    Choose {
        cameras: Vec<face::Lens>,
        chosen: Option<usize>,
        picture: Option<image::Handle>,
        hint: Option<face::Hint>,
    },
    Looking {
        picture: Option<image::Handle>,
        percent: u8,
        hint: face::Hint,
    },
    /// Learned; what "Try it now" said.
    Done(Option<&'static str>),
    Failed(&'static str),
}

/// What comes from the service while setting up.
#[derive(Debug, Clone)]
pub enum FaceNews {
    Allowed,
    Picture(image::Handle),
    Progress(u8),
    Hint(face::Hint),
    /// It ended: `None` when the face was learned.
    End(Option<String>),
    Tried(Option<face::Verdict>),
}

/// The connection of a set-up under way. Shutting it gives up.
pub struct FaceSetup {
    stream: std::os::unix::net::UnixStream,
    /// "Improve recognition": no welcome page.
    add: bool,
    /// The camera to use; `None` once the learning has begun.
    choosing: Option<usize>,
    cameras: Vec<face::Lens>,
    percent: u8,
    hint: Option<face::Hint>,
    picture: Option<image::Handle>,
    /// The looks from further away were not taken.
    near_only: bool,
}

impl FaceSetup {
    fn step(&self) -> FaceStep {
        if self.choosing.is_some() {
            return FaceStep::Choose {
                cameras: self.cameras.clone(),
                chosen: self.choosing,
                picture: self.picture.clone(),
                hint: self.hint,
            };
        }
        FaceStep::Looking {
            picture: self.picture.clone(),
            percent: self.percent,
            hint: self.hint.unwrap_or(face::Hint::Straight),
        }
    }

    /// Show what camera `number` sees.
    fn try_camera(&mut self, number: usize) {
        let _ = face::test(&self.stream, number);
        self.choosing = Some(number);
        (self.picture, self.hint) = (None, None);
    }

    fn learn(&mut self, number: usize) {
        let _ = face::go(&self.stream, number);
        self.choosing = None;
        (self.picture, self.hint) = (None, None);
    }
}

impl Drop for FaceSetup {
    fn drop(&mut self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }
}

/// The camera's grey picture as a round one, mirrored as in a glass.
fn round(width: u32, height: u32, grey: &[u8]) -> image::Handle {
    let mut rgba = Vec::with_capacity(grey.len() * 4);
    let (cx, cy) = (width as f32 / 2.0, height as f32 / 2.0);
    let radius = cx.min(cy);
    for y in 0..height {
        for x in 0..width {
            let v = grey[(y * width + width - 1 - x) as usize];
            let far = (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy);
            let alpha = ((radius - far).clamp(0.0, 1.0) * 255.0) as u8;
            rgba.extend_from_slice(&[v, v, v, alpha]);
        }
    }
    image::Handle::from_rgba(width, height, rgba)
}

/// Ask the service to learn a face. The pictures stay in this window.
fn face_start(s: &mut Shared, add: bool, fx: &mut Fx) {
    let cameras = face::cameras(face_socket(), &me_of(s).login);
    let stream = face::enrol(face_socket(), &me_of(s).login, add);
    let Ok((stream, read)) = stream.and_then(|s| Ok((s.try_clone()?, s))) else {
        fx.sheet = Some(Sheet::Face(FaceStep::Failed("Face unlock did not answer.")));
        return;
    };
    let (tell, told) = async_channel::bounded(2);
    std::thread::spawn(move || {
        let mut events = face::Events::new(read);
        loop {
            let news = match events.next_event() {
                Some(face::Event::Allowed) => FaceNews::Allowed,
                Some(face::Event::Picture { width, height, pixels }) => {
                    FaceNews::Picture(round(width, height, &pixels))
                }
                Some(face::Event::Progress(p)) => FaceNews::Progress(p),
                Some(face::Event::Hint(h)) => FaceNews::Hint(h),
                Some(face::Event::Done) => FaceNews::End(None),
                Some(face::Event::Failed(why)) => FaceNews::End(Some(why)),
                None => FaceNews::End(Some("gone".into())),
            };
            let end = matches!(news, FaceNews::End(_));
            if tell.send_blocking(Msg::Face(news)).is_err() || end {
                break;
            }
        }
    });
    fx.task(Task::run(told, |m| m));
    s.face = Some(FaceSetup {
        stream,
        add,
        choosing: None,
        cameras,
        percent: 0,
        hint: None,
        picture: None,
        near_only: false,
    });
    fx.sheet = Some(Sheet::Face(FaceStep::Password));
}

/// Why a set-up ended with nothing kept.
fn face_failed(why: &str) -> &'static str {
    match why {
        "camera" => "The camera cannot be used. Is camera access switched off?",
        "busy" => "The camera is in use. Try again in a moment.",
        "time" => "That took too long. Try again with more light on the screen.",
        "password" => "The password was not given.",
        "model" => "The face recognition files are damaged. Reinstall NexusOS to repair them.",
        _ => "Face unlock did not answer.",
    }
}

pub fn face_news(s: &mut Shared, news: FaceNews, fx: &mut Fx) {
    if let FaceNews::Tried(said) = news {
        fx.sheet = Some(Sheet::Face(FaceStep::Done(Some(match said {
            Some(face::Verdict::Yes) => "Recognised. That is you.",
            Some(face::Verdict::Nobody) => "No face was seen.",
            Some(face::Verdict::Dark) => "Too dark.",
            Some(face::Verdict::Far) => "Come closer.",
            _ => "Not recognised.",
        }))));
        return;
    }
    // Given up: what still arrives is dropped.
    let Some(setup) = &mut s.face else {
        return;
    };
    match news {
        FaceNews::Allowed if setup.add => {
            setup.learn(0);
            fx.sheet = Some(Sheet::Face(setup.step()));
        }
        FaceNews::Allowed => fx.sheet = Some(Sheet::Face(FaceStep::Welcome)),
        FaceNews::Picture(picture) => {
            setup.picture = Some(picture);
            fx.sheet = Some(Sheet::Face(setup.step()));
        }
        FaceNews::Progress(p) => {
            setup.percent = p.min(100);
            fx.sheet = Some(Sheet::Face(setup.step()));
        }
        FaceNews::Hint(h) => {
            setup.near_only |= h == face::Hint::NearOnly;
            setup.hint = Some(h);
            fx.sheet = Some(Sheet::Face(setup.step()));
        }
        FaceNews::End(end) => {
            let note = setup.near_only.then_some(
                "It learned your face from close by only. If it misses you further away, sit there and choose Improve recognition.",
            );
            s.face = None;
            fx.sheet = Some(Sheet::Face(match &end {
                None => FaceStep::Done(note),
                Some(why) => FaceStep::Failed(face_failed(why)),
            }));
            fx.task(system::later(|| Msg::Accounts(Box::new(read()), None)));
        }
        FaceNews::Tried(_) => {}
    }
}

/// The main button of the set-up.
pub fn face_ok(s: &mut Shared, step: &FaceStep, fx: &mut Fx) -> Option<Sheet> {
    match step {
        FaceStep::Welcome => {
            let setup = s.face.as_mut()?;
            let first = setup.cameras.iter().find(|c| c.infrared).map_or(0, |c| c.number);
            setup.try_camera(first);
            Some(Sheet::Face(setup.step()))
        }
        FaceStep::Choose { chosen, .. } => {
            let setup = s.face.as_mut()?;
            setup.learn((*chosen)?);
            Some(Sheet::Face(setup.step()))
        }
        FaceStep::Done(_) => {
            let login = me_of(s).login.clone();
            fx.task(system::later(move || {
                Msg::Face(FaceNews::Tried(face::try_it(face_socket(), &login)))
            }));
            Some(Sheet::Face(FaceStep::Done(Some("Looking for you\u{2026}"))))
        }
        _ => None,
    }
}

/// Another camera was picked in the list.
pub fn face_camera(s: &mut Shared, number: usize) -> Option<Sheet> {
    let setup = s.face.as_mut()?;
    if setup.choosing.is_some_and(|c| c != number) {
        setup.try_camera(number);
    }
    Some(Sheet::Face(setup.step()))
}

fn picture(file: &Path) -> Option<image::Handle> {
    let pixels = nexus_ui::wall::picture(file, 92, 92, nexus_config::Fit::Fill).ok()?;
    let mut rgba = pixels.data().to_vec();
    // Cut round.
    let (w, h) = (pixels.width(), pixels.height());
    for y in 0..h {
        for x in 0..w {
            let (dx, dy) = (x as f32 + 0.5 - 46.0, y as f32 + 0.5 - 46.0);
            if dx * dx + dy * dy > 46.0 * 46.0 {
                let at = ((y * w + x) * 4) as usize;
                rgba[at..at + 4].fill(0);
            }
        }
    }
    Some(image::Handle::from_rgba(w, h, rgba))
}

/// Who this is, from the account files alone: quick enough to ask at start.
pub fn me() -> Me {
    let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    let found = user::current(&passwd);
    let login = found.as_ref().map(|u| u.name.clone()).unwrap_or_default();
    let admin = std::fs::read_to_string("/etc/group")
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut f = l.split(':');
            let name = f.next()?;
            (name == "sudo").then(|| f.nth(2).unwrap_or_default().to_owned())
        })
        .any(|members| members.split(',').any(|m| m == login));
    let face = found
        .as_ref()
        .map(|u| PathBuf::from(&u.home).join(".face"))
        .filter(|f| f.is_file());
    Me {
        full: found.map(|u| u.full_name).unwrap_or_default(),
        admin: admin || login == "root",
        picture: face.and_then(|f| picture(&f)),
        login,
    }
}

/// The user's object in AccountsService.
fn account(c: &zbus::blocking::Connection, login: &str) -> zbus::Result<OwnedObjectPath> {
    zbus::blocking::Proxy::new(c, ACCOUNTS, "/org/freedesktop/Accounts", ACCOUNTS)?
        .call("FindUserByName", &(login,))
}

fn account_proxy<'a>(
    c: &zbus::blocking::Connection,
    path: OwnedObjectPath,
) -> zbus::Result<zbus::blocking::Proxy<'a>> {
    zbus::blocking::Proxy::new(c, ACCOUNTS, path, "org.freedesktop.Accounts.User")
}

fn reader(c: &zbus::blocking::Connection) -> zbus::Result<zbus::blocking::Proxy<'static>> {
    let manager = zbus::blocking::Proxy::new(
        c,
        FPRINT,
        "/net/reactivated/Fprint/Manager",
        "net.reactivated.Fprint.Manager",
    )?;
    let path: OwnedObjectPath = manager.call("GetDefaultDevice", &())?;
    zbus::blocking::Proxy::new(c, FPRINT, path, "net.reactivated.Fprint.Device")
}

fn pin_status(login: &str) -> Option<Reply> {
    pin::ask(Path::new(pin::SOCKET), &[b"status", login.as_bytes()]).ok()
}

fn read() -> Accounts {
    let mut a = Accounts {
        me: me(),
        ..Accounts::default()
    };
    a.pin = pin_status(&a.me.login)
        .filter(|r| matches!(r, Reply::None | Reply::Set { .. } | Reply::Off { .. }));
    let auto = [b"auto".as_slice(), a.me.login.as_bytes()];
    a.pin_auto = !matches!(pin::ask(Path::new(pin::SOCKET), &auto), Ok(Reply::No));
    a.face = face::status(face_socket(), &a.me.login);
    let Ok(c) = system::bus() else {
        return a;
    };
    if let Ok(p) = account(&c, &a.me.login).and_then(|p| account_proxy(&c, p)) {
        a.rename = true;
        if let Ok(full) = p.get_property::<String>("RealName") {
            a.me.full = full;
        }
        if let Ok(icon) = p.get_property::<String>("IconFile")
            && let Some(found) = picture(Path::new(&icon))
        {
            a.me.picture = Some(found);
        }
    }
    a.fingers = reader(&c).ok().map(|d| {
        d.call::<_, _, Vec<String>>("ListEnrolledFingers", &("",))
            .unwrap_or_default()
    });
    a
}

pub fn enter(fx: &mut Fx) {
    fx.task(system::later(|| Msg::Accounts(Box::new(read()), None)));
}

fn me_of(s: &Shared) -> &Me {
    s.accounts.as_ref().map_or(&s.me, |a| &a.me)
}

pub fn groups(s: &Shared, page: &str) -> Vec<Group> {
    let me = me_of(s);
    let rename = s.accounts.as_ref().is_some_and(|a| a.rename);
    if page == "account" {
        let shown = if me.full.is_empty() {
            "Not set".to_owned()
        } else {
            me.full.clone()
        };
        let name = if rename {
            Row::new("account-name", "Your name", Control::Open(shown))
        } else {
            Row::info("account-name", "Your name", shown)
        };
        return vec![group(
            "",
            vec![
                name,
                Row::button("account-password", "Password", "Change")
                    .help("Asks for the present one first."),
                Row::info("account-login", "Sign-in name", me.login.clone()),
                Row::info("account-type", "Account type", me.kind()),
            ],
        )];
    }
    let Some(a) = &s.accounts else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    match &a.pin {
        Some(Reply::None) => rows.push(
            Row::button("pin", "PIN", "Set up").help("A short number in place of the password."),
        ),
        Some(state @ (Reply::Set { at_start } | Reply::Off { at_start })) => {
            let help = if matches!(state, Reply::Off { .. }) {
                "Off after five wrong tries. Sign in with the password to switch it on."
            } else {
                "A PIN is set."
            };
            rows.push(
                Row::new(
                    "pin",
                    "PIN",
                    Control::Buttons(vec!["Change".into(), "Remove".into()]),
                )
                .help(help),
            );
            rows.push(
                Row::toggle("pin-at-start", "PIN right after start-up", *at_start)
                    .help("Otherwise the first sign-in takes the password."),
            );
            rows.push(
                Row::toggle("pin-auto", "PIN opens without Enter", a.pin_auto)
                    .help("As soon as its last character is typed."),
            );
        }
        _ => {}
    }
    if let Some(fingers) = &a.fingers
        && a.pin.is_some()
    {
        let (buttons, help) = if fingers.is_empty() {
            (vec!["Set up".to_owned()], "No finger saved.".to_owned())
        } else {
            let n = fingers.len();
            let mut buttons = vec!["Add".to_owned(), "Remove all".to_owned()];
            if n >= FINGERS.len() {
                buttons.remove(0);
            }
            (
                buttons,
                format!("{n} finger{} saved.", if n == 1 { "" } else { "s" }),
            )
        };
        rows.push(Row::new("finger", "Fingerprint", Control::Buttons(buttons)).help(help));
    }
    match a.face.camera {
        face::Camera::None => {}
        face::Camera::Ordinary => rows.push(
            Row::info("face", "Face unlock", "Not available")
                .help("Needs an infrared camera: a photo could fool an ordinary one."),
        ),
        face::Camera::Damaged => rows.push(
            Row::info("face", "Face unlock", "Not available")
                .help("The face recognition files are damaged. Reinstall NexusOS to repair them."),
        ),
        face::Camera::Infrared if !a.face.enrolled => rows.push(
            Row::button("face", "Face unlock", "Set up")
                .help("Unlock by looking at the screen."),
        ),
        face::Camera::Infrared => {
            rows.push(
                Row::new(
                    "face",
                    "Face unlock",
                    Control::Buttons(vec!["Improve recognition".into(), "Remove".into()]),
                )
                .help("Improve it with glasses or in other light."),
            );
            rows.push(
                Row::toggle("face-admin", "Face unlock for administrator actions", a.face.admin)
                    .help("A button for it in the password window."),
            );
        }
    }
    if rows.is_empty() {
        rows.push(Row::info(
            "pin",
            "PIN and fingerprint",
            "Not available on this system",
        ));
    } else {
        rows.push(Row::info(
            "password-note",
            "Password",
            "Always keeps working",
        ));
    }
    vec![group("", rows)]
}

fn password_field() -> Field {
    Field::secret("Your password")
}

fn pin_form(change: bool) -> Form {
    Form::new(
        if change { "Change the PIN" } else { "Set up a PIN" },
        "4 to 32 characters. Your password comes first.",
        "Save",
        Then::PinSet,
    )
    .field(password_field())
    .field(Field::secret("New PIN"))
    .field(Field::secret("New PIN again"))
}

fn ask_password(title: &str, body: &str, ok: &'static str, then: Then) -> Sheet {
    Sheet::Form(Form::new(title, body, ok, then).field(password_field()))
}

pub fn act(s: &mut Shared, id: &str, value: Value, fx: &mut Fx) {
    let Value::Press(at) = value else {
        if id == "face-admin"
            && let Some(a) = &s.accounts
        {
            let (login, on) = (a.me.login.clone(), !a.face.admin);
            fx.task(system::later(move || {
                let done = face::set_admin(face_socket(), &login, on);
                let said = (!done).then(|| "Not changed".to_owned());
                Msg::Accounts(Box::new(read()), said)
            }));
            return;
        }
        if id == "pin-at-start"
            && let Some(Reply::Set { at_start } | Reply::Off { at_start }) =
                s.accounts.as_ref().and_then(|a| a.pin.clone())
        {
            fx.sheet = Some(ask_password(
                "PIN right after start-up",
                "",
                "Change",
                Then::PinAtStart(!at_start),
            ));
            nexus_auth::private_memory();
        }
        if id == "pin-auto"
            && let Some(a) = &s.accounts
        {
            fx.sheet = Some(ask_password(
                "PIN opens without Enter",
                "",
                "Change",
                Then::PinAuto(!a.pin_auto),
            ));
            nexus_auth::private_memory();
        }
        return;
    };
    let labels = |id: &str| {
        groups(s, "signin")
            .iter()
            .flat_map(|g| g.rows.clone())
            .find(|r| r.id == id)
            .and_then(|r| match r.control {
                Control::Buttons(l) => l.get(at).cloned(),
                _ => None,
            })
            .unwrap_or_default()
    };
    match id {
        "account-name" => {
            fx.sheet = Some(Sheet::Form(
                Form::new("Your name", "Shown when you sign in.", "Save", Then::FullName)
                    .field(Field::new("Name", me_of(s).full.clone())),
            ));
        }
        "account-password" => {
            fx.sheet = Some(Sheet::Form(
                Form::new("Change your password", "", "Change", Then::Password)
                    .field(Field::secret("Present password"))
                    .field(Field::secret("New password"))
                    .field(Field::secret("New password again")),
            ));
        }
        "pin" => {
            fx.sheet = Some(match labels("pin").as_str() {
                "Remove" => ask_password("Remove the PIN", "", "Remove", Then::PinRemove),
                what => Sheet::Form(pin_form(what == "Change")),
            });
        }
        "finger" => {
            fx.sheet = Some(match labels("finger").as_str() {
                "Remove all" => ask_password("Remove the fingerprints", "", "Remove", Then::FingerRemove),
                _ => ask_password(
                    "Add a fingerprint",
                    "Your password first, then lay the finger on the reader several times.",
                    "Start",
                    Then::FingerAdd,
                ),
            });
        }
        "face" => {
            if labels("face") == "Remove" {
                let login = me_of(s).login.clone();
                fx.task(system::later(move || {
                    let said = if face::remove(face_socket(), &login) {
                        "Face data removed"
                    } else {
                        "Not removed"
                    };
                    Msg::Accounts(Box::new(read()), Some(said.to_owned()))
                }));
            } else {
                face_start(s, labels("face") != "Set up", fx);
            }
            return;
        }
        _ => return,
    }
    // No core file and no debugger while a password may be in memory.
    nexus_auth::private_memory();
}

fn secret(text: &str) -> Result<Secret, String> {
    let mut s = Secret::default();
    if !s.push(text) || s.is_empty() {
        return Err("Type a password.".into());
    }
    Ok(s)
}

fn refusal(reply: &Reply) -> String {
    match reply {
        Reply::No => "That password is not right.".into(),
        Reply::Wait(s) => format!("Too many wrong tries. Wait {s} seconds."),
        Reply::BadPin => "A PIN is 4 to 32 characters.".into(),
        _ => "The sign-in service did not allow it.".into(),
    }
}

/// One request to `nexus-authd`; the words hold secrets and are not kept.
fn authd(words: &[&[u8]]) -> Result<(), String> {
    match pin::ask(Path::new(pin::SOCKET), words) {
        Ok(Reply::Ok) => Ok(()),
        Ok(other) => Err(refusal(&other)),
        Err(_) => Err("The sign-in service did not answer.".into()),
    }
}

/// What a form of these pages does once sent. The slow part runs elsewhere and
/// answers with [`Msg::Accounts`].
pub fn submit(s: &mut Shared, then: &Then, values: &[String], fx: &mut Fx) -> Result<(), String> {
    let value = |i: usize| values.get(i).map_or("", String::as_str);
    let login = me_of(s).login.clone();
    match then {
        Then::FullName => {
            let name = value(0).trim().to_owned();
            if name.chars().any(|c| c == ':' || c == ',' || c.is_control()) || name.len() > 100 {
                return Err("Leave out colons and commas.".into());
            }
            fx.task(system::later(move || {
                let done = system::bus().and_then(|c| {
                    account_proxy(&c, account(&c, &login)?)?
                        .call::<_, _, ()>("SetRealName", &(name.as_str(),))
                });
                let said = done.err().map(|e| system::why(&e));
                Msg::Accounts(Box::new(read()), said)
            }));
        }
        Then::Password => {
            let (old, new) = (secret(value(0))?, secret(value(1))?);
            if value(1) != value(2) {
                return Err("The two new passwords differ.".into());
            }
            fx.task(system::later(move || {
                match change_password(&old, &new) {
                    Ok(()) => Msg::Accounts(Box::new(read()), Some("Password changed".into())),
                    Err(why) => Msg::AccountRefused(Box::new(Then::Password), why),
                }
            }));
        }
        Then::PinSet => {
            let password = secret(value(0))?;
            let new = secret(value(1))?;
            if value(1) != value(2) {
                return Err("The two PINs differ.".into());
            }
            if !pin::PIN_LENGTH.contains(&value(1).chars().count()) {
                return Err(refusal(&Reply::BadPin));
            }
            fx.task(system::later(move || {
                let words: [&[u8]; 4] =
                    [b"set", login.as_bytes(), password.as_bytes(), new.as_bytes()];
                done(authd(&words), Then::PinSet, "PIN saved")
            }));
        }
        Then::PinRemove => {
            let password = secret(value(0))?;
            fx.task(system::later(move || {
                let words: [&[u8]; 3] = [b"remove", login.as_bytes(), password.as_bytes()];
                done(authd(&words), Then::PinRemove, "PIN removed")
            }));
        }
        Then::PinAtStart(on) => {
            let (on, password) = (*on, secret(value(0))?);
            fx.task(system::later(move || {
                let words: [&[u8]; 4] = [
                    b"at-start",
                    login.as_bytes(),
                    password.as_bytes(),
                    if on { b"1" } else { b"0" },
                ];
                done(authd(&words), Then::PinAtStart(on), "Changed")
            }));
        }
        Then::PinAuto(on) => {
            let (on, password) = (*on, secret(value(0))?);
            fx.task(system::later(move || {
                let words: [&[u8]; 4] = [
                    b"auto",
                    login.as_bytes(),
                    password.as_bytes(),
                    if on { b"1" } else { b"0" },
                ];
                done(authd(&words), Then::PinAuto(on), "Changed")
            }));
        }
        Then::FingerRemove => {
            let password = secret(value(0))?;
            fx.task(system::later(move || {
                let checked = authd(&[b"used", login.as_bytes(), password.as_bytes()]);
                let removed = checked.and_then(|()| {
                    let c = system::bus().map_err(|e| system::why(&e))?;
                    let device = reader(&c).map_err(|e| system::why(&e))?;
                    device
                        .call::<_, _, ()>("Claim", &("",))
                        .map_err(|e| system::why(&e))?;
                    let gone = device.call::<_, _, ()>("DeleteEnrolledFingers2", &());
                    let _ = device.call::<_, _, ()>("Release", &());
                    gone.map_err(|e| system::why(&e))
                });
                done(removed, Then::FingerRemove, "Fingerprints removed")
            }));
        }
        Then::FingerAdd => {
            let password = secret(value(0))?;
            let (cancel, stop) = async_channel::bounded::<()>(1);
            let (tell, told) = async_channel::unbounded();
            let saved = s
                .accounts
                .as_ref()
                .and_then(|a| a.fingers.clone())
                .unwrap_or_default();
            std::thread::spawn(move || {
                if let Err(why) = authd(&[b"used", login.as_bytes(), password.as_bytes()]) {
                    let _ = tell.send_blocking(Msg::AccountRefused(Box::new(Then::FingerAdd), why));
                    return;
                }
                drop(password);
                let finger = FINGERS
                    .iter()
                    .find(|f| !saved.iter().any(|s| s == *f))
                    .unwrap_or(&FINGERS[0]);
                let _ = tell.send_blocking(Msg::Finger("Lay your finger on the reader.".into()));
                let ended = async_io::block_on(enrol(finger, &tell, stop));
                let words = match ended {
                    Ok(true) => Some("Fingerprint saved".into()),
                    Ok(false) => None,
                    Err(e) => Some(system::why(&e)),
                };
                let _ = tell.send_blocking(Msg::Accounts(Box::new(read()), words));
                let _ = tell.send_blocking(Msg::FingerDone);
            });
            fx.task(Task::run(told, |m| m));
            s.finger = Some(cancel);
            fx.sheet = Some(Sheet::Finger("Checking the password\u{2026}".into()));
        }
        _ => {}
    }
    Ok(())
}

fn done(result: Result<(), String>, then: Then, words: &str) -> Msg {
    match result {
        Ok(()) => Msg::Accounts(Box::new(read()), Some(words.to_owned())),
        Err(why) => Msg::AccountRefused(Box::new(then), why),
    }
}

/// The form again, with why it was refused.
pub fn refused(then: &Then, why: String) -> Sheet {
    let form = match then {
        Then::Password => Form::new("Change your password", "", "Change", Then::Password)
            .field(Field::secret("Present password"))
            .field(Field::secret("New password"))
            .field(Field::secret("New password again")),
        Then::PinSet => pin_form(false),
        other => Form::new("Your password", "", "Try again", other.clone()).field(password_field()),
    };
    let mut form = form;
    form.error = why;
    Sheet::Form(form)
}

/// Save one finger. `Ok(false)` when the person gave up.
async fn enrol(
    finger: &str,
    tell: &async_channel::Sender<Msg>,
    stop: async_channel::Receiver<()>,
) -> zbus::Result<bool> {
    let c = zbus::Connection::system().await?;
    let manager = zbus::Proxy::new(
        &c,
        FPRINT,
        "/net/reactivated/Fprint/Manager",
        "net.reactivated.Fprint.Manager",
    )
    .await?;
    let path: OwnedObjectPath = manager.call("GetDefaultDevice", &()).await?;
    let device = zbus::Proxy::new(&c, FPRINT, path, "net.reactivated.Fprint.Device").await?;
    device.call::<_, _, ()>("Claim", &("",)).await?;
    let mut status = device.receive_signal("EnrollStatus").await?;
    let result = async {
        device.call::<_, _, ()>("EnrollStart", &(finger,)).await?;
        let mut touches = 0;
        loop {
            let gave_up = async {
                let _ = stop.recv().await;
                None
            };
            let heard = async { Some(status.next().await) };
            let Some(signal) = gave_up.or(heard).await else {
                return Ok(false);
            };
            let Some(signal) = signal else {
                return Err(zbus::Error::Failure("the reader stopped answering".into()));
            };
            let (result, ended): (String, bool) = signal.body().deserialize()?;
            if result == "enroll-completed" {
                return Ok(true);
            }
            if ended {
                return Err(zbus::Error::Failure(format!(
                    "The finger was not saved ({result})."
                )));
            }
            let words = if result == "enroll-stage-passed" {
                touches += 1;
                format!("Good ({touches}). Lift and lay it again.")
            } else {
                "Not read well. Try again.".into()
            };
            let _ = tell.send(Msg::Finger(words)).await;
        }
    }
    .await;
    let _ = device.call::<_, _, ()>("EnrollStop", &()).await;
    let _ = device.call::<_, _, ()>("Release", &()).await;
    result
}

/// Run `passwd` for ourselves and answer its questions as they come. It is the
/// system's own program; nothing is written but into its input.
fn change_password(old: &Secret, new: &Secret) -> Result<(), String> {
    let failed = |_| "`passwd` could not be run.".to_owned();
    let mut child = Command::new("/usr/bin/passwd")
        .env("LC_ALL", "C")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    let (Some(mut input), Some(mut said)) = (child.stdin.take(), child.stderr.take()) else {
        return Err("`passwd` could not be run.".into());
    };
    let mut text = String::new();
    let mut chunk = [0u8; 256];
    let mut new_asked = 0;
    loop {
        let n = said.read(&mut chunk).map_err(failed)?;
        if n == 0 {
            break;
        }
        text.push_str(&String::from_utf8_lossy(&chunk[..n]));
        let Some(prompt) = text.trim_end().rsplit('\n').next() else {
            continue;
        };
        if !prompt.ends_with("password:") {
            continue;
        }
        let answer = if prompt.ends_with("Current password:") {
            old
        } else {
            new_asked += 1;
            // A third question means the new one was not taken.
            if new_asked > 2 {
                break;
            }
            new
        };
        text.push('\n');
        // Room for the line end from the start: growing would leave a copy.
        let mut line = Vec::with_capacity(answer.as_bytes().len() + 1);
        line.extend_from_slice(answer.as_bytes());
        line.push(b'\n');
        let wrote = input.write_all(&line);
        let mut line = String::from_utf8(line).unwrap_or_default();
        wipe(&mut line);
        if wrote.is_err() {
            break;
        }
    }
    drop(input);
    if new_asked > 2 {
        let _ = child.kill();
    }
    let ok = child.wait().is_ok_and(|s| s.success());
    if ok {
        Ok(())
    } else if new_asked == 0 {
        Err("The present password is not right.".into())
    } else {
        Err(reason(&text))
    }
}

/// The line of `passwd` that says why.
fn reason(said: &str) -> String {
    said.lines()
        .map(str::trim)
        .find(|l| l.starts_with("BAD PASSWORD") || l.contains("must choose") || l.contains("unchanged"))
        .filter(|l| !l.ends_with("unchanged"))
        .map_or_else(
            || "The new password was not accepted. Try a longer one.".to_owned(),
            |l| l.trim_start_matches("BAD PASSWORD: ").to_owned(),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_passwd_says_is_put_in_words() {
        assert_eq!(reason("New password: \nBAD PASSWORD: too short\n"), "too short");
        assert!(reason("passwd: password unchanged\n").starts_with("The new password"));
    }
}
