//! Lock, sign out, sleep, restart and shut down, through logind.
//!
//! `NEXUS_SESSION_DRYRUN=1` says what would be done instead, for the tests.

use crate::ext::{self, Ext};
use nexus_system::sounds;
use zbus::{blocking::Connection, blocking::Proxy, zvariant::OwnedObjectPath};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verb {
    Lock,
    SignOut,
    Sleep,
    Restart,
    ShutDown,
}

impl Verb {
    pub fn label(self) -> &'static str {
        match self {
            Self::Lock => "Lock",
            Self::SignOut => "Sign out",
            Self::Sleep => "Sleep",
            Self::Restart => "Restart",
            Self::ShutDown => "Shut down",
        }
    }

    /// The inhibitor kind that guards it.
    fn what(self) -> &'static str {
        match self {
            Self::Sleep => "sleep",
            _ => "shutdown",
        }
    }

    /// Whether work can be lost, so that open apps are worth asking about.
    pub fn ends_apps(self) -> bool {
        matches!(self, Self::SignOut | Self::Restart | Self::ShutDown)
    }
}

/// The screen lockers we know; Lock is offered only when there is one.
pub const LOCKERS: [&str; 1] = ["nexus-lock"];

pub fn can_lock() -> bool {
    LOCKERS.iter().any(|l| crate::apps::in_path(l))
}

fn dry_run() -> bool {
    std::env::var_os("NEXUS_SESSION_DRYRUN").is_some()
}

fn manager(bus: &Connection) -> zbus::Result<Proxy<'_>> {
    Proxy::new(
        bus,
        "org.freedesktop.login1",
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )
}

fn inhibitors(verb: Verb) -> zbus::Result<Vec<String>> {
    type Row = (String, String, String, String, u32, u32);
    let bus = Connection::system()?;
    let rows: Vec<Row> = manager(&bus)?.call("ListInhibitors", &())?;
    Ok(rows
        .into_iter()
        .filter(|(what, _, _, mode, _, _)| {
            mode == "block" && what.split(':').any(|w| w == verb.what())
        })
        .map(|(_, who, why, ..)| format!("{who}: {why}"))
        .collect())
}

/// Look for programs that block `verb`, then report with `Ext::Blockers`.
pub fn ask(verb: Verb) {
    std::thread::spawn(move || {
        let blockers = if dry_run() {
            Vec::new()
        } else {
            inhibitors(verb).unwrap_or_default()
        };
        ext::send(Ext::Blockers(verb, blockers));
    });
}

fn call(verb: Verb) -> zbus::Result<()> {
    let bus = Connection::system()?;
    let logind = manager(&bus)?;
    // `false`: never ask for a password; refuse instead.
    match verb {
        Verb::Restart => logind.call("Reboot", &(true,)),
        Verb::ShutDown => logind.call("PowerOff", &(true,)),
        Verb::Sleep => logind.call("Suspend", &(true,)),
        Verb::SignOut | Verb::Lock => {
            let session: OwnedObjectPath = match std::env::var("XDG_SESSION_ID") {
                Ok(id) => logind.call("GetSession", &(id,))?,
                Err(_) => logind.call("GetSessionByPID", &(std::process::id(),))?,
            };
            let proxy = Proxy::new(
                &bus,
                "org.freedesktop.login1",
                session,
                "org.freedesktop.login1.Session",
            )?;
            let method = if verb == Verb::Lock {
                "Lock"
            } else {
                "Terminate"
            };
            proxy.call(method, &())
        }
    }
}

/// Do it.
pub fn run(verb: Verb) {
    if dry_run() {
        eprintln!("nexus-shell: would {}", verb.label().to_lowercase());
        return;
    }
    std::thread::spawn(move || {
        if verb == Verb::Lock {
            // The locker draws; logind is told so others know.
            if let Some(locker) = LOCKERS.iter().find(|l| crate::apps::in_path(l)) {
                let _ = crate::apps::spawn(&[(*locker).to_owned()]);
            }
        }
        // The goodbye has to be heard before the session ends.
        if verb == Verb::SignOut
            && matches!(
                crate::sys::effects().play(sounds::Event::SignOut),
                sounds::Outcome::Playing(..)
            )
        {
            std::thread::sleep(std::time::Duration::from_millis(1200));
        }
        if let Err(err) = call(verb) {
            ext::send(Ext::Say {
                title: format!("Cannot {}", verb.label().to_lowercase()),
                body: err.to_string(),
            });
        }
    });
}
