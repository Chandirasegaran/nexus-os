//! `nexus-remind`: started by one systemd user timer at the next due moment.
//! It says what is due, sets the timer for the next, and ends once nothing it
//! said is still open. Waiting is done on the clock, D-Bus and inotify.
#![forbid(unsafe_code)]

use chrono::{DateTime, Duration, Utc};
use nexus_agenda::{
    clock,
    due::{Due, Kind, LEAD, due, next, next_ring, wake_for},
    store::{self, Agenda},
};
use nexus_system::{
    helper,
    sounds::{self, Effects, Event, Outcome},
};
use rustix::time::{Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    os::fd::OwnedFd,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Instant,
};
use zbus::{
    blocking::Connection,
    blocking::Proxy,
    zvariant::{OwnedFd as OwnedValueFd, Value},
};

/// Older than this when we look, it was missed, not due now.
const LATE: Duration = Duration::seconds(90);
/// What was due longer ago than this is forgotten.
const MEMORY: Duration = Duration::days(7);
/// An unanswered notification is not waited for longer.
const WAIT: Duration = Duration::hours(12);
const RING: std::time::Duration = std::time::Duration::from_secs(120);

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    /// Everything up to here has been said.
    last: Option<DateTime<Utc>>,
    snoozed: Vec<Due>,
    /// Could not be said, as no notification service answered.
    unsaid: Vec<Due>,
    /// What the timer is set to, for the eye and the tests.
    next: Option<DateTime<Utc>>,
}

enum News {
    Action(u32, String),
    Closed(u32),
    Files,
    Time,
}

fn state_path() -> Option<PathBuf> {
    Some(nexus_config::data_dir()?.join("remind/state.json"))
}

fn load_state() -> State {
    state_path()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save_state(state: &State) {
    let Some(path) = state_path() else { return };
    let saved = serde_json::to_vec(state)
        .map_err(std::io::Error::other)
        .and_then(|b| nexus_config::write_atomic(&path, &b));
    if let Err(e) = saved {
        eprintln!("nexus-remind: cannot save {}: {e}", path.display());
    }
}

fn systemctl(args: &[&str]) {
    let _ = Command::new("systemctl")
        .arg("--user")
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// `at`, or the next whole second: timers count those, and one that is early
/// finds nothing due and is not set again.
fn whole(at: DateTime<Utc>) -> DateTime<Utc> {
    let up = i64::from(at.timestamp_subsec_nanos() > 0);
    DateTime::from_timestamp(at.timestamp() + up, 0).unwrap_or(at)
}

/// Set the timer to `at` by a drop-in that lasts until the computer restarts.
fn arm(at: DateTime<Utc>) {
    let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") else {
        return;
    };
    let path = PathBuf::from(runtime).join("systemd/user/nexus-remind.timer.d/next.conf");
    let text = format!(
        "[Timer]\nOnCalendar={} UTC\n",
        at.format("%Y-%m-%d %H:%M:%S")
    );
    if std::fs::read_to_string(&path).is_ok_and(|old| old == text) {
        return;
    }
    if let Err(e) = nexus_config::write_atomic(&path, text.as_bytes()) {
        eprintln!("nexus-remind: cannot set the timer: {e}");
        return;
    }
    systemctl(&["daemon-reload"]);
    systemctl(&["restart", "nexus-remind.timer"]);
}

/// Ask the system to wake the computer at `at` (seconds since 1970, 0 for not
/// at all). What was asked is remembered until sign-out, when the system drops
/// it too, so that the root service is not started for nothing.
fn set_wake(at: u64) {
    let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") else {
        return;
    };
    let path = PathBuf::from(runtime).join("nexus-wake");
    let asked = std::fs::read_to_string(&path).ok();
    if asked.as_deref().unwrap_or("0") == at.to_string() {
        return;
    }
    let call = Connection::system().and_then(|bus| {
        bus.call_method(
            Some(helper::BUS_NAME),
            helper::BUS_PATH,
            Some(helper::BUS_NAME),
            "SetWake",
            &(at,),
        )
    });
    match call {
        Ok(_) => {
            if let Err(e) = nexus_config::write_atomic(&path, at.to_string().as_bytes()) {
                eprintln!("nexus-remind: {e}");
            }
        }
        Err(e) => eprintln!("nexus-remind: the computer will not wake by itself: {e}"),
    }
}

/// Keeps logind from putting the computer back to sleep for a closed lid, for
/// as long as the result is held.
fn stay_awake() -> zbus::Result<OwnedValueFd> {
    Connection::system()?
        .call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            Some("org.freedesktop.login1.Manager"),
            "Inhibit",
            &("handle-lid-switch", "Clock", "An alarm is due", "block"),
        )?
        .body()
        .deserialize()
}

/// The sound of an alarm, again and again until told to stop.
fn ring(effects: &Effects, sound: String) -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    let (effects, told) = (effects.clone(), stop.clone());
    std::thread::spawn(move || {
        let began = Instant::now();
        while !told.load(Ordering::Relaxed) && began.elapsed() < RING {
            let once = Instant::now();
            let chosen = (!sound.is_empty() && !sounds::scheme().muted)
                .then(|| effects.preview(Event::Alarm, &sound))
                .flatten();
            let played = chosen.or_else(|| match effects.play(Event::Alarm) {
                Outcome::Playing(_, done) => Some(done),
                _ => None,
            });
            let Some(done) = played else { break };
            if !matches!(done.recv_blocking(), Ok(Ok(_))) {
                break;
            }
            // A breath between rings.
            std::thread::sleep(
                std::time::Duration::from_secs(1)
                    .max(std::time::Duration::from_secs(2).saturating_sub(once.elapsed())),
            );
        }
    });
    stop
}

struct Open {
    due: Due,
    since: DateTime<Utc>,
    ringing: Option<Arc<AtomicBool>>,
}

impl Drop for Open {
    fn drop(&mut self) {
        if let Some(stop) = &self.ringing {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

fn send(
    server: &Proxy,
    due: &Due,
    actions: &[&str],
    urgent: bool,
    stays: bool,
) -> zbus::Result<u32> {
    let (app, entry, icon) = match due.kind {
        Kind::Reminder => ("Calendar", "org.nexusos.Calendar", "org.nexusos.Calendar"),
        _ => ("Clock", "org.nexusos.Clock", "org.nexusos.Clock"),
    };
    let mut hints: HashMap<&str, Value> = HashMap::new();
    hints.insert("urgency", Value::U8(if urgent { 2 } else { 1 }));
    hints.insert("desktop-entry", Value::from(entry));
    // We play the alarm and reminder sounds ourselves.
    hints.insert("suppress-sound", Value::Bool(true));
    let timeout = if stays { 0 } else { -1 };
    server.call(
        "Notify",
        &(app, 0u32, icon, &due.title, &due.body, actions, hints, timeout),
    )
}

/// One notice for what passed while nobody could say it.
fn missed(server: &Proxy, late: &[Due], local: chrono_tz::Tz, h24: bool) -> zbus::Result<u32> {
    let f = if h24 { "%a %H:%M" } else { "%a %-I:%M %p" };
    let mut lines: Vec<String> = late
        .iter()
        .take(5)
        .map(|d| format!("{} {}", d.at.with_timezone(&local).format(f), d.title))
        .collect();
    if late.len() > 5 {
        lines.push(format!("and {} more", late.len() - 5));
    }
    let kind = if late.iter().all(|d| d.kind == Kind::Reminder) {
        Kind::Reminder
    } else {
        Kind::Alarm
    };
    let note = Due {
        at: late[0].at,
        kind,
        title: "Missed while the computer was off or asleep".into(),
        body: lines.join("\n"),
        sound: String::new(),
        snooze: 0,
    };
    send(server, &note, &[], false, true)
}

fn set_timer(fd: &OwnedFd, at: DateTime<Utc>) {
    let spec = Itimerspec {
        it_interval: Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        },
        it_value: Timespec {
            tv_sec: whole(at).timestamp().max(1),
            tv_nsec: 0,
        },
    };
    let _ = rustix::time::timerfd_settime(fd, TimerfdTimerFlags::ABSTIME, &spec);
}

fn listen(connection: &Connection, tx: mpsc::Sender<News>) -> zbus::Result<()> {
    let proxy = server(connection)?;
    let signals = proxy.receive_all_signals()?;
    std::thread::spawn(move || {
        for message in signals {
            let header = message.header();
            let body = message.body();
            let news = match header.member().map(|m| m.as_str()) {
                Some("ActionInvoked") => body
                    .deserialize::<(u32, String)>()
                    .ok()
                    .map(|(id, key)| News::Action(id, key)),
                Some("NotificationClosed") => body
                    .deserialize::<(u32, u32)>()
                    .ok()
                    // An expired one is still in the list, with its buttons.
                    .and_then(|(id, why)| (why != 1).then_some(News::Closed(id))),
                _ => None,
            };
            if let Some(news) = news
                && tx.send(news).is_err()
            {
                break;
            }
        }
    });
    Ok(())
}

fn server(connection: &Connection) -> zbus::Result<Proxy<'static>> {
    Proxy::new(
        connection,
        "org.freedesktop.Notifications",
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
    )
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let (tx, rx) = mpsc::channel();
    let connection = Connection::session()?;
    listen(&connection, tx.clone())?;
    let server = server(&connection)?;
    let effects = Effects::start();

    let timer = Arc::new(rustix::time::timerfd_create(
        TimerfdClockId::Realtime,
        TimerfdFlags::CLOEXEC,
    )?);
    let (clock_fd, clock_tx) = (timer.clone(), tx.clone());
    std::thread::spawn(move || {
        let mut count = [0u8; 8];
        while rustix::io::read(&*clock_fd, &mut count).is_ok() && clock_tx.send(News::Time).is_ok() {}
    });
    let dirs: Vec<PathBuf> = store::root().into_iter().chain(clock::dir()).collect();
    nexus_agenda::watch(dirs, move || {
        let _ = tx.send(News::Files);
    })?;

    let mut state = load_state();
    let mut open: HashMap<u32, Open> = HashMap::new();
    let mut awake = None;
    let ring_for = Duration::seconds(RING.as_secs() as i64);
    loop {
        let now = Utc::now();
        let local = nexus_agenda::local_tz();
        let h24 = nexus_config::load().settings.clock.h24;
        let data = clock::load().unwrap_or_else(|e| {
            eprintln!("nexus-remind: cannot read the clock's file: {e}");
            clock::Data::default()
        });
        let agenda = store::root().map_or_else(Agenda::default, |r| Agenda::load(&r));
        // A clock set back does not say things twice.
        let after = state.last.unwrap_or(now).min(now).max(now - MEMORY);
        let mut now_due = due(&data, &agenda, after, now, local, h24);
        let (ready, later): (Vec<Due>, Vec<Due>) =
            state.snoozed.drain(..).partition(|d| d.at <= now);
        state.snoozed = later;
        now_due.extend(ready);
        now_due.extend(state.unsaid.drain(..).filter(|d| now - d.at < MEMORY));
        let (late, fresh): (Vec<Due>, Vec<Due>) =
            now_due.into_iter().partition(|d| now - d.at > LATE);

        let mut failed = Vec::new();
        if !late.is_empty()
            && let Err(e) = missed(&server, &late, local, h24)
        {
            eprintln!("nexus-remind: {e}");
            failed.extend(late);
        }
        for item in fresh {
            let alarm = item.kind != Kind::Reminder;
            let mut actions = Vec::new();
            if item.snooze > 0 {
                actions.extend(["snooze", "Snooze"]);
            }
            actions.extend(["dismiss", "Dismiss"]);
            match send(&server, &item, &actions, alarm, true) {
                Ok(id) => {
                    let ringing = if alarm {
                        Some(ring(&effects, item.sound.clone()))
                    } else {
                        if let Outcome::Playing(_, done) = effects.play(Event::Reminder) {
                            std::thread::spawn(move || done.recv_blocking());
                        }
                        None
                    };
                    open.insert(
                        id,
                        Open {
                            due: item,
                            since: now,
                            ringing,
                        },
                    );
                }
                Err(e) => {
                    eprintln!("nexus-remind: {e}");
                    failed.push(item);
                }
            }
        }
        state.last = Some(now);
        open.retain(|_, o| now - o.since < WAIT);

        let ring_at = next_ring(&data, &state.snoozed, now, local);
        set_wake(wake_for(ring_at, now));
        // Shortly before an alarm and while it rings, a closed lid must not
        // send the computer back to sleep.
        let soon = ring_at.is_some_and(|at| at - now <= LEAD * 2);
        let ringing = open
            .values()
            .filter(|o| o.ringing.is_some() && now - o.since < ring_for);
        let silent_at = ringing.map(|o| o.since + ring_for).max();
        if !soon && silent_at.is_none() {
            awake = None;
        } else if awake.is_none() {
            awake = stay_awake()
                .map_err(|e| eprintln!("nexus-remind: cannot stay awake: {e}"))
                .ok();
        }

        let mut wake = next(&data, &agenda, now, local);
        // Run shortly before it too, to be there when the computer wakes.
        if let Some(ready) = ring_at.map(|at| at - LEAD).filter(|at| *at > now) {
            wake = wake.min(ready);
        }
        wake = state.snoozed.iter().map(|d| d.at).fold(wake, DateTime::min);
        if let Some(newest) = failed.iter().map(|d| now - d.at).min() {
            // No notification service yet (just signed in): try again soon,
            // then now and then. They keep their time, so a late one is told
            // as missed and does not ring.
            let soon = newest < Duration::minutes(10);
            let pause = Duration::seconds(if soon { 20 } else { 600 });
            wake = wake.min(now + pause);
            state.unsaid = failed;
        }
        wake = whole(wake);
        state.next = Some(wake);
        save_state(&state);
        arm(wake);
        if open.is_empty() && !soon {
            // A change made while we worked found the service running and
            // started no other: look again, or a switched-off alarm would
            // keep its wake.
            if rx.try_iter().any(|news| matches!(news, News::Files)) {
                continue;
            }
            return Ok(());
        }
        let expiry = open.values().map(|o| o.since + WAIT).chain(silent_at).min();
        set_timer(&timer, expiry.map_or(wake, |e| wake.min(e)));

        // Sleep until something happens that matters here.
        loop {
            match rx.recv()? {
                News::Time | News::Files => break,
                News::Action(id, key) => {
                    let Some(o) = open.remove(&id) else { continue };
                    if key == "snooze" && o.due.snooze > 0 {
                        let mut again = o.due.clone();
                        again.at = Utc::now() + Duration::minutes(o.due.snooze.into());
                        state.snoozed.push(again);
                    } else if key == "default" {
                        let program = match o.due.kind {
                            Kind::Reminder => "nexus-calendar",
                            _ => "nexus-clock",
                        };
                        // Out of this service, or it would end with it.
                        let _ = Command::new("systemd-run")
                            .args(["--user", "--collect", "--quiet", program])
                            .status();
                    }
                    break;
                }
                News::Closed(id) => {
                    if open.remove(&id).is_some() {
                        break;
                    }
                }
            }
        }
    }
}

#[test]
fn a_timer_is_never_set_early() {
    let at = |ms| DateTime::from_timestamp_millis(ms).unwrap();
    assert_eq!(whole(at(5_000)), at(5_000));
    assert_eq!(whole(at(5_001)), at(6_000));
    assert_eq!(whole(at(5_999)), at(6_000));
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("nexus-remind: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}
