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
    boost::{self, Choice, MARK, Plan, Reading},
    boost_speed::{self, Meter, Sample},
    dbus,
    network::{NM, NM_PATH},
};

/// Whether the kernel picks a line by addresses only (0, as it comes) or by
/// ports too (1), which spreads connections to one server.
const HASH: &str = "/proc/sys/net/ipv4/fib_multipath_hash_policy";
/// The value found before ours, so that it comes back also after a crash.
const FOUND: &str = "/run/nexus-system/hash-policy";

/// Ours while new connections are shared, otherwise what was found. Without
/// it Boost still shares, by server only, so a failure is told and no more.
fn hash_by_connection(wanted: bool) {
    let done = if wanted {
        std::fs::read_to_string(HASH).and_then(|found| {
            if found.trim() == "1" {
                return Ok(());
            }
            // The first value found stays the one to give back.
            if !std::path::Path::new(FOUND).exists() {
                std::fs::write(FOUND, found.trim())?;
            }
            std::fs::write(HASH, "1")
        })
    } else {
        match std::fs::read_to_string(FOUND) {
            // Changed by somebody else meanwhile: theirs stays.
            Ok(found) => std::fs::read_to_string(HASH)
                .and_then(|now| match (now.trim(), found.trim().parse::<u8>()) {
                    ("1", Ok(found)) => std::fs::write(HASH, found.to_string()),
                    _ => Ok(()),
                })
                .and_then(|()| std::fs::remove_file(FOUND)),
            Err(_) => Ok(()),
        }
    };
    if let Err(e) = done {
        eprintln!("nexus-system-helper: {HASH}: {e}");
    }
}

/// How often the connections are looked at while Boost has rules loaded.
pub const TICK: Duration = Duration::from_secs(3);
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
    hash_by_connection(plan.spreads());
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
    hash_by_connection(false);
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

/// The connections now; `None` with a VPN or anything unknown, where all of
/// ours goes at once, whatever is running.
async fn look(conn: &Connection) -> Option<Reading> {
    reading(conn)
        .await
        .filter(|r| !r.vpn && matches!(steered(r), Ok(false)))
}

fn steered(reading: &Reading) -> Result<bool, String> {
    Ok(boost::steered(
        &ip("rule show")?,
        &ip("route show table main default")?,
        &reading.hardware,
    ))
}

/// Have NetworkManager look for the internet on every connection. It checks
/// each one through its own interface; we open no internet socket.
async fn check(conn: &Connection) {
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

/// The kernel's count of bytes received. The name has been checked by
/// [`boost::read`].
fn received(interface: &str) -> Option<u64> {
    let path = format!("/sys/class/net/{interface}/statistics/rx_bytes");
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// Boost while it has rules loaded.
#[derive(Debug)]
pub struct Active {
    plan: Plan,
    /// What the caller says is switched off, and which metered ones are not.
    choice: Choice,
    /// How fast each line is, and whether it still answers.
    meter: Meter,
    /// Those shared between, as last written to [`MARK`].
    used: Vec<String>,
    /// Set once switched off: the rest goes then.
    until: Option<Instant>,
    checked: Instant,
    pub next: Instant,
}

impl Active {
    fn wanted(&mut self, reading: &Reading, spread: &[&boost::Line]) -> Plan {
        let weighted: Vec<(&boost::Line, u32)> = spread
            .iter()
            .copied()
            .zip(self.meter.weights(spread))
            .collect();
        // A chosen line left out for its silence: the others take over even
        // when only one is left.
        let around = self.on()
            && boost::shared(&reading.lines, &self.choice)
                .iter()
                .any(|l| self.meter.silent(&l.uuid));
        let links: Vec<(u32, &boost::Line)> = reading
            .lines
            .iter()
            .filter_map(|l| Some((index_of(&l.interface)?, l)))
            .collect();
        boost::plan(&links, &weighted, around)
    }

    /// Read the counters, and the connections that wait for an answer.
    /// `true` when NetworkManager should be asked at once.
    fn measure(&mut self, reading: &Reading) -> bool {
        let samples: Vec<Sample> = reading
            .lines
            .iter()
            .filter_map(|l| {
                Some(Sample {
                    uuid: &l.uuid,
                    index: index_of(&l.interface)?,
                    address: l.route?.address,
                    received: received(&l.interface)?,
                })
            })
            .collect();
        let table = std::fs::read_to_string("/proc/net/tcp").unwrap_or_default();
        self.meter
            .sample(&samples, &boost_speed::stuck(&table), Instant::now())
    }

    /// The connections to share between right now.
    fn spread<'a>(&self, reading: &'a Reading) -> Vec<&'a boost::Line> {
        if !self.on() {
            return Vec::new();
        }
        // A silent one is left out before the router is counted once, so that
        // its twin can stand in.
        let mut choice = self.choice.clone();
        choice.off.extend(
            reading
                .lines
                .iter()
                .filter(|l| self.meter.silent(&l.uuid))
                .map(|l| l.uuid.clone()),
        );
        boost::shared(&reading.lines, &choice)
    }

    /// Tell the desktop what is really in use: nothing under two.
    fn mark(&mut self, spread: &[&boost::Line]) -> Result<(), String> {
        let used: Vec<String> = if spread.len() >= 2 {
            spread.iter().map(|l| l.uuid.clone()).collect()
        } else {
            Vec::new()
        };
        std::fs::write(MARK, used.join("\n")).map_err(|e| e.to_string())?;
        self.used = used;
        Ok(())
    }

    /// What the desktop is told, to see whether it changed.
    pub fn shown(&self) -> Option<Vec<String>> {
        self.on().then(|| self.used.clone())
    }

    /// Switch on. On any trouble nothing of ours is left behind.
    pub async fn start(conn: &Connection, choice: Choice) -> Result<Self, String> {
        let reading = reading(conn).await.ok_or("NetworkManager does not answer")?;
        if reading.vpn || steered(&reading)? {
            return Err("Network boost stays off while a VPN is on".into());
        }
        if !reading.available() {
            return Err("Network boost needs two connections with internet".into());
        }
        let mut active = Self {
            plan: Plan::default(),
            choice,
            meter: Meter::default(),
            used: Vec::new(),
            until: None,
            checked: Instant::now(),
            next: Instant::now() + TICK,
        };
        // The first look, to count from.
        active.measure(&reading);
        let spread = active.spread(&reading);
        active.plan = active.wanted(&reading, &spread);
        if let Err(e) = apply(&active.plan).and_then(|()| active.mark(&spread)) {
            let _ = clean();
            return Err(e);
        }
        Ok(active)
    }

    /// Another choice while on. `false` as for [`Active::tick`].
    pub async fn choose(&mut self, conn: &Connection, choice: Choice) -> bool {
        self.choice = choice;
        self.tick(conn).await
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
            // At once: connections already open keep their lines by rule.
            hash_by_connection(false);
        }
    }

    /// Look again. `false` once nothing of ours is left and `self` can go.
    pub async fn tick(&mut self, conn: &Connection) -> bool {
        self.next = Instant::now() + TICK;
        let Some(mut reading) = look(conn).await else {
            return self.gone();
        };
        if self.on() {
            let mut ask = self.measure(&reading);
            let spread = self.spread(&reading);
            if self.checked.elapsed() >= boost_speed::check_interval(&spread) {
                self.checked = Instant::now();
                // Not needed while every line shows by itself that it works.
                ask |= !self.meter.all_received(&spread);
            }
            if ask {
                check(conn).await;
                let Some(after) = look(conn).await else {
                    return self.gone();
                };
                reading = after;
            }
        }
        if self.on() && !reading.available() {
            self.stop();
        }
        if self.until.is_some_and(|t| Instant::now() >= t) {
            return self.gone();
        }
        let spread = self.spread(&reading);
        let plan = self.wanted(&reading, &spread);
        if plan.rules.is_empty() {
            return self.gone();
        }
        // Applied each time it differs; the kernel may also have dropped a
        // route with its interface, so a table found empty counts too.
        let lost = plan.spreads() && ip(&format!("route show table {}", boost::TABLE)).is_ok_and(|t| t.trim().is_empty());
        if plan != self.plan || lost {
            if let Err(e) = apply(&plan) {
                eprintln!("nexus-system-helper: {e}");
                return self.gone();
            }
            self.plan = plan;
        }
        if self.on()
            && let Err(e) = self.mark(&spread)
        {
            eprintln!("nexus-system-helper: {e}");
            return self.gone();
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
