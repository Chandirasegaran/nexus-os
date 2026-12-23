//! What a query finds: apps, a sum, a conversion, actions, settings, files,
//! and last a command to run or a search on the web.

use crate::{apps::Catalogue, effect::Effect, index::Index, session::Verb};
use nexus_ui::glyph;
use std::path::Path;

#[derive(Debug, Clone)]
pub enum Picture {
    App(String),
    Symbol(&'static str),
}

#[derive(Debug, Clone)]
pub struct Hit {
    pub group: &'static str,
    pub label: String,
    pub detail: String,
    pub picture: Picture,
    pub effect: Effect,
}

/// A query word matches the start of a word, as in the prototype.
pub fn word_match(name: &str, query: &str) -> bool {
    let name = name.to_lowercase();
    name.starts_with(query)
        || name
            .match_indices(query)
            .any(|(i, _)| name[..i].ends_with([' ', '-', '_', '.']))
}

pub fn is_sum(q: &str) -> bool {
    q.chars().any(|c| c.is_ascii_digit()) && q.chars().any(|c| "+-*/^%×÷()".contains(c))
}

pub fn number(v: f64) -> String {
    if v == v.trunc() && v.abs() < 1e15 {
        format!("{v:.0}")
    } else {
        let s = format!("{v:.10}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

pub fn sum(q: &str) -> Option<String> {
    if !is_sum(q) {
        return None;
    }
    let q = q.replace('×', "*").replace('÷', "/");
    nexus_calc::eval(&q).ok().map(number)
}

/// Unit, the names it goes by, and its size in the kind's base unit.
const UNITS: &[(&str, &[&str], &str, f64)] = &[
    ("length", &["mm"], "mm", 0.001),
    ("length", &["cm"], "cm", 0.01),
    (
        "length",
        &["m", "metre", "metres", "meter", "meters"],
        "m",
        1.0,
    ),
    ("length", &["km"], "km", 1000.0),
    ("length", &["in", "inch", "inches"], "in", 0.0254),
    ("length", &["ft", "foot", "feet"], "ft", 0.3048),
    ("length", &["mi", "mile", "miles"], "mi", 1609.344),
    ("mass", &["g", "gram", "grams"], "g", 0.001),
    ("mass", &["kg", "kilo", "kilos"], "kg", 1.0),
    ("mass", &["oz", "ounce", "ounces"], "oz", 0.028_349_523_125),
    (
        "mass",
        &["lb", "lbs", "pound", "pounds"],
        "lb",
        0.453_592_37,
    ),
    ("data", &["kb"], "kB", 1e3),
    ("data", &["mb"], "MB", 1e6),
    ("data", &["gb"], "GB", 1e9),
    ("data", &["tb"], "TB", 1e12),
    ("data", &["kib"], "KiB", 1024.0),
    ("data", &["mib"], "MiB", 1_048_576.0),
    ("data", &["gib"], "GiB", 1_073_741_824.0),
    ("speed", &["km/h", "kmh", "kph"], "km/h", 1.0),
    ("speed", &["mph"], "mph", 1.609_344),
    ("temperature", &["c", "celsius", "°c"], "°C", 0.0),
    ("temperature", &["f", "fahrenheit", "°f"], "°F", 1.0),
];

/// `10 km in mi`, `100 f to c`.
pub fn convert(q: &str) -> Option<String> {
    let q = q.trim().to_lowercase();
    let split = q.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))?;
    let value: f64 = q[..split].parse().ok()?;
    let mut words = q[split..].split_whitespace();
    let (from, mid, to) = (words.next()?, words.next()?, words.next()?);
    if !matches!(mid, "in" | "to" | "as") || words.next().is_some() {
        return None;
    }
    let find = |name: &str| UNITS.iter().find(|u| u.1.contains(&name));
    let (a, b) = (find(from)?, find(to)?);
    if a.0 != b.0 {
        return None;
    }
    let result = if a.0 == "temperature" {
        match (a.2, b.2) {
            ("°C", "°F") => value * 9.0 / 5.0 + 32.0,
            ("°F", "°C") => (value - 32.0) * 5.0 / 9.0,
            _ => value,
        }
    } else {
        value * a.3 / b.3
    };
    let rounded = (result * 1e4).round() / 1e4;
    Some(format!("{} {}", number(rounded), b.2))
}

/// The pages of Settings, as the prototype lists them.
const SETTINGS: &[(&str, &str)] = &[
    ("Display brightness", "system"),
    ("Night light", "system"),
    ("Sound output and volume", "system"),
    ("Notifications", "system"),
    ("Power and battery", "system"),
    ("Wi-Fi networks", "net"),
    ("Mobile hotspot", "net"),
    ("VPN", "net"),
    ("Aeroplane mode", "net"),
    ("Bluetooth devices", "dev"),
    ("Hot corners", "input"),
    ("Trackpad gestures", "input"),
    ("Wallpaper", "look"),
    ("Accent colour", "look"),
    ("Dark mode", "look"),
    ("Task bar position and size", "bar"),
    ("Start and pinned apps", "bar"),
    ("Workspaces", "win"),
    ("Window snapping and gaps", "win"),
    ("Storage", "store"),
    ("Clock and time format", "time"),
    ("Contrast and animations", "acc"),
    ("Camera, microphone and location", "priv"),
    ("Updates", "upd"),
];

/// Encode for the query part of a URL.
pub fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub struct Context<'a> {
    pub apps: &'a Catalogue,
    pub index: Option<&'a Index>,
    pub home: &'a Path,
    pub dark: bool,
    pub dnd: bool,
    /// Whether there is a Settings app to open pages in.
    pub settings_app: bool,
    pub running: Vec<String>,
}

pub fn results(query: &str, cx: &Context) -> Vec<Hit> {
    let q = query.trim().to_lowercase();
    let mut out = Vec::new();
    if q.is_empty() {
        return out;
    }
    if let Some(v) = sum(&q).or_else(|| convert(&q)) {
        out.push(Hit {
            group: "Calculator",
            label: format!("= {v}"),
            detail: "Copy".into(),
            picture: Picture::Symbol(glyph::SUM),
            effect: Effect::Copy(v),
        });
    }
    out.extend(
        cx.apps
            .apps
            .iter()
            .filter(|a| word_match(&a.entry.name, &q) || word_match(&a.id, &q))
            .take(6)
            .map(|a| Hit {
                group: "Apps",
                label: a.entry.name.clone(),
                detail: if cx.running.contains(&a.id) {
                    "Running".into()
                } else {
                    String::new()
                },
                picture: Picture::App(a.id.clone()),
                effect: Effect::Launch(a.id.clone()),
            }),
    );
    let actions = [
        (
            if cx.dark {
                "Turn off dark mode"
            } else {
                "Turn on dark mode"
            },
            Effect::Dark(!cx.dark),
        ),
        (
            if cx.dnd {
                "Turn off do not disturb"
            } else {
                "Turn on do not disturb"
            },
            Effect::Dnd(!cx.dnd),
        ),
        ("Show desktop", Effect::Action("show-desktop".into())),
        ("Open Overview", Effect::Action("overview".into())),
        ("Sleep", Effect::Session(Verb::Sleep)),
        ("Restart", Effect::Session(Verb::Restart)),
        ("Shut down", Effect::Session(Verb::ShutDown)),
        ("Sign out", Effect::Session(Verb::SignOut)),
    ];
    out.extend(
        actions
            .into_iter()
            .filter(|(name, _)| word_match(name, &q))
            .take(4)
            .map(|(name, effect)| Hit {
                group: "Actions",
                label: name.into(),
                detail: String::new(),
                picture: Picture::Symbol(glyph::ACTION),
                effect,
            }),
    );
    if cx.settings_app {
        out.extend(
            SETTINGS
                .iter()
                .filter(|(name, _)| word_match(name, &q))
                .take(4)
                .map(|(name, page)| Hit {
                    group: "Settings",
                    label: (*name).into(),
                    detail: String::new(),
                    picture: Picture::Symbol(glyph::SLIDERS),
                    effect: Effect::Exec(vec!["nexus-settings".into(), (*page).into()]),
                }),
        );
    }
    if let Some(index) = cx.index {
        out.extend(index.search(&q, 6).into_iter().map(|f| {
            let parent = f.path.parent().unwrap_or(cx.home);
            let detail = match parent.strip_prefix(cx.home) {
                Ok(p) if p.as_os_str().is_empty() => "Home".into(),
                Ok(p) => p.display().to_string(),
                Err(_) => parent.display().to_string(),
            };
            Hit {
                group: "Files",
                label: f
                    .path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                detail,
                picture: Picture::Symbol(file_glyph(&f.path, f.dir)),
                effect: Effect::OpenPath(f.path),
            }
        }));
    }
    let words = crate::apps::split(query.trim());
    if words
        .first()
        .is_some_and(|p| !p.contains('=') && crate::apps::in_path(p))
    {
        out.push(Hit {
            group: "Run",
            label: query.trim().into(),
            detail: "Command".into(),
            picture: Picture::Symbol(glyph::ACTION),
            effect: Effect::Run(query.trim().into()),
        });
    }
    out.push(Hit {
        group: "Web",
        label: format!("Search the web for \u{201c}{}\u{201d}", query.trim()),
        detail: "Opens the browser".into(),
        picture: Picture::Symbol(glyph::GLOBE),
        effect: Effect::OpenUrl(format!(
            "https://duckduckgo.com/?q={}",
            url_encode(query.trim())
        )),
    });
    out
}

pub fn file_glyph(path: &Path, dir: bool) -> &'static str {
    if dir {
        return glyph::FOLDER;
    }
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" => glyph::IMAGE,
        "mp3" | "flac" | "ogg" | "opus" | "wav" | "m4a" => glyph::AUDIO,
        _ => glyph::TEXT,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_and_units() {
        assert_eq!(sum("12*(3+1)").as_deref(), Some("48"));
        assert_eq!(sum("10/4").as_deref(), Some("2.5"));
        assert_eq!(sum("2024"), None);
        assert_eq!(convert("10 km in mi").as_deref(), Some("6.2137 mi"));
        assert_eq!(convert("100 c to f").as_deref(), Some("212 °F"));
        assert_eq!(convert("1gib to mib").as_deref(), Some("1024 MiB"));
        assert_eq!(convert("10 km in kg"), None);
        assert_eq!(convert("10 things"), None);
    }

    #[test]
    fn groups_come_in_order() {
        let apps = crate::apps::tests::catalogue(&["foot", "Dark Room"]);
        let cx = Context {
            apps: &apps,
            index: None,
            home: Path::new("/h"),
            dark: false,
            dnd: false,
            settings_app: false,
            running: vec![],
        };
        let groups: Vec<&str> = results("dar", &cx).iter().map(|h| h.group).collect();
        assert_eq!(groups, ["Apps", "Actions", "Web"]);
        assert_eq!(url_encode("a b&c"), "a%20b%26c");
        assert!(results("  ", &cx).is_empty());
    }
}
