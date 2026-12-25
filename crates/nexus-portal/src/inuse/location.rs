//! Location through GeoClue. GeoClue asks an "agent" before a program gets the
//! position; we are that agent, so we learn who asks and can say no.

use super::{Action, Hub, Kind, Use, now};
use crate::{Answer, Question, asker, capture::Result};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, PoisonError},
};
use zbus::{
    blocking::{Connection, MessageIterator, fdo::DBusProxy},
    zvariant::OwnedValue,
};

const NAME: &str = "org.freedesktop.GeoClue2";
const MANAGER: &str = "/org/freedesktop/GeoClue2/Manager";
const AGENT: &str = "/org/freedesktop/GeoClue2/Agent";
/// The id GeoClue must list under `[agent] whitelist`.
const AGENT_ID: &str = "nexus-shell";

/// What the person answered before, by program.
type Answers = BTreeMap<String, bool>;

fn answers_file() -> Option<std::path::PathBuf> {
    Some(nexus_config::data_dir()?.join("location.json"))
}

fn answers() -> Answers {
    answers_file()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save(app_id: &str, allowed: bool) -> Result<()> {
    let file = answers_file().ok_or("no data folder")?;
    let mut all = answers();
    all.insert(app_id.to_owned(), allowed);
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    nexus_config::write_atomic(&file, &serde_json::to_vec(&all)?)?;
    Ok(())
}

pub fn refuse(app_id: &str) -> Result<()> {
    save(app_id, false)
}

/// Programs let in since the location was last unused.
type Allowed = Arc<Mutex<Vec<String>>>;

struct Agent {
    allowed: Allowed,
}

fn ask(app_id: &str) -> bool {
    let name = asker::named(0, app_id).name;
    let question = Question::Permission {
        name: name.clone(),
        title: "Use your location?".into(),
        subtitle: format!("{name} asks where this computer is."),
        body: "You can change this later.".into(),
        grant: "Allow".into(),
        deny: "Don't allow".into(),
    };
    let Ok(json) = serde_json::to_string(&question) else {
        return false;
    };
    let Ok(here) = std::env::current_exe() else {
        return false;
    };
    let yes = std::process::Command::new(here.with_file_name("nexus-portal-chooser"))
        .arg(json)
        .output()
        .ok()
        .and_then(|o| {
            let line = String::from_utf8(o.stdout).ok()?;
            serde_json::from_str::<Answer>(line.trim()).ok()
        })
        == Some(Answer::Yes);
    let _ = save(app_id, yes);
    yes
}

#[zbus::interface(name = "org.freedesktop.GeoClue2.Agent")]
impl Agent {
    async fn authorize_app(&self, desktop_id: String, accuracy: u32) -> (bool, u32) {
        let id = desktop_id.clone();
        let yes = blocking::unblock(move || match answers().get(&id) {
            Some(&yes) => yes,
            None => ask(&id),
        })
        .await;
        if yes {
            let mut allowed = self.allowed.lock().unwrap_or_else(PoisonError::into_inner);
            if !allowed.contains(&desktop_id) {
                allowed.push(desktop_id);
            }
        }
        (yes, if yes { accuracy } else { 0 })
    }

    #[zbus(property)]
    fn max_accuracy_level(&self) -> u32 {
        // Exact.
        8
    }
}

fn in_use(conn: &Connection) -> bool {
    conn.call_method(
        Some(NAME),
        MANAGER,
        Some("org.freedesktop.DBus.Properties"),
        "Get",
        &("org.freedesktop.GeoClue2.Manager", "InUse"),
    )
    .ok()
    .and_then(|r| r.body().deserialize::<OwnedValue>().ok())
    .and_then(|v| bool::try_from(v).ok())
    .unwrap_or(false)
}

fn publish(hub: &Hub, allowed: &Allowed, using: bool) {
    let mut allowed = allowed.lock().unwrap_or_else(PoisonError::into_inner);
    let uses = if using {
        let mut names: Vec<String> = allowed.clone();
        if names.is_empty() {
            // Let in by GeoClue's own settings, without asking us.
            names.push(String::new());
        }
        names
            .into_iter()
            .map(|id| {
                let asker = asker::named(0, &id);
                Use {
                    kind: Kind::Location,
                    key: format!("location-{id}"),
                    name: asker.name,
                    pid: 0,
                    since: now(),
                    target: String::new(),
                    muted: false,
                    actions: if id.is_empty() {
                        Vec::new()
                    } else {
                        vec![Action::Refuse { app_id: id.clone() }]
                    },
                    app_id: id,
                }
            })
            .collect()
    } else {
        allowed.clear();
        Vec::new()
    };
    drop(allowed);
    hub.set(Kind::Location, uses);
}

pub fn run(hub: Arc<Hub>) -> Result<()> {
    let allowed = Allowed::default();
    let conn = zbus::blocking::connection::Builder::system()?
        .serve_at(
            AGENT,
            Agent {
                allowed: allowed.clone(),
            },
        )?
        .build()?;
    let bus = DBusProxy::new(&conn)?;
    bus.add_match_rule(
        zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender("org.freedesktop.DBus")?
            .member("NameOwnerChanged")?
            .arg(0, NAME)?
            .build(),
    )?;
    bus.add_match_rule(
        zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .path(MANAGER)?
            .member("PropertiesChanged")?
            .build(),
    )?;
    let messages = MessageIterator::from(&conn);
    let register = || {
        let _ = conn.call_method(
            Some(NAME),
            MANAGER,
            Some("org.freedesktop.GeoClue2.Manager"),
            "AddAgent",
            &AGENT_ID,
        );
    };
    if bus.name_has_owner(NAME.try_into()?)? {
        register();
        publish(&hub, &allowed, in_use(&conn));
    }
    for message in messages {
        let message = message?;
        match message.header().member().map(|m| m.as_str()) {
            Some("NameOwnerChanged") => {
                let (_, _, new): (String, String, String) = message.body().deserialize()?;
                if new.is_empty() {
                    publish(&hub, &allowed, false);
                } else {
                    register();
                    publish(&hub, &allowed, in_use(&conn));
                }
            }
            Some("PropertiesChanged") => publish(&hub, &allowed, in_use(&conn)),
            _ => {}
        }
    }
    Ok(())
}
