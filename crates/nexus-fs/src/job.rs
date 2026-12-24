//! A piece of file work running on its own thread: what it is asked to do,
//! how it reports, asks, pauses, stops and waits its turn.

use crate::archive::{self, EditOp, Format, Overwrite, PackOptions, Par2Action};
use crate::trash::{self, Trashed};
use crate::undo::{self, Record, Step};
use crate::{Env, sys, transfer};
use std::collections::HashSet;
use std::ffi::OsString;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub enum Op {
    Copy {
        sources: Vec<PathBuf>,
        dest: PathBuf,
    },
    Move {
        sources: Vec<PathBuf>,
        dest: PathBuf,
    },
    Trash(Vec<PathBuf>),
    /// For good. The caller has asked the person.
    Delete(Vec<PathBuf>),
    Restore(Vec<Trashed>),
    /// For good. The caller has asked the person.
    EmptyTrash,
    /// Full path and new name.
    Rename(Vec<(PathBuf, OsString)>),
    NewFolder {
        dir: PathBuf,
        name: OsString,
    },
    NewFile {
        dir: PathBuf,
        name: OsString,
        template: Option<PathBuf>,
    },
    /// A link to each of `targets` in `dir`.
    Link {
        targets: Vec<PathBuf>,
        dir: PathBuf,
    },
    Compress {
        sources: Vec<PathBuf>,
        dest: PathBuf,
        name: OsString,
        format: Format,
    },
    Extract {
        archive: PathBuf,
        dest: PathBuf,
    },
    Convert {
        archive: PathBuf,
        dest: PathBuf,
        name: OsString,
        format: Format,
    },
    ModifyArchive {
        archive: PathBuf,
        edit: EditOp,
    },
    TestArchive {
        archive: PathBuf,
    },
    RepairZip {
        archive: PathBuf,
        dest: PathBuf,
    },
    Par2 {
        path: PathBuf,
        action: Par2Action,
    },
    Undo(Record),
}

/// One side of a clash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Side {
    pub path: PathBuf,
    pub size: u64,
    pub mtime: i64,
    pub dir: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Question {
    /// Something has the name already. Two folders merge on `Replace`; a file
    /// and a folder cannot replace each other.
    Clash {
        source: Side,
        dest: Side,
        can_replace: bool,
    },
    Error {
        path: PathBuf,
        what: String,
    },
    NoSpace {
        needed: u64,
        free: u64,
    },
    /// The drive refuses the name; `suggestion` it would take.
    BadName {
        path: PathBuf,
        suggestion: OsString,
    },
    /// These disks have no trash: delete for good?
    NoTrash {
        paths: Vec<PathBuf>,
    },
    /// An archive that unpacks to far more than it looks.
    TooBig {
        archive: PathBuf,
        bytes: u64,
    },
    Password {
        archive: PathBuf,
        wrong: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// `true`: the same for every following clash.
    Replace(bool),
    KeepBoth(bool),
    Skip(bool),
    Retry,
    Continue,
    Cancel,
    Password(String),
}

#[derive(Debug, Clone, Default)]
pub struct Progress {
    pub files_done: u64,
    pub files: u64,
    pub bytes_done: u64,
    pub bytes: u64,
    pub current: PathBuf,
}

#[derive(Debug)]
pub enum Event {
    /// Another job is writing to the same disk.
    Waiting,
    Progress(Progress),
    /// The job sleeps until the sender is used or the job is cancelled.
    Ask(Question, Sender<Answer>),
    Done(Report),
}

#[derive(Debug, Clone, Default)]
pub struct Report {
    /// How to take it back; empty when it cannot be.
    pub record: Record,
    pub errors: Vec<(PathBuf, String)>,
    /// What now exists that did not, to be selected in the window.
    pub made: Vec<PathBuf>,
    pub cancelled: bool,
    /// Optional human-readable summary from tests, repairs, or PAR2.
    pub note: Option<String>,
}

/// Pause and stop a running job.
#[derive(Debug, Default)]
pub struct Control {
    cancelled: AtomicBool,
    paused: Mutex<bool>,
    woken: Condvar,
    asked: Mutex<Option<Sender<Answer>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Control {
    pub fn pause(&self, on: bool) {
        *lock(&self.paused) = on;
        self.woken.notify_all();
    }

    pub fn paused(&self) -> bool {
        *lock(&self.paused)
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.pause(false);
        if let Some(s) = lock(&self.asked).take() {
            let _ = s.send(Answer::Cancel);
        }
        let _turns = lock(&QUEUE);
        TURN.notify_all();
    }

    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

/// The job was cancelled.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stop;

/// Why one item failed.
#[derive(Debug)]
pub(crate) enum Fail {
    Stop,
    Io(io::Error),
}

impl From<Stop> for Fail {
    fn from(_: Stop) -> Self {
        Fail::Stop
    }
}

impl From<io::Error> for Fail {
    fn from(e: io::Error) -> Self {
        Fail::Io(e)
    }
}

impl From<rustix::io::Errno> for Fail {
    fn from(e: rustix::io::Errno) -> Self {
        Fail::Io(e.into())
    }
}

pub(crate) fn fail(what: impl Into<String>) -> Fail {
    Fail::Io(io::Error::other(what.into()))
}

/// Plain words for the errors people meet.
pub fn words(e: &io::Error) -> String {
    use io::ErrorKind as K;
    match e.kind() {
        K::PermissionDenied => "You do not have permission".into(),
        K::NotFound => "It is no longer there".into(),
        K::StorageFull => "The disk is full".into(),
        K::ReadOnlyFilesystem => "The disk is read-only".into(),
        K::InvalidFilename => "The name is too long or not allowed here".into(),
        K::FileTooLarge => "The file is too large for this disk".into(),
        K::ResourceBusy => "It is in use".into(),
        K::AlreadyExists => "Something with this name is already there".into(),
        _ => e.to_string(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Clash {
    Replace,
    KeepBoth,
    Skip,
}

/// What the work carries along.
pub(crate) struct Ctx<'a> {
    pub env: Env,
    pub ctl: Arc<Control>,
    events: &'a mut dyn FnMut(Event),
    pub progress: Progress,
    sent: Instant,
    /// Answers given "for all": clashes of files, and of folders.
    for_all: [Option<Clash>; 2],
    skip_errors: bool,
    /// See [`Extra`].
    pub only: Option<HashSet<PathBuf>>,
    pub password: Option<String>,
    pub overwrite: Overwrite,
    pub pack: PackOptions,
    pub report: Report,
}

impl Ctx<'_> {
    /// Stops here while paused, and for good when cancelled.
    pub fn point(&self) -> Result<(), Stop> {
        let mut paused = lock(&self.ctl.paused);
        while *paused && !self.ctl.cancelled() {
            paused = self
                .ctl
                .woken
                .wait(paused)
                .unwrap_or_else(PoisonError::into_inner);
        }
        if self.ctl.cancelled() {
            Err(Stop)
        } else {
            Ok(())
        }
    }

    pub fn tell(&mut self, now: bool) {
        if now || self.sent.elapsed() >= Duration::from_millis(100) {
            self.sent = Instant::now();
            (self.events)(Event::Progress(self.progress.clone()));
        }
    }

    pub fn on(&mut self, path: &Path) -> Result<(), Stop> {
        self.point()?;
        path.clone_into(&mut self.progress.current);
        self.tell(false);
        Ok(())
    }

    pub fn ask(&mut self, q: Question) -> Result<Answer, Stop> {
        self.point()?;
        let (tx, rx) = channel();
        *lock(&self.ctl.asked) = Some(tx.clone());
        if self.ctl.cancelled() {
            return Err(Stop);
        }
        self.tell(true);
        (self.events)(Event::Ask(q, tx));
        // `Control` keeps a sender, so this ends only with an answer.
        let answer = rx.recv().unwrap_or(Answer::Cancel);
        *lock(&self.ctl.asked) = None;
        if answer == Answer::Cancel {
            self.ctl.cancel();
            return Err(Stop);
        }
        Ok(answer)
    }

    /// Something went wrong with `path`: try again, or go on without it.
    pub fn retry(&mut self, path: &Path, e: &io::Error) -> Result<bool, Stop> {
        let what = words(e);
        if !self.skip_errors {
            match self.ask(Question::Error {
                path: path.into(),
                what: what.clone(),
            })? {
                Answer::Retry => return Ok(true),
                Answer::Skip(all) => self.skip_errors = all,
                _ => {}
            }
        }
        self.report.errors.push((path.into(), what));
        Ok(false)
    }

    /// Run `work`, asking after each failure whether to try again.
    pub fn attempt<T>(
        &mut self,
        path: &Path,
        mut work: impl FnMut(&mut Self) -> Result<T, Fail>,
    ) -> Result<Option<T>, Stop> {
        loop {
            match work(self) {
                Ok(v) => return Ok(Some(v)),
                Err(Fail::Stop) => return Err(Stop),
                Err(Fail::Io(e)) => {
                    if !self.retry(path, &e)? {
                        return Ok(None);
                    }
                }
            }
        }
    }

    pub fn clash(&mut self, source: Side, dest: Side) -> Result<Clash, Stop> {
        let dirs = source.dir && dest.dir;
        let can_replace = dirs || (!source.dir && !dest.dir);
        let slot = usize::from(dirs);
        if let Some(c) = self.for_all[slot]
            && (c != Clash::Replace || can_replace)
        {
            return Ok(c);
        }
        let (answer, all) = match self.ask(Question::Clash {
            source,
            dest,
            can_replace,
        })? {
            Answer::Replace(all) if can_replace => (Clash::Replace, all),
            Answer::KeepBoth(all) => (Clash::KeepBoth, all),
            Answer::Skip(all) => (Clash::Skip, all),
            _ => (Clash::Skip, false),
        };
        if all {
            self.for_all[slot] = Some(answer);
        }
        Ok(answer)
    }

    /// Answer every further clash with "skip": for undo.
    pub fn never_replace(&mut self) {
        self.for_all = [Some(Clash::Skip), Some(Clash::Replace)];
    }

    pub fn step(&mut self, step: Step) {
        self.report.record.steps.push(step);
    }
}

static QUEUE: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());
static TURN: Condvar = Condvar::new();

/// A place in the line for the disk `dev`, given up when dropped.
struct Ticket(u64);

impl Ticket {
    fn new(dev: u64) -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        lock(&QUEUE).push((n, dev));
        Ticket(n)
    }

    fn first(&self, queue: &[(u64, u64)]) -> bool {
        let Some(&(_, dev)) = queue.iter().find(|t| t.0 == self.0) else {
            return true;
        };
        queue
            .iter()
            .find(|t| t.1 == dev)
            .is_none_or(|t| t.0 == self.0)
    }

    fn wait(&self, ctl: &Control, waiting: impl FnOnce()) -> Result<(), Stop> {
        let mut queue = lock(&QUEUE);
        if !self.first(&queue) {
            drop(queue);
            waiting();
            queue = lock(&QUEUE);
        }
        while !self.first(&queue) && !ctl.cancelled() {
            queue = TURN.wait(queue).unwrap_or_else(PoisonError::into_inner);
        }
        if ctl.cancelled() { Err(Stop) } else { Ok(()) }
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        lock(&QUEUE).retain(|t| t.0 != self.0);
        TURN.notify_all();
    }
}

/// The disk a long job writes to.
fn writes_to(op: &Op) -> Option<u64> {
    let dir = match op {
        Op::Copy { dest, .. }
        | Op::Move { dest, .. }
        | Op::Compress { dest, .. }
        | Op::Extract { dest, .. }
        | Op::Convert { dest, .. }
        | Op::RepairZip { dest, .. } => dest,
        Op::ModifyArchive { archive, .. } | Op::Par2 { path: archive, .. } => {
            archive.parent().unwrap_or(archive)
        }
        _ => return None,
    };
    sys::existing(dir).metadata().ok().map(|m| m.dev())
}

/// Do `op` on a new thread. `events` is called from that thread; the last call
/// is [`Event::Done`].
pub fn start(env: Env, op: Op, events: impl FnMut(Event) + Send + 'static) -> Arc<Control> {
    start_with(env, op, Extra::default(), events)
}

/// What few jobs need beside their [`Op`].
#[derive(Debug, Clone, Default)]
pub struct Extra {
    /// Unpack only these names of the archive, and what is in them.
    pub only: Option<HashSet<PathBuf>>,
    /// The archive's password, or the one for a new zip or 7z.
    pub password: Option<String>,
    /// Policy when destination entries already exist.
    pub overwrite: Overwrite,
    /// Compression and filter options.
    pub pack: PackOptions,
}

/// [`start`] with more.
pub fn start_with(
    env: Env,
    op: Op,
    extra: Extra,
    mut events: impl FnMut(Event) + Send + 'static,
) -> Arc<Control> {
    let ctl = Arc::new(Control::default());
    let theirs = ctl.clone();
    let ticket = writes_to(&op).map(Ticket::new);
    std::thread::spawn(move || {
        let report = run(env, op, extra, theirs, ticket, &mut events);
        events(Event::Done(report));
    });
    ctl
}

fn run(
    env: Env,
    op: Op,
    extra: Extra,
    ctl: Arc<Control>,
    ticket: Option<Ticket>,
    events: &mut dyn FnMut(Event),
) -> Report {
    let mut waited = Ok(());
    if let Some(t) = &ticket {
        waited = t.wait(&ctl, || events(Event::Waiting));
    }
    let mut ctx = Ctx {
        env,
        ctl,
        events,
        progress: Progress::default(),
        sent: Instant::now(),
        for_all: [None, None],
        skip_errors: false,
        only: extra.only,
        password: extra.password,
        overwrite: extra.overwrite,
        pack: extra.pack,
        report: Report::default(),
    };
    let done = waited.and_then(|()| work(&mut ctx, op));
    ctx.report.cancelled = done.is_err();
    ctx.tell(true);
    ctx.report
}

fn work(ctx: &mut Ctx<'_>, op: Op) -> Result<(), Stop> {
    match op {
        Op::Copy { sources, dest } => transfer::all(ctx, &sources, &dest, false),
        Op::Move { sources, dest } => transfer::all(ctx, &sources, &dest, true),
        Op::Trash(paths) => trash::all(ctx, &paths),
        Op::Delete(paths) => crate::delete::all(ctx, &paths),
        Op::Restore(items) => trash::restore(ctx, &items),
        Op::EmptyTrash => trash::empty(ctx),
        Op::Rename(pairs) => undo::rename(ctx, &pairs),
        Op::NewFolder { dir, name } => transfer::new_folder(ctx, &dir, &name),
        Op::NewFile {
            dir,
            name,
            template,
        } => transfer::new_file(ctx, &dir, &name, template.as_deref()),
        Op::Link { targets, dir } => transfer::links(ctx, &targets, &dir),
        Op::Compress {
            sources,
            dest,
            name,
            format,
        } => archive::compress(ctx, &sources, &dest, &name, format),
        Op::Extract { archive, dest } => archive::extract(ctx, &archive, &dest),
        Op::Convert {
            archive,
            dest,
            name,
            format,
        } => archive::convert(ctx, &archive, &dest, &name, format),
        Op::ModifyArchive { archive, edit } => archive::modify_job(ctx, &archive, &edit),
        Op::TestArchive { archive } => archive::test_job(ctx, &archive),
        Op::RepairZip { archive, dest } => archive::repair_zip_job(ctx, &archive, &dest),
        Op::Par2 { path, action } => archive::par2_job(ctx, &path, action),
        Op::Undo(record) => undo::undo(ctx, record),
    }
}
