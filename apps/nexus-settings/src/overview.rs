//! The home page and the pages of the categories: large rows that open a
//! page, each with the value it has now.

use crate::{
    pages::{self, State},
    rows::{Control, Group, Row, group},
};
use nexus_config::pages::{CATEGORIES, PAGES, Page};
use nexus_ui::anim_icon::Icon;

/// How many pages "Used most" shows.
const MOST: usize = 5;
/// What it shows before anything has been opened often.
const START: [&str; MOST] = ["background", "display", "signin", "sound", "taskbar"];

/// The picture of a page or category.
pub fn icon(id: &str) -> Icon {
    match id {
        "home" => Icon::Home,
        "update" => Icon::Update,
        "backup" => Icon::Backup,
        "system" | "taskbar" => Icon::System,
        "devices" | "bluetooth" => Icon::Devices,
        "network" | "wifi" | "proxy" => Icon::Network,
        "personalize" | "background" => Icon::Look,
        "accounts" | "account" => Icon::Accounts,
        "time" | "date" | "recent" | "wellbeing" => Icon::Time,
        "accessibility" => Icon::Access,
        "privacy" | "firewall" | "vpn" => Icon::Privacy,
        "display" | "seeing" => Icon::Display,
        "sound" => Icon::Sound,
        "notifications" => Icon::Bell,
        "power" => Icon::Power,
        "windows" | "motion" | "movement" => Icon::Windows,
        "shortcuts" | "keyboard" | "language" => Icon::Keys,
        "about" => Icon::About,
        "boot" => Icon::Boot,
        "mouse" => Icon::Mouse,
        "printers" => Icon::Apps,
        "casting" | "remote" => Icon::Display,
        "ethernet" => Icon::Cable,
        "hotspot" => Icon::Hotspot,
        "colours" => Icon::Moon,
        "signin" | "lock" => Icon::Finger,
        "camera" => Icon::Camera,
        _ => Icon::About,
    }
}

/// Whether the computer has what a page is about, as far as is known.
fn offered(state: &State, id: &str) -> bool {
    match id {
        "mouse" => pages::devices::has_pointer() || state.has_touch,
        "boot" => pages::boot::offered(),
        "bluetooth" => state
            .devices
            .bluetooth
            .as_ref()
            .is_none_or(|b| b.state().available || *b.state() == Default::default()),
        _ => true,
    }
}

fn value_of(rows: &[Group], id: &str) -> Option<String> {
    rows.iter()
        .flat_map(|g| &g.rows)
        .find(|r| r.id == id)
        .map(Row::shown)
}

fn on(yes: bool) -> String {
    if yes { "On" } else { "Off" }.into()
}

/// The present value of a page, for its large row. Empty while not known.
pub fn value(state: &State, id: &str) -> String {
    let set = state.settings();
    let rows = || pages::groups(state, id);
    let row = |r: &str| value_of(&rows(), r).unwrap_or_default();
    match id {
        "display" => match state.display.outputs.as_slice() {
            [] => String::new(),
            [o] => o.mode.map_or_else(String::new, |m| {
                format!("{} \u{d7} {}", m.width, m.height)
            }),
            many => format!("{} screens", many.len()),
        },
        // Only the device's name; not why there is none.
        "sound" => rows()
            .iter()
            .flat_map(|g| &g.rows)
            .find(|r| r.id == "output" && matches!(r.control, Control::Choice { .. }))
            .map(Row::shown)
            .unwrap_or_default(),
        "notifications" => {
            if set.notifications.do_not_disturb {
                "Do not disturb".into()
            } else {
                on(set.notifications.toasts)
            }
        }
        "power" => state
            .power
            .as_ref()
            .and_then(|p| p.state().battery.as_ref().map(|b| format!("{} %", b.percent)))
            .unwrap_or_default(),
        "windows" => format!("Snap {}", on(state.get_bool("windows", "snap", true)).to_lowercase()),
        "shortcuts" => format!(
            "{} shortcuts",
            nexus_config::shortcuts::count(&state.loaded.table)
        ),
        "about" => pages::about::identity()[2].clone(),
        "bluetooth" => network_like(state).1,
        "mouse" => match value_of(&rows(), "tap").as_deref() {
            Some("on") => "Tap to click".into(),
            _ => String::new(),
        },
        "keyboard" => rows()
            .iter()
            .flat_map(|g| &g.rows)
            .filter(|r| r.id.starts_with("layout:"))
            .map(|r| r.name.clone())
            .collect::<Vec<_>>()
            .join(", "),
        "printers" => {
            let n = rows()
                .iter()
                .flat_map(|g| &g.rows)
                .filter(|r| r.id.starts_with("printer:"))
                .count();
            match n {
                0 if state.printers.data.is_none() => String::new(),
                0 => "None yet".into(),
                n => n.to_string(),
            }
        }
        "wifi" => wifi(state),
        "ethernet" => rows()
            .iter()
            .flat_map(|g| &g.rows)
            .find(|r| r.id.starts_with("ethernet"))
            .map(Row::shown)
            .unwrap_or_default(),
        "hotspot" => value_of(&rows(), "hotspot").map_or_else(String::new, |v| on(v == "on")),
        "vpn" => rows()
            .iter()
            .flat_map(|g| &g.rows)
            .find(|r| r.id.starts_with("vpn:") && r.shown().contains("Disconnect"))
            .map_or_else(
                || {
                    if state.network.network.is_some() {
                        "None".into()
                    } else {
                        String::new()
                    }
                },
                |r| r.name.clone(),
            ),
        "proxy" => row("proxy"),
        "colours" => if set.appearance.dark { "Dark" } else { "Light" }.into(),
        "background" => pages::personalize::wall_name(state),
        "taskbar" => row("taskbar-align"),
        "motion" => on(!set.appearance.reduce_motion),
        "account" => state.me.name().to_owned(),
        "signin" => state.accounts.as_ref().map_or_else(String::new, |a| {
            let pin = matches!(a.pin, Some(nexus_auth::pin::Reply::Set { .. }));
            let finger = a.fingers.as_ref().is_some_and(|f| !f.is_empty());
            match (pin, finger) {
                (true, true) => "PIN, fingerprint",
                (true, false) => "PIN",
                (false, true) => "Fingerprint",
                (false, false) => "Password",
            }
            .into()
        }),
        "date" => state.time.as_ref().map_or_else(String::new, |t| t.zone.clone()),
        "language" => row("language"),
        "seeing" => format!("Text {}", row("text-size")),
        "movement" => if set.appearance.reduce_motion {
            "Less"
        } else {
            "Normal"
        }
        .into(),
        "camera" => state.switches.as_ref().map_or_else(String::new, |s| {
            let s = s.state();
            let off = [s.camera_off, s.microphone_off, s.location_off]
                .iter()
                .filter(|o| **o)
                .count();
            match (s.available, off) {
                (false, _) => String::new(),
                (true, 0) => "All on".into(),
                (true, n) => format!("{n} off"),
            }
        }),
        "firewall" => row("firewall"),
        "recent" => if set.privacy.keep_recent {
            "Kept"
        } else {
            "Not kept"
        }
        .into(),
        _ => String::new(),
    }
}

fn wifi(state: &State) -> String {
    let Some(n) = state.network.network.as_ref().map(|h| h.state()) else {
        return String::new();
    };
    if !n.available || !n.has_wifi {
        return String::new();
    }
    if !n.wifi_enabled {
        return "Off".into();
    }
    n.networks
        .iter()
        .find(|x| x.link == nexus_system::network::Link::Connected)
        .map_or_else(|| "Not connected".into(), |x| x.ssid.clone())
}

/// The Bluetooth device in use and its battery, or whether it is on.
fn network_like(state: &State) -> (Option<u8>, String) {
    let Some(b) = state.devices.bluetooth.as_ref().map(|h| h.state()) else {
        return (None, String::new());
    };
    if !b.available {
        return (None, String::new());
    }
    match b.devices.iter().find(|d| d.connected) {
        Some(d) => (d.battery, d.name.clone()),
        None => (None, on(b.powered)),
    }
}

fn open(state: &State, page: &Page) -> Row {
    Row::new(
        format!("page:{}", page.id),
        page.name,
        Control::Open(value(state, page.id)),
    )
    .help(page.help)
    .icon(icon(page.id))
}

/// The rows of a category.
pub fn category(state: &State, id: &str) -> Vec<Group> {
    let rows = PAGES
        .iter()
        // Developer is reached from About, not listed.
        .filter(|p| p.category == id && p.id != "developer" && offered(state, p.id))
        .map(|p| open(state, p))
        .collect();
    vec![group("", rows)]
}

fn tile(id: &str, picture: Icon, value: String, words: String) -> Row {
    let mut r = Row::new(format!("tile:{id}"), id, Control::Tile { value, words });
    r.icon = Some(picture);
    r
}

/// Network, Bluetooth and battery, each only when something says how it is.
fn tiles(state: &State) -> Vec<Row> {
    let mut out = Vec::new();
    if let Some(n) = state.network.network.as_ref().map(|h| h.state())
        && n.available
    {
        let name = wifi(state);
        let cable = n
            .wired
            .iter()
            .any(|d| d.link == nexus_system::network::Link::Connected);
        out.push(if !name.is_empty() && name != "Off" && name != "Not connected" {
            tile("wifi", Icon::Network, name, "Connected".into())
        } else if cable {
            tile("ethernet", Icon::Cable, "Cable".into(), "Connected".into())
        } else if n.has_wifi {
            let words = if name == "Off" { "Off" } else { "Not connected" };
            tile("wifi", Icon::Network, "Wi-Fi".into(), words.into())
        } else {
            tile("ethernet", Icon::Cable, "Network".into(), "Not connected".into())
        });
    }
    if state
        .devices
        .bluetooth
        .as_ref()
        .is_some_and(|b| b.state().available)
    {
        let (battery, name) = network_like(state);
        let (value, words) = match (battery, name.as_str()) {
            (_, "On" | "Off") => ("Bluetooth".to_owned(), name.clone()),
            (Some(b), _) => (name.clone(), format!("{b} % battery")),
            (None, _) => (name.clone(), "Connected".to_owned()),
        };
        out.push(tile("bluetooth", Icon::Devices, value, words));
    }
    if let Some(b) = state
        .power
        .as_ref()
        .and_then(|p| p.state().battery.clone())
    {
        use nexus_system::power::Charge;
        let left = |s: u64| format!("{} h {} min", s / 3600, s % 3600 / 60);
        let words = match (b.charge, b.seconds_to_empty, b.seconds_to_full) {
            (Charge::Charging, _, Some(t)) if t > 0 => format!("Full in {}", left(t)),
            (Charge::Charging, ..) => "Charging".into(),
            (_, Some(t), _) if t > 0 => format!("{} left", left(t)),
            _ => "Battery".into(),
        };
        out.push(tile("power", Icon::Power, format!("{} %", b.percent), words));
    }
    out
}

/// The pages opened most, filled up with a start set.
pub fn most(state: &State) -> Vec<&'static Page> {
    let used = nexus_config::used::load();
    let counted = if state.settings().privacy.keep_recent {
        used.most_opened()
    } else {
        Vec::new()
    };
    let mut out: Vec<&'static Page> = Vec::new();
    for id in counted.into_iter().chain(START) {
        if let Some(p) = PAGES.iter().find(|p| p.id == id)
            && out.len() < MOST
            && !out.contains(&p)
            && offered(state, p.id)
        {
            out.push(p);
        }
    }
    out
}

/// The home page. `most` is chosen when the page opens, so that it does not
/// move under the hand.
pub fn home(state: &State, most: &[&'static Page]) -> Vec<Group> {
    let mut top = group("", tiles(state));
    top.tiles = true;
    let rows = most.iter().map(|p| open(state, p)).collect();
    vec![top, group("Used most", rows)]
}

pub fn category_at(id: &str) -> usize {
    let category = nexus_config::pages::find(id).map_or(id, |p| p.category);
    CATEGORIES.iter().position(|c| c.id == category).unwrap_or(0)
}
