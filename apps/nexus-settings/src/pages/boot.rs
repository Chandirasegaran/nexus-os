//! Settings > System > Boot menu (docs/boot-menu.md). Changes are collected and
//! go to the root service together, with Apply.

use super::{Fx, Msg, State as Settings, Then, system};
use crate::{
    rows::{Control, Group, Row, Value, group},
    sheet::{Field, Form, Sheet},
};
use iced::Task;
use nexus_system::boot::{
    self, Choices, Entry, Found, Kind, LAST, Look, client, menu::arrange, valid_name, valid_words,
};
use std::path::Path;

/// The waiting time's slider: 0 is off, the last step no limit.
const NO_LIMIT: u32 = 61;

#[derive(Default)]
pub struct State {
    got: Option<Result<boot::State, String>>,
    pending: Choices,
    found: Vec<Found>,
    scanning: bool,
    scanned: bool,
    /// The service is working, or asking for the password.
    busy: bool,
    /// The row taken with the pointer.
    drag: Option<String>,
}

#[derive(Debug, Clone)]
pub enum Seen {
    Loaded(Result<boot::State, String>),
    /// What to say once it is done, or why it was not.
    Done(Result<&'static str, String>),
    Found(Found),
    Scanned(Result<Vec<Found>, String>),
}

fn seen(s: Seen) -> Msg {
    Msg::Boot(Box::new(s))
}

/// An installed NexusOS has a boot menu of its own; the live system does not.
pub fn offered() -> bool {
    std::env::var_os("NEXUS_BOOT").is_some()
        || (Path::new(nexus_system::helper::HELPER).exists()
            && Path::new("/boot/grub/grub.cfg").exists()
            && !Path::new("/run/live").exists())
}

fn load() -> Task<Msg> {
    system::later(|| seen(Seen::Loaded(client::state())))
}

pub fn enter(s: &mut Settings, fx: &mut Fx) {
    s.boot.found.clear();
    s.boot.scanned = false;
    fx.task(load());
}

impl State {
    fn changed(&self) -> bool {
        matches!(&self.got, Some(Ok(got)) if got.choices != self.pending)
    }

    /// Every entry in the order it would have.
    fn entries(&self) -> Vec<&Entry> {
        let Some(Ok(got)) = &self.got else {
            return Vec::new();
        };
        let keys: Vec<(&str, Kind)> = got.entries.iter().map(|e| (e.key.as_str(), e.kind)).collect();
        arrange(&self.pending.order, &keys)
            .into_iter()
            .filter_map(|k| got.entries.iter().find(|e| e.key == k))
            .collect()
    }

    fn name(&self, e: &Entry) -> String {
        self.pending
            .names
            .get(&e.key)
            .unwrap_or(&e.title)
            .to_owned()
    }

    fn hidden(&self, key: &str) -> bool {
        self.pending.hidden.iter().any(|k| k == key)
    }

    /// Whether `e` is what starts when nobody chooses.
    fn is_default(&self, e: &Entry) -> bool {
        match self.pending.default.as_str() {
            LAST => false,
            "" => e.kind == Kind::Nexus,
            key => e.key == key,
        }
    }

    /// Moves `key` to the place `to` among the entries.
    fn shift(&mut self, key: &str, to: usize) {
        let mut order: Vec<String> = self.entries().iter().map(|e| e.key.clone()).collect();
        let Some(from) = order.iter().position(|k| k == key) else {
            return;
        };
        let moved = order.remove(from);
        order.insert(to.min(order.len()), moved);
        self.pending.order = order;
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Act {
    Up,
    Down,
    Default,
    Rename,
    Hide,
    Show,
}

/// The buttons of one entry, in order. Up and Down come first: Alt with the
/// arrows presses them.
fn actions(s: &State, e: &Entry) -> Vec<(Act, &'static str)> {
    let mut out = vec![(Act::Up, "\u{2191}"), (Act::Down, "\u{2193}")];
    if e.kind != Kind::Firmware && !s.hidden(&e.key) && !s.is_default(e) {
        out.push((Act::Default, "Default"));
    }
    out.push((Act::Rename, "Rename"));
    // NexusOS stays, so that there is always a way back to this page.
    if e.kind != Kind::Nexus {
        out.push(if s.hidden(&e.key) {
            (Act::Show, "Show")
        } else {
            (Act::Hide, "Hide")
        });
    }
    out
}

fn kind(k: Kind) -> &'static str {
    match k {
        Kind::Nexus => "This system",
        Kind::Windows => "Windows",
        Kind::Linux => "Linux",
        Kind::Firmware => "The computer's own settings",
        Kind::Other => "Another system",
    }
}

fn entry_row(s: &State, e: &Entry) -> Row {
    let mut help = kind(e.kind).to_owned();
    if s.is_default(e) {
        help.push_str(", starts by default");
    }
    if s.hidden(&e.key) {
        help.push_str(", hidden");
    }
    let labels = actions(s, e).iter().map(|a| a.1.to_owned()).collect();
    let mut row = Row::new(
        format!("boot:{}", e.key),
        s.name(e),
        Control::Buttons(labels),
    )
    .help(help);
    row.movable = true;
    row
}

pub fn groups(s: &Settings) -> Vec<Group> {
    let b = &s.boot;
    let got = match &b.got {
        None => {
            return vec![group(
                "",
                vec![Row::info("boot-state", "Boot menu", "Reading\u{2026}")],
            )];
        }
        Some(Err(why)) => {
            return vec![group(
                "",
                vec![Row::info("boot-state", "The boot menu cannot be read", why.clone())],
            )];
        }
        Some(Ok(got)) => got,
    };
    let c = &b.pending;
    let mut top = Vec::new();
    if got.unreadable {
        top.push(
            Row::info("boot-state", "Your choices cannot be read", "Standard menu")
                .help("Apply or restore to write them again."),
        );
    }
    if b.busy {
        top.push(Row::info("boot-busy", "Working", "Please wait\u{2026}"));
    } else if b.changed() {
        top.push(
            Row::new(
                "boot-apply",
                "Changes not applied yet",
                Control::Buttons(vec!["Discard".into(), "Apply".into()]),
            )
            .help("Apply asks for your password."),
        );
    }

    let mut systems: Vec<Row> = b.entries().iter().map(|e| entry_row(b, e)).collect();
    let mut scan = Row::button(
        "boot-scan",
        "Scan for systems",
        if b.scanning { "Scanning\u{2026}" } else { "Scan" },
    )
    .help("Looks on all disks. Nothing on them is changed.");
    scan.enabled = !b.scanning && !b.busy;
    systems.push(scan);
    for f in &b.found {
        let words = match f.status.as_str() {
            "new" => "New: Apply adds it",
            "gone" => "Gone: Apply removes it",
            _ => "In the menu",
        };
        systems.push(Row::info(
            format!("boot-found:{}", f.key),
            f.name.clone(),
            words,
        ));
    }
    if b.scanned && b.found.is_empty() {
        systems.push(Row::info(
            "boot-found",
            "No other system found",
            "Only this one",
        ));
    }
    // A scan is a change of its own: new and vanished systems come with Apply.
    if b.scanned && !b.busy && !b.changed() && b.found.iter().any(|f| f.status != "here") {
        systems.push(
            Row::button("boot-rebuild", "Update the menu", "Apply")
                .help("Apply asks for your password."),
        );
    }

    let mut start = Vec::new();
    if got.writes {
        start.push(Row::toggle(
            "boot-last",
            "Start the one used last",
            c.default == LAST,
        ));
    }
    let time = match c.timeout {
        -1 => NO_LIMIT,
        t => t.clamp(0, 60) as u32,
    };
    let mut wait = Row::slider("boot-time", "Waiting time", time, 0, NO_LIMIT, 1, " s");
    if let Control::Slider { shown, .. } = &mut wait.control {
        match time {
            0 => *shown = "Off".into(),
            NO_LIMIT => *shown = "No limit".into(),
            _ => {}
        }
    }
    if time == 0 {
        wait = wait.help("Shift or Esc still opens the menu.");
    }
    start.push(wait);

    let restart: Vec<Row> = b
        .entries()
        .iter()
        .filter(|e| e.restart)
        .map(|e| {
            Row::button(format!("boot-restart:{}", e.key), b.name(e), "Restart")
                .help("Once; what starts by default stays.")
        })
        .collect();

    let mut look = vec![Row::choice(
        "boot-look",
        "Menu look",
        &["Accent colour", "Plain"],
        usize::from(c.look == Look::Plain),
    )];
    if c.look == Look::Accent {
        look.push(Row::choice(
            "boot-large",
            "Text size",
            &["Normal", "Large"],
            usize::from(c.large),
        ));
    }

    let mut firmware = Vec::new();
    if got.uefi
        && let Some(first) = &got.first
    {
        let row = if got.nexus_first {
            Row::info("boot-first", "The firmware starts first", first.clone())
        } else {
            Row::button("boot-first", "The firmware starts first", "Put NexusOS first")
                .help(format!("Now: {first}. Nothing is removed."))
        };
        firmware.push(row);
    }

    let words = if c.words.is_empty() {
        "For NexusOS only; the older kernels do without.".to_owned()
    } else {
        c.words.clone()
    };
    let advanced = vec![
        Row::toggle("boot-older", "Older kernels in a submenu", c.older),
        Row::toggle("boot-safe", "Safe graphics entry", c.safe)
            .help("For a screen that stays black."),
        Row::button("boot-words", "Extra kernel words", "Change").help(words),
        Row::button("boot-restore", "Restore the standard menu", "Restore")
            .help("Forgets every choice on this page."),
    ];

    vec![
        group("", top),
        group("Systems", systems),
        group("Start", start),
        group("Restart into", restart),
        group("Look", look),
        group("This computer's own order (UEFI)", firmware),
        group("Advanced", advanced),
    ]
}

/// Hands `work` to the service and reads the menu again afterwards.
fn ask(
    b: &mut State,
    fx: &mut Fx,
    done: &'static str,
    work: impl FnOnce() -> Result<(), String> + Send + 'static,
) {
    b.busy = true;
    fx.task(system::later(move || {
        seen(Seen::Done(work().map(|()| done)))
    }));
}

fn scan() -> Task<Msg> {
    let (tx, rx) = async_channel::unbounded();
    std::thread::spawn(move || {
        let each = tx.clone();
        let all = client::scan(move |f| {
            let _ = each.send_blocking(seen(Seen::Found(f)));
        });
        let _ = tx.send_blocking(seen(Seen::Scanned(all)));
    });
    Task::run(rx, |m| m)
}

pub fn act(s: &mut Settings, id: &str, value: Value, fx: &mut Fx) {
    let b = &mut s.boot;
    if b.busy {
        return;
    }
    if let Some(key) = id.strip_prefix("boot:") {
        return entry(b, key, value, fx);
    }
    if let Some(key) = id.strip_prefix("boot-restart:") {
        let name = b
            .entries()
            .iter()
            .find(|e| e.key == key)
            .map(|e| b.name(e))
            .unwrap_or_default();
        fx.sheet = Some(Sheet::Form(Form::new(
            "Restart now?",
            format!("The computer restarts into {name}, this once. Save your work first."),
            "Restart",
            Then::BootRestart(key.to_owned()),
        )));
        return;
    }
    match (id, value) {
        ("boot-apply", Value::Press(0)) => {
            if let Some(Ok(got)) = &b.got {
                b.pending = got.choices.clone();
            }
        }
        ("boot-apply", Value::Press(_)) | ("boot-rebuild", Value::Press(_)) => {
            let choices = b.pending.clone();
            b.scanned = false;
            b.found.clear();
            ask(b, fx, "The boot menu is updated", move || {
                client::apply(&choices)
            });
        }
        ("boot-scan", _) => {
            b.scanning = true;
            b.scanned = false;
            b.found.clear();
            fx.task(scan());
        }
        ("boot-last", _) => {
            b.pending.default = if b.pending.default == LAST {
                String::new()
            } else {
                LAST.into()
            };
        }
        ("boot-time", Value::Number(n)) => {
            b.pending.timeout = if n >= NO_LIMIT { -1 } else { n as i32 };
        }
        ("boot-look", Value::Pick(i)) => {
            b.pending.look = if i == 0 { Look::Accent } else { Look::Plain };
        }
        ("boot-large", Value::Pick(i)) => b.pending.large = i == 1,
        ("boot-older", _) => b.pending.older = !b.pending.older,
        ("boot-safe", _) => b.pending.safe = !b.pending.safe,
        ("boot-words", _) => {
            fx.sheet = Some(Sheet::Form(
                Form::new(
                    "Extra kernel words",
                    "Added to the NexusOS entry. If it then does not start, choose an older kernel in the menu.",
                    "OK",
                    Then::BootWords,
                )
                .field(Field::new("Words", b.pending.words.clone())),
            ));
        }
        ("boot-first", _) => ask(
            b,
            fx,
            "NexusOS is first now",
            client::put_first,
        ),
        ("boot-restore", _) => {
            fx.sheet = Some(Sheet::Form(Form::new(
                "Restore the standard menu?",
                "Order, names, hidden systems and the waiting time go back.",
                "Restore",
                Then::BootRestore,
            )));
        }
        _ => {}
    }
}

fn entry(b: &mut State, key: &str, value: Value, fx: &mut Fx) {
    let entries: Vec<Entry> = b.entries().into_iter().cloned().collect();
    let Some(at) = entries.iter().position(|e| e.key == key) else {
        return;
    };
    match value {
        Value::Point(..) => b.drag = Some(key.to_owned()),
        Value::Drop => {
            if let Some(taken) = b.drag.take().filter(|t| t != key) {
                b.shift(&taken, at);
            }
        }
        Value::Press(i) => {
            b.drag = None;
            let e = &entries[at];
            let Some(&(act, _)) = actions(b, e).get(i) else {
                return;
            };
            match act {
                Act::Up => b.shift(key, at.saturating_sub(1)),
                Act::Down => b.shift(key, at + 1),
                Act::Default => {
                    b.pending.default = if e.kind == Kind::Nexus {
                        String::new()
                    } else {
                        key.to_owned()
                    };
                }
                Act::Hide => {
                    b.pending.hidden.push(key.to_owned());
                    if b.pending.default == key {
                        b.pending.default.clear();
                    }
                }
                Act::Show => b.pending.hidden.retain(|k| k != key),
                Act::Rename => {
                    fx.sheet = Some(Sheet::Form(
                        Form::new(
                            "Name in the boot menu",
                            "Leave it empty for the system's own name.",
                            "Rename",
                            Then::BootName(key.to_owned()),
                        )
                        .field(Field::new("Name", b.name(e))),
                    ));
                }
            }
        }
        _ => {}
    }
}

/// Logind restarts the computer; for the firmware's settings it is told first.
fn restart(key: &str) -> Result<(), String> {
    let firmware = client::restart_into(key)?;
    let text = |e: zbus::Error| system::why(&e);
    let conn = system::bus().map_err(text)?;
    let logind = |method: &str, flag: bool| {
        conn.call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            Some("org.freedesktop.login1.Manager"),
            method,
            &(flag,),
        )
        .map(drop)
        .map_err(text)
    };
    if firmware {
        logind("SetRebootToFirmwareSetup", true)?;
    }
    logind("Reboot", true)
}

pub fn submit(s: &mut Settings, then: &Then, values: &[String], fx: &mut Fx) -> Result<(), String> {
    let b = &mut s.boot;
    let typed = values.first().map_or("", |v| v.trim());
    match then {
        Then::BootName(key) => {
            let own = b.entries().iter().any(|e| &e.key == key && e.title == typed);
            if typed.is_empty() || own {
                b.pending.names.remove(key);
            } else if valid_name(typed) {
                b.pending.names.insert(key.clone(), typed.to_owned());
            } else {
                return Err(
                    "Use letters, numbers, spaces and . _ - ! ( ) + , : / & @ #, at most 60".into(),
                );
            }
        }
        Then::BootWords => {
            valid_words(typed)?;
            b.pending.words = typed.to_owned();
        }
        Then::BootRestart(key) => {
            let key = key.clone();
            ask(b, fx, "Restarting\u{2026}", move || restart(&key));
        }
        Then::BootRestore => ask(b, fx, "The standard menu is back", || {
            client::restore()
        }),
        _ => {}
    }
    Ok(())
}

pub fn update(s: &mut Settings, what: Seen, fx: &mut Fx) {
    let b = &mut s.boot;
    match what {
        Seen::Loaded(got) => {
            // What was changed on the page and not applied is kept.
            if let Ok(new) = &got
                && !b.changed()
            {
                b.pending = new.choices.clone();
            }
            b.got = Some(got);
        }
        Seen::Done(done) => {
            b.busy = false;
            match done {
                Ok(words) => {
                    fx.say(words);
                    // Read again: what is there now is what is chosen.
                    b.got = None;
                    fx.task(load());
                }
                Err(why) => fx.say(why),
            }
        }
        Seen::Found(f) => b.found.push(f),
        Seen::Scanned(all) => {
            b.scanning = false;
            match all {
                Ok(all) => {
                    b.found = all;
                    b.scanned = true;
                }
                Err(why) => fx.say(why),
            }
        }
    }
}

/// What the picture above the page shows.
pub struct Preview {
    /// Each line of the menu and whether it starts by default.
    pub lines: Vec<(String, bool)>,
    pub words: String,
    pub plain: bool,
    pub large: bool,
    /// The boot screen's colour, as the menu has it now.
    pub colour: (u8, u8, u8),
}

fn menu_colour() -> (u8, u8, u8) {
    let parse = || {
        let text = std::fs::read_to_string("/boot/grub/themes/nexus/colours.cfg").ok()?;
        let hex = text.split("nexus_bg=\"#").nth(1)?.get(..6)?;
        let n = u32::from_str_radix(hex, 16).ok()?;
        Some(((n >> 16) as u8, (n >> 8) as u8, n as u8))
    };
    parse().unwrap_or((0x15, 0x3a, 0x30))
}

pub fn preview(s: &Settings) -> Option<Preview> {
    let b = &s.boot;
    if !matches!(b.got, Some(Ok(_))) {
        return None;
    }
    let c = &b.pending;
    let mut lines = Vec::new();
    for e in b.entries().into_iter().filter(|e| !b.hidden(&e.key)) {
        lines.push((b.name(e), b.is_default(e)));
        if e.kind == Kind::Nexus {
            if c.safe {
                lines.push(("NexusOS (safe graphics)".into(), false));
            }
            if c.older || !c.words.is_empty() {
                lines.push(("Older kernels".into(), false));
            }
        }
    }
    let mut words = match c.timeout {
        0 => "Starts at once".to_owned(),
        -1 => "Waits for a choice".to_owned(),
        1 => "Starts after 1 second".to_owned(),
        t => format!("Starts after {t} seconds"),
    };
    if c.default == LAST {
        words.push_str(": the one used last");
    }
    Some(Preview {
        lines,
        words,
        plain: c.look == Look::Plain,
        large: c.large && c.look == Look::Accent,
        colour: menu_colour(),
    })
}
