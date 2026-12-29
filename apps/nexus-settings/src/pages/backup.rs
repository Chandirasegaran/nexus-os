//! Settings > Backup (docs/backup.md). The page chooses and brings back;
//! making the backup is `nexus-backup`, which goes on when the window closes.

use super::{Fx, Msg, State as Shared, Then, system};
use crate::{
    chooser,
    rows::{Control, Group, Row, Value, group},
    sheet::{Field, Form, Sheet, wipe},
};
use chrono::TimeZone;
use iced::Task;
use nexus_backup::{
    Backup, Entry, Report, Snapshot, Status, Where, clean,
    config::{self, Config, Env, Keep, Kind, Plan, Problem, Target},
    disks::{self, Disk},
    keyring::Desktop,
};
use nexus_ui::anim_icon::Icon;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

const PROGRAM: &str = "nexus-backup";
/// Rows of one folder of a backup.
const SHOWN: usize = 300;
const DAY: u64 = 24 * 3600;

/// What the page shows, read together.
#[derive(Debug, Clone, Default)]
pub struct Seen {
    pub config: Option<Config>,
    pub state: config::State,
    pub running: Option<Status>,
    /// Whether the chosen disk or folder is there.
    pub there: bool,
    pub installed: bool,
    /// Name, place, and whether a new backup has it.
    pub folders: Vec<(String, PathBuf)>,
    /// Only read while a place is being chosen.
    pub disks: Vec<Disk>,
    /// Backups on those disks, or in the chosen folder.
    pub found: Vec<Found>,
}

/// A backup that is there already.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub choice: Where,
    pub dir: PathBuf,
    pub name: String,
    pub on: String,
}

#[derive(Debug, Clone)]
pub struct Browse {
    pub versions: Vec<Snapshot>,
    pub at: usize,
    /// `None`: the folders the version was made of.
    pub dir: Option<PathBuf>,
    pub entries: Vec<Entry>,
    pub ticked: BTreeSet<PathBuf>,
    /// The home folder here.
    pub home: PathBuf,
}

/// A path of a backup in short: from the home folder, this computer's or the
/// one it was made on.
fn short(path: &Path, home: &Path, user: &str) -> String {
    let old = Path::new("/home").join(user);
    let rest = path
        .strip_prefix(home)
        .ok()
        .or_else(|| path.strip_prefix(old).ok().filter(|_| !user.is_empty()));
    match rest {
        Some(r) if r.as_os_str().is_empty() => "Home folder".into(),
        Some(r) => clean(&r.to_string_lossy()),
        None => clean(&path.to_string_lossy()),
    }
}

#[derive(Debug, Clone)]
pub enum Event {
    Read(Box<Seen>),
    /// A new or an old backup was set up, or why not. `true`: make one now.
    SetUp(Result<bool, String>),
    Opened(Result<Box<Browse>, String>),
    Listed(Option<PathBuf>, Result<Vec<Entry>, String>),
    BroughtBack(Result<Report, String>),
    Percent(u8),
    /// A folder chosen in the file window.
    Picked(Picked, Option<PathBuf>),
    Said(Option<String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Picked {
    /// To keep a backup in.
    Place,
    /// To keep safe.
    Folder,
    /// To bring files back into.
    Into,
}

#[derive(Default)]
pub struct State {
    pub seen: Option<Seen>,
    /// The person wants another place.
    choosing: bool,
    /// A folder chosen for keeping backups in, with those found in it.
    folder_found: Vec<Found>,
    /// What is being done, in words.
    pub working: Option<String>,
    percent: u8,
    pub browse: Option<Browse>,
    /// The outcome of the last thing done here.
    note: String,
    /// Set to stop the watching of a run; the watcher sets it when it ends.
    watching: Option<Arc<AtomicBool>>,
}

fn installed() -> bool {
    std::env::var_os("PATH").is_some_and(|path| {
        ["restic", PROGRAM]
            .iter()
            .all(|p| std::env::split_paths(&path).any(|d| d.join(p).is_file()))
    })
}

fn disk_name(target: &Target) -> String {
    match target {
        Target::Disk { name, .. } => clean(name),
        Target::Folder { path } => clean(&path.to_string_lossy()),
    }
}

fn found_in(choice: &Where, root: &Path, on: &str) -> Vec<Found> {
    nexus_backup::existing(root)
        .into_iter()
        .map(|dir| Found {
            choice: choice.clone(),
            name: dir
                .file_name()
                .map(|n| clean(&n.to_string_lossy()))
                .unwrap_or_default(),
            dir,
            on: on.to_owned(),
        })
        .collect()
}

fn read(choosing: bool) -> Seen {
    let env = Env::from_process();
    let config = config::load(&env);
    let there = config.as_ref().is_some_and(|c| match &c.target {
        Target::Disk { uuid, .. } => disks::device(&env, uuid).is_some(),
        Target::Folder { path } => path.join("config").is_file(),
    });
    let listed = if config.is_none() || choosing {
        disks::list(&env)
    } else {
        Vec::new()
    };
    let found = listed
        .iter()
        .filter_map(|d| Some((d, d.mounted.as_ref()?)))
        .flat_map(|(d, at)| {
            let choice = Where::Disk {
                uuid: d.uuid.clone(),
                name: d.name.clone(),
            };
            found_in(&choice, at, &d.name)
        })
        .collect();
    Seen {
        state: config::state(&env),
        running: nexus_backup::running(&env),
        there,
        installed: installed(),
        folders: config::user_folders(&env)
            .into_iter()
            .map(|f| (f.0.to_owned(), f.1))
            .collect(),
        disks: listed,
        found,
        config,
    }
}

fn reread(choosing: bool) -> Msg {
    Msg::Backup(Event::Read(Box::new(read(choosing))))
}

fn reload(s: &Shared, fx: &mut Fx) {
    let choosing = s.backup.choosing;
    fx.task(system::later(move || reread(choosing)));
}

/// Read twice a second for as long as a backup runs.
fn watch(s: &mut Shared, fx: &mut Fx) {
    stop_watching(s);
    let choosing = s.backup.choosing;
    let over = Arc::new(AtomicBool::new(false));
    s.backup.watching = Some(over.clone());
    let (tx, rx) = async_channel::unbounded();
    std::thread::spawn(move || {
        // A run that was just started needs a moment to say so.
        let mut starting = 10;
        while !over.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(500));
            let env = Env::from_process();
            let running = nexus_backup::running(&env).is_some();
            let last = !running && starting == 0;
            if last {
                over.store(true, Ordering::Relaxed);
            }
            if tx.send_blocking(reread(choosing)).is_err() || last {
                break;
            }
            starting = if running { 0 } else { starting - 1 };
        }
    });
    fx.task(Task::run(rx, |m| m));
}

fn stop_watching(s: &mut Shared) {
    if let Some(old) = s.backup.watching.take() {
        old.store(true, Ordering::Relaxed);
    }
}

/// Start `nexus-backup run`, which goes on without this window.
fn back_up_now(s: &mut Shared, fx: &mut Fx) {
    s.backup.note.clear();
    let started = Command::new(PROGRAM)
        .arg("run")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn();
    match started {
        Ok(mut child) => {
            // Waited for, so that no dead process is left behind.
            std::thread::spawn(move || child.wait());
            watch(s, fx);
        }
        Err(e) => fx.say(format!("The backup did not start: {e}")),
    }
}

pub fn enter(s: &mut Shared, fx: &mut Fx) {
    s.backup.note.clear();
    fx.task(system::later(|| {
        let seen = read(false);
        Msg::Backup(Event::Read(Box::new(seen)))
    }));
}

pub fn leave(s: &mut Shared) {
    stop_watching(s);
    s.backup.choosing = false;
    s.backup.browse = None;
    s.backup.folder_found.clear();
}

/// The list again after browsing, and its parent.
fn list(version: Snapshot, dir: Option<PathBuf>, fx: &mut Fx) {
    fx.task(system::later(move || {
        let env = Env::from_process();
        let entries = Backup::open(&env, &Desktop { ask: true })
            .and_then(|b| b.browse(&version, dir.as_deref()))
            .map_err(|e| e.words);
        Msg::Backup(Event::Listed(dir, entries))
    }));
}

fn open(s: &mut Shared, fx: &mut Fx) {
    s.backup.note.clear();
    s.backup.working = Some("Opening the backup".into());
    fx.task(system::later(|| {
        let env = Env::from_process();
        let opened = Backup::open(&env, &Desktop { ask: true }).and_then(|b| {
            let versions = b.snapshots()?;
            let entries = match versions.first() {
                Some(v) => b.browse(v, None)?,
                None => return Err(Problem::with(Kind::Other, "There is no backup in it yet.")),
            };
            Ok(Box::new(Browse {
                versions,
                at: 0,
                dir: None,
                entries,
                ticked: BTreeSet::new(),
                home: env.home.clone(),
            }))
        });
        Msg::Backup(Event::Opened(opened.map_err(|e| e.words)))
    }));
}

fn bring_back(s: &mut Shared, to: Option<PathBuf>, fx: &mut Fx) {
    let Some(b) = &s.backup.browse else { return };
    if b.ticked.is_empty() || s.backup.working.is_some() {
        return;
    }
    let version = b.versions[b.at].clone();
    let items: Vec<PathBuf> = b.ticked.iter().cloned().collect();
    s.backup.note.clear();
    s.backup.percent = 0;
    s.backup.working = Some("Bringing files back".into());
    let (tx, rx) = async_channel::unbounded();
    std::thread::spawn(move || {
        let env = Env::from_process();
        let tell = tx.clone();
        let mut last = 0;
        let done = Backup::open(&env, &Desktop { ask: true }).and_then(|b| {
            b.restore(&version, &items, to.as_deref(), &mut |p| {
                if p != last {
                    last = p;
                    let _ = tell.send_blocking(Msg::Backup(Event::Percent(p)));
                }
            })
        });
        let _ = tx.send_blocking(Msg::Backup(Event::BroughtBack(done.map_err(|e| e.words))));
    });
    fx.task(Task::run(rx, |m| m));
}

/// What bringing back did, in words.
fn outcome(r: &Report) -> String {
    let files = |n: u64| match n {
        1 => "1 file".to_owned(),
        n => format!("{n} files"),
    };
    let mut words = vec![format!("{} brought back.", files(r.restored + r.renamed))];
    if r.renamed > 0 {
        words.push(format!(
            "{} with other contents was already there: the one from the backup has the date in its name.",
            files(r.renamed)
        ));
    }
    if r.same > 0 {
        words.push(format!("{} already there, the same.", files(r.same)));
    }
    if r.failed > 0 {
        words.push(format!(
            "{} could not be brought back. {}",
            files(r.failed),
            r.why
        ));
    }
    words.join(" ")
}

pub fn event(s: &mut Shared, event: Event, fx: &mut Fx) {
    match event {
        Event::Read(seen) => {
            // A run that was started elsewhere is followed too.
            let watched = s
                .backup
                .watching
                .as_ref()
                .is_some_and(|over| !over.load(Ordering::Relaxed));
            let follow = seen.running.is_some() && !watched;
            s.backup.seen = Some(*seen);
            if follow {
                watch(s, fx);
            }
        }
        Event::SetUp(done) => {
            s.backup.working = None;
            match done {
                Ok(now) => {
                    s.backup.choosing = false;
                    s.backup.folder_found.clear();
                    if now {
                        back_up_now(s, fx);
                    }
                }
                Err(why) => s.backup.note = why,
            }
            reload(s, fx);
        }
        Event::Opened(done) => {
            s.backup.working = None;
            match done {
                Ok(browse) => s.backup.browse = Some(*browse),
                Err(why) => s.backup.note = why,
            }
        }
        Event::Listed(dir, done) => {
            s.backup.working = None;
            match (done, &mut s.backup.browse) {
                (Ok(entries), Some(b)) => (b.dir, b.entries) = (dir, entries),
                (Err(why), _) => s.backup.note = why,
                _ => {}
            }
        }
        Event::BroughtBack(done) => {
            s.backup.working = None;
            s.backup.note = match done {
                Ok(report) => outcome(&report),
                Err(why) => why,
            };
        }
        Event::Percent(p) => s.backup.percent = p,
        Event::Picked(what, path) => {
            if let Some(path) = path {
                picked(s, what, path, fx);
            }
        }
        Event::Said(said) => {
            fx.toast = said;
            reload(s, fx);
        }
    }
}

fn change(s: &mut Shared, fx: &mut Fx, change: impl FnOnce(&mut Config)) {
    let env = Env::from_process();
    let Some(mut config) = config::load(&env) else {
        return;
    };
    change(&mut config);
    if let Err(e) = config::save(&env, &config) {
        fx.say(format!("Not saved: {e}"));
    }
    if let Some(seen) = &mut s.backup.seen {
        seen.config = Some(config);
    }
}

fn choose_folder(what: Picked, title: &'static str, fx: &mut Fx) {
    fx.task(system::later(move || {
        let path = match chooser::open(title, false, true) {
            Ok(list) => list.into_iter().next(),
            Err(e) => return Msg::Backup(Event::Said(Some(format!("No file window: {e}")))),
        };
        Msg::Backup(Event::Picked(what, path))
    }));
}

/// The sheet that asks for a password before a backup is made.
fn new_form(choice: Where, name: &str) -> Sheet {
    Sheet::Form(
        Form::new(
            format!("Back up to {name}"),
            "With a password nobody else can read the backup. If you forget it, the backup cannot \
             be read, by you either. Without one, leave both empty: whoever has the disk can read \
             your files.",
            "Start",
            Then::BackupNew(choice),
        )
        .field(Field::secret("Password (optional)"))
        .field(Field::secret("Password again")),
    )
}

fn same_disk_form(path: PathBuf) -> Sheet {
    Sheet::Form(Form::new(
        "This does not help when the disk breaks",
        "That folder is on the same disk as your files. It only helps against a file deleted or \
         changed by mistake. Choose a USB disk to be safe.",
        "Use it anyway",
        Then::BackupSameDisk(path),
    ))
}

fn picked(s: &mut Shared, what: Picked, path: PathBuf, fx: &mut Fx) {
    match what {
        Picked::Folder => change(s, fx, |c| {
            if !c.folders.contains(&path) {
                c.folders.push(path);
            }
        }),
        Picked::Into => bring_back(s, Some(path), fx),
        Picked::Place => {
            let env = Env::from_process();
            let shown = clean(&path.to_string_lossy());
            if disks::network(&env, &path) {
                s.backup.note = Problem::new(Kind::Network).words;
                return;
            }
            let choice = Where::Folder {
                path: path.clone(),
                same_disk: false,
            };
            // A folder that holds backups: offer them.
            let found = found_in(&choice, &path, &shown);
            if !found.is_empty() {
                s.backup.folder_found = found;
                s.backup.choosing = true;
                s.backup.note.clear();
            } else if disks::same_disk(&env, &path, &env.home) {
                fx.sheet = Some(same_disk_form(path));
            } else {
                fx.sheet = Some(new_form(choice, &shown));
            }
        }
    }
}

/// Do the slow part of setting up on a thread.
fn set_up<F>(s: &mut Shared, fx: &mut Fx, words: &str, work: F)
where
    F: FnOnce(&Env) -> Result<bool, Problem> + Send + 'static,
{
    s.backup.working = Some(words.to_owned());
    s.backup.note.clear();
    fx.task(system::later(move || {
        let done = work(&Env::from_process()).map_err(|e| e.words);
        Msg::Backup(Event::SetUp(done))
    }));
}

pub fn submit(s: &mut Shared, then: &Then, values: &[String], fx: &mut Fx) -> Result<(), String> {
    let value = |i: usize| values.get(i).map_or("", String::as_str);
    match then {
        Then::BackupNew(choice) => {
            if value(0) != value(1) {
                return Err("The two passwords differ.".into());
            }
            let choice = choice.clone();
            let mut password = value(0).to_owned();
            set_up(s, fx, "Preparing the backup", move |env| {
                let given = (!password.is_empty()).then_some(password.as_str());
                let done = nexus_backup::setup(env, &Desktop { ask: true }, &choice, given);
                wipe(&mut password);
                done.map(|_| true)
            });
        }
        Then::BackupAdopt(choice, dir) => {
            let (choice, dir) = (choice.clone(), dir.clone());
            let mut password = value(0).to_owned();
            set_up(s, fx, "Opening the backup", move |env| {
                let given = (!password.is_empty()).then_some(password.as_str());
                let done = nexus_backup::adopt(env, &Desktop { ask: true }, &choice, &dir, given);
                wipe(&mut password);
                // Nothing is written into it until the person says so.
                done.map(|_| false)
            });
        }
        Then::BackupSameDisk(path) => {
            let name = clean(&path.to_string_lossy());
            let choice = Where::Folder {
                path: path.clone(),
                same_disk: true,
            };
            fx.sheet = Some(new_form(choice, &name));
        }
        Then::BackupKeep(keep) => {
            let keep = *keep;
            change(s, fx, |c| c.keep = keep);
        }
        Then::BackupStop => {
            if let Err(e) = config::forget(&Env::from_process()) {
                return Err(e.to_string());
            }
            s.backup.note.clear();
            s.backup.seen = None;
            reload(s, fx);
        }
        Then::BackupPassword => {
            let env = Env::from_process();
            nexus_backup::give_password(&env, &Desktop { ask: true }, value(0))
                .map_err(|e| e.words)?;
            reload(s, fx);
        }
        _ => {}
    }
    Ok(())
}

// --- what is shown -----------------------------------------------------------

/// `today, 14:05`.
fn when(then: u64, now: u64) -> String {
    let at = |s: u64| {
        chrono::Local
            .timestamp_opt(s.try_into().unwrap_or(0), 0)
            .single()
    };
    let (Some(then), Some(now)) = (at(then), at(now)) else {
        return String::new();
    };
    match (now.date_naive() - then.date_naive()).num_days() {
        0 => then.format("today, %H:%M").to_string(),
        1 => then.format("yesterday, %H:%M").to_string(),
        _ => then.format("%-d %b %Y, %H:%M").to_string(),
    }
}

/// The large words at the top of the page, and the line below them.
pub fn headline(s: &State, now: u64) -> (String, String) {
    let Some(seen) = &s.seen else {
        return ("Looking".into(), String::new());
    };
    let Some(config) = &seen.config else {
        return (
            "No backup yet".into(),
            "Keep a copy of your files on a USB disk, with older versions.".into(),
        );
    };
    let state = &seen.state;
    let place = disk_name(&config.target);
    let last = match state.last_ok {
        0 => "Not backed up yet".to_owned(),
        t => {
            let at = when(t, now);
            let days = now.saturating_sub(t) / DAY;
            if at.starts_with("today") || at.starts_with("yesterday") {
                format!("Backed up {at}")
            } else {
                format!("Last backup {} days ago", days.max(2))
            }
        }
    };
    if let Some(run) = &seen.running {
        let title = match run.percent {
            0 => "Backing up".to_owned(),
            p => format!("Backing up, {p} %"),
        };
        return (title, format!("To {place}. You can close this window."));
    }
    if state.damaged {
        return (
            "The backup is damaged".into(),
            "Some of it can no longer be read. Make a new backup on another disk.".into(),
        );
    }
    if let Some(p) = &state.problem {
        let title = match p.kind {
            Kind::Full => "The backup disk is full",
            Kind::Away => "The backup disk is not there",
            Kind::Gone => "The backup is not in its place",
            Kind::Password | Kind::NoPassword => "The backup needs its password",
            Kind::Stopped => "The backup was stopped",
            _ => "The backup did not work",
        };
        let words = match p.kind {
            Kind::Away => format!("Plug in {place} and try again. {last}."),
            // The title has said it.
            Kind::Stopped => format!("{last}."),
            _ => format!("{} {last}.", p.words),
        };
        return (title.into(), words);
    }
    let under = if seen.there && state.last_ok == 0 && config.plan == Plan::Manual {
        format!("Kept on {place}. Nothing is saved until you ask.")
    } else if seen.there {
        format!("Kept on {place}.")
    } else {
        format!("Kept on {place}, which is not plugged in.")
    };
    (last, under)
}

const PLANS: [(Plan, &str); 4] = [
    (Plan::Daily, "Every day"),
    (Plan::Weekly, "Every week"),
    (Plan::Connect, "When the disk is there"),
    (Plan::Manual, "Only when I ask"),
];

const KEEPS: [(Keep, &str); 4] = [
    (Keep::All, "All older versions"),
    (Keep::Month, "For 1 month"),
    (Keep::HalfYear, "For 6 months"),
    (Keep::Year, "For 1 year"),
];

fn gigabytes(bytes: u64) -> String {
    format!("{:.0} GB", bytes as f64 / 1e9)
}

fn choose_rows(s: &State, seen: &Seen) -> Vec<Group> {
    let mut rows: Vec<Row> = seen
        .disks
        .iter()
        .map(|d| {
            let help = if d.mounted.is_some() {
                gigabytes(d.size)
            } else {
                format!("{}, not opened yet", gigabytes(d.size))
            };
            Row::button(format!("disk:{}", d.uuid), d.name.clone(), "Use this disk").help(help)
        })
        .collect();
    if rows.is_empty() {
        rows.push(
            Row::info("no-disk", "No other disk found", "")
                .help("Plug in a USB disk, then look again."),
        );
    }
    rows.push(Row::button("look", "Disk not in the list?", "Look again"));
    rows.push(Row::button(
        "folder",
        "Or keep it in a folder",
        "Choose folder",
    ));
    if seen.config.is_some() {
        rows.push(Row::button(
            "cancel",
            "Stay with the present place",
            "Cancel",
        ));
    }
    let mut groups = vec![group("Where to keep the copy", rows)];
    let found: Vec<Row> = seen
        .found
        .iter()
        .chain(&s.folder_found)
        .enumerate()
        .map(|(i, f)| {
            Row::button(
                format!("found:{i}"),
                format!("Backup of {}", f.name),
                "Use it",
            )
            .help(format!("On {}", f.on))
        })
        .collect();
    if !found.is_empty() {
        groups.push(group("Use an existing backup", found));
    }
    groups
}

fn browse_rows(s: &State, b: &Browse) -> Vec<Group> {
    let many = b.versions.iter().any(|v| v.host != b.versions[0].host);
    let versions = b
        .versions
        .iter()
        .map(|v| {
            let at = chrono::Local
                .timestamp_opt(v.time as i64, 0)
                .single()
                .map(|t| t.format("%-d %b %Y, %H:%M").to_string())
                .unwrap_or_default();
            if many {
                format!("{at}, {}", v.host)
            } else {
                at
            }
        })
        .collect();
    let mut top = vec![
        Row::button("close", "Bring files back", "Done"),
        Row::list("version", "Version of", versions, Some(b.at)),
    ];
    if let Some(words) = &s.working {
        top.push(Row::new(
            "busy",
            words.clone(),
            Control::Meter(u32::from(s.percent)),
        ));
    } else {
        let count = match b.ticked.len() {
            0 => "Nothing selected".to_owned(),
            1 => "1 selected".to_owned(),
            n => format!("{n} selected"),
        };
        if b.ticked.is_empty() {
            top.push(Row::info("chosen", count, "").help("Select files or folders below."));
        } else {
            top.push(
                Row::new(
                    "chosen",
                    count,
                    Control::Buttons(vec!["Into a folder".into(), "Where they were".into()]),
                )
                .help("Nothing there is written over.")
                .main(false),
            );
        }
    }
    if !s.note.is_empty() {
        top.push(Row::new("note", "", Control::Note(s.note.clone())));
    }
    let mut rows = Vec::new();
    let user = b.versions.get(b.at).map_or("", |v| v.user.as_str());
    if let Some(dir) = &b.dir {
        rows.push(Row::button("up", short(dir, &b.home, user), "Up").help("This folder"));
    }
    let all = !b.entries.is_empty() && b.entries.iter().all(|e| b.ticked.contains(&e.path));
    rows.push(Row::button(
        "all",
        "Everything listed here",
        if all { "Select none" } else { "Select all" },
    ));
    for (i, e) in b.entries.iter().take(SHOWN).enumerate() {
        // The folders of the first list say where they were.
        let name = match (&b.dir, e.path.file_name()) {
            (Some(_), Some(n)) => clean(&n.to_string_lossy()),
            _ => short(&e.path, &b.home, user),
        };
        let kind = if e.dir {
            "Folder".to_owned()
        } else {
            super::update::size(e.size.max(1))
        };
        let on = b.ticked.contains(&e.path);
        let help = if on {
            format!("{kind}, selected")
        } else {
            kind
        };
        let pick = if on { "Selected \u{2713}" } else { "Select" }.to_owned();
        let buttons = if e.dir {
            vec!["Open".to_owned(), pick]
        } else {
            vec![pick]
        };
        rows.push(Row::new(format!("e:{i}"), name, Control::Buttons(buttons)).help(help));
    }
    if b.entries.len() > SHOWN {
        rows.push(Row::new(
            "more",
            "",
            Control::Note(format!(
                "Only the first {SHOWN} of {} are listed. Select the folder to bring all of them back.",
                b.entries.len()
            )),
        ));
    }
    vec![group("", top), group("In this version", rows)]
}

fn main_rows(s: &State, seen: &Seen, config: &Config) -> Vec<Group> {
    let state = &seen.state;
    let running = seen.running.is_some();
    let mut top = Vec::new();
    if let Some(words) = &s.working {
        top.push(Row::info("busy", words.clone(), "\u{2026}"));
    } else if let Some(run) = &seen.running {
        top.push(Row::button("now", "Backup running", "Stop").icon(Icon::Backup));
        top.push(Row::new(
            "progress",
            "Progress",
            Control::Meter(u32::from(run.percent)),
        ));
    } else {
        let again = state.problem.is_some();
        let (name, button) = if again {
            ("Make the backup", "Try again")
        } else {
            ("Back up your files", "Back up now")
        };
        top.push(
            Row::button("now", name, button)
                .icon(Icon::Backup)
                .main(true),
        );
        if state
            .problem
            .as_ref()
            .is_some_and(|p| p.kind == Kind::NoPassword || p.kind == Kind::Password)
        {
            top.push(Row::button("password-give", "Password", "Give password"));
        }
        top.push(Row::button(
            "restore",
            "Bring files back",
            "Look in the backup",
        ));
    }
    if !s.note.is_empty() {
        top.push(Row::new("note", "", Control::Note(s.note.clone())));
    }
    if state.skipped > 0 {
        let names = state.skipped_names.join(", ");
        top.push(Row::new(
            "skipped",
            "",
            Control::Note(format!(
                "{} could not be read and {} not in the last backup: {names}",
                if state.skipped == 1 {
                    "1 file".to_owned()
                } else {
                    format!("{} files", state.skipped)
                },
                if state.skipped == 1 { "is" } else { "are" },
            )),
        ));
    }
    if !state.missing.is_empty() {
        top.push(Row::new(
            "missing",
            "",
            Control::Note(format!(
                "Not on this computer, so not in the backup: {}",
                state.missing.join(", ")
            )),
        ));
    }

    let has = |p: &Path| config.folders.iter().any(|f| f == p);
    let mut what: Vec<Row> = seen
        .folders
        .iter()
        .map(|(name, at)| {
            Row::toggle(
                format!("folder:{name}"),
                name.clone(),
                config.whole_home || has(at),
            )
        })
        .collect();
    if config.whole_home {
        for row in &mut what {
            row.enabled = false;
        }
    }
    what.push(
        Row::toggle(
            "whole-home",
            "Everything in the home folder",
            config.whole_home,
        )
        .help("Also settings, and files outside these folders."),
    );
    for (i, f) in config.folders.iter().enumerate() {
        if !seen.folders.iter().any(|(_, at)| at == f) {
            what.push(Row::button(
                format!("extra:{i}"),
                clean(&f.to_string_lossy()),
                "Remove",
            ));
        }
    }
    what.push(Row::button("add", "Another folder", "Add folder"));
    what.push(Row::new(
        "left-out",
        "",
        Control::Note(
            "Always left out: caches, the trash and other disks inside these folders.".into(),
        ),
    ));

    let plan = PLANS.iter().position(|p| p.0 == config.plan);
    let keep = KEEPS.iter().position(|k| k.0 == config.keep);
    let plan_help = match config.plan {
        Plan::Manual => "Nothing happens by itself.",
        _ => "Also when the disk is plugged in and a backup is due.",
    };
    let keep_help = match config.keep {
        Keep::All => "Nothing is removed from the backup disk.",
        _ => "Older versions are removed from the backup disk. Your files are not touched.",
    };
    let names = |l: &[(Plan, &str)]| l.iter().map(|p| p.1.to_owned()).collect::<Vec<_>>();
    let when_rows = vec![
        Row::list("plan", "Back up", names(&PLANS), plan).help(plan_help),
        Row::list(
            "keep",
            "Keep older versions",
            KEEPS.iter().map(|k| k.1.to_owned()).collect(),
            keep,
        )
        .help(keep_help),
    ];
    let password = if config.password {
        Row::info("password", "Password", "Set")
            .help("Kept in your keyring. Write it down: without it the backup cannot be read.")
    } else {
        Row::info("password", "Password", "None").help("Whoever has the disk can read the backup.")
    };
    let mut place = vec![
        Row::button("change", "Where it is kept", "Change").help(disk_name(&config.target)),
        password,
    ];
    if !running {
        place.push(
            Row::button("stop-using", "Stop using this backup", "Stop using")
                .help("What is on the disk stays there."),
        );
    }
    vec![
        group("", top),
        group("What is kept safe", what),
        group("When", when_rows),
        group("Where", place),
    ]
}

pub fn groups(s: &Shared) -> Vec<Group> {
    let s = &s.backup;
    let one = |row: Row| vec![group("", vec![row])];
    let Some(seen) = &s.seen else {
        return one(Row::info("looking", "Looking", "\u{2026}"));
    };
    if !seen.installed {
        return one(Row::info("missing", "Backup", "Not installed"));
    }
    if let Some(b) = &s.browse {
        return browse_rows(s, b);
    }
    match &seen.config {
        Some(config) if !s.choosing => main_rows(s, seen, config),
        _ => {
            let mut groups = choose_rows(s, seen);
            if let Some(words) = &s.working {
                groups = one(Row::info("busy", words.clone(), "\u{2026}"));
            } else if !s.note.is_empty() {
                groups.insert(
                    0,
                    group(
                        "",
                        vec![Row::new("note", "", Control::Note(s.note.clone()))],
                    ),
                );
            }
            groups
        }
    }
}

/// A row of a browsed version.
fn entry(s: &mut Shared, i: usize, button: usize, fx: &mut Fx) {
    let Some(b) = &mut s.backup.browse else {
        return;
    };
    let Some(e) = b.entries.get(i).cloned() else {
        return;
    };
    if e.dir && button == 0 {
        s.backup.working = Some("Opening".into());
        s.backup.percent = 0;
        list(b.versions[b.at].clone(), Some(e.path), fx);
    } else if !b.ticked.remove(&e.path) {
        // A folder and what is in it are not both chosen.
        b.ticked
            .retain(|t| !t.starts_with(&e.path) && !e.path.starts_with(t));
        b.ticked.insert(e.path);
    }
}

pub fn act(s: &mut Shared, id: &str, value: Value, fx: &mut Fx) {
    if s.backup.working.is_some() && id != "close" {
        return;
    }
    match (id, value) {
        ("now", Value::Press(_)) => {
            let running = s.backup.seen.as_ref().is_some_and(|x| x.running.is_some());
            if running {
                nexus_backup::stop(&Env::from_process());
            } else {
                back_up_now(s, fx);
            }
        }
        ("restore", Value::Press(_)) => open(s, fx),
        ("close", Value::Press(_)) => {
            s.backup.browse = None;
            s.backup.note.clear();
            reload(s, fx);
        }
        ("version", Value::Pick(at)) => {
            if let Some(b) = &mut s.backup.browse
                && at < b.versions.len()
            {
                b.at = at;
                b.ticked.clear();
                list(b.versions[at].clone(), None, fx);
            }
        }
        ("up", Value::Press(_)) => {
            if let Some(b) = &s.backup.browse {
                let version = b.versions[b.at].clone();
                let up = b
                    .dir
                    .as_ref()
                    .filter(|d| !version.paths.contains(d))
                    .and_then(|d| d.parent().map(Path::to_owned));
                list(version, up, fx);
            }
        }
        ("all", Value::Press(_)) => {
            if let Some(b) = &mut s.backup.browse {
                if b.entries.iter().all(|e| b.ticked.contains(&e.path)) {
                    for e in &b.entries {
                        b.ticked.remove(&e.path);
                    }
                } else {
                    for e in &b.entries {
                        b.ticked
                            .retain(|t| !t.starts_with(&e.path) && !e.path.starts_with(t));
                        b.ticked.insert(e.path.clone());
                    }
                }
            }
        }
        ("chosen", Value::Press(0)) => {
            choose_folder(Picked::Into, "Bring files back into", fx);
        }
        ("chosen", Value::Press(_)) => bring_back(s, None, fx),
        ("look", Value::Press(_)) => reload(s, fx),
        ("folder", Value::Press(_)) => {
            choose_folder(Picked::Place, "Keep the backup in", fx);
        }
        ("change", Value::Press(_)) => {
            stop_watching(s);
            s.backup.choosing = true;
            s.backup.note.clear();
            reload(s, fx);
        }
        ("cancel", Value::Press(_)) => {
            s.backup.choosing = false;
            s.backup.folder_found.clear();
            s.backup.note.clear();
        }
        ("add", Value::Press(_)) => choose_folder(Picked::Folder, "Keep safe", fx),
        ("whole-home", _) => change(s, fx, |c| c.whole_home ^= true),
        ("plan", Value::Pick(i)) => {
            if let Some(p) = PLANS.get(i) {
                change(s, fx, |c| c.plan = p.0);
            }
        }
        ("keep", Value::Pick(i)) => {
            let Some((keep, name)) = KEEPS.get(i).copied() else {
                return;
            };
            let now = s.backup.seen.as_ref().and_then(|x| x.config.as_ref());
            if keep == Keep::All {
                change(s, fx, |c| c.keep = keep);
            } else if now.is_some_and(|c| c.keep != keep) {
                fx.sheet = Some(Sheet::Form(Form::new(
                    format!("Keep older versions {}?", name.to_lowercase()),
                    "Versions older than that are then removed from the backup disk after each \
                     backup, and cannot be brought back. The newest is always kept, and your files \
                     are not touched.",
                    "Remove older versions",
                    Then::BackupKeep(keep),
                )));
            }
        }
        ("stop-using", Value::Press(_)) => {
            fx.sheet = Some(Sheet::Form(Form::new(
                "Stop using this backup?",
                "Nothing more is backed up. What is on the disk stays there, and can be used again.",
                "Stop using",
                Then::BackupStop,
            )));
        }
        ("password-give", Value::Press(_)) => {
            fx.sheet = Some(Sheet::Form(
                Form::new(
                    "The backup's password",
                    "It is kept in your keyring, so that backups can be made by themselves.",
                    "Keep",
                    Then::BackupPassword,
                )
                .field(Field::secret("Password")),
            ));
        }
        (id, Value::Press(button)) => {
            if let Some(uuid) = id.strip_prefix("disk:") {
                let disk = s
                    .backup
                    .seen
                    .as_ref()
                    .and_then(|x| x.disks.iter().find(|d| d.uuid == uuid));
                if let Some(d) = disk {
                    let choice = Where::Disk {
                        uuid: d.uuid.clone(),
                        name: d.name.clone(),
                    };
                    fx.sheet = Some(new_form(choice, &d.name));
                }
            } else if let Some(i) = id
                .strip_prefix("found:")
                .and_then(|i| i.parse::<usize>().ok())
            {
                let found = s
                    .backup
                    .seen
                    .as_ref()
                    .and_then(|x| x.found.iter().chain(&s.backup.folder_found).nth(i));
                if let Some(f) = found {
                    let choice = match &f.choice {
                        // Using a backup on the same disk is only reading it.
                        Where::Folder { path, .. } => Where::Folder {
                            path: path.clone(),
                            same_disk: true,
                        },
                        disk => disk.clone(),
                    };
                    fx.sheet = Some(Sheet::Form(
                        Form::new(
                            format!("Use the backup of {}", f.name),
                            "Give its password, or leave it empty if it has none. Nothing is \
                             written into it until you ask for a backup.",
                            "Use it",
                            Then::BackupAdopt(choice, f.dir.clone()),
                        )
                        .field(Field::secret("Password")),
                    ));
                }
            } else if let Some(i) = id.strip_prefix("e:").and_then(|i| i.parse().ok()) {
                // A file has only its one button, which selects.
                let file = s
                    .backup
                    .browse
                    .as_ref()
                    .and_then(|b| b.entries.get(i))
                    .is_some_and(|e: &Entry| !e.dir);
                entry(s, i, if file { 1 } else { button }, fx);
            } else if let Some(i) = id.strip_prefix("extra:").and_then(|i| i.parse().ok()) {
                change(s, fx, |c| {
                    if i < c.folders.len() {
                        c.folders.remove(i);
                    }
                });
            }
        }
        (id, _) => {
            if let Some(name) = id.strip_prefix("folder:") {
                let at = s
                    .backup
                    .seen
                    .as_ref()
                    .and_then(|x| x.folders.iter().find(|f| f.0 == name))
                    .map(|f| f.1.clone());
                if let Some(at) = at {
                    change(s, fx, |c| {
                        if c.folders.contains(&at) {
                            c.folders.retain(|f| *f != at);
                        } else {
                            c.folders.push(at);
                        }
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Config {
        Config {
            target: Target::Disk {
                uuid: "u".into(),
                path: "p".into(),
                name: "Stick".into(),
            },
            id: "i".into(),
            repo: "r".into(),
            password: false,
            folders: Vec::new(),
            whole_home: false,
            plan: Plan::Daily,
            keep: Keep::All,
            since: 0,
        }
    }

    #[test]
    fn the_large_words_say_what_is_so() {
        let now = 2_000_000_000;
        let mut s = State {
            seen: Some(Seen::default()),
            ..State::default()
        };
        assert_eq!(headline(&s, now).0, "No backup yet");
        let seen = s.seen.as_mut().unwrap();
        seen.config = Some(config());
        seen.there = true;
        assert_eq!(headline(&s, now).0, "Not backed up yet");
        s.seen.as_mut().unwrap().state.last_ok = now - 60;
        assert!(headline(&s, now).0.starts_with("Backed up today, "));
        s.seen.as_mut().unwrap().state.last_ok = now - 12 * DAY;
        assert_eq!(headline(&s, now).0, "Last backup 12 days ago");
        s.seen.as_mut().unwrap().state.problem = Some(Problem::new(Kind::Full));
        let (title, under) = headline(&s, now);
        assert_eq!(title, "The backup disk is full");
        assert!(under.contains("Nothing was removed") && under.contains("12 days ago"));
        s.seen.as_mut().unwrap().running = Some(Status {
            percent: 40,
            pid: 1,
        });
        assert_eq!(headline(&s, now).0, "Backing up, 40 %");
    }

    #[test]
    fn what_came_back_is_said_in_words() {
        let r = Report {
            restored: 2,
            renamed: 1,
            same: 3,
            failed: 0,
            why: String::new(),
        };
        let words = outcome(&r);
        assert!(words.starts_with("3 files brought back. 1 file with other contents"));
        assert!(words.ends_with("3 files already there, the same."));
    }
}
