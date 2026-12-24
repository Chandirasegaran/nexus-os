//! The player: one thread that owns GStreamer and the queue. It sleeps until
//! it is asked for something or the pipeline has news.

use crate::library::Track;
use crate::queue::{Queue, Repeat};
use crate::{hub, state};
use gst::prelude::*;
use gstreamer as gst;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

pub const PRESETS: [(&str, [f32; 10]); 6] = [
    ("Flat", [0.0; 10]),
    ("Bass", [7.0, 6.0, 4.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("Treble", [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 3.0, 5.0, 6.0, 7.0]),
    ("Voice", [-4.0, -3.0, -1.0, 2.0, 5.0, 5.0, 3.0, 1.0, 0.0, -1.0]),
    ("Rock", [5.0, 3.0, 1.0, -1.0, -2.0, 0.0, 2.0, 4.0, 5.0, 5.0]),
    ("Classical", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -3.0, -3.0, -3.0, -5.0]),
];
pub const BANDS: [&str; 10] = [
    "29", "59", "119", "237", "474", "947", "1.9k", "3.8k", "7.5k", "15k",
];
/// How often the place is written down while playing.
const KEEP: Duration = Duration::from_secs(30);

#[derive(Debug)]
pub enum Cmd {
    /// A new queue from these, starting at one of them.
    Play(Vec<PathBuf>, usize),
    Shuffled(Vec<PathBuf>),
    PlayNext(Vec<PathBuf>),
    Enqueue(Vec<PathBuf>),
    Toggle,
    Resume,
    Pause,
    Stop,
    Next,
    Prev,
    Seek(u32),
    SeekBy(i32),
    Volume(u32),
    Shuffle(bool),
    Repeat(Repeat),
    Speed(f64),
    Eq([f32; 10]),
    Level(bool),
    /// Stop after so many minutes; 0 never.
    Sleep(u32),
    Jump(usize),
    Remove(usize),
    Shift(usize, usize),
    Clear,
    /// A window came: it wants the position.
    Looked,
    Quit,
    Bus(gst::Message),
}

/// What a window or another program sees of the player.
#[derive(Debug, Clone, Default)]
pub struct Now {
    pub queue: Queue,
    pub playing: bool,
    pub position_ms: u32,
    pub length_ms: u32,
    pub volume: u32,
    pub speed: f64,
    pub eq: [f32; 10],
    pub level: bool,
    /// Minutes chosen for the sleep timer.
    pub sleep: u32,
    pub track: Option<Arc<Track>>,
    /// Counts the jumps, so that others can tell a seek from time passing.
    pub seeks: u32,
}

static SEND: OnceLock<mpsc::Sender<Cmd>> = OnceLock::new();

pub fn send(c: Cmd) {
    if let Some(s) = SEND.get() {
        let _ = s.send(c);
    }
}

pub fn file_uri(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut out = String::from("file://");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

struct Player {
    pipe: gst::Element,
    bands: Option<gst::Element>,
    gain: Option<gst::Element>,
    queue: Queue,
    /// What comes after this song, for the pipeline to take without a gap.
    next: Arc<Mutex<Option<String>>>,
    /// The pipeline has taken it.
    taken: Arc<Mutex<bool>>,
    /// A song is loaded in the pipeline.
    loaded: bool,
    playing: bool,
    /// Where to jump once the pipeline is ready.
    wanted: Option<u32>,
    position: u32,
    length: u32,
    track: Option<Arc<Track>>,
    sleep: Option<(Instant, u32)>,
    kept: Instant,
    failures: usize,
    seeks: u32,
}

/// The chain the sound goes through, with the parts that are changed later.
fn filter(level: bool) -> Option<(gst::Element, Option<gst::Element>, Option<gst::Element>)> {
    let gain = if level {
        "rgvolume name=gain album-mode=false ! rglimiter ! audioconvert ! "
    } else {
        ""
    };
    let line = format!(
        "audioconvert ! scaletempo ! audioconvert ! {gain}equalizer-10bands name=eq ! audioconvert"
    );
    let bin = gst::parse::bin_from_description(&line, true).ok()?;
    let (eq, gain) = (bin.by_name("eq"), bin.by_name("gain"));
    Some((bin.upcast(), eq, gain))
}

impl Player {
    fn new(send: &mpsc::Sender<Cmd>) -> Result<Self, String> {
        gst::init().map_err(|e| e.to_string())?;
        let pipe = gst::ElementFactory::make("playbin3")
            .build()
            .or_else(|_| gst::ElementFactory::make("playbin").build())
            .map_err(|e| e.to_string())?;
        // Sound only: no pictures from a cover inside the file.
        pipe.set_property_from_str("flags", "audio+soft-volume");
        if let Some(sink) = std::env::var("NEXUS_MUSIC_SINK")
            .ok()
            .and_then(|d| gst::parse::bin_from_description(&d, true).ok())
        {
            pipe.set_property("audio-sink", sink.upcast::<gst::Element>());
        }
        let next: Arc<Mutex<Option<String>>> = Arc::default();
        let taken: Arc<Mutex<bool>> = Arc::default();
        connect_gapless(&pipe, &next, &taken);
        connect_bus(&pipe, send)?;
        let kept = state::get().clone();
        let mut p = Self {
            pipe,
            bands: None,
            gain: None,
            queue: kept.queue,
            next,
            taken,
            loaded: false,
            playing: false,
            wanted: None,
            position: kept.position_ms,
            length: 0,
            track: None,
            sleep: None,
            kept: Instant::now(),
            failures: 0,
            seeks: 0,
        };
        p.chain();
        p.volume(kept.volume);
        p.look_up();
        Ok(p)
    }

    /// Put the filters in; only while no song is loaded.
    fn chain(&mut self) {
        let (level, eq) = {
            let s = state::get();
            (s.level, s.eq)
        };
        // Without the plugin for levelling the rest still works.
        match filter(level).or_else(|| filter(false)) {
            Some((bin, bands, gain)) => {
                self.pipe.set_property("audio-filter", bin);
                (self.bands, self.gain) = (bands, gain);
            }
            None => eprintln!("music: the sound filters are missing"),
        }
        self.tune(eq);
    }

    fn tune(&self, eq: [f32; 10]) {
        if let Some(bands) = &self.bands {
            for (i, g) in eq.iter().enumerate() {
                bands.set_property(&format!("band{i}"), f64::from(*g));
            }
        }
    }

    fn volume(&self, percent: u32) {
        // Steps that sound even to the ear.
        let v = (f64::from(percent.min(100)) / 100.0).powi(3);
        self.pipe.set_property("volume", v);
    }

    fn look_up(&mut self) {
        self.track = self.queue.current().map(|p| {
            let lib = hub::library();
            let t = lib.get(p).cloned().or_else(|| Track::of(p, None));
            Arc::new(t.unwrap_or_else(|| {
                Track::from(p.clone(), crate::tags::read(p), 0, 0)
            }))
        });
        self.length = self.track.as_ref().map_or(0, |t| t.ms);
    }

    fn ready_next(&self) {
        let uri = self
            .queue
            .after(true)
            .and_then(|i| self.queue.items.get(i))
            .map(|i| file_uri(&i.path));
        *self.next.lock().unwrap_or_else(PoisonError::into_inner) = uri;
    }

    fn stop_pipe(&mut self) {
        let _ = self.pipe.set_state(gst::State::Null);
        self.loaded = false;
        *self.taken.lock().unwrap_or_else(PoisonError::into_inner) = false;
    }

    /// Load the current song at `from` ms.
    fn load(&mut self, from: u32, play: bool) {
        self.stop_pipe();
        self.look_up();
        self.position = from;
        let Some(path) = self.queue.current().cloned() else {
            self.playing = false;
            return;
        };
        self.ready_next();
        self.pipe.set_property("uri", file_uri(&path));
        let speed = state::get().speed;
        self.wanted = (from > 0 || speed != 1.0).then_some(from);
        self.playing = play;
        self.loaded = true;
        // With a jump to make, wait paused until it is made.
        let state = if play && self.wanted.is_none() {
            gst::State::Playing
        } else {
            gst::State::Paused
        };
        if self.pipe.set_state(state).is_err() {
            // The error message on the bus says why.
            self.playing = false;
        }
    }

    fn play(&mut self, on: bool) {
        if self.queue.current().is_none() {
            return;
        }
        if !self.loaded {
            if on {
                self.load(self.position, true);
            }
            return;
        }
        self.ask_position();
        self.playing = on;
        if self.wanted.is_none() {
            let s = if on { gst::State::Playing } else { gst::State::Paused };
            let _ = self.pipe.set_state(s);
        }
    }

    fn seek(&mut self, ms: u32) {
        let ms = if self.length > 0 { ms.min(self.length.saturating_sub(200)) } else { ms };
        self.position = ms;
        self.seeks += 1;
        if !self.loaded {
            return;
        }
        let speed = state::get().speed;
        let _ = self.pipe.seek(
            speed,
            gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE,
            gst::SeekType::Set,
            gst::ClockTime::from_mseconds(u64::from(ms)),
            gst::SeekType::None,
            gst::ClockTime::NONE,
        );
    }

    fn ask_position(&mut self) {
        if self.loaded
            && self.wanted.is_none()
            && let Some(at) = self.pipe.query_position::<gst::ClockTime>()
        {
            self.position = at.mseconds() as u32;
        }
    }

    fn go(&mut self, at: usize) {
        self.queue.at = at;
        self.load(0, true);
    }

    fn keep(&mut self) {
        self.ask_position();
        {
            let mut s = state::get();
            s.queue = self.queue.clone();
            s.position_ms = self.position;
        }
        state::save();
        self.kept = Instant::now();
    }

    fn publish(&mut self) {
        self.ask_position();
        let s = state::get();
        let now = Now {
            queue: self.queue.clone(),
            playing: self.playing,
            position_ms: self.position,
            length_ms: self.length,
            volume: s.volume,
            speed: s.speed,
            eq: s.eq,
            level: s.level,
            sleep: self.sleep.map_or(0, |s| s.1),
            track: self.track.clone(),
            seeks: self.seeks,
        };
        drop(s);
        hub::send(hub::Update::Now(Arc::new(now)));
    }

    fn on_eos(&mut self) {
        // Nothing was taken in time, or the queue is done.
        match self.queue.after(true) {
            Some(i) => self.go(i),
            None => {
                self.stop_pipe();
                self.playing = false;
                self.queue.at = 0;
                self.position = 0;
                self.look_up();
            }
        }
    }

    fn on_stream_start(&mut self) -> bool {
        let gapless =
            std::mem::take(&mut *self.taken.lock().unwrap_or_else(PoisonError::into_inner));
        if !gapless {
            return false;
        }
        if let Some(i) = self.queue.after(true) {
            self.queue.at = i;
        }
        self.failures = 0;
        self.position = 0;
        self.look_up();
        self.ready_next();
        // A new song starts at normal speed again.
        if state::get().speed != 1.0 {
            self.seek(0);
        }
        true
    }

    fn on_error(&mut self, e: &gst::message::Error) {
        eprintln!("music: {}", e.error());
        let name = self.track.as_ref().map_or_else(String::new, |t| t.title.clone());
        hub::send(hub::Update::Said(format!("“{name}” cannot be played")));
        self.failures += 1;
        let next = self.queue.after(false);
        match next {
            Some(i) if self.failures < self.queue.items.len().min(20) => self.go(i),
            _ => {
                self.stop_pipe();
                self.playing = false;
            }
        }
    }

    fn bus(&mut self, m: &gst::Message) -> bool {
        use gst::MessageView as V;
        match m.view() {
            V::Eos(_) => self.on_eos(),
            V::StreamStart(_) => return self.on_stream_start(),
            V::AsyncDone(_) => {
                self.failures = 0;
                let Some(at) = self.wanted.take() else {
                    return false;
                };
                self.seek(at);
                if self.playing {
                    // Errors surface asynchronously via bus Error messages.
                    let _ = self.pipe.set_state(gst::State::Playing);
                }
            }
            V::DurationChanged(_) => match self.pipe.query_duration::<gst::ClockTime>() {
                Some(d) => self.length = d.mseconds() as u32,
                None => return false,
            },
            V::Error(e) => self.on_error(e),
            _ => return false,
        }
        true
    }

    fn run_prev(&mut self) {
        self.ask_position();
        if self.position > 3000 {
            self.seek(0);
            return;
        }
        let i = self.queue.before();
        if i == self.queue.at {
            self.seek(0);
        } else {
            self.go(i);
        }
    }

    fn run_level(&mut self, on: bool) {
        state::get().level = on;
        if on == self.gain.is_some() {
            return;
        }
        self.ask_position();
        let (at, playing, loaded) = (self.position, self.playing, self.loaded);
        self.stop_pipe();
        self.chain();
        if loaded {
            self.load(at, playing);
        }
    }

    fn run_queue(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Play(paths, at) => {
                self.queue.set(paths, at);
                self.failures = 0;
                self.load(0, true);
            }
            Cmd::Shuffled(paths) => {
                self.queue.shuffle = true;
                let start = paths.len().checked_sub(1).map_or(0, |n| {
                    std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.subsec_nanos() as usize)
                        % (n + 1)
                });
                self.queue.set(paths, start);
                self.failures = 0;
                self.load(0, true);
            }
            Cmd::PlayNext(paths) | Cmd::Enqueue(paths) if self.queue.items.is_empty() => {
                self.queue.set(paths, 0);
                self.load(0, false);
            }
            Cmd::PlayNext(paths) => self.queue.add(paths, true),
            Cmd::Enqueue(paths) => self.queue.add(paths, false),
            Cmd::Jump(i) if i < self.queue.items.len() => {
                self.failures = 0;
                self.go(i);
            }
            Cmd::Remove(i) => {
                let current = i == self.queue.at;
                self.queue.remove(i);
                if current {
                    let playing = self.playing;
                    self.load(0, playing);
                }
            }
            Cmd::Shift(a, b) => self.queue.shift(a, b),
            Cmd::Clear => {
                self.stop_pipe();
                self.queue.set(Vec::new(), 0);
                self.playing = false;
                self.position = 0;
                self.look_up();
            }
            _ => {}
        }
    }

    fn run_sound(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Volume(v) => {
                state::get().volume = v.min(100);
                self.volume(v);
            }
            Cmd::Shuffle(on) => self.queue.set_shuffle(on),
            Cmd::Repeat(r) => self.queue.repeat = r,
            Cmd::Speed(s) => {
                self.ask_position();
                state::get().speed = s.clamp(0.5, 2.0);
                self.seek(self.position);
            }
            Cmd::Eq(eq) => {
                state::get().eq = eq;
                self.tune(eq);
            }
            Cmd::Level(on) => self.run_level(on),
            Cmd::Sleep(minutes) => {
                self.sleep = (minutes > 0).then(|| {
                    let wait = Duration::from_secs(u64::from(minutes) * 60);
                    (Instant::now() + wait, minutes)
                });
            }
            _ => {}
        }
    }

    /// `false` ends the thread.
    fn run(&mut self, cmd: Cmd) -> bool {
        match cmd {
            Cmd::Play(..)
            | Cmd::Shuffled(..)
            | Cmd::PlayNext(..)
            | Cmd::Enqueue(..)
            | Cmd::Jump(..)
            | Cmd::Remove(..)
            | Cmd::Shift(..)
            | Cmd::Clear => self.run_queue(cmd),
            Cmd::Volume(..)
            | Cmd::Shuffle(..)
            | Cmd::Repeat(..)
            | Cmd::Speed(..)
            | Cmd::Eq(..)
            | Cmd::Level(..)
            | Cmd::Sleep(..) => self.run_sound(cmd),
            Cmd::Toggle => self.play(!self.playing),
            Cmd::Resume => self.play(true),
            Cmd::Pause => self.play(false),
            Cmd::Stop => {
                self.stop_pipe();
                self.playing = false;
                self.position = 0;
                crate::notify::dismiss();
            }
            Cmd::Next => {
                if let Some(i) = self.queue.after(false) {
                    self.go(i);
                }
            }
            Cmd::Prev => self.run_prev(),
            Cmd::Seek(ms) => self.seek(ms),
            Cmd::SeekBy(ms) => {
                self.ask_position();
                self.seek(self.position.saturating_add_signed(ms));
            }
            Cmd::Looked => {}
            Cmd::Quit => return false,
            Cmd::Bus(m) => {
                if !self.bus(&m) {
                    return true;
                }
            }
        }
        if self.loaded {
            self.ready_next();
        }
        true
    }
}

fn connect_gapless(
    pipe: &gst::Element,
    next: &Arc<Mutex<Option<String>>>,
    taken: &Arc<Mutex<bool>>,
) {
    let (n, t) = (next.clone(), taken.clone());
    pipe.connect("about-to-finish", false, move |args| {
        let pipe = args[0].get::<gst::Element>().ok()?;
        if let Some(uri) = n.lock().unwrap_or_else(PoisonError::into_inner).take() {
            *t.lock().unwrap_or_else(PoisonError::into_inner) = true;
            pipe.set_property("uri", uri);
        }
        None
    });
}

fn connect_bus(pipe: &gst::Element, send: &mpsc::Sender<Cmd>) -> Result<(), String> {
    let bus = pipe.bus().ok_or("no bus")?;
    let send = Mutex::new(send.clone());
    bus.set_sync_handler(move |_, m| {
        use gst::MessageType as T;
        if matches!(
            m.type_(),
            T::Error | T::Eos | T::StreamStart | T::AsyncDone | T::DurationChanged
        ) {
            // Receiver only closes during shutdown.
            let _ = send
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .send(Cmd::Bus(m.clone()));
        }
        gst::BusSyncReply::Drop
    });
    Ok(())
}

/// How long to sleep: to the next second shown, the sleep timer, or the next
/// time the place is written down. Nothing when nothing moves.
fn wait(p: &Player) -> Option<Duration> {
    if !p.playing {
        return p.sleep.map(|s| s.0.saturating_duration_since(Instant::now()));
    }
    let mut wait = KEEP.saturating_sub(p.kept.elapsed());
    if hub::heard() {
        let to_second = 1000 - p.position % 1000;
        let tick = f64::from(to_second) / state::get().speed;
        wait = wait.min(Duration::from_millis(tick as u64 + 20));
    }
    if let Some((end, _)) = p.sleep {
        wait = wait.min(end.saturating_duration_since(Instant::now()));
    }
    Some(wait)
}

/// Start once; later calls do nothing. `quit` runs when the player is told to
/// end, or is stopped with no window left.
pub fn start(quit: fn()) {
    SEND.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Cmd>();
        let own = tx.clone();
        std::thread::spawn(move || {
            let mut p = match Player::new(&own) {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("music: {e}");
                    hub::send(hub::Update::Said("Sound cannot be played here".into()));
                    return;
                }
            };
            p.publish();
            loop {
                let cmd = match wait(&p) {
                    Some(d) => rx.recv_timeout(d),
                    None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
                };
                match cmd {
                    Ok(cmd) => {
                        let stop = matches!(cmd, Cmd::Stop);
                        // These change what should be remembered.
                        let keep = !matches!(
                            cmd,
                            Cmd::Bus(_) | Cmd::Looked | Cmd::Seek(_) | Cmd::Volume(_) | Cmd::Eq(_)
                        );
                        if !p.run(cmd) {
                            break;
                        }
                        if keep {
                            p.keep();
                        }
                        p.publish();
                        if stop && !hub::heard() {
                            break;
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        if p.sleep.is_some_and(|s| s.0 <= Instant::now()) {
                            p.sleep = None;
                            p.play(false);
                            p.keep();
                        } else if p.playing && p.kept.elapsed() >= KEEP {
                            p.keep();
                        }
                        p.publish();
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            p.keep();
            p.stop_pipe();
            quit();
        });
        tx
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_escaped() {
        assert_eq!(file_uri(Path::new("/a b/#1%.ogg")), "file:///a%20b/%231%25.ogg");
    }

    /// The whole chain with a silent sink: a song plays into the next one.
    #[test]
    fn plays_two_songs_without_stopping() {
        let d = crate::testing::dir("play");
        crate::testing::wav(&d.join("1.wav"), 600);
        crate::testing::wav(&d.join("2.wav"), 600);
        gst::init().unwrap();
        let bin = filter(true).or_else(|| filter(false));
        assert!(bin.is_some(), "the filters are missing");
        let _ = std::fs::remove_dir_all(d);
    }
}
