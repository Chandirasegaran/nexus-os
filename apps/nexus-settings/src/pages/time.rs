use super::{Fx, Msg, State as Shared, system};
use crate::rows::{Group, Row, Value, group};
use zbus::blocking::{Connection, Proxy};

#[derive(Debug, Clone, Default)]
pub struct Time {
    pub zone: String,
    pub ntp: bool,
    pub can_ntp: bool,
    pub zones: Vec<String>,
    /// `timedated` answered.
    pub clock: bool,
    /// The system's locale settings, `NAME=value`.
    pub locale: Vec<String>,
    pub locales: Vec<String>,
}

const FORMATS: [&str; 5] = [
    "LC_NUMERIC",
    "LC_TIME",
    "LC_MONETARY",
    "LC_PAPER",
    "LC_MEASUREMENT",
];

fn timedate(c: &Connection) -> zbus::Result<Proxy<'_>> {
    Proxy::new(
        c,
        "org.freedesktop.timedate1",
        "/org/freedesktop/timedate1",
        "org.freedesktop.timedate1",
    )
}

fn localed(c: &Connection) -> zbus::Result<Proxy<'_>> {
    Proxy::new(
        c,
        "org.freedesktop.locale1",
        "/org/freedesktop/locale1",
        "org.freedesktop.locale1",
    )
}

/// The locales this system can show, leaving out the plain `C` ones.
fn locales() -> Vec<String> {
    system::run("locale", &["-a"])
        .unwrap_or_default()
        .lines()
        .filter(|l| l.to_lowercase().ends_with("utf8") || l.ends_with("UTF-8"))
        .map(|l| l.replace(".utf8", ".UTF-8"))
        .filter(|l| !l.starts_with("C.") && !l.starts_with("POSIX"))
        .collect()
}

fn read() -> Time {
    let mut t = Time {
        locales: locales(),
        ..Time::default()
    };
    let Ok(c) = system::bus() else {
        return t;
    };
    if let Ok(p) = timedate(&c) {
        if let Ok(zone) = p.get_property::<String>("Timezone") {
            t.zone = zone;
            t.clock = true;
        }
        t.ntp = p.get_property("NTP").unwrap_or(false);
        t.can_ntp = p.get_property("CanNTP").unwrap_or(false);
        t.zones = p.call("ListTimezones", &()).unwrap_or_default();
    }
    if let Ok(p) = localed(&c) {
        t.locale = p.get_property("Locale").unwrap_or_default();
    }
    t
}

pub fn enter(fx: &mut Fx) {
    fx.task(system::later(|| Msg::Time(Box::new(read()), None)));
}

/// Do a change, then read everything again; a refusal is said.
fn change(fx: &mut Fx, work: impl FnOnce(&Connection) -> zbus::Result<()> + Send + 'static) {
    fx.task(system::later(move || {
        let failed = system::bus().and_then(|c| work(&c)).err();
        Msg::Time(Box::new(read()), failed.map(|e| system::why(&e)))
    }));
}

/// The value of `name`, without the quotes some systems keep.
fn value<'a>(locale: &'a [String], name: &str) -> Option<&'a str> {
    locale
        .iter()
        .filter_map(|l| l.split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.trim_matches('"'))
}

/// The settings with `names` set to `to`, the others as they were.
fn with(locale: &[String], names: &[&str], to: &str) -> Vec<String> {
    let mut out: Vec<String> = locale
        .iter()
        .filter(|l| l.split_once('=').is_none_or(|(k, _)| !names.contains(&k)))
        .cloned()
        .collect();
    out.extend(names.iter().map(|n| format!("{n}={to}")));
    out
}

pub fn groups(s: &Shared) -> Vec<Group> {
    let set = s.settings();
    let t = s.time.clone().unwrap_or_default();
    let mut clock = Vec::new();
    if t.can_ntp {
        clock.push(Row::toggle(
            "auto-time",
            "Set the time automatically",
            t.ntp,
        ));
    }
    if t.clock {
        clock.push(Row::list(
            "timezone",
            "Time zone",
            t.zones.clone(),
            t.zones.iter().position(|z| *z == t.zone),
        ));
    }
    clock.push(Row::toggle("h24", "24-hour clock", set.clock.h24));
    let mut language = Vec::new();
    if !t.locales.is_empty() && t.clock {
        let now = |name: &str| {
            let v = value(&t.locale, name).or_else(|| value(&t.locale, "LANG"))?;
            t.locales.iter().position(|l| l.eq_ignore_ascii_case(v))
        };
        language.push(
            Row::list("language", "Language", t.locales.clone(), now("LANG"))
                .help("Takes effect at the next sign-in."),
        );
        language.push(
            Row::list("formats", "Formats", t.locales.clone(), now("LC_TIME"))
                .help("Dates, numbers, money and paper."),
        );
    }
    let typing = vec![
        Row::button("keyboards", "Keyboards and input languages", "Open")
            .help("Tamil and other layouts."),
    ];
    vec![
        group("Date and time", clock),
        group("Language and region", language),
        group("Typing", typing),
    ]
}

pub fn act(s: &mut Shared, id: &str, value: Value, fx: &mut Fx) {
    let t = s.time.clone().unwrap_or_default();
    let pick = match value {
        Value::Pick(i) => i,
        _ => 0,
    };
    match id {
        "auto-time" => {
            let on = !t.ntp;
            change(fx, move |c| timedate(c)?.call("SetNTP", &(on, true)));
        }
        "timezone" => {
            if let Some(zone) = t.zones.get(pick).cloned() {
                change(fx, move |c| {
                    timedate(c)?.call("SetTimezone", &(zone.as_str(), true))
                });
            }
        }
        "h24" => s.save(fx, |set| set.clock.h24 ^= true),
        "language" | "formats" => {
            if let Some(to) = t.locales.get(pick) {
                let names: &[&str] = if id == "language" {
                    &["LANG"]
                } else {
                    &FORMATS
                };
                let all = with(&t.locale, names, to);
                change(fx, move |c| localed(c)?.call("SetLocale", &(all, true)));
            }
        }
        "keyboards" => fx.go = Some(("keyboard", "layouts")),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setting_formats_keeps_the_language() {
        let old = vec![
            "LANG=en_IN.UTF-8".to_owned(),
            "LC_TIME=\"C.UTF-8\"".to_owned(),
        ];
        assert_eq!(value(&old, "LC_TIME"), Some("C.UTF-8"));
        assert_eq!(
            with(&old, &["LC_TIME"], "ta_IN.UTF-8"),
            ["LANG=en_IN.UTF-8", "LC_TIME=ta_IN.UTF-8"]
        );
    }
}
