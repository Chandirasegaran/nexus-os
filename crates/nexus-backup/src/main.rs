//! `nexus-backup`: one command and it leaves. `run --timer` is what the user
//! timer starts, and also when a disk appears; it does nothing when nothing is
//! due. Everything runs as the person.
#![forbid(unsafe_code)]

use nexus_backup::{
    Backup, Ran, Snapshot, Why, config,
    config::{Env, Kind, Problem},
    keyring::Desktop,
    rules,
};
use std::{collections::HashMap, path::PathBuf, process::ExitCode};
use zbus::{blocking::Connection, zvariant::Value};

const USAGE: &str = "usage: nexus-backup run [--timer] | list | browse VERSION [FOLDER] | \
                     restore VERSION [--to FOLDER] PATH... | check | stop";

fn notify(title: &str, body: &str) -> zbus::Result<()> {
    let hints: HashMap<&str, Value> = HashMap::from([
        ("urgency", Value::U8(1)),
        ("desktop-entry", Value::from("org.nexusos.Settings")),
    ]);
    Connection::session()?.call_method(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        Some("org.freedesktop.Notifications"),
        "Notify",
        &(
            "NexusOS Backup",
            0u32,
            "drive-harddisk",
            title,
            body,
            Vec::<&str>::new(),
            hints,
            -1i32,
        ),
    )?;
    Ok(())
}

/// Say what needs saying, once a week at most.
fn notices(env: &Env) {
    let Some(set) = config::load(env) else { return };
    let mut state = config::state(env);
    let now = nexus_backup::now();
    if let Some((key, title, body)) = rules::notice(&state, set.plan, set.since, now) {
        match notify(&title, &body) {
            Ok(()) => {
                state.noticed = key;
                state.noticed_at = now;
                config::save_state(env, &state);
            }
            Err(e) => eprintln!("nexus-backup: {e}"),
        }
    }
}

fn run(env: &Env, why: Why) -> Result<(), Problem> {
    // Out of the way of what the person is doing.
    let _ = rustix::process::nice(10);
    let secrets = Desktop {
        ask: why == Why::Asked,
    };
    let done = nexus_backup::run(env, &secrets, why, &mut |_| {});
    if why == Why::Timer {
        notices(env);
    }
    match done {
        Ok(Ran::NotSetUp) if why == Why::Asked => {
            Err(Problem::with(Kind::Gone, "No backup is set up."))
        }
        Ok(_) => Ok(()),
        // Recorded and said by a notice; the unit did its work.
        Err(e) if why == Why::Timer => {
            eprintln!("nexus-backup: {e}");
            Ok(())
        }
        Err(e) => Err(e),
    }
}

fn when(time: u64) -> String {
    chrono::TimeZone::timestamp_opt(&chrono::Local, time as i64, 0)
        .single()
        .map(|t| t.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}

fn pick(backup: &Backup<'_>, id: &str) -> Result<Snapshot, Problem> {
    let all = backup.snapshots()?;
    let found = if id == "latest" {
        all.into_iter().next()
    } else {
        all.into_iter()
            .find(|s| id.len() >= 6 && s.id.starts_with(id))
    };
    found.ok_or_else(|| Problem::with(Kind::Other, "There is no such version."))
}

fn command(env: &Env, args: &[std::ffi::OsString]) -> Result<(), Problem> {
    let word = |i: usize| args.get(i).and_then(|a| a.to_str());
    let secrets = Desktop { ask: true };
    match (word(0), args.len()) {
        (Some("run"), 1) => run(env, Why::Asked),
        (Some("run"), 2) if word(1) == Some("--timer") => run(env, Why::Timer),
        (Some("stop"), 1) => {
            nexus_backup::stop(env);
            Ok(())
        }
        (Some("check"), 1) => {
            nexus_backup::check(env, &secrets)?;
            println!("The backup is whole.");
            Ok(())
        }
        (Some("list"), 1) => {
            for s in Backup::open(env, &secrets)?.snapshots()? {
                println!(
                    "{}  {}  {}",
                    &s.id[..8.min(s.id.len())],
                    when(s.time),
                    s.host
                );
            }
            Ok(())
        }
        (Some("browse"), 2 | 3) => {
            let backup = Backup::open(env, &secrets)?;
            let version = pick(&backup, word(1).unwrap_or_default())?;
            let dir = args.get(2).map(PathBuf::from);
            for e in backup.browse(&version, dir.as_deref())? {
                let mark = if e.dir { "/" } else { "" };
                println!("{}{mark}", nexus_backup::clean(&e.path.to_string_lossy()));
            }
            Ok(())
        }
        (Some("restore"), 3..) => {
            let backup = Backup::open(env, &secrets)?;
            let version = pick(&backup, word(1).unwrap_or_default())?;
            let (to, rest) = match word(2) {
                Some("--to") => (args.get(3).map(PathBuf::from), args.get(4..)),
                _ => (None, args.get(2..)),
            };
            let items: Vec<PathBuf> = rest.unwrap_or_default().iter().map(PathBuf::from).collect();
            if items.is_empty() {
                return Err(Problem::with(Kind::Other, USAGE));
            }
            let r = backup.restore(&version, &items, to.as_deref(), &mut |_| {})?;
            println!(
                "{} brought back, {} already there, {} beside a different file, {} failed",
                r.restored, r.same, r.renamed, r.failed
            );
            if r.failed == 0 {
                Ok(())
            } else {
                Err(Problem::with(Kind::Other, r.why))
            }
        }
        _ => Err(Problem::with(Kind::Other, USAGE)),
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match command(&Env::from_process(), &args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("nexus-backup: {e}");
            ExitCode::FAILURE
        }
    }
}
