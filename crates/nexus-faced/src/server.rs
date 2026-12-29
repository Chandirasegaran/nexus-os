//! The socket. Who asks is taken from the socket, never from the request: a
//! user reaches only their own account, root any, the login screen may only ask
//! whether to look.

use crate::{
    Cameras, Installed, Model, Models,
    engine::{self, Limits},
    face::{Camera, Event, REQUEST_LIMIT, Verdict},
    store::{LOOKS, Record, Store},
};
use std::{
    collections::HashMap,
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::net::{UnixListener, UnixStream},
    },
    path::PathBuf,
    sync::{
        Arc, Mutex, TryLockError,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

/// Failures before only the password works.
pub const TRIES: u32 = 3;
/// How long "Try it now" works after setting up.
const TRYING: Duration = Duration::from_secs(120);
/// How long a camera is shown before the person chooses.
const SHOWING: Duration = Duration::from_secs(180);
/// Connections handled at once; more are turned away.
const AT_ONCE: usize = 8;

pub const ENROL: &str = "org.nexusos.face.enroll";
pub const ADMIN: &str = "org.nexusos.face.admin";

/// Asks the person at the screen for their password, in the password window.
pub trait Authority: Send + Sync {
    /// `gone` says that the asker has given up.
    fn allows(&self, peer: &UnixStream, uid: u32, action: &str, gone: &dyn Fn() -> bool) -> bool;
}

/// When the password of an account was last used since the computer started.
pub trait Passwords: Send + Sync {
    /// `None`: not since start-up, the account is locked, or nobody knows.
    fn used(&self, name: &str) -> Option<u64>;
}

/// A model that is in memory while this lives. Freed memory goes back to the
/// system at once: at rest the service holds next to nothing.
struct Loaded(Option<Box<dyn Model>>);

impl Loaded {
    fn get(&self) -> &dyn Model {
        self.0.as_deref().expect("held until dropped")
    }
}

impl Drop for Loaded {
    fn drop(&mut self) {
        self.0 = None;
        // SAFETY: only hands free memory of this process back to the system.
        unsafe { libc::malloc_trim(0) };
    }
}

pub struct Service {
    pub store: Store,
    /// Where it is noted whose pictures are being taken, for the camera mark.
    pub marker: PathBuf,
    pub passwd: PathBuf,
    pub cameras: Box<dyn Cameras>,
    pub models: Box<dyn Models>,
    pub authority: Box<dyn Authority>,
    pub passwords: Box<dyn Passwords>,
    pub limits: Limits,
    /// One user of the camera at a time.
    pub camera: Mutex<()>,
    /// Held over every read-and-write of a record.
    pub records: Mutex<()>,
    pub trying: Mutex<HashMap<u32, Instant>>,
    /// How the last look for each account ended.
    pub last: Mutex<HashMap<u32, Verdict>>,
}

/// The mark in the top bar, up while this lives.
struct Mark(PathBuf);

impl Mark {
    fn new(file: PathBuf, uid: u32) -> Self {
        if std::fs::write(&file, uid.to_string()).is_ok() {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644));
        }
        Self(file)
    }
}

impl Drop for Mark {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Unlock,
    Admin,
}

fn entry(passwd: &str, name: &str) -> Option<u32> {
    passwd.lines().find_map(|line| {
        let mut f = line.split(':');
        (f.next()? == name).then(|| f.nth(1)?.parse::<u32>().ok())?
    })
}

/// What the set-up window asks for once the password was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Order {
    /// Learn with this camera.
    Go(usize),
    /// Show what this camera sees.
    Test(usize),
}

/// The next order, waited for a few minutes at most.
fn order(mut stream: &UnixStream) -> Option<Order> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(300)));
    let mut said = Vec::new();
    let mut byte = [0; 1];
    while said.last() != Some(&b'\n') {
        if said.len() >= 16 {
            return None;
        }
        stream.read_exact(&mut byte).ok()?;
        said.push(byte[0]);
    }
    let (what, number) = std::str::from_utf8(&said).ok()?.trim_end().split_once(' ')?;
    let number = number.parse().ok()?;
    match what {
        "go" => Some(Order::Go(number)),
        "test" => Some(Order::Test(number)),
        _ => None,
    }
}

/// Whether the asker said something new, or has hung up.
fn waiting(stream: &UnixStream) -> bool {
    let mut p = libc::pollfd {
        fd: stream.as_raw_fd(),
        events: libc::POLLIN | libc::POLLRDHUP,
        revents: 0,
    };
    // SAFETY: one descriptor, no waiting.
    unsafe { libc::poll(&mut p, 1, 0) > 0 }
}

/// Whether the asker has hung up.
pub fn hung_up(stream: &UnixStream) -> bool {
    let mut p = libc::pollfd {
        fd: stream.as_raw_fd(),
        events: libc::POLLRDHUP,
        revents: 0,
    };
    // SAFETY: one descriptor, no waiting.
    let n = unsafe { libc::poll(&mut p, 1, 0) };
    n > 0 && p.revents & (libc::POLLRDHUP | libc::POLLHUP | libc::POLLERR) != 0
}

fn say(mut stream: &UnixStream, line: &str) -> bool {
    stream.write_all(format!("{line}\n").as_bytes()).is_ok()
}

fn tell(mut stream: &UnixStream, event: &Event) -> bool {
    match event {
        Event::Allowed => say(stream, "allowed"),
        Event::Hint(h) => say(stream, &format!("hint {}", h.word())),
        Event::Progress(p) => say(stream, &format!("progress {p}")),
        Event::Picture { width, height, pixels } => {
            say(stream, &format!("frame {width} {height}")) && stream.write_all(pixels).is_ok()
        }
        Event::Done => say(stream, "done"),
        Event::Failed(why) => say(stream, &format!("failed {why}")),
    }
}

impl Service {
    fn camera_kind(&self) -> Camera {
        match self.models.installed() {
            Installed::No => Camera::None,
            Installed::Yes(_) => self.cameras.kind(),
            // Said only where there is a camera to use.
            Installed::Damaged => match self.cameras.kind() {
                Camera::None => Camera::None,
                _ => Camera::Damaged,
            },
        }
    }

    /// The model, for one look. Dropped with what is returned.
    fn model(&self) -> Option<Loaded> {
        match self.models.load() {
            Ok(model) => Some(Loaded(Some(model))),
            Err(why) => {
                eprintln!("nexus-faced: face unlock is off: {why}");
                None
            }
        }
    }

    /// The record of this account, if it still fits the computer.
    fn record(&self, uid: u32, name: &str) -> Option<Record> {
        let Installed::Yes(model) = self.models.installed() else {
            return None;
        };
        self.store.read(uid).filter(|r| {
            r.name == name && r.model == model && self.cameras.has(&r.camera)
        })
    }

    /// The record when an attempt may be made now, or why not. Failures are
    /// forgotten only when the password was used after them.
    fn allowed(&self, uid: u32, name: &str, purpose: Purpose) -> Result<Record, Verdict> {
        if self.camera_kind() != Camera::Infrared {
            return Err(Verdict::Off);
        }
        let mut record = self.record(uid, name).ok_or(Verdict::Off)?;
        if purpose == Purpose::Admin && !record.admin {
            return Err(Verdict::Off);
        }
        let used = self.passwords.used(name).ok_or(Verdict::PasswordFirst)?;
        if record.stamp != used {
            record.stamp = used;
            record.fails = 0;
        }
        if record.fails >= TRIES {
            return Err(Verdict::Locked);
        }
        Ok(record)
    }

    fn verify(&self, stream: &UnixStream, uid: u32, name: &str, purpose: Purpose) -> Verdict {
        let _camera = match self.camera.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
            Err(TryLockError::WouldBlock) => return Verdict::Busy,
        };
        // Asked first, so that nothing is loaded for a look that may not be.
        {
            let Ok(_records) = self.records.lock() else {
                return Verdict::Off;
            };
            if let Err(why) = self.allowed(uid, name, purpose) {
                return why;
            }
        }
        // Before the try is counted: a model that cannot be read costs none.
        let Some(model) = self.model() else {
            return Verdict::Off;
        };
        // Counted before the camera opens: ending this service gives no free try.
        let (looks, camera) = {
            let Ok(_records) = self.records.lock() else {
                return Verdict::Off;
            };
            let mut record = match self.allowed(uid, name, purpose) {
                Ok(r) => r,
                Err(why) => return why,
            };
            record.fails += 1;
            if self.store.write(uid, &record).is_err() {
                return Verdict::Off;
            }
            (record.looks, record.camera)
        };
        let outcome = {
            let _mark = Mark::new(self.marker.clone(), uid);
            engine::attempt(self.cameras.open(&camera), model.get(), &looks, self.limits, &|| {
                hung_up(stream)
            })
        };
        let Ok(_records) = self.records.lock() else {
            return Verdict::No;
        };
        // Removed or learned anew meanwhile: the answer is for nobody.
        let Some(mut record) = self.record(uid, name).filter(|r| r.looks == looks) else {
            return Verdict::Off;
        };
        match outcome.verdict {
            Verdict::Yes => record.fails = 0,
            _ if !outcome.judged => record.fails = record.fails.saturating_sub(1),
            _ => {}
        }
        if self.store.write(uid, &record).is_err() {
            return Verdict::No;
        }
        let verdict = match outcome.verdict {
            Verdict::No if record.fails >= TRIES => Verdict::Locked,
            other => other,
        };
        if let Ok(mut last) = self.last.lock() {
            last.insert(uid, verdict);
        }
        verdict
    }

    /// "Try it now": only just after setting up, and it counts nothing.
    fn try_it(&self, stream: &UnixStream, uid: u32, name: &str) -> Verdict {
        let fresh = self
            .trying
            .lock()
            .is_ok_and(|t| t.get(&uid).is_some_and(|at| at.elapsed() < TRYING));
        let (Ok(_camera), Some(record), true) = (self.camera.try_lock(), self.record(uid, name), fresh)
        else {
            return Verdict::Off;
        };
        let Some(model) = self.model() else {
            return Verdict::Off;
        };
        let _mark = Mark::new(self.marker.clone(), uid);
        let camera = self.cameras.open(&record.camera);
        engine::attempt(camera, model.get(), &record.looks, self.limits, &|| hung_up(stream))
        .verdict
    }

    fn enrol(&self, stream: &UnixStream, uid: u32, name: &str, add: bool) -> Result<(), &'static str> {
        if self.camera_kind() != Camera::Infrared {
            return Err("camera");
        }
        // The password first, so that nobody at an open computer adds a face.
        if !self.authority.allows(stream, uid, ENROL, &|| hung_up(stream)) {
            return Err("password");
        }
        // Allowed for this connection alone; nothing is looked at until the
        // person at it says so.
        if !tell(stream, &Event::Allowed) {
            return Err("cancelled");
        }
        let lenses = self.cameras.list();
        let of = |number: usize| lenses.get(number).filter(|l| l.infrared).ok_or("camera");
        let camera = loop {
            match order(stream).ok_or("cancelled")? {
                // More looks go to the camera that has the others.
                Order::Go(_) if add => break String::new(),
                Order::Go(number) => break of(number)?.id.clone(),
                Order::Test(number) => self.show(stream, uid, &of(number)?.id)?,
            }
        };
        let _camera = self.camera.try_lock().map_err(|_| "busy")?;
        // Loaded only now: not while the password window waits.
        let model = self.model().ok_or("model")?;
        let old = self.record(uid, name);
        if add && old.is_none() {
            return Err("nothing");
        }
        let camera = old.as_ref().filter(|_| add).map_or(camera, |r| r.camera.clone());
        let before = old.as_ref().filter(|_| add).map_or(&[][..], |r| &r.looks[..]);
        let new = {
            let _mark = Mark::new(self.marker.clone(), uid);
            engine::enrol(self.cameras.open(&camera), model.get(), before, self.limits, &mut |e| {
                !hung_up(stream) && tell(stream, &e)
            })?
        };
        if hung_up(stream) {
            return Err("cancelled");
        }
        let Ok(_records) = self.records.lock() else {
            return Err("store");
        };
        let mut looks = before.to_vec();
        looks.extend(new);
        // The oldest go first.
        let extra = looks.len().saturating_sub(LOOKS);
        looks.drain(..extra);
        let record = Record {
            name: name.to_owned(),
            camera,
            model: model.get().id(),
            // Off at first, and off again after a new set-up.
            admin: old.as_ref().is_some_and(|r| add && r.admin),
            fails: 0,
            stamp: self.passwords.used(name).unwrap_or(0),
            looks,
        };
        self.store.write(uid, &record).map_err(|_| "store")?;
        if let Ok(mut trying) = self.trying.lock() {
            trying.insert(uid, Instant::now());
        }
        Ok(())
    }

    /// What a camera sees, until the window says something else.
    fn show(&self, stream: &UnixStream, uid: u32, camera: &str) -> Result<(), &'static str> {
        let _camera = self.camera.try_lock().map_err(|_| "busy")?;
        let model = self.model().ok_or("model")?;
        let _mark = Mark::new(self.marker.clone(), uid);
        engine::show(self.cameras.open(camera), model.get(), SHOWING, &mut |e| {
            !waiting(stream) && tell(stream, &e)
        })
    }

    /// For a developer, as root: the numbers of what the camera sees now,
    /// against the face kept for this account. It opens nothing.
    fn measure(&self, stream: &UnixStream, uid: u32, name: &str) -> Result<(), &'static str> {
        let _camera = self.camera.try_lock().map_err(|_| "busy")?;
        let record = self.record(uid, name).ok_or("nothing")?;
        let model = self.model().ok_or("model")?;
        let _mark = Mark::new(self.marker.clone(), uid);
        let camera = self.cameras.open(&record.camera);
        engine::measure(camera, model.get(), &record.looks, &mut |line| {
            !hung_up(stream) && say(stream, line)
        })
    }

    fn set_admin(&self, stream: &UnixStream, uid: u32, name: &str, on: bool) -> bool {
        if self.record(uid, name).is_none() {
            return false;
        }
        if on && !self.authority.allows(stream, uid, ADMIN, &|| hung_up(stream)) {
            return false;
        }
        let Ok(_records) = self.records.lock() else {
            return false;
        };
        self.record(uid, name).is_some_and(|mut r| {
            r.admin = on;
            self.store.write(uid, &r).is_ok()
        })
    }

    /// Answer one request of the account `peer`.
    pub fn answer(&self, stream: &UnixStream, peer: u32, words: &[&str]) {
        let (Some(&verb), Some(&name)) = (words.first(), words.get(1)) else {
            say(stream, "denied");
            return;
        };
        let passwd = std::fs::read_to_string(&self.passwd).unwrap_or_default();
        let greeter = verb == "offer" && entry(&passwd, "_greetd") == Some(peer);
        let Some(uid) = entry(&passwd, name).filter(|&uid| peer == 0 || peer == uid || greeter)
        else {
            say(stream, "denied");
            return;
        };
        let rest = &words[2..];
        match (verb, rest) {
            ("status", []) => {
                let camera = self.camera_kind();
                let record = self.record(uid, name);
                let word = match camera {
                    Camera::None => "none",
                    Camera::Ordinary => "ordinary",
                    Camera::Infrared => "infrared",
                    Camera::Damaged => "damaged",
                };
                let bit = |on| u8::from(camera == Camera::Infrared && on);
                say(
                    stream,
                    &format!(
                        "status {word} {} {}",
                        bit(record.is_some()),
                        bit(record.is_some_and(|r| r.admin))
                    ),
                );
            }
            ("cameras", []) => {
                if self.camera_kind() != Camera::Infrared {
                    return;
                }
                for (number, lens) in self.cameras.list().iter().enumerate() {
                    let kind = if lens.infrared { "infrared" } else { "ordinary" };
                    say(stream, &format!("camera {number} {kind} {}", lens.name));
                }
            }
            ("offer", []) => {
                let yes = self.allowed(uid, name, Purpose::Unlock).is_ok();
                say(stream, if yes { "yes" } else { "no" });
            }
            // How the last look ended; "off" when there was none.
            ("last", []) => {
                let last = self.last.lock().ok().and_then(|l| l.get(&uid).copied());
                say(stream, last.unwrap_or(Verdict::Off).word());
            }
            ("verify", ["unlock"]) => {
                say(stream, self.verify(stream, uid, name, Purpose::Unlock).word());
            }
            // Only the password window's PAM, which runs as root.
            ("verify", ["admin"]) if peer == 0 => {
                say(stream, self.verify(stream, uid, name, Purpose::Admin).word());
            }
            // Never asked by any program of ours.
            ("measure", []) if peer == 0 => {
                if let Err(why) = self.measure(stream, uid, name) {
                    say(stream, &format!("failed {why}"));
                }
            }
            ("try", []) => {
                say(stream, self.try_it(stream, uid, name).word());
            }
            ("enrol", [how @ ("new" | "add")]) => {
                let event = match self.enrol(stream, uid, name, *how == "add") {
                    Ok(()) => Event::Done,
                    Err(why) => Event::Failed(why.into()),
                };
                tell(stream, &event);
            }
            // Deleting asks nothing: it only takes a way in away.
            ("remove", []) => {
                let gone = self.records.lock().is_ok_and(|_r| self.store.remove(uid).is_ok());
                say(stream, if gone { "ok" } else { "denied" });
            }
            ("admin", [on @ ("0" | "1")]) => {
                let done = self.set_admin(stream, uid, name, *on == "1");
                say(stream, if done { "ok" } else { "denied" });
            }
            _ => {
                say(stream, "denied");
            }
        }
    }

    fn serve(&self, stream: UnixStream) {
        let Some(peer) = peer_uid(&stream) else {
            return;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        // A window that does not read must not hold the camera.
        let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
        let mut request = Vec::with_capacity(REQUEST_LIMIT);
        let mut byte = [0; 1];
        // Each word ends with a NUL, the request with a line end. Sent slowly,
        // it may not keep one of the few places.
        let start = Instant::now();
        while !(request.ends_with(b"\0\n")) {
            if request.len() >= REQUEST_LIMIT
                || start.elapsed() > Duration::from_secs(3)
                || (&stream).read(&mut byte).ok() != Some(1)
            {
                return;
            }
            request.push(byte[0]);
        }
        let Ok(text) = std::str::from_utf8(&request[..request.len() - 2]) else {
            return;
        };
        let words: Vec<&str> = text.split('\0').collect();
        self.answer(&stream, peer, &words);
    }
}

fn peer_uid(stream: &UnixStream) -> Option<u32> {
    let mut cred = libc::ucred {
        pid: 0,
        uid: u32::MAX,
        gid: u32::MAX,
    };
    let mut len = size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: the pointer and length are those of `cred`.
    let got = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            std::ptr::from_mut(&mut cred).cast(),
            &mut len,
        )
    };
    (got == 0).then_some(cred.uid)
}

/// The asking process itself, so that a reused number cannot be taken for it.
pub fn peer_pidfd(stream: &UnixStream) -> Option<OwnedFd> {
    let mut fd: libc::c_int = -1;
    let mut len = size_of::<libc::c_int>() as libc::socklen_t;
    // SAFETY: the pointer and length are those of `fd`; on success it is a new
    // descriptor that we own.
    unsafe {
        let got = libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERPIDFD,
            std::ptr::from_mut(&mut fd).cast(),
            &mut len,
        );
        (got == 0 && fd >= 0).then(|| OwnedFd::from_raw_fd(fd))
    }
}

/// The socket systemd listens on for us.
pub fn inherited() -> Option<UnixListener> {
    let ours = std::env::var("LISTEN_PID").ok()?.parse::<u32>().ok()? == std::process::id();
    let one = std::env::var("LISTEN_FDS").ok()? == "1";
    // SAFETY: systemd hands the first socket as descriptor 3, ours alone.
    (ours && one).then(|| unsafe { UnixListener::from_raw_fd(3) })
}

/// Serve until nothing came for `idle`; systemd starts us again when asked.
pub fn run(service: Service, listener: UnixListener, idle: Option<Duration>) -> io::Result<()> {
    let service = Arc::new(service);
    let busy = Arc::new(AtomicUsize::new(0));
    // A mark left by a service that was killed.
    let _ = std::fs::remove_file(&service.marker);
    listener.set_nonblocking(true)?;
    let mut last = Instant::now();
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                last = Instant::now();
                stream.set_nonblocking(false)?;
                if busy.fetch_add(1, Ordering::SeqCst) >= AT_ONCE {
                    busy.fetch_sub(1, Ordering::SeqCst);
                    continue;
                }
                let (service, busy) = (service.clone(), busy.clone());
                std::thread::spawn(move || {
                    // A fault while looking ends that request, not its place.
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        service.serve(stream)
                    }));
                    busy.fetch_sub(1, Ordering::SeqCst);
                });
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                if busy.load(Ordering::SeqCst) > 0 {
                    last = Instant::now();
                } else if idle.is_some_and(|i| last.elapsed() > i) {
                    return Ok(());
                }
                let mut p = libc::pollfd {
                    fd: listener.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                };
                // SAFETY: one descriptor of ours.
                unsafe { libc::poll(&mut p, 1, 1000) };
            }
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}
