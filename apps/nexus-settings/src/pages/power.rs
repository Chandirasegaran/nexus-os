use super::{Fx, Msg, State, system};
use crate::rows::{Group, Row, Value, group};
use nexus_config::Percent;
use nexus_system::power::{Charge, Command};

/// Minutes, 0 never.
const SCREEN_OFF: [u64; 7] = [1, 3, 5, 10, 15, 30, 0];

fn minutes(m: u64) -> String {
    match m {
        0 => "Never".into(),
        1 => "1 minute".into(),
        m => format!("{m} minutes"),
    }
}

fn mode_name(profile: &str) -> &str {
    match profile {
        "power-saver" => "Saver",
        "balanced" => "Balanced",
        "performance" => "Fast",
        other => other,
    }
}

fn time_left(seconds: u64) -> String {
    format!("{} h {} min", seconds / 3600, seconds % 3600 / 60)
}

/// The battery at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub percent: f32,
    pub charging: bool,
}

/// The most bars in the picture of the day.
const BARS: usize = 48;

/// What upower recorded of the last day, oldest first. Empty without a
/// battery or without upower.
fn history() -> Vec<Point> {
    let read = || -> zbus::Result<Vec<(u32, f64, u32)>> {
        use zbus::{blocking::Proxy, zvariant::OwnedObjectPath};
        const UPOWER: &str = "org.freedesktop.UPower";
        const DEVICE: &str = "org.freedesktop.UPower.Device";
        let c = system::bus()?;
        let devices: Vec<OwnedObjectPath> =
            Proxy::new(&c, UPOWER, "/org/freedesktop/UPower", UPOWER)?
                .call("EnumerateDevices", &())?;
        for path in devices {
            let d = Proxy::new(&c, UPOWER, path, DEVICE)?;
            // 2 is a battery.
            if d.get_property::<u32>("Type").is_ok_and(|t| t == 2) {
                return d.call("GetHistory", &("charge", 86_400u32, BARS as u32));
            }
        }
        Ok(Vec::new())
    };
    let mut points = read().unwrap_or_default();
    // State 0 is unknown; 1 charging.
    points.retain(|p| p.2 != 0 && p.1 > 0.0);
    points.sort_by_key(|p| p.0);
    let skip = points.len().saturating_sub(BARS);
    points
        .into_iter()
        .skip(skip)
        .map(|(_, value, state)| Point {
            percent: value.clamp(0.0, 100.0) as f32,
            charging: state == 1,
        })
        .collect()
}

pub fn enter(s: &mut State, fx: &mut Fx) {
    s.power(fx);
    if super::has_battery() {
        fx.task(system::later(|| Msg::History(history())));
    }
}

pub fn groups(s: &State) -> Vec<Group> {
    let state = s.power.as_ref().map(|p| p.state()).unwrap_or_default();
    let mut battery = Vec::new();
    if let Some(b) = &state.battery {
        let words = match (b.charge, b.seconds_to_empty, b.seconds_to_full) {
            (Charge::Charging, _, Some(t)) if t > 0 => {
                format!("{} %, full in {}", b.percent, time_left(t))
            }
            (Charge::Charging, ..) => format!("{} %, charging", b.percent),
            (_, Some(t), _) if t > 0 => format!("{} %, {} left", b.percent, time_left(t)),
            _ => format!("{} %", b.percent),
        };
        let health = b
            .health_percent
            .map(|h| format!("Holds {h} % of what it did when new."))
            .unwrap_or_default();
        battery.push(Row::info("battery", "Battery", words).help(health));
        if let Some(limit) = b.charge_limit {
            battery.push(
                Row::toggle("charge-limit", "Stop charging at 80 %", limit <= 80)
                    .help("The battery lasts more years. Some Lenovo laptops stop near 60 %."),
            );
        }
        let percent = match s.settings().battery.percent {
            Percent::Off => 0,
            Percent::Inside => 1,
            Percent::Next => 2,
        };
        battery.push(Row::choice(
            "battery-percent",
            "Battery percentage",
            &["Off", "In icon", "Beside"],
            percent,
        ));
    }
    let mut use_of = Vec::new();
    if !state.profiles.is_empty() {
        let names: Vec<&str> = state.profiles.iter().map(|p| mode_name(p)).collect();
        let at = state
            .profile
            .as_ref()
            .and_then(|p| state.profiles.iter().position(|x| x == p));
        let mut row = Row::choice("power-mode", "Power mode", &names, at.unwrap_or(0));
        if let Some(why) = &state.degraded {
            row = row.help(format!("Held back: {why}."));
        }
        use_of.push(row);
    }
    let off = s.get_number("power", "screen_off_after_s", 600.0) as u64;
    use_of.push(Row::list(
        "screen-off",
        "Turn the screen off after",
        SCREEN_OFF.iter().map(|m| minutes(*m)).collect(),
        SCREEN_OFF.iter().position(|m| m * 60 == off),
    ));
    vec![group("Battery", battery), group("Use", use_of)]
}

pub fn act(s: &mut State, id: &str, value: Value, fx: &mut Fx) {
    match (id, value) {
        ("power-mode", Value::Pick(i)) => {
            let power = s.power(fx);
            if let Some(profile) = power.state().profiles.get(i).cloned() {
                power.send(Command::SetProfile { profile });
            }
        }
        ("charge-limit", _) => {
            let power = s.power(fx);
            let now = power.state().battery.as_ref().and_then(|b| b.charge_limit);
            let percent = if now.is_some_and(|l| l <= 80) {
                100
            } else {
                80
            };
            power.send(Command::SetChargeLimit { percent });
        }
        ("battery-percent", Value::Pick(i)) => s.save(fx, |set| {
            set.battery.percent = [Percent::Off, Percent::Inside, Percent::Next][i.min(2)];
        }),
        ("screen-off", Value::Pick(i)) => {
            if let Some(m) = SCREEN_OFF.get(i) {
                s.edit(fx, "power", "screen_off_after_s", (*m * 60) as i64);
            }
        }
        _ => {}
    }
}
