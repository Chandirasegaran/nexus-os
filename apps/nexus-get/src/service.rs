//! The downloads of the window, and the private socket in the person's runtime
//! folder through which the Firefox host hands one over.
//!
//! One connection is one download. The host sends the job as one line of JSON,
//! hears `started` or `refused`, says `taken` once Firefox has given up its own
//! download (or `cancel`), and then hears how it goes. A job with a cookie is
//! kept in memory only.

use std::{
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::{Component, Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{Download, Headers, Lines, Options, Request, State, Status};

/// The longest line of the socket: an address and its cookies.
pub const LONGEST: u64 = 256 * 1024;

/// What the host hands over. It comes from a browser, so nothing in it is
/// believed before it is checked.
#[derive(Serialize, Deserialize, Default, Clone)]
pub struct Job {
    pub url: String,
    /// Where the browser was going to put the file.
    pub path: PathBuf,
    pub size: u64,
    #[serde(default)]
    pub cookie: Option<String>,
    #[serde(default)]
    pub authorization: Option<String>,
    #[serde(default)]
    pub referer: Option<String>,
    #[serde(default, rename = "userAgent")]
    pub user_agent: Option<String>,
    #[serde(default, rename = "acceptLanguage")]
    pub accept_language: Option<String>,
}

impl Job {
    /// Only into a folder a person can see: a path through a hidden one, such
    /// as `~/.config/autostart`, stays with the browser.
    pub fn request(self) -> Option<Request> {
        let folder = self.path.parent()?.to_owned();
        let name = self.path.file_name()?.to_str()?.to_owned();
        let seen = self.path.components().all(|c| match c {
            Component::RootDir => true,
            Component::Normal(part) => !part.as_encoded_bytes().starts_with(b"."),
            _ => false,
        });
        if !self.path.is_absolute() || !seen || !folder.is_dir() || self.size == 0 {
            return None;
        }
        let mut request = Request::new(self.url, folder);
        request.name = Some(name);
        request.expect_size = Some(self.size);
        request.only_parts = true;
        request.hold = true;
        request.headers = Headers {
            cookie: self.cookie,
            authorization: self.authorization,
            referer: self.referer,
            user_agent: self.user_agent,
            accept_language: self.accept_language,
        };
        Some(request)
    }
}

/// One row of the window.
#[derive(Clone)]
pub struct Row {
    pub id: u64,
    pub status: Status,
    pub folder: PathBuf,
    /// Did not work here, so the browser downloads it itself.
    pub given_back: bool,
    /// Can be tried again from here.
    pub again: bool,
}

struct Entry {
    id: u64,
    download: Download,
    folder: PathBuf,
    given_back: bool,
    /// For another try; dropped, with its cookies, when it is not needed.
    request: Option<Request>,
}

pub struct Downloads {
    entries: Mutex<Vec<Entry>>,
    lines: Lines,
    options: Options,
    changed: Box<dyn Fn() + Send + Sync>,
    next: AtomicUsize,
    /// Connections that still have something to hear.
    clients: AtomicUsize,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Downloads {
    /// `changed` is called when a row looks different.
    pub fn new(
        lines: Lines,
        options: Options,
        changed: impl Fn() + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            entries: Mutex::default(),
            lines,
            options,
            changed: Box::new(changed),
            next: AtomicUsize::new(1),
            clients: AtomicUsize::new(0),
        })
    }

    fn begin(self: &Arc<Self>, request: Request) -> Download {
        let me = Arc::downgrade(self);
        Download::start(
            request,
            self.options.clone(),
            self.lines.clone(),
            move |_| {
                if let Some(me) = me.upgrade() {
                    (me.changed)();
                }
            },
        )
    }

    fn list_new(&self, download: Download, request: Request) -> u64 {
        let id = self.next.fetch_add(1, Ordering::Relaxed) as u64;
        lock(&self.entries).push(Entry {
            id,
            download,
            folder: request.folder.clone(),
            given_back: false,
            request: Some(request),
        });
        (self.changed)();
        id
    }

    /// Start one and show it.
    pub fn add(self: &Arc<Self>, request: Request) -> (u64, Download) {
        let download = self.begin(request.clone());
        (self.list_new(download.clone(), request), download)
    }

    pub fn rows(&self) -> Vec<Row> {
        lock(&self.entries)
            .iter_mut()
            .map(|e| {
                let status = e.download.status();
                if matches!(status.state, State::Done | State::Cancelled) || e.given_back {
                    e.request = None;
                }
                let failed = matches!(status.state, State::Failed(_) | State::Refused(_));
                Row {
                    id: e.id,
                    folder: e.folder.clone(),
                    given_back: e.given_back,
                    again: failed && e.request.is_some(),
                    status,
                }
            })
            .collect()
    }

    fn with(&self, id: u64, act: impl FnOnce(&Download)) {
        if let Some(e) = lock(&self.entries).iter().find(|e| e.id == id) {
            act(&e.download);
        }
    }

    pub fn pause(&self, id: u64) {
        self.with(id, Download::pause);
    }

    pub fn resume(&self, id: u64) {
        self.with(id, Download::resume);
    }

    pub fn cancel(&self, id: u64) {
        self.with(id, Download::cancel);
    }

    /// Off the list; only for one that is over.
    pub fn remove(&self, id: u64) {
        lock(&self.entries).retain(|e| e.id != id || !e.download.status().state.is_over());
        (self.changed)();
    }

    fn forget(&self, id: u64) {
        lock(&self.entries).retain(|e| e.id != id);
        (self.changed)();
    }

    pub fn again(self: &Arc<Self>, id: u64) {
        let request = {
            let entries = lock(&self.entries);
            let entry = entries.iter().find(|e| e.id == id);
            entry.and_then(|e| e.request.clone())
        };
        let Some(mut request) = request else { return };
        // Nobody else has it any more.
        request.hold = false;
        request.only_parts = false;
        request.expect_size = None;
        let download = self.begin(request);
        if let Some(e) = lock(&self.entries).iter_mut().find(|e| e.id == id) {
            e.download = download;
        }
        (self.changed)();
    }

    /// Whether anything is still on its way.
    pub fn busy(&self) -> bool {
        lock(&self.entries)
            .iter()
            .any(|e| !e.download.status().state.is_over())
    }

    /// Cancel everything, and let the browser hear it before we go.
    pub fn stop_all(&self) {
        let all: Vec<Download> = lock(&self.entries)
            .iter()
            .map(|e| e.download.clone())
            .collect();
        for download in &all {
            download.cancel();
        }
        for download in &all {
            download.wait();
        }
        let asked = Instant::now();
        while self.clients.load(Ordering::SeqCst) > 0 && asked.elapsed() < Duration::from_secs(1) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Where the window listens. One for each compositor, like the window itself.
pub fn socket_path() -> Option<PathBuf> {
    let folder = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
    let display = std::env::var("WAYLAND_DISPLAY")
        .unwrap_or_default()
        .replace('/', "_");
    Some(folder.join(format!("nexus-get-jobs-{display}.sock")))
}

/// Take jobs at `path`. Only for the one window that runs.
pub fn serve(path: &Path, downloads: Arc<Downloads>) -> std::io::Result<()> {
    // Left over from one that was killed.
    let _ = std::fs::remove_file(path);
    let listener = UnixListener::bind(path)?;
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let downloads = downloads.clone();
            std::thread::spawn(move || {
                downloads.clients.fetch_add(1, Ordering::SeqCst);
                client(stream, &downloads);
                downloads.clients.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });
    Ok(())
}

fn say(stream: &mut UnixStream, message: serde_json::Value) -> bool {
    writeln!(stream, "{message}").is_ok()
}

fn client(mut stream: UnixStream, downloads: &Arc<Downloads>) {
    let Ok(reading) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(reading);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut line = String::new();
    let read = (&mut reader).take(LONGEST).read_line(&mut line);
    let job: Option<Job> = read.ok().and_then(|_| serde_json::from_str(&line).ok());
    let _ = stream.set_read_timeout(None);
    let Some(request) = job.and_then(Job::request) else {
        say(&mut stream, json!({"type": "refused"}));
        return;
    };
    let download = downloads.begin(request.clone());
    let listed: Arc<Mutex<Option<u64>>> = Arc::default();
    // What the host says, beside what we tell it.
    let (its, id, all) = (download.clone(), listed.clone(), downloads.clone());
    let ears = std::thread::spawn(move || {
        let mut taken = false;
        let mut line = String::new();
        loop {
            line.clear();
            if !matches!((&mut reader).take(LONGEST).read_line(&mut line), Ok(1..)) {
                break;
            }
            let word: serde_json::Value = serde_json::from_str(&line).unwrap_or_default();
            match word["type"].as_str() {
                Some("taken") => {
                    taken = true;
                    its.release();
                }
                Some("cancel") => break,
                _ => {}
            }
        }
        // Until it is taken, the browser still has its own.
        if !taken {
            its.cancel();
            its.wait();
            if let Some(id) = lock(&id).take() {
                all.forget(id);
            }
        }
    });
    let started = download.wait_until(|s| s.state != State::Starting);
    if matches!(started.state, State::Refused(_) | State::Cancelled) {
        say(&mut stream, json!({"type": "refused"}));
    } else {
        *lock(&listed) = Some(downloads.list_new(download.clone(), request));
        say(&mut stream, json!({"type": "started"}));
        let mut told = None;
        loop {
            let status = download.wait_until(|s| s.percent() != told);
            match status.state {
                State::Done => {
                    say(&mut stream, json!({"type": "done"}));
                    break;
                }
                State::Cancelled => {
                    say(&mut stream, json!({"type": "cancelled"}));
                    break;
                }
                State::Failed(_) | State::Refused(_) => {
                    if say(&mut stream, json!({"type": "failed"}))
                        && let Some(id) = *lock(&listed)
                        && let Some(e) = lock(&downloads.entries).iter_mut().find(|e| e.id == id)
                    {
                        e.given_back = true;
                        e.request = None;
                    }
                    (downloads.changed)();
                    break;
                }
                _ => {
                    told = status.percent();
                    say(&mut stream, json!({"type": "progress", "percent": told}));
                }
            }
        }
    }
    let _ = stream.shutdown(std::net::Shutdown::Both);
    let _ = ears.join();
}
