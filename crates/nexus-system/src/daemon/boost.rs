//! Network boost as root: puts [`crate::boost::Plan`] into the kernel and
//! takes it out again. Commands are `ip` by full path with an empty
//! environment; every word in them is a number, an address or an interface
//! name that [`crate::boost::read`] has checked.

use std::{
    process::Command,
    time::{Duration, Instant},
};

use async_io::Timer;
use futures_lite::FutureExt;
use zbus::Connection;

use crate::{
    boost::{self, MARK, Plan, Reading},
    dbus,
    network::{NM, NM_PATH},
};

/// How often the connections are looked at while Boost has rules loaded.
pub const TICK: Duration = Duration::from_secs(3);
/// NetworkManager looks for the internet every five minutes by itself: too
/// slow for a line that new connections are sent to.
const CHECK: Duration = Duration::from_secs(15);
/// How long, after switching off, a download on the second line may go on.
const DRAIN: Duration = Duration::from_secs(600);

fn ip(args: &str) -> Result<String, String> {
    let out = Command::new("/usr/sbin/ip")
        .env_clear()
        .arg("-4")
        .args(args.split_whitespace())
        .output()
        .map_err(|e| format!("ip: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "ip {args}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn index_of(name: &str) -> Option<u32> {
    let c = std::ffi::CString::new(name).ok()?;
    // SAFETY: a valid C string.
    Some(unsafe { libc::if_nametoindex(c.as_ptr()) }).filter(|i| *i != 0)
}

/// Make the kernel's rules of ours exactly those of `plan`. Routes first, so
/// that no rule ever points at a table that is not ready.
pub fn apply(plan: &Plan) -> Result<(), String> {
    for route in &plan.routes {
        ip(&format!("route replace {route}"))?;
    }
    let listing = ip("rule show")?;
    let there: Vec<(u32, &str)> = boost::rules(&listing)
        .filter(|r| boost::ours(r.0))
        .collect();
    for (priority, rule) in &there {
        if !plan.rules.iter().any(|r| (r.0, r.1.as_str()) == (*priority, *rule)) {
            ip(&format!("rule del priority {priority} {rule}"))?;
        }
    }
    for (priority, rule) in &plan.rules {
        if !there.contains(&(*priority, rule.as_str())) {
            ip(&format!("rule add priority {priority} {rule}"))?;
        }
    }
    Ok(())
}

/// Take out everything of ours; safe to repeat, and run however the service
/// ends.
pub fn clean() -> Result<(), String> {
    let _ = std::fs::remove_file(MARK);
    let listing = match ip("rule show") {
        Ok(listing) => listing,
        // Without `ip` nothing of ours was ever added.
        Err(_) if !std::path::Path::new("/usr/sbin/ip").exists() => return Ok(()),
        Err(e) => return Err(e),
    };
    let mut tables = vec![boost::TABLE];
    let mut failed = Ok(());
    for (priority, rule) in boost::rules(&listing).filter(|r| boost::ours(r.0)) {
        if let Some((_, table)) = rule.rsplit_once("lookup ")
            && let Ok(table) = table.trim().parse()
        {
            tables.push(table);
        }
        // By priority alone: whatever it says, it goes.
        if let Err(e) = ip(&format!("rule del priority {priority}")) {
            failed = Err(e);
        }
    }
    for table in tables {
        // An empty table is an error to flush.
        let _ = ip(&format!("route flush table {table}"));
    }
    failed
}

pub async fn reading(conn: &Connection) -> Option<Reading> {
    let objects = dbus::managed_objects(conn, NM, "/org/freedesktop").await?;
    Some(boost::read(&objects))
}

fn steered(reading: &Reading) -> Result<bool, String> {
    Ok(boost::steered(
        &ip("rule show")?,
        &ip("route show table main default")?,
        &reading.hardware,
    ))
}

/// Boost while it has rules loaded.
#[derive(Debug)]
pub struct Active {
    plan: Plan,
    /// Set once switched off: the rest goes then.
    until: Option<Instant>,
    checked: Instant,
    pub next: Instant,
}

impl Active {
    fn wanted(reading: &Reading, spreading: bool) -> Plan {
        let links: Vec<(u32, &boost::Link)> = reading
            .links
            .iter()
            .filter_map(|l| Some((index_of(&l.name)?, l)))
            .collect();
        let spread = if spreading {
            reading.spread()
        } else {
            Vec::new()
        };
        boost::plan(&links, &spread)
    }

    /// Switch on. On any trouble nothing of ours is left behind.
    pub async fn start(conn: &Connection) -> Result<Self, String> {
        let reading = reading(conn).await.ok_or("NetworkManager does not answer")?;
        if reading.vpn || steered(&reading)? {
            return Err("Network boost stays off while a VPN is on".into());
        }
        if !reading.available() {
            return Err("Network boost needs two connections with internet".into());
        }
        let plan = Self::wanted(&reading, true);
        let done = apply(&plan)
            .and_then(|()| std::fs::write(MARK, "").map_err(|e| e.to_string()));
        if let Err(e) = done {
            let _ = clean();
            return Err(e);
        }
        Ok(Self {
            plan,
            until: None,
            checked: Instant::now(),
            next: Instant::now() + TICK,
        })
    }

    pub fn on(&self) -> bool {
        self.until.is_none()
    }

    /// Switched off: nothing new is shared from now on. Connections already on
    /// a line keep it for a while, so that they are not cut off.
    pub fn stop(&mut self) {
        let _ = std::fs::remove_file(MARK);
        if self.until.is_none() {
            self.until = Some(Instant::now() + DRAIN);
            self.next = Instant::now();
        }
    }

    /// Look again. `false` once nothing of ours is left and `self` can go.
    pub async fn tick(&mut self, conn: &Connection) -> bool {
        self.next = Instant::now() + TICK;
        if self.on() && self.checked.elapsed() >= CHECK {
            self.checked = Instant::now();
            // It answers when its checks are done; they go on without us.
            let ask = async {
                let _ = conn
                    .call_method(Some(NM), NM_PATH, Some(NM), "CheckConnectivity", &())
                    .await;
            };
            ask.or(async {
                Timer::after(Duration::from_secs(2)).await;
            })
            .await;
        }
        let reading = reading(conn).await;
        // A VPN or anything unknown: out at once, whatever is running.
        let reading = match reading {
            Some(r) if !r.vpn && matches!(steered(&r), Ok(false)) => r,
            _ => return self.gone(),
        };
        if self.on() && !reading.available() {
            self.stop();
        }
        if self.until.is_some_and(|t| Instant::now() >= t) {
            return self.gone();
        }
        let plan = Self::wanted(&reading, self.on());
        if plan.rules.is_empty() {
            return self.gone();
        }
        // Applied each time it differs; the kernel may also have dropped a
        // route with its interface, so a table found empty counts too.
        let lost = self.on() && ip(&format!("route show table {}", boost::TABLE)).is_ok_and(|t| t.trim().is_empty());
        if plan != self.plan || lost {
            if let Err(e) = apply(&plan) {
                eprintln!("nexus-system-helper: {e}");
                return self.gone();
            }
            self.plan = plan;
        }
        true
    }

    fn gone(&mut self) -> bool {
        match clean() {
            Ok(()) => false,
            // Tried again at the next tick.
            Err(e) => {
                eprintln!("nexus-system-helper: {e}");
                self.until = Some(Instant::now());
                true
            }
        }
    }
}
