//! One download: what is asked for, which line carries which part, and what
//! happens when a line or the server does not do as said.
//!
//! A download has one thread that decides and one for each curl. The parts are
//! written in place into `<name>.part`; a part is owned by exactly one curl,
//! and one that is taken away cannot write any more.

use std::{
    collections::HashMap,
    fs::File,
    io,
    net::Ipv4Addr,
    os::{fd::AsRawFd, unix::fs::FileExt},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    time::{Duration, Instant},
};

use crate::{
    curl::{self, Fetch, Head, Headers, Running},
    lines::{Line, Lines},
    names,
};

/// What to download, and where to.
#[derive(Clone)]
pub struct Request {
    pub url: String,
    pub headers: Headers,
    pub folder: PathBuf,
    /// In place of the server's or the address's name.
    pub name: Option<String>,
    /// The size the caller was told; another one is another file, such as a
    /// page that asks to sign in.
    pub expect_size: Option<u64>,
    /// Refuse it unless it can be split, for a caller that downloads it better
    /// itself otherwise.
    pub only_parts: bool,
    /// Do not give the file its name until [`Download::release`].
    pub hold: bool,
}

impl Request {
    pub fn new(url: impl Into<String>, folder: PathBuf) -> Self {
        Self {
            url: url.into(),
            headers: Headers::default(),
            folder,
            name: None,
            expect_size: None,
            only_parts: false,
            hold: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Options {
    /// A part is not split below this.
    pub min_part: u64,
    pub per_line: usize,
    /// A part that gets nothing for this long is taken off its line.
    pub stall: Duration,
    /// The longest wait for a connection and the first byte.
    pub patience: Duration,
    /// Without any byte for this long, the download has failed.
    pub give_up: Duration,
    /// The pause before a line that failed is asked again, doubled each time.
    pub retry_first: Duration,
    pub retry_most: Duration,
    /// How often the lines are asked for.
    pub relook: Duration,
    /// How often the progress is told.
    pub tell: Duration,
    pub curl: PathBuf,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            min_part: 4 << 20,
            per_line: 2,
            stall: Duration::from_secs(8),
            patience: Duration::from_secs(12),
            give_up: Duration::from_secs(300),
            retry_first: Duration::from_secs(2),
            retry_most: Duration::from_secs(30),
            relook: Duration::from_secs(3),
            tell: Duration::from_millis(500),
            curl: curl::CURL.into(),
        }
    }
}

/// Why it did not work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    Address,
    NoAnswer,
    Http(u16),
    /// The server did not send what it said it has.
    Changed,
    OtherFile,
    /// No parts: the server, the size or the lines do not allow it.
    NoParts,
    NoSpace,
    Disk,
}

impl Trouble {
    /// Plain words for a person. No address is in them.
    pub fn words(self) -> String {
        match self {
            Self::Address => "This address cannot be downloaded".into(),
            Self::NoAnswer => "The server does not answer".into(),
            Self::Http(code) => format!("The server refused it ({code})"),
            Self::Changed => "The server sent something else".into(),
            Self::OtherFile => "The server gives this program another file".into(),
            Self::NoParts => "It cannot be downloaded in parts".into(),
            Self::NoSpace => "Not enough free space".into(),
            Self::Disk => "The file could not be written".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum State {
    #[default]
    Starting,
    Running,
    Paused,
    /// Every byte is there; waiting for [`Download::release`].
    Held,
    Done,
    /// Never begun: nothing was written.
    Refused(Trouble),
    Failed(Trouble),
    Cancelled,
}

impl State {
    pub fn is_over(self) -> bool {
        matches!(
            self,
            Self::Done | Self::Refused(_) | Self::Failed(_) | Self::Cancelled
        )
    }
}

#[derive(Debug, Clone, Default)]
pub struct Status {
    pub state: State,
    pub name: String,
    /// The finished file, once [`State::Done`].
    pub path: Option<PathBuf>,
    pub total: Option<u64>,
    pub done: u64,
    /// Bytes in a second.
    pub speed: u64,
    /// The lines that brought something in the last moments, by name.
    pub carried: Vec<String>,
    /// Pausing keeps what is there.
    pub resumable: bool,
}

impl Status {
    pub fn percent(&self) -> Option<u8> {
        let total = self.total.filter(|&t| t > 0)?;
        Some((self.done.min(total) as u128 * 100 / total as u128) as u8)
    }
}

#[derive(Default)]
struct Shared {
    status: Mutex<Status>,
    changed: Condvar,
}

/// A download that runs. Cheap to clone.
#[derive(Clone)]
pub struct Download {
    shared: Arc<Shared>,
    tx: Sender<Msg>,
}

impl Download {
    /// Begin. `notify` is called from the download's thread when the status
    /// changed, at most about twice a second, and not while nothing happens.
    pub fn start(
        request: Request,
        options: Options,
        lines: Lines,
        notify: impl FnMut(&Status) + Send + 'static,
    ) -> Self {
        let shared = Arc::new(Shared::default());
        let (tx, rx) = channel();
        let engine = Engine {
            request,
            options,
            lines,
            notify: Box::new(notify),
            shared: shared.clone(),
            work: Arc::default(),
            tx: tx.clone(),
            rx,
        };
        std::thread::spawn(move || engine.run());
        Self { shared, tx }
    }

    pub fn status(&self) -> Status {
        lock(&self.shared.status).clone()
    }

    pub fn pause(&self) {
        let _ = self.tx.send(Msg::Pause);
    }

    pub fn resume(&self) {
        let _ = self.tx.send(Msg::Resume);
    }

    /// Stop and remove what was written.
    pub fn cancel(&self) {
        let _ = self.tx.send(Msg::Cancel);
    }

    pub fn release(&self) {
        let _ = self.tx.send(Msg::Release);
    }

    /// Wait until `enough` says so, or until it is over.
    pub fn wait_until(&self, enough: impl Fn(&Status) -> bool) -> Status {
        let mut status = lock(&self.shared.status);
        while !enough(&status) && !status.state.is_over() {
            status = self
                .shared
                .changed
                .wait(status)
                .unwrap_or_else(PoisonError::into_inner);
        }
        status.clone()
    }

    pub fn wait(&self) -> Status {
        self.wait_until(|_| false)
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

enum Msg {
    Pause,
    Resume,
    Cancel,
    Release,
    Probed(Box<Result<Probe, Trouble>>),
    Ended(u64, Outcome),
}

/// The line a part goes over; `None` is whichever the computer takes.
type Route = Option<Ipv4Addr>;

/// One curl and the part of the file that is its own.
struct Slot {
    id: u64,
    route: Route,
    start: u64,
    pos: u64,
    /// `u64::MAX` when the size is not known.
    end: u64,
    pid: i32,
    /// Its curl has not been waited for, so `pid` is still its.
    running: bool,
    born: Instant,
    /// The last byte, or the start.
    heard: Instant,
}

#[derive(Default)]
struct Work {
    slots: Vec<Slot>,
    /// Bytes of the file that are written.
    done: u64,
    /// Bytes each route brought, ever.
    brought: HashMap<Route, u64>,
}

enum Outcome {
    Complete,
    Short,
    Refused(u16),
    /// Not what was promised.
    Lie,
    Disk(io::ErrorKind),
}

#[derive(Default)]
struct Health {
    fails: u32,
    refusals: u32,
    given_up: bool,
    retry_at: Option<Instant>,
    /// Bytes in a second, while it last carried.
    rate: f64,
    seen: u64,
    carried_at: Option<Instant>,
}

/// The first answer.
struct Probe {
    url: String,
    headers: Headers,
    head: Head,
    /// Kept when it is the whole file.
    body: Option<Running>,
}

impl Drop for Probe {
    fn drop(&mut self) {
        if let Some(mut body) = self.body.take() {
            body.stop();
            body.end();
        }
    }
}

/// Ask for the first byte, following redirects one at a time, so that a
/// cookie never goes to another server.
fn probe(request: &Request, options: &Options, route: Route) -> Result<Probe, Trouble> {
    let origin = curl::origin(&request.url);
    let mut url = request.url.clone();
    let mut headers = request.headers.clone();
    let mut range = Some((0, 0));
    for _ in 0..12 {
        curl::check_url(&url).map_err(|_| Trouble::Address)?;
        // Once gone elsewhere, it stays out, also on the way back.
        if curl::origin(&url) != origin {
            headers = headers.for_strangers();
        }
        let fetch = Fetch {
            url: &url,
            headers: &headers,
            range,
            if_range: None,
            from: route,
            patience: options.patience,
        };
        let mut running = fetch.start(&options.curl).map_err(|e| match e.kind() {
            io::ErrorKind::InvalidInput => Trouble::Address,
            _ => Trouble::NoAnswer,
        })?;
        let Some(head) = running.head() else {
            running.stop();
            running.end();
            return Err(Trouble::NoAnswer);
        };
        match head.status {
            200 | 206 => {
                let body = if head.status == 200 {
                    Some(running)
                } else {
                    running.stop();
                    running.end();
                    None
                };
                return Ok(Probe {
                    url,
                    headers,
                    head,
                    body,
                });
            }
            status => {
                // curl says where a redirect leads only when it ends by
                // itself, so its short body is read first.
                if (300..400).contains(&status) {
                    let mut buffer = [0; 4096];
                    for _ in 0..64 {
                        if !matches!(running.read(&mut buffer), Ok(1..)) {
                            break;
                        }
                    }
                }
                running.stop();
                let ended = running.end();
                match status {
                    301 | 302 | 303 | 307 | 308 => url = ended.to.ok_or(Trouble::Http(status))?,
                    // An empty file has no first byte.
                    416 if range.is_some() => range = None,
                    status => return Err(Trouble::Http(status)),
                }
            }
        }
    }
    Err(Trouble::NoAnswer)
}

/// What a part asks for and must get back.
struct Ask {
    url: String,
    headers: Headers,
    /// The total and the validator; `None` for a plain request.
    part: Option<(u64, String)>,
    from: u64,
    to: u64,
}

/// One curl: start it, check its answer, and write what comes into its part.
fn carry(
    id: u64,
    ask: Ask,
    body: Option<Running>,
    options: Options,
    route: Route,
    work: Arc<Mutex<Work>>,
    file: Arc<File>,
) -> Outcome {
    let checked = body.is_some();
    let started = match body {
        Some(running) => Ok(running),
        None => Fetch {
            url: &ask.url,
            headers: &ask.headers,
            range: ask.part.as_ref().map(|_| (ask.from, ask.to - 1)),
            if_range: ask.part.as_ref().map(|p| p.1.as_str()),
            from: route,
            patience: options.patience,
        }
        .start(&options.curl),
    };
    let Ok(mut running) = started else {
        return Outcome::Short;
    };
    {
        let mut work = lock(&work);
        match work.slots.iter_mut().find(|s| s.id == id) {
            Some(slot) => {
                slot.pid = running.id();
                slot.running = true;
            }
            // Taken away before it began.
            None => running.stop(),
        }
    }
    let mut wrong = None;
    if !checked {
        match running.head() {
            None => wrong = Some(Outcome::Short),
            Some(head) => {
                let fine = match &ask.part {
                    Some((total, validator)) => {
                        head.status == 206
                            && head.range == Some((ask.from, ask.to - 1, *total))
                            && head.validator() == Some(validator)
                            && !head.encoded
                    }
                    None => head.status == 200 && !head.encoded,
                };
                if !fine {
                    wrong = Some(match head.status {
                        200 | 206 | 412 | 416 => Outcome::Lie,
                        status => Outcome::Refused(status),
                    });
                }
            }
        }
    }
    let mut buffer = vec![0; 64 * 1024];
    let mut reached = false;
    while wrong.is_none() && !reached {
        let Ok(n @ 1..) = running.read(&mut buffer) else {
            break;
        };
        let mut work = lock(&work);
        let Work {
            slots,
            done,
            brought,
        } = &mut *work;
        let Some(slot) = slots.iter_mut().find(|s| s.id == id) else {
            break;
        };
        let n = (n as u64).min(slot.end - slot.pos);
        match file.write_all_at(&buffer[..n as usize], slot.pos) {
            Ok(()) => {
                slot.pos += n;
                slot.heard = Instant::now();
                *done += n;
                *brought.entry(route).or_default() += n;
                reached = slot.pos == slot.end;
            }
            Err(e) => wrong = Some(Outcome::Disk(e.kind())),
        }
    }
    let unknown_end = {
        let mut work = lock(&work);
        match work.slots.iter_mut().find(|s| s.id == id) {
            Some(slot) => {
                slot.running = false;
                slot.end == u64::MAX
            }
            None => false,
        }
    };
    if reached || wrong.is_some() {
        running.stop();
    }
    let ended = running.end();
    match wrong {
        Some(wrong) => wrong,
        None if reached || (unknown_end && ended.code == Some(0)) => Outcome::Complete,
        None => Outcome::Short,
    }
}

/// How the file is fetched.
#[derive(Clone)]
enum Mode {
    /// In parts, or one that can go on where it stopped.
    Parts { total: u64, validator: String },
    /// One request from the start to the end.
    Plain { total: Option<u64> },
}

struct Engine {
    request: Request,
    options: Options,
    lines: Lines,
    notify: Box<dyn FnMut(&Status) + Send>,
    shared: Arc<Shared>,
    work: Arc<Mutex<Work>>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
}

/// What the deciding thread keeps while bytes come.
struct Transfer {
    mode: Mode,
    url: String,
    headers: Headers,
    file: Arc<File>,
    /// Parts nobody has.
    pending: Vec<(u64, u64)>,
    lines: Vec<Line>,
    looked: Instant,
    health: HashMap<Route, Health>,
    next_id: u64,
    paused: bool,
    released: bool,
    /// No line ever got through, so it goes the usual way only.
    unreachable: bool,
    /// The last time a byte came.
    heard: Instant,
    seen_done: u64,
    /// Starts of a plain download from zero.
    restarts: u32,
    /// What ended the last request, to say if nothing works.
    last_trouble: Trouble,
    plain_done: bool,
}

const LOOK: Duration = Duration::from_millis(100);

impl Engine {
    fn set(&mut self, change: impl FnOnce(&mut Status)) {
        let status = {
            let mut status = lock(&self.shared.status);
            change(&mut status);
            status.clone()
        };
        self.shared.changed.notify_all();
        (self.notify)(&status);
    }

    fn end(&mut self, state: State) {
        self.set(|s| {
            s.state = state;
            s.speed = 0;
            s.carried.clear();
        });
    }

    fn run(mut self) {
        let name = self.request.name.clone();
        let shown = name.or_else(|| names::from_url(&self.request.url));
        self.set(|s| s.name = names::sanitize(&shown.unwrap_or_default()));
        let probe = match self.first_answer() {
            Ok(Some(probe)) => probe,
            Ok(None) => return self.end(State::Cancelled),
            Err(trouble) => return self.end(State::Refused(trouble)),
        };
        match self.prepare(probe) {
            Ok((mut transfer, part, body)) => {
                let state = self.transfer(&mut transfer, &part, body);
                if state != State::Done {
                    self.drop_all(&mut transfer);
                    let _ = std::fs::remove_file(&part);
                }
                self.end(state);
            }
            Err(trouble) => self.end(State::Refused(trouble)),
        }
    }

    /// `None` when cancelled meanwhile.
    fn first_answer(&mut self) -> Result<Option<Probe>, Trouble> {
        curl::check_url(&self.request.url).map_err(|_| Trouble::Address)?;
        let mut trouble = Trouble::NoAnswer;
        for attempt in 0..4 {
            // The usual way first, then each line by itself. One that is only
            // wanted in parts must be reached by the lines from the start.
            let lines = (self.lines)();
            let route = match attempt {
                0 if !self.request.only_parts => None,
                n => lines
                    .get((n + lines.len() - 1) % lines.len().max(1))
                    .map(|l| l.address),
            };
            let (request, options, tx) =
                (self.request.clone(), self.options.clone(), self.tx.clone());
            // Beside us, so that cancelling does not wait for a slow server.
            std::thread::spawn(move || {
                let _ = tx.send(Msg::Probed(Box::new(probe(&request, &options, route))));
            });
            loop {
                match self.rx.recv() {
                    Ok(Msg::Probed(answer)) => match *answer {
                        Ok(probe) => return Ok(Some(probe)),
                        Err(e) => {
                            trouble = e;
                            break;
                        }
                    },
                    Ok(Msg::Cancel) | Err(_) => return Ok(None),
                    Ok(_) => {}
                }
            }
            if !matches!(trouble, Trouble::NoAnswer | Trouble::Http(429 | 500..)) {
                break;
            }
            let wait = self.options.retry_first.saturating_mul(1 << attempt.min(4));
            if let Ok(Msg::Cancel) = self.rx.recv_timeout(wait.min(self.options.retry_most)) {
                return Ok(None);
            }
        }
        Err(trouble)
    }

    /// Decide how, and make the `.part` file.
    fn prepare(
        &mut self,
        mut probe: Probe,
    ) -> Result<(Transfer, PathBuf, Option<Running>), Trouble> {
        let head = probe.head.clone();
        if head.encoded {
            return Err(Trouble::Changed);
        }
        let mode = match (head.status, head.range, head.validator()) {
            (206, Some((0, 0, total)), Some(validator)) => Mode::Parts {
                total,
                validator: validator.to_owned(),
            },
            // Parts, but nothing to tell that they are of one file.
            (206, range, _) => Mode::Plain {
                total: range.map(|r| r.2),
            },
            _ => Mode::Plain { total: head.length },
        };
        let total = match &mode {
            Mode::Parts { total, .. } => Some(*total),
            Mode::Plain { total } => *total,
        };
        if self.request.expect_size.is_some() && total != self.request.expect_size {
            return Err(Trouble::OtherFile);
        }
        let lines = (self.lines)();
        if self.request.only_parts
            && !matches!(&mode, Mode::Parts { total, .. }
                if lines.len() >= 2 && *total >= 2 * self.options.min_part)
        {
            return Err(Trouble::NoParts);
        }
        let name = self
            .request
            .name
            .clone()
            .or_else(|| {
                head.disposition
                    .as_deref()
                    .and_then(names::from_disposition)
            })
            .or_else(|| names::from_url(&probe.url));
        let name = names::sanitize(&name.unwrap_or_default());
        if let Some(total) = total
            && free_space(&self.request.folder).map_err(|_| Trouble::Disk)? < total
        {
            return Err(Trouble::NoSpace);
        }
        let (file, part) =
            names::create_part(&self.request.folder, &name).map_err(|e| disk(e.kind()))?;
        if let Some(total) = total
            && let Err(e) = reserve(&file, total)
        {
            let _ = std::fs::remove_file(&part);
            return Err(disk(e.kind()));
        }
        let resumable = matches!(mode, Mode::Parts { .. });
        self.set(|s| {
            s.name = name;
            s.total = total;
            s.resumable = resumable;
            s.state = State::Running;
        });
        let body = probe.body.take();
        let transfer = Transfer {
            pending: match &mode {
                Mode::Parts { total, .. } if *total > 0 => vec![(0, *total)],
                _ => Vec::new(),
            },
            mode,
            url: std::mem::take(&mut probe.url),
            headers: std::mem::take(&mut probe.headers),
            file: Arc::new(file),
            lines,
            looked: Instant::now(),
            health: HashMap::new(),
            next_id: 0,
            paused: false,
            released: !self.request.hold,
            unreachable: false,
            heard: Instant::now(),
            seen_done: 0,
            restarts: 0,
            last_trouble: Trouble::NoAnswer,
            plain_done: false,
        };
        Ok((transfer, part, body))
    }

    fn transfer(&mut self, t: &mut Transfer, part: &Path, mut body: Option<Running>) -> State {
        // Only a plain download comes with the server's first answer.
        if let Some(running) = body.take() {
            self.start_plain(t, Some(running));
        }
        let mut told = Instant::now();
        let mut told_done = 0;
        loop {
            let message = if t.paused {
                self.rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
            } else {
                self.rx.recv_timeout(LOOK)
            };
            match message {
                Ok(Msg::Cancel) | Err(RecvTimeoutError::Disconnected) => return State::Cancelled,
                Ok(Msg::Release) => t.released = true,
                Ok(Msg::Pause) if !t.paused => {
                    t.paused = true;
                    self.drop_all(t);
                    if matches!(t.mode, Mode::Plain { .. }) && !t.plain_done {
                        reset(t, &self.work);
                    }
                    let done = lock(&self.work).done;
                    self.set(|s| {
                        s.state = State::Paused;
                        s.done = done;
                        s.speed = 0;
                        s.carried.clear();
                    });
                }
                Ok(Msg::Resume) if t.paused => {
                    t.unreachable = false;
                    t.paused = false;
                    t.heard = Instant::now();
                    t.health.clear();
                    self.set(|s| s.state = State::Running);
                }
                Ok(Msg::Ended(id, outcome)) => {
                    if let Some(state) = self.ended(t, id, outcome) {
                        return state;
                    }
                }
                _ => {}
            }
            if t.paused {
                continue;
            }
            if t.looked.elapsed() >= self.options.relook {
                t.looked = Instant::now();
                self.look_at_lines(t);
            }
            if let Some(state) = self.take_stalled(t) {
                return state;
            }

            let (idle, done) = {
                let work = lock(&self.work);
                (work.slots.is_empty(), work.done)
            };
            if done != t.seen_done {
                t.seen_done = done;
                t.heard = Instant::now();
            }
            let complete = match t.mode {
                Mode::Parts { total, .. } => idle && t.pending.is_empty() && done == total,
                Mode::Plain { .. } => t.plain_done,
            };
            if complete {
                // Begun again in one request, a server may have sent something
                // else, such as a page that asks to sign in.
                if self.request.expect_size.is_some_and(|size| size != done) {
                    return State::Failed(Trouble::OtherFile);
                }
                if !t.released {
                    self.set(|s| {
                        s.state = State::Held;
                        s.done = done;
                        s.speed = 0;
                        s.carried.clear();
                    });
                    loop {
                        match self.rx.recv() {
                            Ok(Msg::Release) => break,
                            Ok(Msg::Cancel) | Err(_) => return State::Cancelled,
                            Ok(_) => {}
                        }
                    }
                }
                return self.finish(t, part, done);
            }
            if t.heard.elapsed() >= self.options.give_up {
                return State::Failed(t.last_trouble);
            }
            match t.mode {
                Mode::Parts { .. } => {
                    if let Some(state) = self.assign(t) {
                        return state;
                    }
                }
                Mode::Plain { .. } => {
                    let wait = t.health.get(&None).and_then(|h| h.retry_at);
                    if idle && wait.is_none_or(|at| at <= Instant::now()) {
                        self.start_plain(t, None);
                    }
                }
            }
            if told.elapsed() >= self.options.tell {
                let seconds = told.elapsed().as_secs_f64();
                told = Instant::now();
                self.tell(t, told_done, seconds);
                told_done = done;
            }
        }
    }

    /// The status, only when something in it changed.
    fn tell(&mut self, t: &mut Transfer, before: u64, seconds: f64) {
        let (done, brought) = {
            let work = lock(&self.work);
            (work.done, work.brought.clone())
        };
        let now = Instant::now();
        for (route, bytes) in brought {
            let health = t.health.entry(route).or_default();
            let new = bytes.saturating_sub(health.seen) as f64 / seconds;
            health.seen = bytes;
            if new > 0.0 {
                health.rate = new.max((health.rate + new) / 2.0);
                health.carried_at = Some(now);
            }
        }
        let carried: Vec<String> = t
            .lines
            .iter()
            .filter(|l| {
                t.health
                    .get(&Some(l.address))
                    .and_then(|h| h.carried_at)
                    .is_some_and(|at| now - at < Duration::from_secs(2))
            })
            .map(|l| l.title.clone())
            .collect();
        let speed = (done.saturating_sub(before) as f64 / seconds) as u64;
        let old = lock(&self.shared.status).clone();
        if (old.done, old.speed, &old.carried) != (done, speed, &carried) {
            self.set(|s| {
                s.done = done;
                s.speed = speed;
                s.carried = carried;
            });
        }
    }

    fn finish(&mut self, t: &Transfer, part: &Path, done: u64) -> State {
        // On the disk before it gets its name.
        let name = lock(&self.shared.status).name.clone();
        let named = t
            .file
            .set_len(done)
            .and_then(|()| t.file.sync_all())
            .and_then(|()| names::finish(part, &self.request.folder, &name));
        match named {
            Ok(path) => {
                self.set(|s| {
                    s.name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    s.path = Some(path);
                    s.total = Some(done);
                    s.done = done;
                });
                State::Done
            }
            Err(e) => State::Failed(disk(e.kind())),
        }
    }

    /// The lines this moment: several parts beside each other over each of
    /// Boost's, or one request the usual way.
    fn routes(&self, t: &Transfer) -> (Vec<Route>, usize) {
        if t.lines.len() >= 2 && !t.unreachable {
            let lines = t.lines.iter().map(|l| Some(l.address)).collect();
            (lines, self.options.per_line)
        } else {
            (vec![None], 1)
        }
    }

    fn look_at_lines(&mut self, t: &mut Transfer) {
        t.lines = (self.lines)();
        if matches!(t.mode, Mode::Plain { .. }) {
            return;
        }
        let (routes, _) = self.routes(t);
        let gone: Vec<u64> = lock(&self.work)
            .slots
            .iter()
            .filter(|s| !routes.contains(&s.route))
            .map(|s| s.id)
            .collect();
        for id in gone {
            self.take(t, id);
        }
    }

    /// Stop a slot's curl; what it had not brought is free again.
    fn take(&mut self, t: &mut Transfer, id: u64) -> Option<Slot> {
        let mut work = lock(&self.work);
        let at = work.slots.iter().position(|s| s.id == id)?;
        let slot = work.slots.swap_remove(at);
        kill(&slot);
        if matches!(t.mode, Mode::Parts { .. }) && slot.pos < slot.end {
            t.pending.push((slot.pos, slot.end));
        }
        Some(slot)
    }

    fn drop_all(&mut self, t: &mut Transfer) {
        let ids: Vec<u64> = lock(&self.work).slots.iter().map(|s| s.id).collect();
        for id in ids {
            self.take(t, id);
        }
    }

    fn take_stalled(&mut self, t: &mut Transfer) -> Option<State> {
        let stalled: Vec<u64> = lock(&self.work)
            .slots
            .iter()
            .filter(|s| {
                let most = if s.pos == s.start {
                    self.options.patience
                } else {
                    self.options.stall
                };
                s.heard.elapsed() >= most
            })
            .map(|s| s.id)
            .collect();
        for id in stalled {
            if let Some(slot) = self.take(t, id) {
                t.last_trouble = Trouble::NoAnswer;
                self.failed(t, slot.route);
                if matches!(t.mode, Mode::Plain { .. })
                    && let Some(state) = self.restart_plain(t)
                {
                    return Some(state);
                }
            }
        }
        None
    }

    /// A route is asked again later, and later each time.
    fn failed(&self, t: &mut Transfer, route: Route) {
        let health = t.health.entry(route).or_default();
        health.fails += 1;
        let wait = self
            .options
            .retry_first
            .saturating_mul(1 << (health.fails - 1).min(8));
        health.retry_at = Some(Instant::now() + wait.min(self.options.retry_most));
    }

    /// `Some` ends the download.
    fn ended(&mut self, t: &mut Transfer, id: u64, outcome: Outcome) -> Option<State> {
        // One that was taken away has nothing to say.
        let slot = {
            let mut work = lock(&self.work);
            let at = work.slots.iter().position(|s| s.id == id)?;
            work.slots.swap_remove(at)
        };
        let route = slot.route;
        let plain = matches!(t.mode, Mode::Plain { .. });
        if !plain && slot.pos < slot.end {
            t.pending.push((slot.pos, slot.end));
        }
        match outcome {
            Outcome::Complete => {
                let health = t.health.entry(route).or_default();
                (health.fails, health.refusals) = (0, 0);
                t.plain_done = plain;
                None
            }
            Outcome::Short => {
                t.last_trouble = Trouble::NoAnswer;
                // One that brought a fair piece is asked again at once.
                if slot.pos - slot.start >= self.options.min_part.min(64 << 10) && !plain {
                    t.health.entry(route).or_default().fails = 0;
                } else {
                    self.failed(t, route);
                }
                if plain {
                    return self.restart_plain(t);
                }
                None
            }
            Outcome::Refused(code) => {
                t.last_trouble = Trouble::Http(code);
                self.failed(t, route);
                let health = t.health.entry(route).or_default();
                health.refusals += 1;
                health.given_up = health.refusals >= 5;
                if plain {
                    return self.restart_plain(t);
                }
                None
            }
            Outcome::Lie if plain => {
                t.last_trouble = Trouble::Changed;
                self.failed(t, route);
                self.restart_plain(t)
            }
            Outcome::Lie => self.go_plain(t),
            Outcome::Disk(kind) => Some(State::Failed(disk(kind))),
        }
    }

    /// The parts do not fit together: all of it again, in one request.
    fn go_plain(&mut self, t: &mut Transfer) -> Option<State> {
        self.drop_all(t);
        t.pending.clear();
        // The new one may be another version, with another size.
        t.mode = Mode::Plain { total: None };
        t.health.clear();
        t.heard = Instant::now();
        reset(t, &self.work);
        self.set(|s| {
            s.done = 0;
            s.resumable = false;
            s.total = None;
        });
        None
    }

    fn restart_plain(&mut self, t: &mut Transfer) -> Option<State> {
        t.restarts += 1;
        if t.restarts > 4 {
            return Some(State::Failed(t.last_trouble));
        }
        reset(t, &self.work);
        self.set(|s| s.done = 0);
        None
    }

    fn spawn(&mut self, t: &mut Transfer, route: Route, from: u64, to: u64, body: Option<Running>) {
        t.next_id += 1;
        let id = t.next_id;
        let now = Instant::now();
        lock(&self.work).slots.push(Slot {
            id,
            route,
            start: from,
            pos: from,
            end: to,
            pid: 0,
            running: false,
            born: now,
            heard: now,
        });
        let ask = Ask {
            url: t.url.clone(),
            headers: t.headers.clone(),
            part: match &t.mode {
                Mode::Parts { total, validator } => Some((*total, validator.clone())),
                Mode::Plain { .. } => None,
            },
            from,
            to,
        };
        let (options, work, file, tx) = (
            self.options.clone(),
            self.work.clone(),
            t.file.clone(),
            self.tx.clone(),
        );
        std::thread::spawn(move || {
            let outcome = carry(id, ask, body, options, route, work, file);
            let _ = tx.send(Msg::Ended(id, outcome));
        });
    }

    fn start_plain(&mut self, t: &mut Transfer, body: Option<Running>) {
        // A new request may be of a new version; its own length counts, and
        // curl says when it was cut short.
        let end = match t.mode {
            Mode::Plain { total } if body.is_some() => total.unwrap_or(u64::MAX),
            _ => u64::MAX,
        };
        // An empty file is complete as it is.
        if end == 0 {
            if let Some(mut running) = body {
                running.stop();
                running.end();
            }
            t.plain_done = true;
            return;
        }
        self.spawn(t, None, 0, end, body);
    }

    /// Give work to every line that has room: a free part, or half of the one
    /// that will take longest, or all of a much slower one's.
    fn assign(&mut self, t: &mut Transfer) -> Option<State> {
        // A server only the usual way reaches: one with IPv6 alone, or one
        // at home. Waiting for the lines would not help.
        if !t.unreachable && t.lines.len() >= 2 {
            let brought = lock(&self.work).brought.keys().any(Option::is_some);
            let failed = |l: &Line| t.health.get(&Some(l.address)).is_some_and(|h| h.fails >= 2);
            t.unreachable = !brought && t.lines.iter().all(failed);
        }
        let (routes, per_line) = self.routes(t);
        if routes
            .iter()
            .all(|r| t.health.get(r).is_some_and(|h| h.given_up))
        {
            return if t.lines.len() >= 2 {
                self.go_plain(t)
            } else {
                Some(State::Failed(t.last_trouble))
            };
        }
        loop {
            let mut gave = false;
            for &route in &routes {
                let now = Instant::now();
                let health = t.health.entry(route).or_default();
                let waiting = health.given_up || health.retry_at.is_some_and(|at| at > now);
                // One that just failed is tried with one request.
                let room = if health.fails > 0 { 1 } else { per_line };
                let mine = health.rate;
                let busy = lock(&self.work)
                    .slots
                    .iter()
                    .filter(|s| s.route == route)
                    .count();
                if waiting || busy >= room {
                    continue;
                }
                let part = largest(&mut t.pending).or_else(|| self.steal(t, route, mine));
                if let Some((from, to)) = part {
                    self.spawn(t, route, from, to, None);
                    gave = true;
                }
            }
            if !gave {
                return None;
            }
        }
    }

    /// A part off a busy slot, for `route`, which brings `mine` a second.
    fn steal(&mut self, t: &mut Transfer, route: Route, mine: f64) -> Option<(u64, u64)> {
        let mut work = lock(&self.work);
        // How long each still needs. Unknown rates are alike; one that has
        // had a second and brought nothing needs for ever.
        let left = |s: &Slot| {
            let age = s.born.elapsed().as_secs_f64();
            let rate = if age < 1.0 {
                t.health.get(&s.route).map_or(0.0, |h| h.rate).max(1.0)
            } else {
                ((s.pos - s.start) as f64 / age).max(0.001)
            };
            (s.end - s.pos) as f64 / rate
        };
        let longest = |a: &&mut Slot, b: &&mut Slot| left(a).total_cmp(&left(b));
        let least = 2 * self.options.min_part;
        if let Some(slot) = work
            .slots
            .iter_mut()
            .filter(|s| s.end - s.pos >= least)
            .max_by(longest)
        {
            let middle = slot.pos + (slot.end - slot.pos) / 2;
            let part = (middle, slot.end);
            slot.end = middle;
            return Some(part);
        }
        // Too small to halve: all of it, if this line is much quicker.
        let slot = work
            .slots
            .iter_mut()
            .filter(|s| s.route != route && s.born.elapsed() >= Duration::from_millis(1500))
            .max_by(longest)?;
        let needs = left(slot);
        if mine <= 0.0 || needs < 1.5 || 3.0 * (slot.end - slot.pos) as f64 / mine >= needs {
            return None;
        }
        let id = slot.id;
        let at = work.slots.iter().position(|s| s.id == id)?;
        let slot = work.slots.swap_remove(at);
        kill(&slot);
        Some((slot.pos, slot.end))
    }
}

fn largest(pending: &mut Vec<(u64, u64)>) -> Option<(u64, u64)> {
    let at = (0..pending.len()).max_by_key(|&i| pending[i].1 - pending[i].0)?;
    Some(pending.swap_remove(at))
}

/// Forget what was written, to start from zero.
fn reset(t: &mut Transfer, work: &Mutex<Work>) {
    lock(work).done = 0;
    t.seen_done = 0;
    t.plain_done = false;
    let _ = t.file.set_len(0);
}

/// Called with the lock on the slots held, or on a slot taken from them under
/// it: its thread waits for that lock before it waits for the curl.
fn kill(slot: &Slot) {
    if slot.running && slot.pid > 0 {
        // SAFETY: a signal to our own child, which has not been waited for.
        unsafe { libc::kill(slot.pid, libc::SIGKILL) };
    }
}

fn disk(kind: io::ErrorKind) -> Trouble {
    match kind {
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => Trouble::NoSpace,
        _ => Trouble::Disk,
    }
}

/// Bytes a person may still write in `folder`.
fn free_space(folder: &Path) -> io::Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(folder.as_os_str().as_bytes())?;
    // SAFETY: a NUL-terminated path and a structure of the right size.
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(path.as_ptr(), &mut stat) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(stat.f_bavail.saturating_mul(stat.f_frsize))
}

/// Set the room aside, where the file system can.
fn reserve(file: &File, size: u64) -> io::Result<()> {
    let Ok(length) = libc::off_t::try_from(size) else {
        return Err(io::ErrorKind::StorageFull.into());
    };
    if length == 0 {
        return Ok(());
    }
    // SAFETY: an open file of ours.
    if unsafe { libc::fallocate(file.as_raw_fd(), 0, 0, length) } == 0 {
        return Ok(());
    }
    match io::Error::last_os_error() {
        e if e.raw_os_error() == Some(libc::EOPNOTSUPP) => file.set_len(size),
        e => Err(e),
    }
}
