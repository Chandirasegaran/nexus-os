//! Services, asked of systemd through its own tools, with fixed arguments.
//! For a system service systemd asks for the password itself.

use crate::clean;
use std::process::Command;

#[derive(Debug, Clone, Default)]
pub struct Unit {
    pub name: String,
    pub what: String,
    /// `active`, `inactive`, `failed`.
    pub state: String,
    pub sub: String,
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verb {
    Start,
    Stop,
    Restart,
    Enable,
    Disable,
}

/// Names systemd accepts, and nothing that could be taken for an option.
pub fn sound(name: &str) -> bool {
    name.len() < 256
        && !name.starts_with('-')
        && name.ends_with(".service")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-@:\\".contains(&b))
}

fn run(user: bool, program: &str, args: &[&str]) -> Result<String, String> {
    let mut c = Command::new(program);
    if user {
        c.arg("--user");
    }
    let out = c
        .args(args)
        .env("SYSTEMD_COLORS", "0")
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let said = String::from_utf8_lossy(&out.stderr);
        Err(clean(said.lines().next().unwrap_or("It failed.")))
    }
}

pub fn parse_list(json: &str) -> Vec<Unit> {
    let rows: Vec<serde_json::Value> = serde_json::from_str(json).unwrap_or_default();
    rows.iter()
        .filter_map(|r| {
            let s = |k: &str| r.get(k).and_then(|v| v.as_str()).unwrap_or("").to_owned();
            let name = s("unit");
            sound(&name).then(|| Unit {
                what: clean(&s("description")),
                state: clean(&s("active")),
                sub: clean(&s("sub")),
                enabled: None,
                name,
            })
        })
        .filter(|u| u.sub != "not-found")
        .collect()
}

pub fn list(user: bool) -> Result<Vec<Unit>, String> {
    let json = run(
        user,
        "systemctl",
        &[
            "list-units",
            "--type=service",
            "--all",
            "--output=json",
            "--no-pager",
        ],
    )?;
    Ok(parse_list(&json))
}

/// The user's services that can be turned on and off, for the start-up page.
pub fn switchable() -> Result<Vec<(String, bool)>, String> {
    let text = run(
        true,
        "systemctl",
        &[
            "list-unit-files",
            "--type=service",
            "--no-legend",
            "--no-pager",
        ],
    )?;
    Ok(text
        .lines()
        .filter_map(|l| {
            let mut f = l.split_ascii_whitespace();
            let (name, state) = (f.next()?, f.next()?);
            let on = match state {
                "enabled" => true,
                "disabled" => false,
                _ => return None,
            };
            (sound(name) && !name.contains("@.")).then(|| (name.to_owned(), on))
        })
        .collect())
}

/// How long each user service took to start.
pub fn blame() -> Vec<(String, String)> {
    run(true, "systemd-analyze", &["blame", "--no-pager"])
        .map(|text| {
            text.lines()
                .filter_map(|l| {
                    let (time, name) = l.trim().rsplit_once(' ')?;
                    Some((name.to_owned(), time.trim().to_owned()))
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn act(user: bool, verb: Verb, name: &str) -> Result<(), String> {
    if !sound(name) {
        return Err("Not a service name.".into());
    }
    let word = match verb {
        Verb::Start => "start",
        Verb::Stop => "stop",
        Verb::Restart => "restart",
        Verb::Enable => "enable",
        Verb::Disable => "disable",
    };
    run(user, "systemctl", &[word, "--", name]).map(|_| ())
}

pub fn log(user: bool, name: &str) -> Result<Vec<String>, String> {
    if !sound(name) {
        return Err("Not a service name.".into());
    }
    let unit = if user {
        format!("--user-unit={name}")
    } else {
        format!("--unit={name}")
    };
    // journalctl has no --user before a user unit's name.
    let text = run(
        false,
        "journalctl",
        &[&unit, "-n", "200", "--no-pager", "-o", "short"],
    )?;
    Ok(text.lines().map(clean).collect())
}
