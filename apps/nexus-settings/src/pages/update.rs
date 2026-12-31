//! Settings > Update (docs/upgrades.md). The page runs as the person and asks
//! `nexus-appd` for everything that changes the system; it never names a
//! package, a path or an address.

use super::{Fx, Msg, State as Shared, system};
use crate::rows::{Control, Group, Row, Value, group};
use async_io::block_on;
use chrono::TimeZone;
use iced::Task;
use nexus_appd::{
    Status,
    restore::{self, TWO_KEPT},
    service::client,
    update::{
        self, check,
        choices::{self, Channel, Choices},
        history, news, offer, tonight,
    },
    work::{Job, NO_ROOM},
};
use nexus_ui::anim_icon::Icon;
use std::time::{SystemTime, UNIX_EPOCH};

/// The last check is repeated by itself when the page opens after this long.
const STALE: u64 = 3600;
const DAY: u64 = 24 * 3600;

#[derive(Debug, Clone)]
pub struct Data {
    pub offer: Result<offer::Offer, String>,
    pub checked: check::Checked,
    pub choices: Choices,
    pub status: Status,
    pub history: Vec<history::Entry>,
    /// Notes of the signed index, and of what is installed.
    pub offered: Vec<news::Release>,
    pub installed: Vec<news::Release>,
    pub scheduled: bool,
    pub failed: String,
}

impl Default for Data {
    fn default() -> Self {
        Self {
            offer: Ok(offer::Offer::default()),
            checked: check::Checked::default(),
            choices: Choices::default(),
            status: Status::default(),
            history: Vec::new(),
            offered: Vec::new(),
            installed: Vec::new(),
            scheduled: false,
            failed: String::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Doing {
    Checking,
    Installing,
    Undoing,
    /// "Make a restore point".
    Keeping,
    /// Asking to go back, or removing a point.
    Changing,
}

/// What a second press is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    Back,
    Forward,
    Remove,
}

#[derive(Debug, Clone)]
pub enum Event {
    Read(Box<Data>),
    Progress(u32, String),
    Done(Result<(), String>),
    Said(Option<String>),
}

#[derive(Debug, Default)]
pub struct State {
    pub data: Option<Data>,
    pub doing: Option<(Doing, u32, String)>,
    pub error: Option<String>,
    pub open_news: bool,
    pub open_others: bool,
    /// The restore point something is asked about.
    pub ask: Option<(u32, Ask)>,
    /// The version of the history whose notes are shown.
    pub open_history: Option<String>,
    /// A dot beside "Update" in the side bar.
    pub waiting: bool,
}

impl State {
    pub fn new() -> Self {
        Self {
            waiting: update::waiting_file().is_some_and(|p| p.exists()),
            ..Self::default()
        }
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn read() -> Data {
    Data {
        offer: offer::offer(),
        checked: check::last(),
        choices: choices::load(),
        status: block_on(client::status()).unwrap_or_default(),
        history: history::read_log(),
        offered: news::offered(),
        installed: news::installed(),
        scheduled: update::state_dir().join(tonight::FLAG).exists(),
        failed: std::fs::read_to_string(update::state_dir().join(tonight::FAILED))
            .unwrap_or_default()
            .trim()
            .to_owned(),
    }
}

fn reload(fx: &mut Fx) {
    fx.task(system::later(|| Msg::Update(Event::Read(Box::new(read())))));
}

/// Run a job of the service, with its progress.
fn run(
    s: &mut Shared,
    fx: &mut Fx,
    what: Doing,
    job: impl FnOnce(&dyn Fn(u32, String)) -> Result<(), String> + Send + 'static,
) {
    if s.update.doing.is_some() {
        return;
    }
    s.update.doing = Some((what, 0, String::new()));
    s.update.error = None;
    let (tx, rx) = async_channel::unbounded();
    std::thread::spawn(move || {
        let tell = tx.clone();
        let done = job(&move |percent, words| {
            let _ = tell.send_blocking(Msg::Update(Event::Progress(percent, words)));
        });
        let _ = tx.send_blocking(Msg::Update(Event::Done(done)));
    });
    fx.task(Task::run(rx, |m| m));
}

fn check_now(s: &mut Shared, fx: &mut Fx) {
    run(s, fx, Doing::Checking, |_| {
        block_on(client::check(false)).map(drop)
    });
}

pub fn enter(s: &mut Shared, fx: &mut Fx) {
    reload(fx);
    if now().saturating_sub(check::last().when) > STALE {
        check_now(s, fx);
    }
}

pub fn leave(s: &mut Shared) {
    s.update.open_news = false;
    s.update.open_others = false;
    s.update.open_history = None;
    s.update.ask = None;
}

pub fn event(s: &mut Shared, event: Event, fx: &mut Fx) {
    match event {
        Event::Read(data) => {
            let waiting = data.offer.as_ref().is_ok_and(|o| !o.is_empty())
                || data.status.restart_needed;
            update::say_waiting(waiting);
            s.update.waiting = waiting;
            s.update.data = Some(*data);
        }
        Event::Progress(percent, words) => {
            if let Some(d) = &mut s.update.doing {
                (d.1, d.2) = (percent, words);
            }
        }
        Event::Done(done) => {
            s.update.doing = None;
            s.update.error = done.err();
            reload(fx);
        }
        Event::Said(said) => {
            fx.toast = said;
            reload(fx);
        }
    }
}

/// `today 14:02`, `yesterday 09:00`, `3 Dec 2026`.
pub fn when(then: u64, now: u64) -> String {
    let at = |s: u64| {
        chrono::Local
            .timestamp_opt(s.try_into().unwrap_or(0), 0)
            .single()
    };
    let (Some(then), Some(now)) = (at(then), at(now)) else {
        return String::new();
    };
    let days = (now.date_naive() - then.date_naive()).num_days();
    match days {
        0 => then.format("today %H:%M").to_string(),
        1 => then.format("yesterday %H:%M").to_string(),
        _ => then.format("%-d %b %Y").to_string(),
    }
}

pub fn size(bytes: u64) -> String {
    match bytes {
        0 => String::new(),
        b if b < 1_000_000 => format!("{} KB", b.div_ceil(1000)),
        b if b < 1_000_000_000 => format!("{} MB", (b + 500_000) / 1_000_000),
        b => format!("{:.1} GB", b as f64 / 1e9),
    }
}

/// The large line on top, the line below it, and the button beside them.
fn headline(u: &State, now: u64) -> (String, String, Option<&'static str>) {
    if let Some((what, percent, words)) = &u.doing {
        let downloading = words.starts_with("download");
        if words == "point" {
            let title = format!("Making a restore point, {percent} %");
            return (title, "Keep the computer on.".into(), None);
        }
        let title = match what {
            Doing::Keeping => "Making a restore point".to_owned(),
            Doing::Changing => "One moment".to_owned(),
            Doing::Checking => "Checking for updates".to_owned(),
            Doing::Undoing => format!("Undoing the last update, {percent} %"),
            Doing::Installing if downloading => format!("Downloading {percent} %"),
            Doing::Installing => format!("Installing {percent} %"),
        };
        return (title, "Keep the computer on.".into(), None);
    }
    let Some(d) = &u.data else {
        return ("Looking".into(), String::new(), None);
    };
    let checked = if d.checked.when == 0 {
        "Not checked yet".to_owned()
    } else {
        format!("Last checked {}", when(d.checked.when, now))
    };
    if u.error.as_deref() == Some(TWO_KEPT)
        && let Some(oldest) = d.status.restore.points.first()
    {
        let under = format!(
            "Two restore points are kept. Updating removes the older one: {}.",
            point_name(oldest)
        );
        return ("Make room for a restore point".into(), under, Some("Remove it and update"));
    }
    if let Some(e) = &u.error {
        let button = if e.starts_with(NO_ROOM) {
            "Update without undo"
        } else {
            "Try again"
        };
        return ("That did not work".into(), e.clone(), Some(button));
    }
    if d.status.busy {
        return ("Updating in the background".into(), checked, Some("Look again"));
    }
    match &d.offer {
        Err(e) => ("Could not look for updates".into(), e.clone(), Some("Try again")),
        Ok(o) if d.status.restart_needed && o.is_empty() => {
            ("Restart to finish".into(), checked, Some("Restart now"))
        }
        Ok(o) if !o.is_empty() => {
            let security = !o.security.is_empty() || o.system.as_ref().is_some_and(|s| s.security);
            let title = if security {
                "Security updates available"
            } else {
                "Updates available"
            };
            (title.into(), checked, Some("Check for updates"))
        }
        Ok(_) if d.checked.when == 0 => {
            ("Not checked yet".into(), String::new(), Some("Check for updates"))
        }
        Ok(_) => match d.checked.ours.words().or_else(|| d.checked.others.clone()) {
            Some(why) => ("Could not check".into(), why, Some("Try again")),
            None => ("You're up to date".into(), checked, Some("Check for updates")),
        },
    }
}

/// The notes of one release as rows; the top line is shown by the caller.
fn notes(rows: &mut Vec<Row>, id: &str, release: &news::Release, all: bool) {
    let mut left = if all { usize::MAX } else { 3 };
    for (title, points) in &release.sections {
        if left == 0 {
            break;
        }
        if all {
            rows.push(Row::new(
                format!("{id}:{}:{title}", release.version),
                title.clone(),
                Control::Heading,
            ));
        }
        for (i, point) in points.iter().enumerate() {
            if left == 0 {
                break;
            }
            left -= 1;
            rows.push(Row::new(
                format!("{id}:{}:{title}:{i}", release.version),
                "",
                Control::Note(point.clone()),
            ));
        }
    }
}

fn system_card(u: &State, d: &Data, o: &offer::Offer) -> Option<Group> {
    let s = o.system.as_ref()?;
    let between = news::between(&d.offered, &o.current, &s.version);
    let mut rows = Vec::new();
    let mut help = if s.security {
        "Security fixes. ".to_owned()
    } else {
        String::new()
    };
    if s.bytes > 0 {
        help.push_str(&format!("Download {}", size(s.bytes)));
    } else {
        help.push_str("Downloaded already");
    }
    if d.scheduled {
        help.push_str(". Installs tonight");
    }
    let tonight = if d.scheduled {
        "Not tonight"
    } else {
        "Tonight"
    };
    let buttons = if u.doing.is_some() {
        Control::Info(String::new())
    } else {
        Control::Buttons(vec!["Install now".into(), tonight.into()])
    };
    rows.push(
        Row::new("card", format!("NexusOS {}", s.version), buttons)
            .help(help)
            .icon(Icon::Update)
            .main(true),
    );
    if let Some(first) = between.first() {
        if !first.top.is_empty() {
            rows.push(Row::new("top", "", Control::Note(first.top.clone())));
        }
        if !u.open_news {
            notes(&mut rows, "point", first, false);
        }
        rows.push(Row::button(
            "news",
            "What's new",
            if u.open_news { "Show less" } else { "See what's new" },
        ));
        if u.open_news {
            // Skipped versions too, newest first.
            for release in &between {
                rows.push(Row::new(
                    format!("version:{}", release.version),
                    format!("NexusOS {}", release.version),
                    Control::Heading,
                ));
                notes(&mut rows, "all", release, true);
            }
        }
    }
    Some(group("System upgrade", rows))
}

fn others(u: &State, o: &offer::Offer) -> Option<Group> {
    if o.others.is_empty() {
        return None;
    }
    let kb: u64 = o.others.iter().map(|c| c.kb).sum();
    let count = o.others.len();
    let mut words = if count == 1 {
        "1 update".to_owned()
    } else {
        format!("{count} updates")
    };
    match o.security.len() {
        0 => {}
        1 => words.push_str(", 1 security fix"),
        n => words.push_str(&format!(", {n} security fixes")),
    }
    let mut rows = vec![
        Row::button(
            "others",
            "Debian, Firefox and drivers",
            if u.open_others { "Hide" } else { "Show" },
        )
        .help(format!("{words}, {} installed", size(kb * 1024))),
    ];
    // With a system upgrade, its button installs these too.
    if o.system.is_none() && u.doing.is_none() {
        rows.push(Row::button("install", "Install these updates", "Update now"));
    }
    if u.open_others {
        // Security first, so that the list's end does not hide any.
        let mut all: Vec<_> = o.others.iter().collect();
        all.sort_by_key(|c| !o.security.contains(&c.name));
        rows.extend(all.into_iter().take(100).map(|c| {
            let to = c.new.as_deref().unwrap_or_default();
            let versions = c
                .old
                .as_ref()
                .map_or_else(|| format!("new, {to}"), |old| format!("{old} \u{2192} {to}"));
            let versions = if o.security.contains(&c.name) {
                format!("Security: {versions}")
            } else {
                versions
            };
            Row::info(format!("pkg:{}", c.name), c.name.clone(), versions)
        }));
    }
    Some(group("Other updates", rows))
}

fn hours() -> Vec<String> {
    (0..24).map(|h| format!("{h:02}:00")).collect()
}

/// Weeks of the pause still to come.
pub fn paused_weeks(until: u64, now: u64) -> usize {
    (until.saturating_sub(now).div_ceil(7 * DAY) as usize).min(4)
}

fn options(d: &Data) -> Group {
    let c = &d.choices;
    let pause = paused_weeks(c.paused_until, now());
    let mut rows = vec![
        Row::toggle("auto", "Install updates by themselves", c.auto_fixes).help(
            "Security fixes, Firefox and NexusOS fixes, outside the hours you use the computer. \
             The rest waits for you.",
        ),
        Row::toggle("ask", "Ask before a new version", c.ask_new_version),
        Row::list(
            "pause",
            "Pause updates",
            ["No", "1 week", "2 weeks", "3 weeks", "4 weeks"]
                .map(str::to_owned)
                .to_vec(),
            Some(pause),
        )
        .help("Nothing installs by itself, security fixes too. You are still told of them."),
        Row::toggle("update-metered", "Do not use metered networks", c.avoid_metered),
        Row::list(
            "from",
            "I use the computer from",
            hours(),
            Some(usize::from(c.active_from)),
        )
        .help("Nothing installs by itself in these hours."),
        Row::list("to", "until", hours(), Some(usize::from(c.active_to))),
    ];
    rows.push(
        Row::choice(
            "channel",
            "Channel",
            &["Stable", "Test"],
            usize::from(c.channel == Channel::Test),
        )
        .help("Test gets new versions first, with less proof that they work."),
    );
    group("Options", rows)
}

/// `NexusOS 0.1.2, 29 December`.
fn point_name(p: &restore::Info) -> String {
    let day = chrono::Local
        .timestamp_opt(p.when.try_into().unwrap_or(0), 0)
        .single()
        .map(|t| t.format("%-d %B").to_string())
        .unwrap_or_default();
    format!("NexusOS {}, {day}", p.version)
}

/// What a press will do, said before the second one.
fn asked(p: &restore::Info, ask: Ask) -> (String, &'static str) {
    match ask {
        Ask::Back => (
            "NexusOS and its settings become what they were then. Your files, accounts and \
             passwords stay as they are. Apps installed since are gone until you go forward \
             again. Save your work first: the computer restarts now."
                .into(),
            "Restart and go back",
        ),
        Ask::Forward => (
            format!(
                "You return to the NexusOS you came back from, {}. Your files stay as they are. \
                 Save your work first: the computer restarts now.",
                p.version
            ),
            "Restart and go forward",
        ),
        Ask::Remove => (
            "It cannot be brought back. Your files are not touched.".into(),
            "Remove it",
        ),
    }
}

/// The restore points; none on a computer that cannot have them.
fn points(u: &State, d: &Data) -> Option<Group> {
    let r = &d.status.restore;
    if !r.supported {
        return None;
    }
    let mut rows = Vec::new();
    if !r.failed.is_empty() {
        rows.push(Row::new(
            "point-failed",
            "",
            Control::Note(format!("Going back did not happen. {}", r.failed)),
        ));
    }
    let idle = u.doing.is_none();
    for p in r.points.iter().rev() {
        let id = format!("point:{}", p.id);
        let mut help = if p.used > 0 {
            format!("Uses {}", size(p.used))
        } else {
            "Uses little room so far".into()
        };
        if p.forward {
            help = format!("The system you came back from. {help}");
        }
        if p.suggest_removal {
            help.push_str(". Remove it if all is well");
        }
        let ask = u.ask.filter(|a| a.0 == p.id).map(|a| a.1);
        let mut buttons = Vec::new();
        match ask {
            Some(ask) => {
                buttons.push(asked(p, ask).1.to_owned());
                buttons.push("Cancel".into());
            }
            None => {
                if p.back {
                    buttons.push("Go back".into());
                } else if p.forward {
                    buttons.push("Go forward".into());
                }
                buttons.push("Remove".into());
            }
        }
        let control = if idle {
            Control::Buttons(buttons)
        } else {
            Control::Info(String::new())
        };
        let name = if p.forward {
            format!("Kept: NexusOS {}", p.version)
        } else {
            format!("Restore point: {}", point_name(p))
        };
        rows.push(Row::new(id.clone(), name, control).help(help));
        if let Some(ask) = ask {
            rows.push(Row::new(
                format!("{id}:ask"),
                "",
                Control::Note(asked(p, ask).0),
            ));
        }
    }
    if idle {
        let two = r.points.len() >= 2;
        let mut row = Row::button("make-point", "Make a restore point", "Make one").help(if two {
            "Two are kept. Remove one to make another."
        } else {
            "Keeps NexusOS as it is now, to go back to. Your files are not part of it."
        });
        row.enabled = !two;
        rows.push(row);
    }
    Some(group("Restore points", rows))
}

/// Which question a press on a point's row asks, or answers.
fn press_point(p: &restore::Info, ask: Option<Ask>, button: usize) -> Result<Option<Ask>, Ask> {
    match ask {
        // The second press does it.
        Some(ask) if button == 0 => Err(ask),
        Some(_) => Ok(None),
        None if button == 0 && p.back => Ok(Some(Ask::Back)),
        None if button == 0 && p.forward => Ok(Some(Ask::Forward)),
        None => Ok(Some(Ask::Remove)),
    }
}

fn point_pressed(s: &mut Shared, fx: &mut Fx, id: u32, button: usize) {
    let Some(p) = s
        .update
        .data
        .as_ref()
        .and_then(|d| d.status.restore.points.iter().find(|p| p.id == id))
        .cloned()
    else {
        return;
    };
    let ask = s.update.ask.filter(|a| a.0 == id).map(|a| a.1);
    match press_point(&p, ask, button) {
        Ok(ask) => s.update.ask = ask.map(|a| (id, a)),
        Err(ask) => {
            s.update.ask = None;
            run(s, fx, Doing::Changing, move |_| match ask {
                Ask::Remove => block_on(client::restore_remove(id)),
                Ask::Back | Ask::Forward => {
                    block_on(client::restore_go(id, ask == Ask::Back))?;
                    // Asked through logind, which lets programs that hold it say so.
                    reboot().inspect_err(|_| {
                        // Best-effort: the refusal is said either way.
                        let _ = block_on(client::restore_cancel());
                    })
                }
            });
        }
    }
}

fn past(u: &State, d: &Data) -> Group {
    let mut rows = Vec::new();
    if let Some(undo) = d.status.undo.first()
        && u.doing.is_none()
    {
        rows.push(
            Row::button("undo", "Undo the last update", "Undo").help(format!(
                "{}, {} packages",
                when(undo.when, now()),
                undo.packages.len()
            )),
        );
    }
    for (i, e) in d.history.iter().take(10).enumerate() {
        let what = match (&e.system, e.packages.len()) {
            (Some(v), 0) => format!("NexusOS {v}"),
            (Some(v), n) => format!("NexusOS {v} and {n} more"),
            (None, 1) => e.packages[0].clone(),
            (None, n) => format!("{n} updates"),
        };
        let notes_of = e
            .system
            .as_ref()
            .and_then(|v| d.installed.iter().find(|r| r.version == *v));
        match notes_of {
            Some(release) => {
                let open = u.open_history.as_deref() == Some(release.version.as_str());
                rows.push(
                    Row::button(
                        format!("hist:{}", release.version),
                        what,
                        if open { "Show less" } else { "What's new" },
                    )
                    .help(e.when.clone()),
                );
                if open {
                    if !release.top.is_empty() {
                        rows.push(Row::new(
                            format!("htop:{}", release.version),
                            "",
                            Control::Note(release.top.clone()),
                        ));
                    }
                    notes(&mut rows, "h", release, true);
                    // Versions that came in the same step.
                    let older = d.history.get(i + 1).and_then(|p| p.system.as_deref());
                    if let Some(older) = older {
                        for skipped in news::between(&d.installed, older, &release.version)
                            .into_iter()
                            .skip(1)
                        {
                            rows.push(Row::new(
                                format!("hv:{}", skipped.version),
                                format!("NexusOS {}", skipped.version),
                                Control::Heading,
                            ));
                            notes(&mut rows, "h", skipped, true);
                        }
                    }
                }
            }
            None => rows.push(Row::info(format!("past:{i}"), what, e.when.clone())),
        }
    }
    if rows.is_empty() {
        rows.push(Row::info("none", "Nothing has been updated yet", ""));
    }
    group("History", rows)
}

pub fn groups(s: &Shared) -> Vec<Group> {
    let u = &s.update;
    let (title, under, button) = headline(u, now());
    let main = button == Some("Restart now");
    let control = button.map_or_else(
        || Control::Info(String::new()),
        |b| Control::Buttons(vec![b.to_owned()]),
    );
    let mut top = vec![
        Row::new("state", title, control)
            .help(under)
            .icon(Icon::Update)
            .main(main),
    ];
    let Some(d) = &u.data else {
        return vec![group("", top)];
    };
    if let Some((_, percent, _)) = u.doing.as_ref().filter(|d| d.0 != Doing::Checking) {
        top.push(Row::new("progress", "Progress", Control::Meter(*percent)));
    }
    // What Debian's sources or ours said, when the title does not say it.
    let offered = d.offer.as_ref().ok();
    if offered.is_some_and(|o| !o.is_empty())
        && let Some(why) = d.checked.ours.words()
    {
        top.push(Row::new("source", "", Control::Note(why)));
    }
    if !d.failed.is_empty() && u.doing.is_none() {
        top.push(Row::new(
            "failed",
            "",
            Control::Note(format!("The last update did not install: {}", d.failed)),
        ));
    }
    if let Some(why) = offered.and_then(|o| o.refused.clone()) {
        top.push(Row::new("refused", "", Control::Note(why)));
    }
    if d.status.restart_needed && offered.is_some_and(|o| !o.is_empty()) {
        top.push(Row::button("restart", "Restart to finish", "Restart now"));
    }
    let mut all = vec![group("", top)];
    if let Some(o) = offered {
        all.extend(system_card(u, d, o));
        all.extend(others(u, o));
    }
    all.extend(points(u, d));
    all.push(options(d));
    all.push(past(u, d));
    all
}

fn install(s: &mut Shared, fx: &mut Fx, without_undo: bool) {
    run(s, fx, Doing::Installing, move |tell| {
        block_on(client::run(Job::Update(Vec::new()), without_undo, tell))
    });
}

fn reboot() -> Result<(), String> {
    let done = system::bus().and_then(|c| {
        zbus::blocking::Proxy::new(
            &c,
            "org.freedesktop.login1",
            "/org/freedesktop/login1",
            "org.freedesktop.login1.Manager",
        )?
        .call::<_, _, ()>("Reboot", &(true,))
    });
    done.map_err(|e| system::why(&e))
}

/// The person was told which one goes.
fn replace_oldest(s: &mut Shared, fx: &mut Fx) {
    let Some(id) = s
        .update
        .data
        .as_ref()
        .and_then(|d| d.status.restore.points.first())
        .map(|p| p.id)
    else {
        return;
    };
    run(s, fx, Doing::Installing, move |tell| {
        block_on(client::restore_remove(id))?;
        block_on(client::run(Job::Update(Vec::new()), false, tell))
    });
}

fn restart(fx: &mut Fx) {
    if let Err(e) = reboot() {
        fx.say(e);
    }
}

fn choose(s: &mut Shared, fx: &mut Fx, change: impl FnOnce(&mut Choices)) {
    let Some(d) = &mut s.update.data else { return };
    change(&mut d.choices);
    let new = d.choices.clone();
    fx.task(system::later(move || {
        let said = block_on(client::set_choices(&new)).err();
        Msg::Update(Event::Said(said))
    }));
}

pub fn act(s: &mut Shared, id: &str, value: Value, fx: &mut Fx) {
    match (id, value) {
        ("state", Value::Press(_)) => {
            let (_, _, button) = headline(&s.update, now());
            match button {
                Some("Restart now") => restart(fx),
                Some("Update without undo") => install(s, fx, true),
                Some("Remove it and update") => replace_oldest(s, fx),
                _ => check_now(s, fx),
            }
        }
        ("restart", Value::Press(_)) => restart(fx),
        ("card", Value::Press(0)) | ("install", Value::Press(_)) => install(s, fx, false),
        ("card", Value::Press(_)) => {
            let on = !s.update.data.as_ref().is_some_and(|d| d.scheduled);
            fx.task(system::later(move || {
                let said = block_on(client::tonight(on)).err();
                Msg::Update(Event::Said(said))
            }));
        }
        ("make-point", Value::Press(_)) => run(s, fx, Doing::Keeping, |tell| {
            block_on(client::restore_make(tell))
        }),
        (id, Value::Press(button)) if id.starts_with("point:") => {
            if let Some(id) = id.strip_prefix("point:").and_then(|n| n.parse().ok()) {
                point_pressed(s, fx, id, button);
            }
        }
        ("news", Value::Press(_)) => s.update.open_news ^= true,
        ("others", Value::Press(_)) => s.update.open_others ^= true,
        ("undo", Value::Press(_)) => run(s, fx, Doing::Undoing, |tell| {
            block_on(client::undo(tell))
        }),
        ("auto", _) => choose(s, fx, |c| c.auto_fixes ^= true),
        ("ask", _) => choose(s, fx, |c| c.ask_new_version ^= true),
        ("update-metered", _) => choose(s, fx, |c| c.avoid_metered ^= true),
        ("pause", Value::Pick(weeks)) => choose(s, fx, |c| {
            c.paused_until = if weeks == 0 {
                0
            } else {
                now() + weeks as u64 * 7 * DAY
            };
        }),
        ("from", Value::Pick(h)) => choose(s, fx, |c| c.active_from = h.min(23) as u8),
        ("to", Value::Pick(h)) => choose(s, fx, |c| c.active_to = h.min(23) as u8),
        ("channel", Value::Pick(i)) => choose(s, fx, |c| {
            c.channel = if i == 1 {
                Channel::Test
            } else {
                Channel::Stable
            };
        }),
        (id, Value::Press(_)) => {
            if let Some(v) = id.strip_prefix("hist:") {
                s.update.open_history = if s.update.open_history.as_deref() == Some(v) {
                    None
                } else {
                    Some(v.to_owned())
                };
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(data: Data) -> State {
        State {
            data: Some(data),
            ..State::default()
        }
    }

    fn with_points(points: Vec<restore::Info>) -> Data {
        let mut d = Data::default();
        d.status.restore = restore::Overview {
            supported: true,
            points,
            failed: String::new(),
        };
        d
    }

    fn point(id: u32) -> restore::Info {
        restore::Info {
            id,
            version: format!("0.1.{id}"),
            back: true,
            used: 1_200_000_000,
            ..restore::Info::default()
        }
    }

    #[test]
    fn nothing_of_restore_points_where_there_cannot_be_any() {
        assert!(points(&State::default(), &Data::default()).is_none());
    }

    #[test]
    fn a_point_is_named_and_asked_about_before_anything_happens() {
        let d = with_points(vec![point(1)]);
        let mut u = State::default();
        let shown = format!("{:?}", points(&u, &d).unwrap().rows);
        assert!(shown.contains("Restore point: NexusOS 0.1.1, "), "{shown}");
        assert!(shown.contains("Uses 1.2 GB") && shown.contains("Go back"));
        assert_eq!(press_point(&point(1), None, 0), Ok(Some(Ask::Back)));
        assert_eq!(press_point(&point(1), None, 1), Ok(Some(Ask::Remove)));
        assert_eq!(press_point(&point(1), Some(Ask::Back), 1), Ok(None));
        assert_eq!(press_point(&point(1), Some(Ask::Back), 0), Err(Ask::Back));
        u.ask = Some((1, Ask::Back));
        let shown = format!("{:?}", points(&u, &d).unwrap().rows);
        assert!(shown.contains("Restart and go back") && shown.contains("Your files"));
    }

    #[test]
    fn a_third_point_names_the_one_that_would_go() {
        let d = with_points(vec![point(1), point(2)]);
        let shown = format!("{:?}", points(&State::default(), &d).unwrap().rows);
        assert!(shown.contains("Two are kept"), "{shown}");
        let mut u = state(d);
        u.error = Some(TWO_KEPT.into());
        let (_, under, button) = headline(&u, 100);
        assert_eq!(button, Some("Remove it and update"));
        assert!(under.contains("NexusOS 0.1.1"), "{under}");
    }

    #[test]
    fn waiting_security_fixes_are_marked() {
        let change = |name: &str| nexus_appd::Change {
            name: name.into(),
            old: Some("1".into()),
            new: Some("2".into()),
            kb: 10,
        };
        let o = offer::Offer {
            others: vec![change("vlc"), change("openssl")],
            security: vec!["openssl".into()],
            ..offer::Offer::default()
        };
        let d = Data {
            offer: Ok(o.clone()),
            ..Data::default()
        };
        assert_eq!(headline(&state(d), 100).0, "Security updates available");
        let u = State {
            open_others: true,
            ..State::default()
        };
        let shown = format!("{:?}", others(&u, &o).unwrap().rows);
        assert!(shown.contains("1 security fix"), "{shown}");
        assert!(shown.contains("Security: 1"), "{shown}");
        let switch = options(&Data::default());
        assert!(format!("{:?}", switch.rows).contains("Install updates by themselves"));
    }

    #[test]
    fn the_large_line_says_what_is_so() {
        let ok = Data {
            checked: check::Checked {
                when: 100,
                ..check::Checked::default()
            },
            ..Data::default()
        };
        assert_eq!(headline(&state(ok.clone()), 100).0, "You're up to date");
        // Not published yet is not an error.
        let mut d = ok.clone();
        d.checked.ours = check::Ours::Unpublished;
        assert_eq!(headline(&state(d), 100).0, "You're up to date");
        let mut d = ok.clone();
        d.checked.ours = check::Ours::BadSignature;
        let (title, under, button) = headline(&state(d), 100);
        assert_eq!((title.as_str(), button), ("Could not check", Some("Try again")));
        assert!(under.contains("not signed by us"));
        let mut d = ok.clone();
        d.status.restart_needed = true;
        assert_eq!(headline(&state(d), 100).2, Some("Restart now"));
        let mut u = state(ok);
        u.doing = Some((Doing::Installing, 40, "download 2000000".into()));
        assert_eq!(headline(&u, 100).0, "Downloading 40 %");
        assert_eq!(size(82_400_000), "82 MB");
        assert_eq!(paused_weeks(0, 100), 0);
        assert_eq!(paused_weeks(100 + 8 * DAY, 100), 2);
    }
}
