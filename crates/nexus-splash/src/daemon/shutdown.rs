//! The screen of a shutdown or restart: it names the work that is really
//! stopping, counts it down on the ring, and stays until the power goes. Also
//! the screen for installing updates. Nothing waits for this program.

use super::scene::Scene;
use super::screen::Screens;
use super::systemd::{Systemd, Value};
use super::text::Fonts;
use super::vt::Vt;
use super::words::{Words, words};
use super::{log, now, poll, tamil};
use crate::colours::Colours;
use crate::progress::Spring;
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Read};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::mpsc;
use std::time::Duration;

/// A step this old shows its time and limit.
const SLOW: f64 = 5.0;

#[derive(Debug, Clone, Default)]
pub struct Job {
    pub unit: String,
    pub stop: bool,
    pub running: bool,
    pub description: String,
    /// Seconds the unit has been stopping.
    pub age: f64,
    /// Its limit in seconds, if it has one.
    pub limit: Option<u64>,
}

struct Entry {
    pattern: String,
    name: String,
    line: String,
}

pub struct Table(Vec<Entry>);

const DATA: &str = include_str!("../../data/shutdown-lines.tsv");

impl Table {
    pub fn new(tamil: bool) -> Self {
        let text = std::fs::read_to_string("/usr/share/nexus/shutdown-lines.tsv")
            .unwrap_or_else(|_| DATA.to_string());
        Self::parse(&text, tamil)
    }

    pub fn parse(text: &str, tamil: bool) -> Self {
        let first = if tamil { 3 } else { 1 };
        Self(
            text.lines()
                .filter(|l| !l.starts_with('#'))
                .filter_map(|l| {
                    let f: Vec<&str> = l.split('\t').collect();
                    (f.len() == 5).then(|| Entry {
                        pattern: f[0].into(),
                        name: f[first].into(),
                        line: f[first + 1].into(),
                    })
                })
                .collect(),
        )
    }

    fn find(&self, unit: &str) -> Option<&Entry> {
        self.0.iter().find(|e| match e.pattern.split_once('*') {
            Some((a, b)) => {
                unit.len() >= a.len() + b.len() && unit.starts_with(a) && unit.ends_with(b)
            }
            None => e.pattern == unit,
        })
    }
}

/// Only these stop with work worth naming and counting.
fn counts(job: &Job) -> bool {
    job.stop
        && [".service", ".scope", ".mount", ".swap"]
            .iter()
            .any(|s| job.unit.ends_with(s))
        && !job.unit.starts_with("nexus-splash")
}

/// The line on the screen.
#[derive(Debug, Clone, PartialEq)]
pub struct Said {
    pub unit: String,
    pub text: String,
    /// The same message with a new number.
    pub same: bool,
}

pub struct Tracker {
    table: Table,
    words: &'static Words,
    open: HashSet<String>,
    done: HashSet<String>,
    share: f64,
    current: Option<String>,
}

impl Tracker {
    pub fn new(table: Table, words: &'static Words) -> Self {
        Self {
            table,
            words,
            open: HashSet::new(),
            done: HashSet::new(),
            share: 0.0,
            current: None,
        }
    }

    /// The share of the stopping work that is done; it never goes down.
    pub fn share(&self) -> f64 {
        self.share
    }

    pub fn left(&self) -> usize {
        self.open.len()
    }

    pub fn update(&mut self, jobs: &[Job]) -> Option<Said> {
        let now: HashSet<String> = jobs
            .iter()
            .filter(|j| counts(j))
            .map(|j| j.unit.clone())
            .collect();
        for gone in self.open.difference(&now) {
            self.done.insert(gone.clone());
        }
        for unit in &now {
            self.done.remove(unit);
        }
        self.open = now;
        let total = self.open.len() + self.done.len();
        if total > 0 {
            self.share = self.share.max(self.done.len() as f64 / total as f64);
        }
        let running: Vec<&Job> = jobs.iter().filter(|j| counts(j) && j.running).collect();
        let older = |a: &&&Job, b: &&&Job| a.age.total_cmp(&b.age).then(b.unit.cmp(&a.unit));
        // What holds everything up comes first; else stay on one step until it
        // ends, preferring those with words of their own.
        let slow = running.iter().filter(|j| j.age >= SLOW).max_by(older);
        let job = slow.copied().or_else(|| {
            running
                .iter()
                .find(|j| Some(&j.unit) == self.current.as_ref())
                .copied()
                .or_else(|| {
                    running
                        .iter()
                        .filter(|j| self.table.find(&j.unit).is_some())
                        .max_by(older)
                        .copied()
                })
                .or_else(|| running.iter().max_by(older).copied())
        })?;
        let same = self.current.as_deref() == Some(&job.unit);
        self.current = Some(job.unit.clone());
        let entry = self.table.find(&job.unit);
        let description = if job.description.is_empty() {
            &job.unit
        } else {
            &job.description
        };
        let text = if job.age >= SLOW {
            let name = entry.map_or(description.as_str(), |e| e.name.as_str());
            match job.limit {
                Some(limit) => self.words.waiting.replace("{limit}", &limit.to_string()),
                None => self.words.waiting_no_limit.to_string(),
            }
            .replace("{name}", name)
            .replace("{elapsed}", &(job.age as u64).to_string())
        } else {
            entry.map_or_else(
                || self.words.stopping.replace("{name}", description),
                |e| e.line.clone(),
            )
        };
        Some(Said {
            unit: job.unit.clone(),
            text,
            same,
        })
    }
}

/// The last messages, from systemd-shutdown once systemd itself has ended.
pub fn final_line(kmsg: &str, words: &Words) -> Option<(&'static str, bool)> {
    if !kmsg.contains("systemd-shutdown") && !kmsg.contains("reboot: ") {
        return None;
    }
    let has = |t: &str| kmsg.contains(t);
    if has("Powering off") || has("Power down") || has("Halting") {
        Some((words.turning_off, true))
    } else if has("Rebooting") || has("Restarting system") || has("kexec") {
        Some((words.restarting_now, true))
    } else if has("Syncing filesystems") || has("Unmounting file systems") {
        Some((words.writing_files, false))
    } else {
        None
    }
}

/// Asks systemd over its private socket.
struct Watcher {
    systemd: Systemd,
    descriptions: HashMap<String, String>,
}

impl Watcher {
    fn connect() -> std::io::Result<Self> {
        Ok(Self {
            systemd: Systemd::connect()?,
            descriptions: HashMap::new(),
        })
    }

    fn number(&mut self, path: &str, interface: &str, name: &str) -> Option<u64> {
        match self.systemd.property(path, interface, name)? {
            Value::Number(n) => Some(n),
            Value::Text(_) => None,
        }
    }

    fn jobs(&mut self) -> std::io::Result<Vec<Job>> {
        let rows = self.systemd.list_jobs()?;
        let now_us = u64::try_from(now().as_micros()).unwrap_or(u64::MAX);
        Ok(rows
            .into_iter()
            .map(|row| {
                let mut job = Job {
                    stop: row.kind == "stop",
                    running: row.state == "running",
                    unit: row.name,
                    ..Job::default()
                };
                if !(counts(&job) && job.running) {
                    return job;
                }
                let path = row.path;
                let description = match self.descriptions.get(&job.unit) {
                    Some(d) => d.clone(),
                    None => {
                        let d = match self.systemd.property(&path, "Unit", "Description") {
                            Some(Value::Text(d)) => d,
                            _ => String::new(),
                        };
                        self.descriptions.insert(job.unit.clone(), d.clone());
                        d
                    }
                };
                job.description = description;
                if let Some(since) = self.number(&path, "Unit", "StateChangeTimestampMonotonic") {
                    job.age = now_us.saturating_sub(since) as f64 / 1e6;
                }
                let (interface, name) = match job.unit.rsplit_once('.').map(|p| p.1) {
                    Some("service") => ("Service", "TimeoutStopUSec"),
                    Some("scope") => ("Scope", "TimeoutStopUSec"),
                    Some("mount") => ("Mount", "TimeoutUSec"),
                    _ => ("Swap", "TimeoutUSec"),
                };
                job.limit = self
                    .number(&path, interface, name)
                    .filter(|&us| us != u64::MAX && us > 0)
                    .map(|us| us / 1_000_000);
                job
            })
            .collect())
    }
}

enum News {
    Jobs(Vec<Job>),
    /// systemd has ended: every unit is stopped.
    Gone,
}

/// Watches systemd on its own thread, so that a slow answer never stops the
/// picture.
fn watch(send: mpsc::Sender<News>) {
    std::thread::spawn(move || {
        let mut systemd = None;
        let mut failures = 0;
        loop {
            if systemd.is_none() {
                systemd = Watcher::connect()
                    .map_err(|e| {
                        if failures == 0 {
                            log(&format!("cannot reach systemd: {e}"));
                        }
                    })
                    .ok();
            }
            let news = systemd.as_mut().and_then(|s: &mut Watcher| {
                s.jobs()
                    .inspect_err(|e| log(&format!("cannot list systemd's jobs: {e}")))
                    .ok()
            });
            match news {
                Some(jobs) => {
                    failures = 0;
                    if send.send(News::Jobs(jobs)).is_err() {
                        return;
                    }
                }
                None => {
                    systemd = None;
                    failures += 1;
                    if failures == 3 && send.send(News::Gone).is_err() {
                        return;
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    });
}

struct Show {
    screens: Screens,
    fonts: Fonts,
    scene: Scene,
    vt: Option<Vt>,
    spring: Spring,
    start: Duration,
    last: f64,
    had_screen: bool,
}

impl Show {
    /// `vt` is the console the screen is on.
    fn new(vt: Option<Vt>) -> Self {
        let colours = Colours::system();
        if let Some(vt) = &vt {
            vt.set_background(colours.background);
        }
        let mut screens = Screens::new(super::cmdline_has("nexus.splash.debug"));
        screens.scan();
        Self {
            screens,
            fonts: Fonts::load(),
            scene: Scene::new(colours),
            vt,
            spring: Spring::default(),
            start: now(),
            last: 0.0,
            had_screen: false,
        }
    }

    fn seconds(&self) -> f64 {
        now().saturating_sub(self.start).as_secs_f64()
    }

    /// One turn of the loop: move, draw, wait. `goal` is how much of the work
    /// is done. Returns the keys typed.
    fn turn(&mut self, goal: f64, forwards: bool, fading: bool) -> Vec<u8> {
        let t = self
            .screens
            .next_time()
            .saturating_sub(self.start)
            .as_secs_f64();
        let dt = (t - self.last).max(0.0);
        self.last = t.max(self.last);
        if self.screens.shown() {
            self.spring.advance(goal, dt);
        }
        self.scene.ring = if forwards {
            self.spring.x
        } else {
            1.0 - self.spring.x
        };
        if fading {
            self.scene.mark_alpha = (self.scene.mark_alpha - dt / 0.4).max(0.0);
        }
        let moving = !self.spring.settled(goal)
            || self.scene.moving(self.last)
            || (fading && self.scene.mark_alpha > 0.0);
        self.screens
            .submit(&self.scene, &self.fonts, self.last, moving);
        if self.screens.shown() {
            // Keep the console out of the way, and the keyboard ours.
            if let Some(vt) = &self.vt
                && !self.had_screen
            {
                vt.take();
                vt.set_background(self.scene.colours.background);
                log(&format!("took the screen after {:.2} s", self.seconds()));
                let _ = std::fs::create_dir_all("/run/nexus-splash");
                let _ = std::fs::write(crate::SHUTDOWN_UP, "");
            }
            self.had_screen = true;
        }
        let cards = self.screens.fds();
        // Waiting for the compositor to let go: look often.
        let mut wait = Duration::from_millis(if self.screens.shown() { 50 } else { 2 });
        if let Some(w) = self.screens.wait(moving) {
            wait = wait.min(w);
        }
        let ready = poll(&cards, Some(wait));
        for (i, ready) in ready.iter().enumerate() {
            if *ready {
                self.screens.events(i, moving);
            }
        }
        if !self.screens.any() {
            self.screens.scan();
        }
        let mut keys = [0u8; 32];
        let n = match &self.vt {
            Some(vt) if self.had_screen => vt.read(&mut keys),
            _ => 0,
        };
        keys[..n].to_vec()
    }
}

fn details(jobs: &[Job]) -> Vec<String> {
    let mut jobs: Vec<&Job> = jobs.iter().filter(|j| j.stop).collect();
    jobs.sort_by(|a, b| b.running.cmp(&a.running).then(a.unit.cmp(&b.unit)));
    jobs.iter()
        .map(|j| {
            if j.running {
                format!("{}  {}  ({:.0} s)", j.unit, j.description, j.age)
            } else {
                format!("{}  waiting", j.unit)
            }
        })
        .collect()
}

/// How far the desktop already drained the ring while it closed the apps
/// (docs/splash-handover.md): a number from 0 to 1 in the session's runtime
/// directory.
fn drained_by_session() -> f64 {
    std::fs::read_dir("/run/user")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| read_share(&e.path().join(crate::HANDOVER_FILE)))
        .fold(0.0, f64::max)
}

/// The file is the user's: only a short plain number counts, and a link or a
/// pipe in its place is not followed or waited for.
fn read_share(path: &std::path::Path) -> Option<f64> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    file.take(16).read_to_string(&mut text).ok()?;
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|v| (0.0..=1.0).contains(v))
}

/// The shutdown screen. Returns only if the shutdown is called off.
pub fn run() {
    super::boot::guard_console();
    // SAFETY: keeps our pages in memory, so that nothing is read from a disk
    // that is being closed.
    unsafe { libc::mlockall(libc::MCL_CURRENT | libc::MCL_FUTURE) };
    let words = words();
    let mut tracker = Tracker::new(Table::new(tamil()), words);
    let mut kmsg = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open("/dev/kmsg")
        .ok();
    if let Some(k) = &kmsg {
        // SAFETY: only messages from now on.
        unsafe { libc::lseek(k.as_raw_fd(), 0, libc::SEEK_END) };
    }
    let (send, news) = mpsc::channel();
    watch(send);
    // The buffers are made before the switch, so the picture follows at once.
    let mut show = Show::new(None);
    let before = drained_by_session();
    show.scene.ring = 1.0 - before;
    show.screens.paint_console(&show.scene, &show.fonts);
    // Its copy to the card is made a moment later.
    std::thread::sleep(Duration::from_millis(60));
    show.vt = Vt::open_free();
    if let Some(vt) = &show.vt {
        vt.set_background(show.scene.colours.background);
    }
    show.spring.x = before;
    log("shutdown screen started");
    let mut jobs: Vec<Job> = Vec::new();
    let mut restarting = None;
    let mut finished = false;
    let mut over = false;
    let mut expanded = false;
    let mut changed = 0.0;
    let mut idle_since: Option<f64> = None;
    let debug = show.screens.frames.is_some();
    let mut reported = 0.0;
    loop {
        for n in news.try_iter() {
            match n {
                News::Jobs(list) => jobs = list,
                News::Gone => finished = true,
            }
        }
        let t = show.seconds();
        if restarting.is_none() {
            let is = |unit: &str| jobs.iter().any(|j| !j.stop && j.unit == unit);
            if is("reboot.target") || is("kexec.target") {
                restarting = Some(true);
            } else if is("poweroff.target") || is("halt.target") {
                restarting = Some(false);
            }
        }
        let title = if restarting == Some(true) {
            words.restarting
        } else {
            words.shutting_down
        };
        show.scene.title = restarting.map(|_| {
            (
                title.to_string(),
                if before > 0.0 {
                    1.0
                } else {
                    (t / 0.2).min(1.0)
                },
            )
        });
        if !finished
            && let Some(said) = tracker.update(&jobs)
            // Do not flicker through steps that take no time.
            && said.text != show.scene.line.text()
            && t - changed > 0.3
        {
            changed = t;
            log(&format!("shown {}\t{}", said.unit, said.text));
            show.scene.line.set(&said.text, t, said.same);
        }
        if let Some(k) = &mut kmsg {
            let mut record = [0u8; 2048];
            while let Ok(n) = k.read(&mut record) {
                if n == 0 {
                    break;
                }
                let record = String::from_utf8_lossy(&record[..n]);
                if let Some((line, end)) = final_line(&record, words) {
                    if show.scene.line.text() != line {
                        log(&format!("shown final\t{line}"));
                        show.scene.line.set(line, t, false);
                    }
                    finished = true;
                    over |= end;
                }
            }
        }
        show.scene.details = expanded.then(|| details(&jobs));
        let goal = if finished {
            1.0
        } else {
            before + (1.0 - before) * tracker.share()
        };
        let keys = show.turn(goal, false, over);
        if keys.contains(&0x1B) {
            expanded = !expanded;
            log(if expanded {
                "details shown"
            } else {
                "details hidden"
            });
        }
        if debug && show.seconds() - reported > 1.0 {
            reported = show.seconds();
            if let Some(frames) = &mut show.screens.frames
                && !frames.is_empty()
            {
                // The disks will be gone soon: the frame log goes to the kernel's.
                log(&summary(frames));
                frames.clear();
            }
        }
        // A cancelled shutdown leaves no shutdown target and nothing to stop.
        let called_off = restarting.is_none() && !finished && tracker.left() == 0;
        idle_since = called_off.then(|| idle_since.unwrap_or(t));
        if idle_since.is_some_and(|since| t - since > 30.0) {
            if let Some(vt) = &show.vt {
                vt.give_back(true);
            }
            return;
        }
    }
}

/// How many frames came one refresh apart.
fn summary(frames: &[String]) -> String {
    let good = frames
        .iter()
        .filter(|l| {
            let f: Vec<f64> = l
                .split(' ')
                .skip(2)
                .filter_map(|v| v.parse().ok())
                .collect();
            f.len() == 2 && (f[0] - f[1]).abs() < f[1] * 0.25
        })
        .count();
    format!("frames {good} of {} one refresh apart", frames.len())
}

/// The update screen: lines of "number total" on standard input.
pub fn updates() {
    super::boot::guard_console();
    let words = words();
    let (send, news) = mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            let mut fields = line
                .split_ascii_whitespace()
                .filter_map(|f| f.parse::<u32>().ok());
            if let (Some(n), Some(total)) = (fields.next(), fields.next())
                && total > 0
                && send.send(Some((n.min(total), total))).is_err()
            {
                return;
            }
        }
        let _ = send.send(None);
    });
    let mut show = Show::new(Vt::open());
    show.scene.line.set(words.keep_on, 0.0, true);
    let mut share = 0.0;
    loop {
        for n in news.try_iter() {
            let Some((number, total)) = n else {
                if let Some(vt) = &show.vt {
                    vt.give_back(true);
                }
                return;
            };
            share = f64::from(number) / f64::from(total);
            let title = words
                .update
                .replace("{number}", &number.to_string())
                .replace("{total}", &total.to_string());
            show.scene.title = Some((title, 1.0));
        }
        show.turn(share, true, false);
    }
}

#[cfg(test)]
mod tests {
    use super::super::words::ENGLISH;
    use super::*;

    fn job(unit: &str, running: bool, age: f64) -> Job {
        Job {
            unit: unit.into(),
            stop: true,
            running,
            description: format!("The {unit}"),
            age,
            limit: Some(90),
        }
    }

    #[test]
    fn names_counts_and_waits() {
        let mut t = Tracker::new(Table::parse(DATA, false), &ENGLISH);
        let mut jobs = vec![
            job("bluetooth.service", true, 0.1),
            job("odd.service", true, 0.2),
            job("boot.mount", false, 0.0),
            job("sockets.target", true, 0.0),
        ];
        assert_eq!(t.update(&jobs).unwrap().text, "Stopping Bluetooth");
        assert_eq!(t.left(), 3);
        jobs.remove(0);
        assert_eq!(t.update(&jobs).unwrap().text, "Stopping The odd.service");
        assert!((t.share() - 1.0 / 3.0).abs() < 1e-9);
        jobs[0].age = 6.4;
        assert_eq!(
            t.update(&jobs).unwrap().text,
            "Waiting for The odd.service, 6 of 90 seconds"
        );
        jobs.clear();
        assert_eq!(t.update(&jobs), None);
        assert_eq!(t.share(), 1.0);
    }

    #[test]
    fn every_line_of_the_table_is_complete() {
        let rows = DATA.lines().filter(|l| !l.starts_with('#')).count();
        assert_eq!(Table::parse(DATA, false).0.len(), rows);
        assert_eq!(Table::parse(DATA, true).0.len(), rows);
    }

    #[test]
    fn last_messages() {
        let line = |m: &str| final_line(m, &ENGLISH).map(|l| l.0);
        assert_eq!(
            line("6,1,2,-;systemd-shutdown[1]: Syncing filesystems and block devices."),
            Some("Writing files to disk")
        );
        assert_eq!(
            line("6,1,2,-;systemd-shutdown[1]: Powering off."),
            Some("Turning off")
        );
        assert_eq!(line("6,1,2,-;Powering off."), None);
    }
}
