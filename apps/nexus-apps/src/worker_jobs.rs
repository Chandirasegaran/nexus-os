//! Does the queued jobs, one at a time, through `nexus-appd`.

use crate::{
    jobs::{self, Item, State, Step, What},
    user::Home,
};
use nexus_appd::{
    STOPPED,
    service::client,
    work::{Job, NO_ROOM},
};
use std::{collections::HashMap, sync::Once, time::Duration};
use zbus::{block_on, blocking::Connection, zvariant::Value};

/// What the service says while somebody else has it.
const TAKEN: &str = "Another install is running.";

/// Start the worker, once. `idle` is called when the last job is done and no
/// window is left to show it.
pub fn start(idle: fn()) {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        std::thread::spawn(move || {
            loop {
                run(jobs::next_job());
                if !jobs::busy() && jobs::windows() == 0 {
                    idle();
                }
            }
        });
    });
}

fn set(id: u64, state: State) {
    jobs::change(|q| q.set(id, state));
}

/// Whether it is still wanted.
fn there(id: u64) -> bool {
    jobs::read(|q| q.get(id).is_some())
}

/// The package file is read again: the copy the sheet showed may be gone by
/// now, and it must still be what was said.
fn fresh_token(what: &What) -> Result<Job, String> {
    let What::Deb {
        path,
        package,
        version,
        removes,
    } = what
    else {
        return Err("not a package file".into());
    };
    let file = std::fs::File::open(path).map_err(|e| format!("Open the file again. ({e})"))?;
    let info = block_on(client::inspect(file))?;
    if info.package != *package || info.version != *version {
        return Err("The file has changed. Open it again.".into());
    }
    if let Some(why) = info.plan.refused {
        return Err(why);
    }
    if let Some(more) = info.plan.remove.iter().find(|c| !removes.contains(&c.name)) {
        return Err(format!(
            "It would now also remove {}. Open the file again.",
            more.name
        ));
    }
    Ok(Job::InstallDeb(info.token))
}

fn once(item: &Item) -> Result<(), String> {
    let job = match &item.what {
        What::Install(names) => Job::Install(names.clone()),
        What::Deb { .. } => fresh_token(&item.what)?,
        What::Remove { package, .. } => Job::Remove {
            names: vec![package.clone()],
            purge: false,
        },
        What::Update(names) => Job::Update(names.clone()),
        What::CleanUp => Job::CleanUp,
        What::Undo => return block_on(client::undo(teller(item.id))),
        What::Refresh => return block_on(client::refresh(teller(item.id))),
    };
    block_on(client::run(job, item.without_undo, teller(item.id)))
}

fn teller(id: u64) -> impl Fn(u32, String) {
    move |percent, stage| {
        let step = Step::read(&stage);
        // Where there is no number, the bar moves instead.
        let percent = match step {
            Step::Download(_) | Step::Install | Step::Remove => Some(percent.min(100)),
            Step::Other if percent > 0 => Some(percent.min(100)),
            _ => None,
        };
        let state = State::Working(step, percent);
        if jobs::read(|q| q.get(id).is_some_and(|i| i.state != state)) {
            set(id, state);
        }
    }
}

/// "Cancel": out of the line while it waits there, else the service is asked,
/// which agrees only while nothing has changed.
pub fn cancel(id: u64) {
    if jobs::change(|q| q.cancel(id)) {
        return;
    }
    if jobs::read(|q| q.get(id).is_some_and(Item::cancellable)) {
        std::thread::spawn(|| {
            if let Err(e) = block_on(client::cancel()) {
                eprintln!("nexus-apps: not cancelled: {e}");
            }
        });
    }
}

fn run(item: Item) {
    let id = item.id;
    let result = loop {
        // Settings, another user or the boot units may have the service: wait
        // without asking for a password that would only be refused.
        while block_on(client::status()).is_ok_and(|s| s.busy) {
            set(id, State::Waiting(None));
            std::thread::sleep(Duration::from_secs(1));
            if !there(id) {
                return;
            }
        }
        set(id, State::Starting);
        match once(&item) {
            Err(e) if e.contains(TAKEN) => {
                set(id, State::Waiting(None));
                std::thread::sleep(Duration::from_secs(2));
                if !there(id) {
                    return;
                }
            }
            result => break result,
        }
    };
    // Cancelled by the person: nothing to say.
    if result.as_ref().is_err_and(|e| e == STOPPED) {
        jobs::change(|q| q.items.retain(|i| i.id != id));
        return;
    }
    let state = match result {
        Ok(()) => {
            if let What::Remove { data, .. } = &item.what
                && !data.is_empty()
                && let Err(e) = Home::from_system().trash(data.clone())
            {
                eprintln!("nexus-apps: data not moved to the Trash: {e}");
            }
            State::Done
        }
        Err(e) if e.starts_with(NO_ROOM) && !item.without_undo => State::NoRoom,
        Err(e) => State::Failed(e),
    };
    let done = jobs::change(|q| {
        q.set(id, state);
        let done = q.get(id).cloned();
        // A failed look for updates stays for an open window to say.
        if done.as_ref().is_some_and(|i| {
            !i.shown
                && !(i.what == What::Refresh
                    && matches!(i.state, State::Failed(_))
                    && jobs::windows() > 0)
        }) {
            q.items.retain(|i| i.id != id);
        }
        done
    });
    if let Some(done) = done
        && !done.shown
        && !matches!(done.what, What::Refresh)
        && let Err(e) = notify(&done)
    {
        eprintln!("nexus-apps: no notification: {e}");
    }
}

fn notify(item: &Item) -> zbus::Result<()> {
    let body = match &item.state {
        State::Failed(e) => jobs::plainly(e),
        State::NoRoom => "Free some space, then try again in Apps.",
        _ => "",
    };
    let hints: HashMap<&str, Value<'_>> = [("desktop-entry", "org.nexusos.Apps".into())]
        .into_iter()
        .collect();
    Connection::session()?.call_method(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        Some("org.freedesktop.Notifications"),
        "Notify",
        &(
            "Apps",
            0u32,
            "org.nexusos.Apps",
            item.outcome(),
            body,
            Vec::<&str>::new(),
            hints,
            -1i32,
        ),
    )?;
    Ok(())
}
