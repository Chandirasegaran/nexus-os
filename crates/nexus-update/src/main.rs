//! `nexus-update`. `notify`: run by a timer in the session; looks for updates,
//! says what is due and waits for the buttons while a notice is up, so that
//! they work with Settings closed. `apply [--restart|--shutdown]`: what "Update
//! and restart" in the power menu starts. It runs as the person; everything
//! that changes the system goes through `nexus-appd` and its password window.
#![forbid(unsafe_code)]

use async_io::{Timer, block_on};
use futures_lite::{FutureExt as _, StreamExt as _};
use nexus_appd::{
    restore,
    service::client,
    update::{
        self, check, choices, newer,
        notice::{self, Facts, Kind, Said},
        offer, tonight,
    },
    work::Job,
};
use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    process::ExitCode,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use zbus::{Connection, Proxy, zvariant::Value};

const APP: &str = "NexusOS Update";
/// The next look while a notice stays up.
const AGAIN: Duration = Duration::from_secs(4 * 3600);
/// How often to see whether what holds a notice back has ended.
const HELD: Duration = Duration::from_secs(60);
/// The first look at the network waits for the computer to settle.
const SETTLE: f64 = 300.0;

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn said_file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/state")))?;
    Some(base.join("nexus/update-said.json"))
}

fn load_said() -> Said {
    said_file()
        .and_then(|p| fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save_said(said: &Said) {
    let Some(path) = said_file() else { return };
    let saved = path
        .parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| nexus_appd::write_atomic(&path, &serde_json::to_vec(said)?));
    if let Err(e) = saved {
        eprintln!("nexus-update: {e}");
    }
}

fn text(path: &str) -> String {
    fs::read_to_string(path)
        .unwrap_or_default()
        .trim()
        .to_owned()
}

/// Do not disturb, a full-screen program or a shared screen.
async fn held(session: &Connection) -> bool {
    let clock = chrono::Local::now();
    let minutes = chrono::Timelike::hour(&clock) * 60 + chrono::Timelike::minute(&clock);
    if nexus_config::load().settings.quiet_at(minutes) {
        return true;
    }
    let full = nexus_ipc::Client::connect()
        .and_then(|mut c| c.request(&nexus_ipc::Request::Windows))
        .is_ok_and(|reply| {
            matches!(reply, nexus_ipc::Reply::Windows { windows }
                if windows.iter().any(|w| w.focused && w.state == "fullscreen"))
        });
    if full {
        return true;
    }
    // Asked only of a portal that runs: asking another would start it.
    let portal = "org.freedesktop.impl.portal.desktop.nexus";
    let Ok(bus) = zbus::fdo::DBusProxy::new(session).await else {
        return false;
    };
    let Ok(name) = zbus::names::BusName::try_from(portal) else {
        return false;
    };
    if !bus.name_has_owner(name).await.unwrap_or(false) {
        return false;
    }
    let shares = session
        .call_method(
            Some(portal),
            "/org/nexusos/Portal",
            Some("org.nexusos.Portal"),
            "List",
            &(),
        )
        .await
        .ok()
        .and_then(|m| m.body().deserialize::<String>().ok());
    shares.is_some_and(|s| s.trim() != "[]" && !s.trim().is_empty())
}

struct Words {
    summary: String,
    body: String,
    actions: Vec<&'static str>,
    urgent: bool,
}

fn words(kind: &Kind) -> Words {
    match kind {
        Kind::Version { version, security } => {
            let top = update::news::offered()
                .into_iter()
                .find(|r| r.version == *version)
                .map(|r| r.top)
                .unwrap_or_default();
            let mark = if *security { "Security: " } else { "" };
            Words {
                summary: format!("{mark}NexusOS {version} is ready"),
                body: top,
                actions: vec![
                    "now", "Update now", "tonight", "Tonight", "news", "What's new",
                ],
                urgent: *security,
            }
        }
        Kind::Fixes(count) => Words {
            summary: if *count == 1 {
                "Security: 1 fix is waiting".into()
            } else {
                format!("Security: {count} fixes are waiting")
            },
            body: "From Debian. Updating installs everything that waits.".into(),
            actions: vec!["now", "Update now", "tonight", "Tonight"],
            urgent: true,
        },
        Kind::Restart => Words {
            summary: "Restart to finish".into(),
            body: "Updates are installed. They are used after a restart.".into(),
            actions: vec!["restart", "Restart now", "later", "Later"],
            urgent: false,
        },
        Kind::Installed(version) => Words {
            summary: format!("NexusOS {version} is installed"),
            body: "See what's new.".into(),
            actions: vec!["news", "See what's new"],
            urgent: false,
        },
        Kind::Failed(why) => Words {
            summary: "An update did not install".into(),
            body: why.clone(),
            actions: vec!["open", "Open Update"],
            urgent: false,
        },
    }
}

async fn server(session: &Connection) -> zbus::Result<Proxy<'static>> {
    Proxy::new(
        session,
        "org.freedesktop.Notifications",
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
    )
    .await
}

async fn send(proxy: &Proxy<'_>, replaces: u32, w: &Words) -> zbus::Result<u32> {
    let mut hints: HashMap<&str, Value> = HashMap::new();
    hints.insert("urgency", Value::U8(if w.urgent { 2 } else { 1 }));
    hints.insert("desktop-entry", Value::from("org.nexusos.Settings"));
    let mut actions = vec!["default", "Open"];
    actions.extend(&w.actions);
    proxy
        .call(
            "Notify",
            &(
                APP,
                replaces,
                "system-software-update",
                w.summary.as_str(),
                w.body.as_str(),
                actions,
                hints,
                -1i32,
            ),
        )
        .await
}

fn open_settings(row: &str) {
    let mut args = vec!["--page", "update"];
    if !row.is_empty() {
        args.extend(["--row", row]);
    }
    match std::process::Command::new("nexus-settings").args(args).spawn() {
        // Waited for, so that no dead process is left behind.
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
        }
        Err(e) => eprintln!("nexus-update: nexus-settings: {e}"),
    }
}

async fn logind(method: &str) -> Result<(), String> {
    let system = Connection::system().await.map_err(|e| e.to_string())?;
    system
        .call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            Some("org.freedesktop.login1.Manager"),
            method,
            // Ask for a password if somebody else is signed in.
            &(true,),
        )
        .await
        .map(drop)
        .map_err(|e| e.to_string())
}

/// Install what is offered, saying how it goes.
async fn install(session: &Connection) -> Result<(), String> {
    let proxy = server(session).await.map_err(|e| e.to_string())?;
    let mut note = Words {
        summary: "Installing updates".into(),
        body: "Keep the computer on.".into(),
        actions: Vec::new(),
        urgent: false,
    };
    let id = send(&proxy, 0, &note).await.unwrap_or(0);
    let done = client::run(Job::Update(Vec::new()), false, |_, _| {}).await;
    match &done {
        Ok(()) => {
            // Best-effort: the progress notice goes.
            let _: Result<(), _> = proxy.call("CloseNotification", &(id,)).await;
            update::say_waiting(false);
        }
        Err(e) => {
            note = words(&Kind::Failed(e.clone()));
            let _ = send(&proxy, id, &note).await;
        }
    }
    done
}

/// What the buttons of a notice do. `true`: look again.
async fn act(session: &Connection, key: &str) -> bool {
    match key {
        "now" => {
            let _ = install(session).await;
            return true;
        }
        "tonight" => {
            if let Err(e) = client::tonight(true).await {
                eprintln!("nexus-update: {e}");
            }
        }
        "news" => open_settings("news"),
        "open" | "default" => open_settings(""),
        "restart" => {
            if let Err(e) = logind("Reboot").await {
                eprintln!("nexus-update: {e}");
            }
        }
        _ => {}
    }
    false
}

/// The look itself: ask our source, and fetch a new version ahead of time.
async fn look() -> (Option<offer::Offer>, bool) {
    let choices = choices::load();
    let metered = tonight::metered() && choices.avoid_metered;
    // A few hundred bytes while nothing has changed, so also on metered ones.
    if let Err(e) = client::check(true).await {
        eprintln!("nexus-update: {e}");
    }
    let offered = offer::offer()
        .inspect_err(|e| eprintln!("nexus-update: {e}"))
        .ok();
    if offered.as_ref().is_some_and(|o| o.system.is_some())
        && !metered
        && !tonight::low_battery()
        && let Err(e) = client::download(|_, _| {}).await
    {
        eprintln!("nexus-update: {e}");
    }
    (offered, metered)
}

async fn facts_then_notice(
    offered: Option<&offer::Offer>,
    said: &Said,
) -> (Option<Kind>, u64, String, String, bool) {
    let status = client::status().await.unwrap_or_default();
    let boot = text("/proc/sys/kernel/random/boot_id");
    let failed = text(&format!("{}/{}", update::state_dir().display(), tonight::FAILED));
    let installed = offered.map(|o| o.current.clone()).unwrap_or_default();
    let was_updated = std::path::Path::new("/var/lib/nexusos/updated-from").exists();
    let settings = nexus_config::load().settings;
    let at = now();
    let choices = choices::load();
    let waiting = offered.is_some_and(|o| !o.is_empty()) || status.restart_needed;
    update::say_waiting(waiting);
    let facts = Facts {
        now: at,
        offer: offered,
        restart_needed: status.restart_needed,
        boot: &boot,
        failed: &failed,
        installed: &installed,
        was_updated,
        off: !settings.notifications.update_notices,
        paused: at < choices.paused_until,
        by_itself: choices.auto_fixes && at >= choices.paused_until,
    };
    (
        notice::due(&facts, said),
        at,
        boot,
        failed,
        status.restart_needed,
    )
}

/// "You are back on NexusOS 0.1.2", once, after going back or forward.
async fn say_gone_back(session: &Connection, proxy: &Proxy<'_>) -> Result<(), String> {
    let went: restore::Went =
        match fs::read(update::state_dir().join(restore::WENT)).map(|b| serde_json::from_slice(&b)) {
            Ok(Ok(went)) => went,
            _ => return Ok(()),
        };
    let Some(said) = said_file().map(|p| p.with_file_name("restore-said")) else {
        return Ok(());
    };
    if text(&said.to_string_lossy()) == went.when.to_string() {
        return Ok(());
    }
    while held(session).await {
        Timer::after(HELD).await;
    }
    send(proxy, 0, &gone_back(&went)).await.map_err(|e| e.to_string())?;
    let kept = said
        .parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| nexus_appd::write_atomic(&said, went.when.to_string().as_bytes()));
    if let Err(e) = kept {
        eprintln!("nexus-update: {e}");
    }
    Ok(())
}

fn gone_back(went: &restore::Went) -> Words {
    let summary = if went.back {
        format!("You are back on NexusOS {}", went.version)
    } else {
        format!("You are on NexusOS {} again", went.version)
    };
    Words {
        summary,
        body: "Your files were not changed.".into(),
        // "Go forward" is there, and asks first.
        actions: vec!["open", "Open Update"],
        urgent: false,
    }
}

async fn notify() -> Result<(), String> {
    let session = Connection::session().await.map_err(|e| e.to_string())?;
    let proxy = server(&session).await.map_err(|e| e.to_string())?;
    let mut signals = proxy.receive_all_signals().await.map_err(|e| e.to_string())?;

    say_gone_back(&session, &proxy).await?;
    // Said before the network is touched: it needs nothing from it.
    let installed = installed_version();
    let mut said = load_said();
    let mut id = 0;
    if std::path::Path::new("/var/lib/nexusos/updated-from").exists()
        && !installed.is_empty()
        && newer(&installed, &said.running)
        && nexus_config::load().settings.notifications.update_notices
    {
        while held(&session).await {
            Timer::after(HELD).await;
        }
        id = send(&proxy, 0, &words(&Kind::Installed(installed.clone())))
            .await
            .map_err(|e| e.to_string())?;
        said.running = installed;
        save_said(&said);
    }
    let up: f64 = text("/proc/uptime")
        .split_whitespace()
        .next()
        .and_then(|v| v.parse().ok())
        .unwrap_or(SETTLE);
    let settle = std::env::var("NEXUS_UPDATE_SETTLE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(SETTLE);
    let mut wait_until = Instant::now() + Duration::from_secs_f64((settle - up).max(0.0));
    loop {
        // Buttons of the notice that is up, until the next look is due.
        let pressed = async {
            while let Some(m) = signals.next().await {
                let header = m.header();
                match header.member().map(|m| m.as_str()) {
                    Some("ActionInvoked") => {
                        if let Ok((n, key)) = m.body().deserialize::<(u32, String)>()
                            && n == id
                        {
                            return Some(key);
                        }
                    }
                    Some("NotificationClosed") => {
                        // 1: its time ran out; it stays in the list with its buttons.
                        if let Ok((n, why)) = m.body().deserialize::<(u32, u32)>()
                            && n == id
                            && why != 1
                        {
                            return Some(String::new());
                        }
                    }
                    _ => {}
                }
            }
            Some(String::new())
        };
        let timer = async {
            Timer::at(wait_until).await;
            None
        };
        if let Some(key) = pressed.or(timer).await {
            let again = act(&session, &key).await;
            id = 0;
            if !again {
                return Ok(());
            }
        }
        let (offered, _) = look().await;
        let mut said = load_said();
        let since = said.fixes_since;
        notice::seen(
            &mut said,
            &Facts {
                now: now(),
                offer: offered.as_ref(),
                ..Facts::default()
            },
        );
        if said.fixes_since != since {
            save_said(&said);
        }
        let (mut kind, ..) = facts_then_notice(offered.as_ref(), &said).await;
        while kind.is_some() && held(&session).await {
            Timer::after(HELD).await;
            kind = facts_then_notice(offered.as_ref(), &said).await.0;
        }
        let (kind, at, boot, failed, restart) = {
            let (_, at, boot, failed, restart) =
                facts_then_notice(offered.as_ref(), &said).await;
            (kind, at, boot, failed, restart)
        };
        match kind {
            Some(kind) => {
                let facts = Facts {
                    now: at,
                    boot: &boot,
                    failed: &failed,
                    restart_needed: restart,
                    ..Facts::default()
                };
                id = send(&proxy, id, &words(&kind))
                    .await
                    .map_err(|e| e.to_string())?;
                notice::record(&mut said, &kind, &facts);
                save_said(&said);
            }
            None if id == 0 => return Ok(()),
            None => {}
        }
        wait_until = Instant::now() + AGAIN;
    }
}

fn installed_version() -> String {
    nexus_appd::apt::installed()
        .ok()
        .and_then(|h| h.get(update::PACKAGE).map(|p| p.version.clone()))
        .unwrap_or_default()
}

async fn apply(then: Option<&str>) -> Result<(), String> {
    let session = Connection::session().await.map_err(|e| e.to_string())?;
    let offered = offer::offer()?;
    if !offered.is_empty() {
        install(&session).await?;
    }
    match then {
        Some("--restart") => logind("Reboot").await,
        Some("--shutdown") => logind("PowerOff").await,
        _ => Ok(()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = block_on(async {
        match args.as_slice() {
            ["notify"] => notify().await,
            ["apply"] => apply(None).await,
            ["apply", then @ ("--restart" | "--shutdown")] => apply(Some(then)).await,
            ["last-check"] => {
                println!("{:?}", check::last());
                Ok(())
            }
            _ => Err("usage: nexus-update notify | apply [--restart|--shutdown]".into()),
        }
    });
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("nexus-update: {e}");
            ExitCode::FAILURE
        }
    }
}
