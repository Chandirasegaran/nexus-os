//! Who makes NexusOS. The list of contributors is asked of GitHub only when
//! this page is opened, at most once a day, and nothing about the person or
//! the computer goes with the question.

use super::{Fx, Msg, State as Shared, system};
use crate::rows::{Badge, Control, Group, Row, Value, group};
use serde_json::{Value as Json, json};
use std::{
    io::Read,
    path::Path,
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

const ME: &str = "https://github.com/Chandirasegaran";
const SOURCE: &str = "https://github.com/Chandirasegaran/nexus-os";
const WEBSITE: &str = "https://nexusos.chandirasegaran.dpdns.org";
const LIST: &str =
    "https://api.github.com/repos/Chandirasegaran/nexus-os/contributors?per_page=100";
/// The longest answer read.
const ANSWER: usize = 256 * 1024;
const PEOPLE: usize = 100;
const NAME: usize = 64;
const DAY: u64 = 86_400;

#[derive(Debug, Clone, PartialEq)]
pub struct Person {
    pub login: String,
    pub name: String,
    pub commits: u64,
}

#[derive(Default)]
pub struct State {
    people: Vec<Person>,
    asking: bool,
    failed: bool,
}

/// What was found: the list there is, and whether asking for it failed.
#[derive(Debug, Clone)]
pub struct Found {
    people: Vec<Person>,
    failed: bool,
}

/// Letters, digits and hyphens only: safe to put into an address.
fn login(text: &str) -> Option<&str> {
    let fits = !text.is_empty()
        && text.len() <= NAME
        && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    fits.then_some(text)
}

/// One entry, from GitHub or from the kept file; nothing in it is trusted.
fn person(entry: &Json) -> Option<Person> {
    if entry["type"].as_str() == Some("Bot") {
        return None;
    }
    let login = login(entry["login"].as_str()?)?.to_owned();
    let name: String = entry["name"]
        .as_str()
        .unwrap_or_default()
        .chars()
        .filter(|c| {
            // Neither controls nor the marks that turn text around.
            !c.is_control() && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take(NAME)
        .collect();
    let commits = entry["contributions"].as_u64()?;
    Some(Person {
        name: if name.trim().is_empty() {
            login.clone()
        } else {
            name
        },
        login,
        commits,
    })
}

/// GitHub's answer. `None` when it is too long or not a list.
fn parse(body: &[u8]) -> Option<Vec<Person>> {
    if body.len() > ANSWER {
        return None;
    }
    let list: Vec<Json> = serde_json::from_slice(body).ok()?;
    Some(list.iter().filter_map(person).take(PEOPLE).collect())
}

/// One request with `curl`, cut at a size.
fn ask() -> Option<Vec<Person>> {
    // A server on this computer stands in for GitHub in tests.
    let stand_in = std::env::var("NEXUS_CONTRIBUTORS_URL")
        .ok()
        .filter(|u| u.starts_with("http://127.0.0.1:"));
    let (url, proto) = match &stand_in {
        Some(u) => (u.as_str(), "=http"),
        None => (LIST, "=https"),
    };
    let mut child = Command::new("curl")
        .args(["-q", "--silent", "--fail", "--proto", proto])
        .args(["--max-time", "10", "--max-filesize", "262144"])
        .args(["--user-agent", "NexusOS", url])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .ok()?;
    let mut body = Vec::new();
    if let Some(out) = child.stdout.take()
        && out.take(ANSWER as u64 + 1).read_to_end(&mut body).is_err()
    {
        body.clear();
    }
    if body.len() > ANSWER {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    }
    if !child.wait().is_ok_and(|s| s.success()) {
        return None;
    }
    parse(&body)
}

/// The kept list and when it was got.
fn kept(path: &Path) -> Option<(u64, Vec<Person>)> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > ANSWER as u64 {
        return None;
    }
    let file: Json = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    let people = file["people"].as_array()?;
    let people: Vec<Person> = people.iter().filter_map(person).take(PEOPLE).collect();
    Some((file["at"].as_u64()?, people))
}

fn keep(path: &Path, now: u64, people: &[Person]) {
    let people: Vec<Json> = people
        .iter()
        .map(|p| json!({"login": p.login, "name": p.name, "contributions": p.commits}))
        .collect();
    let file = json!({"at": now, "people": people}).to_string();
    // Without it the list is only asked for again.
    let _ = path.parent().map(std::fs::create_dir_all);
    let _ = std::fs::write(path, file);
}

/// The kept list while it is less than a day old, else a new one.
fn load(path: Option<&Path>, now: u64, ask: impl FnOnce() -> Option<Vec<Person>>) -> Found {
    let old = path.and_then(kept);
    if let Some((at, people)) = &old
        && !people.is_empty()
        && now.checked_sub(*at).is_some_and(|age| age < DAY)
    {
        return Found {
            people: people.clone(),
            failed: false,
        };
    }
    match ask() {
        Some(people) => {
            if let Some(path) = path {
                keep(path, now, &people);
            }
            Found {
                people,
                failed: false,
            }
        }
        None => Found {
            people: old.map(|o| o.1).unwrap_or_default(),
            failed: true,
        },
    }
}

fn fetch(fx: &mut Fx) {
    fx.task(system::later(|| {
        let path = nexus_config::cache_dir().map(|d| d.join("contributors.json"));
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        Msg::Developer(load(path.as_deref(), now, ask))
    }));
}

pub fn enter(s: &mut Shared, fx: &mut Fx) {
    if !s.developer.asking {
        s.developer.asking = true;
        fetch(fx);
    }
}

pub fn found(s: &mut Shared, found: Found) {
    s.developer = State {
        people: found.people,
        failed: found.failed,
        asking: false,
    };
}

fn commits(n: u64) -> String {
    match n {
        1 => "1 commit".to_owned(),
        n => format!("{n} commits"),
    }
}

/// Also on the About page.
pub fn website() -> Row {
    Row::new(
        "website",
        "Website",
        Control::Open("nexusos.chandirasegaran.dpdns.org".to_owned()),
    )
}

pub fn groups(s: &Shared) -> Vec<Group> {
    let d = &s.developer;
    let top = vec![
        Row::button("developer-card", "Chandirasegaran", "GitHub")
            .help("Developer of NexusOS")
            .badge(Badge::Sign),
        Row::new(
            "source",
            "Source code",
            Control::Open("On GitHub".to_owned()),
        ),
        website(),
        Row::new(
            "page:about",
            "About this system",
            Control::Open(String::new()),
        ),
    ];
    let mut list = Vec::new();
    if d.failed {
        list.push(Row::button(
            "contributors-retry",
            "Could not load the list. Check the internet connection.",
            "Try again",
        ));
    }
    let letter = |name: &str| Badge::Letter(name.chars().next().unwrap_or('?'));
    for p in &d.people {
        list.push(
            Row::new(
                format!("person:{}", p.login),
                p.name.clone(),
                Control::Open(commits(p.commits)),
            )
            .badge(letter(&p.name)),
        );
    }
    if d.people.is_empty() {
        if d.asking {
            list.push(Row::info("contributors-wait", "Loading the list", ""));
        } else {
            list.push(
                Row::info("contributors-none", "Chandirasegaran", "Developer")
                    .badge(letter("Chandirasegaran")),
            );
        }
    }
    vec![group("", top), group("Contributors", list)]
}

/// Where a row leads. Built here from a checked login, never from an address
/// in the answer.
fn address(id: &str) -> Option<String> {
    match id {
        "developer-card" => Some(ME.to_owned()),
        "source" => Some(SOURCE.to_owned()),
        "website" => Some(WEBSITE.to_owned()),
        _ => Some(format!(
            "https://github.com/{}",
            login(id.strip_prefix("person:")?)?
        )),
    }
}

pub fn act(s: &mut Shared, id: &str, _value: Value, fx: &mut Fx) {
    if id == "contributors-retry" {
        s.developer.failed = false;
        return enter(s, fx);
    }
    let Some(url) = address(id) else {
        return;
    };
    if Command::new("xdg-open").arg(&url).spawn().is_err() {
        fx.say(format!("The address is {url}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_good_answer_without_its_bots_and_odd_logins() {
        let body = json!([
            {"login": "Chandirasegaran", "contributions": 373, "type": "User",
             "html_url": "https://evil.example/"},
            {"login": "dependabot", "contributions": 9, "type": "Bot"},
            {"login": "x[bot]", "contributions": 1},
            {"login": "../../etc", "contributions": 1},
            {"login": "a?b=c", "contributions": 1},
            {"login": "", "contributions": 1},
            {"login": "a".repeat(65), "contributions": 1},
            {"login": "no-count"},
            {"login": "ann", "name": format!("A\u{7}nn\n\u{202e}{}", "n".repeat(99)),
             "contributions": 1},
        ]);
        let got = parse(body.to_string().as_bytes()).unwrap();
        let logins: Vec<&str> = got.iter().map(|p| p.login.as_str()).collect();
        assert_eq!(logins, ["Chandirasegaran", "ann"]);
        assert_eq!(got[1].name.chars().count(), NAME);
        assert!(got[1].name.starts_with("Annn"));
        assert_eq!(
            address("person:ann").as_deref(),
            Some("https://github.com/ann")
        );
        assert_eq!(address("person:a/b"), None);
    }

    #[test]
    fn broken_huge_and_too_many() {
        assert_eq!(parse(b"{\"message\":\"rate limit\"}"), None);
        assert_eq!(parse(b"[{"), None);
        assert_eq!(parse(&vec![b' '; ANSWER + 1]), None);
        let many: Vec<Json> = (0..150)
            .map(|i| json!({"login": format!("p{i}"), "contributions": i}))
            .collect();
        let body = Json::from(many).to_string();
        assert_eq!(parse(body.as_bytes()).map(|l| l.len()), Some(PEOPLE));
    }

    #[test]
    fn kept_for_a_day_and_shown_when_asking_fails() {
        let dir = std::env::temp_dir().join(format!("nexus-people-{}", std::process::id()));
        let path = dir.join("contributors.json");
        let ann = Person {
            login: "ann".into(),
            name: "ann".into(),
            commits: 2,
        };
        let none = load(Some(&path), 100, || None);
        assert!(none.failed && none.people.is_empty());
        let first = load(Some(&path), 100, || Some(vec![ann.clone()]));
        assert_eq!(first.people, std::slice::from_ref(&ann));
        let same_day = load(Some(&path), 100 + DAY - 1, || panic!("asked again"));
        assert_eq!(same_day.people, std::slice::from_ref(&ann));
        let next_day = load(Some(&path), 100 + DAY, || None);
        assert!(next_day.failed);
        assert_eq!(next_day.people, [ann]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
