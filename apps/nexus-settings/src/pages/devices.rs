//! Bluetooth, printers, mouse, touchpad and keyboards.

use super::{Fx, Msg, State as Shared, Then, system};
use crate::{
    rows::{Control, Group, Row, Value, group},
    sheet::{Field, Form, Sheet},
};
use iced::Task;
use nexus_system::{
    Handle, Secret, Update,
    bluetooth::{self, Command, Event, Question},
};

/// Layouts offered: xkb layout, variant, our name.
const LAYOUTS: [(&str, &str, &str); 20] = [
    ("us", "", "English (US)"),
    ("gb", "", "English (UK)"),
    ("us", "intl", "English (US, international)"),
    ("us", "dvorak", "English (Dvorak)"),
    ("us", "colemak", "English (Colemak)"),
    ("in", "eng", "English (India)"),
    ("in", "tam", "Tamil (InScript)"),
    ("in", "tam_tamilnet", "Tamil (TamilNet '99)"),
    ("in", "tam_tamilnet_TAB", "Tamil (TamilNet TAB)"),
    ("in", "", "Hindi (InScript)"),
    ("de", "", "German"),
    ("fr", "", "French"),
    ("es", "", "Spanish"),
    ("it", "", "Italian"),
    ("pt", "", "Portuguese"),
    ("br", "", "Portuguese (Brazil)"),
    ("se", "", "Swedish"),
    ("ru", "", "Russian"),
    ("ara", "", "Arabic"),
    ("jp", "", "Japanese"),
];

const REPEAT_DELAY: [(i64, &str); 4] = [
    (200, "Short"),
    (300, "Normal"),
    (500, "Long"),
    (800, "Longer"),
];

#[derive(Debug, Clone, PartialEq)]
pub struct Printer {
    pub name: String,
    pub state: String,
    pub default: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Printers {
    /// CUPS answered.
    pub running: bool,
    pub list: Vec<Printer>,
}

pub type Bluetooth = Handle<bluetooth::State, Command, Event>;

#[derive(Default)]
pub struct State {
    pub bluetooth: Option<Bluetooth>,
    pub printers: Option<Printers>,
    /// Printers found on the network, as `(uri, name)`.
    found: Vec<(String, String)>,
}

/// What the computer has: `(mouse, touchpad)`.
fn pointers() -> (bool, bool) {
    let path =
        std::env::var_os("NEXUS_INPUT_DEVICES").unwrap_or_else(|| "/proc/bus/input/devices".into());
    let text = std::fs::read_to_string(path).unwrap_or_default();
    pointers_in(&text)
}

fn pointers_in(text: &str) -> (bool, bool) {
    let names: Vec<String> = text
        .split("\n\n")
        .filter(|block| block.contains("Handlers=") && block.contains("mouse"))
        .filter_map(|block| {
            block
                .lines()
                .find_map(|l| l.strip_prefix("N: Name="))
                .map(str::to_lowercase)
        })
        .collect();
    let touch =
        |n: &str| n.contains("touchpad") || n.contains("trackpad") || n.contains("synaptics");
    (
        names.iter().any(|n| !touch(n)),
        names.iter().any(|n| touch(n)),
    )
}

pub fn has_pointer() -> bool {
    let (mouse, touchpad) = pointers();
    mouse || touchpad
}

pub fn has_touchpad() -> bool {
    pointers().1
}

fn parse_printers(printers: &str, default: &str) -> Vec<Printer> {
    let default = default.rsplit(':').next().unwrap_or("").trim();
    printers
        .lines()
        .filter_map(|l| {
            // "printer NAME is idle.  enabled since ..."
            let rest = l.strip_prefix("printer ")?;
            let (name, words) = rest.split_once(' ')?;
            let state = if words.starts_with("disabled") || words.contains(" disabled ") {
                "Paused"
            } else if words.contains("printing") {
                "Printing"
            } else {
                "Ready"
            };
            Some(Printer {
                name: name.to_owned(),
                state: state.into(),
                default: name == default,
            })
        })
        .collect()
}

fn read_printers() -> Printers {
    let running = system::run("lpstat", &["-r"]).is_ok_and(|o| !o.contains("not running"));
    let printers = system::run("lpstat", &["-p"]).unwrap_or_default();
    let default = system::run("lpstat", &["-d"]).unwrap_or_default();
    Printers {
        running,
        list: parse_printers(&printers, &default),
    }
}

/// A printer command, then the list again.
fn printer(fx: &mut Fx, program: &'static str, args: Vec<String>, done: &'static str) {
    fx.task(system::later(move || {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let said = system::run(program, &args)
            .map(|_| done.to_owned())
            .unwrap_or_else(|e| e);
        Msg::Printers(Box::new(read_printers()), Some(said))
    }));
}

/// `lpinfo -v` lines: "network ipp://..." and the like.
fn parse_found(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let uri = l.split_whitespace().nth(1)?;
            let kind = uri.split(':').next()?;
            if !["dnssd", "ipp", "ipps", "usb"].contains(&kind) || !uri.contains("://") {
                return None;
            }
            let host = uri.split("://").nth(1)?.split(['/', '?']).next()?;
            let name = host.replace("%20", " ");
            let name = name.split("._").next()?.to_owned();
            Some((uri.to_owned(), name))
        })
        .collect()
}

fn queue_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .take(64)
        .collect();
    let clean = clean.trim_matches('_').to_owned();
    if clean.is_empty() {
        "printer".into()
    } else {
        clean
    }
}

pub fn found(s: &mut Shared, list: Result<String, String>, fx: &mut Fx) {
    match list {
        Ok(text) => {
            s.devices.found = parse_found(&text);
            if s.devices.found.is_empty() {
                fx.say("No printer was found");
            } else {
                fx.list = Some((
                    "printer-found".into(),
                    s.devices.found.iter().map(|f| f.1.clone()).collect(),
                    None,
                ));
            }
        }
        Err(e) => fx.say(e),
    }
}

/// `look` also searches for devices nearby.
pub fn enter(s: &mut Shared, fx: &mut Fx, look: bool) {
    let handle = s.devices.bluetooth.get_or_insert_with(|| {
        let handle = bluetooth::start();
        fx.task(Task::run(handle.updates(), Msg::Bluetooth));
        handle
    });
    // Devices nearby are only looked for while this page shows.
    if look && handle.state().powered {
        handle.send(Command::Discover { on: true });
    }
    fx.task(system::later(|| {
        Msg::Printers(Box::new(read_printers()), None)
    }));
}

pub fn leave(s: &mut Shared) {
    if let Some(b) = &s.devices.bluetooth {
        b.send(Command::Discover { on: false });
    }
}

pub fn update(s: &mut Shared, update: Update<bluetooth::State, Event>, fx: &mut Fx) {
    match update {
        Update::State(state) => {
            if state.powered
                && !state.discovering
                && s.in_view == "bluetooth"
                && let Some(b) = &s.devices.bluetooth
            {
                b.send(Command::Discover { on: true });
            }
        }
        Update::Event(Event::Prompt {
            id,
            address,
            question,
        }) => {
            let name = s
                .devices
                .bluetooth
                .as_ref()
                .and_then(|b| {
                    let state = b.state();
                    state
                        .devices
                        .iter()
                        .find(|d| d.address == address)
                        .map(|d| d.name.clone())
                })
                .unwrap_or(address);
            let (body, field) = match question {
                Question::Confirm { passkey } => (format!("Does {name} show {passkey:06}?"), None),
                Question::Pin => (format!("The code {name} asks for."), Some("Code")),
                Question::Passkey => (format!("The number {name} shows."), Some("Number")),
                Question::Show { code } => (format!("Type {code} on {name}, then Enter."), None),
                Question::Authorize => (format!("{name} wants to connect."), None),
            };
            let mut form = Form::new("Bluetooth", body, "Yes", Then::BluetoothAnswer(id));
            if let Some(label) = field {
                form = form.field(Field::new(label, ""));
            }
            fx.sheet = Some(Sheet::Form(form));
        }
        Update::Event(Event::PromptGone) => fx.close_sheet = true,
        Update::Event(Event::Failed { message, .. }) => fx.say(message),
        Update::Event(Event::Paired { .. } | Event::Connected { .. }) => {}
    }
}

pub fn answer(s: &mut Shared, id: u64, accept: bool, code: Option<&String>) {
    if let Some(b) = &s.devices.bluetooth {
        b.send(Command::Answer {
            id,
            accept,
            code: code.map(|c| Secret(c.clone())),
        });
    }
}

fn bluetooth_groups(s: &Shared) -> Vec<Group> {
    let Some(state) = s.devices.bluetooth.as_ref().map(|b| b.state()) else {
        return Vec::new();
    };
    if !state.available {
        return Vec::new();
    }
    let mut mine = vec![Row::toggle("bluetooth", "Bluetooth", state.powered)];
    let mut near = Vec::new();
    if state.powered {
        for d in &state.devices {
            if d.paired {
                let mut words = if d.connected {
                    "Connected".to_owned()
                } else {
                    "Not connected".to_owned()
                };
                if let Some(b) = d.battery {
                    words.push_str(&format!(", battery {b} %"));
                }
                let first = if d.connected { "Disconnect" } else { "Connect" };
                mine.push(
                    Row::new(
                        format!("bt:{}", d.address),
                        d.name.clone(),
                        Control::Buttons(vec![first.into(), "Forget".into()]),
                    )
                    .help(words),
                );
            } else if !d.name.is_empty() {
                near.push(Row::new(
                    format!("bt:{}", d.address),
                    d.name.clone(),
                    Control::Buttons(vec!["Pair".into()]),
                ));
            }
        }
        near.truncate(12);
        if near.is_empty() {
            near.push(Row::info(
                "bt-pair",
                "Add a Bluetooth device",
                "Put it in pairing mode",
            ));
        } else if let Some(first) = near.first_mut() {
            first.help = "Ready to pair".into();
            near.insert(
                0,
                Row::info("bt-pair", "Add a Bluetooth device", "Found nearby"),
            );
        }
    }
    vec![group("Bluetooth", mine), group("Nearby", near)]
}

fn printer_groups(s: &Shared) -> Vec<Group> {
    let Some(p) = &s.devices.printers else {
        return Vec::new();
    };
    if !p.running {
        return Vec::new();
    }
    let mut rows: Vec<Row> = p
        .list
        .iter()
        .map(|p| {
            let help = if p.default {
                format!("{}, used by default", p.state)
            } else {
                p.state.clone()
            };
            Row::new(
                format!("printer:{}", p.name),
                p.name.replace('_', " "),
                Control::Buttons(vec!["Default".into(), "Test page".into(), "Remove".into()]),
            )
            .help(help)
        })
        .collect();
    rows.push(
        Row::button("printers", "Printers", "Add a printer")
            .help("Finds printers on the network and on USB."),
    );
    vec![group("Printers", rows)]
}

fn percent(speed: f64) -> u32 {
    ((speed.clamp(-1.0, 1.0) + 1.0) * 50.0).round() as u32
}

/// The keyboard's layouts as xkb has them: `(layout, variant)`.
fn layouts(s: &Shared) -> Vec<(String, String)> {
    let layout = s.get_str("keyboard", "layout", "");
    let layout = if layout.is_empty() {
        "us".into()
    } else {
        layout
    };
    let variant = s.get_str("keyboard", "variant", "");
    let mut variants = variant.split(',');
    layout
        .split(',')
        .map(|l| (l.to_owned(), variants.next().unwrap_or("").to_owned()))
        .collect()
}

fn layout_name(layout: &str, variant: &str) -> String {
    LAYOUTS
        .iter()
        .find(|l| l.0 == layout && l.1 == variant)
        .map_or_else(
            || format!("{layout} {variant}").trim().to_owned(),
            |l| l.2.to_owned(),
        )
}

fn set_layouts(s: &mut Shared, fx: &mut Fx, list: &[(String, String)]) {
    let join = |f: fn(&(String, String)) -> &str| list.iter().map(f).collect::<Vec<_>>().join(",");
    let (layout, variant) = (join(|l| &l.0), join(|l| &l.1));
    s.edit(fx, "keyboard", "layout", layout);
    s.edit(fx, "keyboard", "variant", variant);
}

fn input_groups(s: &Shared) -> Vec<Group> {
    let (mouse, touchpad) = pointers();
    let mut out = Vec::new();
    if mouse {
        out.push(group(
            "Mouse",
            vec![
                Row::slider(
                    "mouse-speed",
                    "Mouse speed",
                    percent(s.get_number("pointer", "speed", 0.0)),
                    0,
                    100,
                    10,
                    "",
                ),
                Row::toggle(
                    "mouse-natural",
                    "Mouse natural scrolling",
                    s.get_bool("pointer", "natural_scroll", false),
                )
                .help("The page moves with the wheel."),
                Row::toggle(
                    "mouse-left",
                    "Left handed mouse",
                    s.get_bool("pointer", "left_handed", false),
                ),
            ],
        ));
    }
    if touchpad {
        out.push(group(
            "Touchpad",
            vec![
                Row::slider(
                    "touchpad-speed",
                    "Touchpad speed",
                    percent(s.get_number("touchpad", "speed", 0.0)),
                    0,
                    100,
                    10,
                    "",
                ),
                Row::toggle("tap", "Tap to click", s.get_bool("touchpad", "tap", true)),
                Row::toggle(
                    "touchpad-natural",
                    "Touchpad natural scrolling",
                    s.get_bool("touchpad", "natural_scroll", true),
                ),
                Row::toggle(
                    "dwt",
                    "Ignore touchpad while typing",
                    s.get_bool("touchpad", "disable_while_typing", true),
                ),
            ],
        ));
        out.push(group(
            "Three fingers",
            vec![
                Row::toggle(
                    "gesture-workspaces",
                    "Swipe sideways for workspaces",
                    s.get_bool("gestures", "workspaces", true),
                ),
                Row::toggle(
                    "gesture-overview",
                    "Swipe up for Overview",
                    s.get_bool("gestures", "overview", true),
                ),
                Row::toggle(
                    "gesture-desktop",
                    "Swipe down to show desktop",
                    s.get_bool("gestures", "desktop", true),
                ),
            ],
        ));
    }
    let list = layouts(s);
    let mut keys: Vec<Row> = list
        .iter()
        .enumerate()
        .map(|(i, (l, v))| {
            let row = if list.len() > 1 {
                Row::new(
                    format!("layout:{i}"),
                    layout_name(l, v),
                    Control::Buttons(vec!["Remove".into()]),
                )
            } else {
                Row::info(format!("layout:{i}"), layout_name(l, v), "In use")
            };
            if i == 0 && list.len() > 1 {
                row.help("Win+Space changes between them.")
            } else {
                row
            }
        })
        .collect();
    if list.len() < 4 {
        keys.push(Row::button("layouts", "Keyboard layouts", "Add"));
    }
    let delay = s.get_number("keyboard", "repeat_delay", 300.0) as i64;
    keys.push(Row::slider(
        "repeat-rate",
        "Key repeat speed",
        s.get_number("keyboard", "repeat_rate", 30.0) as u32,
        5,
        60,
        5,
        "/s",
    ));
    keys.push(Row::list(
        "repeat-delay",
        "Delay before a key repeats",
        REPEAT_DELAY.iter().map(|d| d.1.to_owned()).collect(),
        REPEAT_DELAY.iter().position(|d| d.0 == delay),
    ));
    out.push(group("Keyboard", keys));
    out
}

pub fn groups(s: &Shared) -> Vec<Group> {
    let mut out = bluetooth_groups(s);
    out.extend(printer_groups(s));
    out.extend(input_groups(s));
    out
}

pub fn act(s: &mut Shared, id: &str, value: Value, fx: &mut Fx) {
    let speed = |v: u32| f64::from(v.min(100)) / 50.0 - 1.0;
    let toggle = |s: &mut Shared, fx: &mut Fx, section: &str, key: &str, default: bool| {
        let on = s.get_bool(section, key, default);
        s.edit(fx, section, key, !on);
    };
    if let Some(address) = id.strip_prefix("bt:") {
        let Some(b) = s.devices.bluetooth.clone() else {
            return;
        };
        let state = b.state();
        let Some(d) = state.devices.iter().find(|d| d.address == address) else {
            return;
        };
        let address = d.address.clone();
        match value {
            Value::Press(0) if !d.paired => b.send(Command::Pair { address }),
            Value::Press(0) if d.connected => b.send(Command::Disconnect { address }),
            Value::Press(0) => b.send(Command::Connect { address }),
            Value::Press(1) => {
                fx.sheet = Some(Sheet::Form(Form::new(
                    format!("Forget {}?", d.name),
                    "It has to be paired again to be used.",
                    "Forget",
                    Then::BluetoothForget(address),
                )));
            }
            _ => {}
        }
        return;
    }
    if let Some(name) = id.strip_prefix("printer:") {
        let name = name.to_owned();
        match value {
            Value::Press(0) => printer(fx, "lpoptions", vec!["-d".into(), name], "Now the default"),
            Value::Press(1) => printer(
                fx,
                "lp",
                vec!["-d".into(), name, "/usr/share/cups/data/testprint".into()],
                "Test page sent",
            ),
            Value::Press(2) => {
                fx.sheet = Some(Sheet::Form(Form::new(
                    format!("Remove {name}?"),
                    "Jobs waiting for it are thrown away.",
                    "Remove",
                    Then::PrinterRemove(name),
                )));
            }
            _ => {}
        }
        return;
    }
    if let Some(i) = id
        .strip_prefix("layout:")
        .and_then(|i| i.parse::<usize>().ok())
    {
        let mut list = layouts(s);
        if i < list.len() && list.len() > 1 {
            list.remove(i);
            set_layouts(s, fx, &list);
        }
        return;
    }
    match (id, value) {
        ("bluetooth", _) => {
            if let Some(b) = &s.devices.bluetooth {
                b.send(Command::Power {
                    on: !b.state().powered,
                });
            }
        }
        ("printers", _) => {
            fx.say("Looking for printers\u{2026}");
            fx.task(system::later(|| {
                Msg::PrintersFound(system::run(
                    "lpinfo",
                    &[
                        "--timeout",
                        "8",
                        "--include-schemes",
                        "dnssd,ipp,ipps,usb",
                        "-v",
                    ],
                ))
            }));
        }
        ("printer-found", Value::Pick(i)) => {
            if let Some((uri, name)) = s.devices.found.get(i).cloned() {
                printer(
                    fx,
                    "lpadmin",
                    vec![
                        "-p".into(),
                        queue_name(&name),
                        "-E".into(),
                        "-v".into(),
                        uri,
                        "-m".into(),
                        "everywhere".into(),
                    ],
                    "Printer added",
                );
            }
        }
        ("mouse-speed", Value::Number(v)) => s.edit(fx, "pointer", "speed", speed(v)),
        ("mouse-natural", _) => toggle(s, fx, "pointer", "natural_scroll", false),
        ("mouse-left", _) => toggle(s, fx, "pointer", "left_handed", false),
        ("touchpad-speed", Value::Number(v)) => s.edit(fx, "touchpad", "speed", speed(v)),
        ("tap", _) => toggle(s, fx, "touchpad", "tap", true),
        ("touchpad-natural", _) => toggle(s, fx, "touchpad", "natural_scroll", true),
        ("dwt", _) => toggle(s, fx, "touchpad", "disable_while_typing", true),
        ("gesture-workspaces", _) => toggle(s, fx, "gestures", "workspaces", true),
        ("gesture-overview", _) => toggle(s, fx, "gestures", "overview", true),
        ("gesture-desktop", _) => toggle(s, fx, "gestures", "desktop", true),
        ("layouts", Value::Press(_)) => {
            let have = layouts(s);
            let options = LAYOUTS
                .iter()
                .filter(|l| !have.iter().any(|h| h.0 == l.0 && h.1 == l.1))
                .map(|l| l.2.to_owned())
                .collect();
            fx.list = Some(("layouts".into(), options, None));
        }
        ("layouts", Value::Pick(i)) => {
            let mut have = layouts(s);
            let add = LAYOUTS
                .iter()
                .filter(|l| !have.iter().any(|h| h.0 == l.0 && h.1 == l.1))
                .nth(i);
            if let Some(l) = add {
                have.push((l.0.into(), l.1.into()));
                set_layouts(s, fx, &have);
            }
        }
        ("repeat-rate", Value::Number(v)) => {
            s.edit(fx, "keyboard", "repeat_rate", i64::from(v));
        }
        ("repeat-delay", Value::Pick(i)) => {
            if let Some(d) = REPEAT_DELAY.get(i) {
                s.edit(fx, "keyboard", "repeat_delay", d.0);
            }
        }
        _ => {}
    }
}

pub fn submit(s: &mut Shared, then: &Then, values: &[String], fx: &mut Fx) -> Result<(), String> {
    match then {
        Then::BluetoothAnswer(id) => answer(s, *id, true, values.first()),
        Then::BluetoothForget(address) => {
            if let Some(b) = &s.devices.bluetooth {
                b.send(Command::Remove {
                    address: address.clone(),
                });
            }
        }
        Then::PrinterRemove(name) => printer(
            fx,
            "lpadmin",
            vec!["-x".into(), name.clone()],
            "Printer removed",
        ),
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointing_devices_are_told_apart() {
        let text = "N: Name=\"ELAN Touchpad\"\nH: Handlers=mouse0 event3\n\nN: Name=\"Logitech USB\"\nH: Handlers=mouse1 event4\n\nN: Name=\"Keyboard\"\nH: Handlers=kbd\n";
        assert_eq!(pointers_in(text), (true, true));
        assert_eq!(pointers_in(""), (false, false));
    }

    #[test]
    fn printers_and_found_ones_are_read() {
        let p = parse_printers(
            "printer Desk_HP is idle.  enabled since today\nprinter Old disabled since x -\n",
            "system default destination: Desk_HP\n",
        );
        assert_eq!(p[0].state, "Ready");
        assert!(p[0].default && p[1].state == "Paused");
        let f =
            parse_found("network dnssd://Office%20Jet._ipp._tcp.local/?uuid=1\ndirect parallel\n");
        assert_eq!(f[0].1, "Office Jet");
        assert_eq!(queue_name("Office Jet!"), "Office_Jet");
    }
}
