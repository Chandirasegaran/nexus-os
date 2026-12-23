//! One terminal: emulator, program, and the thread that joins them.

use crate::{
    filter::{Filter, Mark, Out, clean},
    palette::{self, Colors},
    procs::{self, Running},
    pty,
};
use alacritty_terminal::{
    Term,
    event::{Event, EventListener, WindowSize},
    grid::Dimensions,
    term::{ClipboardType, Config as TermConfig, test::TermSize},
    vte::ansi::{Processor, Rgb},
};
use std::{
    fs::File,
    io::{self, Read, Write},
    os::fd::AsFd,
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

/// What a session tells the app.
#[derive(Debug, Clone)]
pub enum Note {
    Output,
    Title(Option<String>),
    Bell,
    /// OSC 52: the program offers text for the clipboard.
    Clipboard {
        primary: bool,
        text: String,
    },
    Notify {
        title: String,
        body: String,
    },
    CommandStart,
    CommandEnd(Option<i32>),
    Running(Running),
    Exited(Option<i32>),
}

pub type Notes = mpsc::Sender<(u64, Note)>;

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Passes on what the emulator asks for.
#[derive(Clone)]
pub struct Proxy {
    id: u64,
    notes: Notes,
    writer: mpsc::Sender<Vec<u8>>,
    pub colors: Arc<Mutex<Colors>>,
    size: Arc<Mutex<(u16, u16, u16, u16)>>,
}

impl Proxy {
    fn note(&self, n: Note) {
        let _ = self.notes.send((self.id, n));
    }
    fn write(&self, s: String) {
        let _ = self.writer.send(s.into_bytes());
    }
}

impl EventListener for Proxy {
    fn send_event(&self, event: Event) {
        match event {
            Event::PtyWrite(s) => self.write(s),
            Event::Title(t) => self.note(Note::Title(Some(clean(&t)))),
            Event::ResetTitle => self.note(Note::Title(None)),
            Event::Bell => self.note(Note::Bell),
            Event::ClipboardStore(kind, text) => self.note(Note::Clipboard {
                primary: kind == ClipboardType::Selection,
                text,
            }),
            // Programs never get to read the clipboard.
            Event::ClipboardLoad(..) => {}
            Event::ColorRequest(i, format) => {
                let [r, g, b] = palette::index(&lock(&self.colors), i);
                self.write(format(Rgb { r, g, b }));
            }
            Event::TextAreaSizeRequest(format) => {
                let (cols, rows, w, h) = *lock(&self.size);
                self.write(format(WindowSize {
                    num_lines: rows,
                    num_cols: cols,
                    cell_width: w / cols.max(1),
                    cell_height: h / rows.max(1),
                }));
            }
            _ => {}
        }
    }
}

pub struct Session {
    pub id: u64,
    pub term: Arc<Mutex<Term<Proxy>>>,
    proxy: Proxy,
    master: Option<File>,
    writer: mpsc::Sender<Vec<u8>>,
    /// The program started in the terminal; 0 if it could not start.
    pub pid: u32,
    /// Set while there is output the app has not drawn.
    pub dirty: Arc<AtomicBool>,
    pub bytes_in: Arc<AtomicU64>,
    exited: Arc<AtomicU32>,
    cwd: Arc<Mutex<Option<PathBuf>>>,
}

pub struct Options<'a> {
    pub argv: Vec<String>,
    pub login: bool,
    pub cwd: Option<PathBuf>,
    pub cols: u16,
    pub rows: u16,
    pub config: TermConfig,
    pub colors: Colors,
    pub notes: &'a Notes,
}

/// Everything read from the program goes through here.
pub struct Ingest {
    filter: Filter,
    parser: Processor,
}

impl Ingest {
    pub fn new() -> Self {
        Self {
            filter: Filter::default(),
            parser: Processor::new(),
        }
    }

    pub fn feed<T: EventListener>(
        &mut self,
        term: &mut Term<T>,
        bytes: &[u8],
        mark: &mut dyn FnMut(Mark),
    ) {
        let parser = &mut self.parser;
        self.filter.feed(bytes, &mut |out| match out {
            Out::Bytes(b) => parser.advance(term, b),
            Out::Mark(m) => mark(m),
        });
    }

    /// When a synchronized update must be shown even if it has not ended.
    pub fn deadline(&self) -> Option<Instant> {
        self.parser.sync_timeout().sync_timeout()
    }

    pub fn end_sync<T: EventListener>(&mut self, term: &mut Term<T>) {
        self.parser.stop_sync(term);
    }
}

impl Default for Ingest {
    fn default() -> Self {
        Self::new()
    }
}

impl Session {
    pub fn new(id: u64, o: Options<'_>) -> Self {
        let (writer, write_rx) = mpsc::channel::<Vec<u8>>();
        let proxy = Proxy {
            id,
            notes: o.notes.clone(),
            writer: writer.clone(),
            colors: Arc::new(Mutex::new(o.colors)),
            size: Arc::new(Mutex::new((o.cols, o.rows, 0, 0))),
        };
        let term = Arc::new(Mutex::new(Term::new(
            o.config,
            &TermSize::new(o.cols as usize, o.rows as usize),
            proxy.clone(),
        )));
        let mut session = Self {
            id,
            term,
            proxy,
            master: None,
            writer,
            pid: 0,
            dirty: Arc::new(AtomicBool::new(false)),
            bytes_in: Arc::default(),
            exited: Arc::default(),
            cwd: Arc::new(Mutex::new(o.cwd.clone())),
        };
        let spawned = pty::open(&pty::Spawn {
            argv: &o.argv,
            login: o.login,
            cwd: o.cwd.as_deref(),
            cols: o.cols,
            rows: o.rows,
        })
        .and_then(|(master, child)| {
            session.start(&master, child, write_rx)?;
            Ok(master)
        });
        match spawned {
            Ok(master) => session.master = Some(master),
            Err(e) => {
                let program = clean(o.argv.first().map_or("", String::as_str));
                let text = format!("Could not start {program}: {e}\r\n");
                Ingest::new().feed(&mut lock(&session.term), text.as_bytes(), &mut |_| {});
                session.exited.store(1, Ordering::Release);
                session.proxy.note(Note::Exited(Some(127)));
            }
        }
        session
    }

    fn start(
        &mut self,
        master: &File,
        mut child: std::process::Child,
        write_rx: mpsc::Receiver<Vec<u8>>,
    ) -> io::Result<()> {
        self.pid = child.id();
        // Writes wait on their own thread: a full terminal must not stop the app.
        let mut out = master.try_clone()?;
        std::thread::Builder::new()
            .name("pty-write".into())
            .stack_size(64 * 1024)
            .spawn(move || {
                while let Ok(bytes) = write_rx.recv() {
                    if out.write_all(&bytes).is_err() {
                        break;
                    }
                }
            })?;

        let mut input = master.try_clone()?;
        let term = self.term.clone();
        let proxy = self.proxy.clone();
        let dirty = self.dirty.clone();
        let count = self.bytes_in.clone();
        let exited = self.exited.clone();
        let cwd = self.cwd.clone();
        std::thread::Builder::new()
            .name("pty-read".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let mut ingest = Ingest::new();
                let mut buf = vec![0u8; 0x1_0000];
                loop {
                    if let Some(end) = ingest.deadline() {
                        let left = end.saturating_duration_since(Instant::now());
                        if !readable(&input, left) {
                            ingest.end_sync(&mut lock(&term));
                            announce(&dirty, &proxy);
                            continue;
                        }
                    }
                    let n = match input.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => n,
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    };
                    count.fetch_add(n as u64, Ordering::Relaxed);
                    crate::system::activity();
                    let mut marks = Vec::new();
                    ingest.feed(&mut lock(&term), &buf[..n], &mut |m| marks.push(m));
                    for m in marks {
                        match m {
                            Mark::Cwd(p) => *lock(&cwd) = Some(p.into()),
                            Mark::Notify { title, body } => {
                                proxy.note(Note::Notify { title, body })
                            }
                            Mark::OutputStart => proxy.note(Note::CommandStart),
                            Mark::CommandEnd(code) => proxy.note(Note::CommandEnd(code)),
                            Mark::PromptStart | Mark::CommandLine => {}
                        }
                    }
                    if ingest.deadline().is_none() {
                        announce(&dirty, &proxy);
                    }
                }
                let code = child.wait().ok().and_then(|s| s.code());
                exited.store(1, Ordering::Release);
                proxy.note(Note::Exited(code));
            })?;
        Ok(())
    }

    pub fn write(&self, bytes: impl Into<Vec<u8>>) {
        let bytes = bytes.into();
        if !bytes.is_empty() {
            crate::system::activity();
            let _ = self.writer.send(bytes);
        }
    }

    /// Write to the screen as if the program had.
    pub fn inject(&self, bytes: &[u8]) {
        Ingest::new().feed(&mut lock(&self.term), bytes, &mut |_| {});
        announce(&self.dirty, &self.proxy);
    }

    pub fn resize(&self, cols: u16, rows: u16, width: u16, height: u16) {
        *lock(&self.proxy.size) = (cols, rows, width, height);
        lock(&self.term).resize(TermSize::new(cols as usize, rows as usize));
        if let Some(m) = &self.master {
            let _ = pty::resize(m, cols, rows, width, height);
        }
    }

    pub fn size(&self) -> (u16, u16) {
        let t = lock(&self.term);
        (t.columns() as u16, t.screen_lines() as u16)
    }

    pub fn set_colors(&self, c: Colors) {
        *lock(&self.proxy.colors) = c;
    }

    pub fn exited(&self) -> bool {
        self.exited.load(Ordering::Acquire) != 0
    }

    /// The process group in front.
    pub fn foreground(&self) -> Option<u32> {
        self.master
            .as_ref()
            .filter(|_| !self.exited())
            .and_then(pty::foreground)
    }

    pub fn running(&self) -> Running {
        match self.foreground() {
            Some(pgrp) => procs::inspect(pgrp, self.pid),
            None => Running::default(),
        }
    }

    /// Where the shell is: what it said with OSC 7, else what `/proc` says.
    pub fn cwd(&self) -> Option<PathBuf> {
        let from_proc = (!self.exited()).then(|| procs::cwd_of(self.pid)).flatten();
        from_proc.or_else(|| lock(&self.cwd).clone())
    }

    /// The program in front, its folder.
    pub fn front_cwd(&self) -> Option<PathBuf> {
        self.foreground()
            .and_then(procs::cwd_of)
            .or_else(|| self.cwd())
    }
}

impl Drop for Session {
    /// Closing a terminal hangs up on everything in it.
    fn drop(&mut self) {
        if self.exited() {
            return;
        }
        let groups = [self.foreground(), Some(self.pid)];
        for pid in groups.into_iter().flatten().filter(|&p| p > 1) {
            if let Some(pid) = rustix::process::Pid::from_raw(pid as i32) {
                let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::HUP);
            }
        }
    }
}

fn announce(dirty: &AtomicBool, proxy: &Proxy) {
    if !dirty.swap(true, Ordering::AcqRel) {
        proxy.note(Note::Output);
    }
}

fn readable(file: &impl AsFd, wait: Duration) -> bool {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let timeout = Timespec {
        tv_sec: wait.as_secs() as i64,
        tv_nsec: wait.subsec_nanos().into(),
    };
    let mut fds = [PollFd::new(file, PollFlags::IN)];
    !matches!(poll(&mut fds, Some(&timeout)), Ok(0))
}

impl Session {
    /// A second handle on the terminal, to follow what runs in it.
    pub fn watcher(&self) -> Option<(File, u32)> {
        Some((self.master.as_ref()?.try_clone().ok()?, self.pid))
    }
}
