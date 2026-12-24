//! The boot screen: started in the initramfs, it lives through the switch to
//! the real root until the desktop or the login prompt takes the screen.

use super::password::{self, Reply, Request, Secret};
use super::scene::{Prompt, Scene};
use super::screen::Screens;
use super::text::Fonts;
use super::vt::{self, Vt};
use super::words::{Words, words};
use super::{log, now, poll};
use crate::colours::Colours;
use crate::progress::{Boot, Spring, Times};
use crate::{image, ipc};
use std::io::{BufRead, BufReader, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn stop(_: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

/// Whatever happens, the console comes back.
pub fn guard_console() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        vt::restore(true);
        let _ = std::fs::remove_file(ipc::PID_FILE);
        let _ = std::fs::remove_file("/run/plymouth/pid");
        log(&format!("internal error: {info}"));
        default(info);
        std::process::exit(1);
    }));
    // SAFETY: the handler only stores a flag.
    unsafe {
        libc::signal(libc::SIGTERM, stop as *const () as libc::sighandler_t);
        libc::signal(libc::SIGHUP, libc::SIG_IGN);
        libc::signal(libc::SIGINT, libc::SIG_IGN);
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
}

fn uevents() -> Option<OwnedFd> {
    // SAFETY: plain socket calls with a correctly sized address.
    unsafe {
        let fd = libc::socket(
            libc::AF_NETLINK,
            libc::SOCK_DGRAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
            libc::NETLINK_KOBJECT_UEVENT,
        );
        if fd < 0 {
            return None;
        }
        let fd = OwnedFd::from_raw_fd(fd);
        let mut address: libc::sockaddr_nl = std::mem::zeroed();
        address.nl_family = libc::AF_NETLINK as libc::sa_family_t;
        address.nl_groups = 1;
        let ok = libc::bind(
            fd.as_raw_fd(),
            std::ptr::from_ref(&address).cast(),
            size_of::<libc::sockaddr_nl>() as libc::socklen_t,
        ) == 0;
        ok.then_some(fd)
    }
}

/// Reads all waiting events; true if one is about a graphics card.
fn graphics_event(fd: &OwnedFd) -> bool {
    let mut found = false;
    let mut buffer = [0u8; 4096];
    loop {
        // SAFETY: the buffer is valid for its length.
        let n = unsafe { libc::recv(fd.as_raw_fd(), buffer.as_mut_ptr().cast(), buffer.len(), 0) };
        if n <= 0 {
            return found;
        }
        found |= buffer[..n as usize]
            .split(|&b| b == 0)
            .any(|f| f == b"SUBSYSTEM=drm");
    }
}

fn keyboard_label(words: &Words) -> String {
    let text = std::fs::read_to_string("/etc/default/keyboard").unwrap_or_default();
    let get = |key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(key))
            .map(|v| v.trim_matches('"').to_string())
            .unwrap_or_default()
    };
    let layouts = get("XKBLAYOUT=").to_uppercase().replace(',', " / ");
    if layouts.is_empty() {
        return String::new();
    }
    let switch = if get("XKBOPTIONS=").contains("grp:alt_shift_toggle") {
        " · Alt+Shift"
    } else {
        ""
    };
    format!("{}: {layouts}{switch}", words.keyboard)
}

struct Asking {
    request: Request,
    secret: Secret,
    since: f64,
}

struct Daemon {
    screens: Screens,
    fonts: Fonts,
    scene: Scene,
    boot: Boot,
    spring: Spring,
    vt: Option<Vt>,
    words: &'static Words,
    start: Duration,
    /// Seconds spent waiting for passwords; the progress stands still then.
    waited: f64,
    last: f64,
    asking: Option<Asking>,
    queue: Vec<Request>,
    /// Messages already answered: asked again, the password was wrong.
    answered: Vec<String>,
    agent_done: Vec<PathBuf>,
    /// Waiting for the ring to close before letting go of the screen.
    letting_go: Vec<UnixStream>,
    letting_go_since: f64,
    released: bool,
    /// The real root is ours to write to.
    rooted: bool,
    heard: f64,
}

impl Daemon {
    fn seconds(&self) -> f64 {
        now().saturating_sub(self.start).as_secs_f64()
    }

    /// Time as the progress sees it.
    fn boot_time(&self) -> f64 {
        let held = self
            .asking
            .as_ref()
            .map_or(0.0, |a| self.seconds() - a.since);
        (self.seconds() - self.waited - held).max(0.0)
    }

    fn command(&mut self, mut stream: UnixStream) -> bool {
        if ipc::peer_uid(&stream) != Some(0) {
            return true;
        }
        let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
        let mut line = String::new();
        if BufReader::new(&stream).read_line(&mut line).is_err() {
            return true;
        }
        self.heard = self.seconds();
        let line = line.trim_end_matches('\n');
        let (verb, rest) = line.split_once(' ').unwrap_or((line, ""));
        match verb {
            "milestone" => {
                let t = self.boot_time();
                if self.boot.step(rest, t) {
                    log(&format!("step {rest} at {:.2} s", self.seconds()));
                    // The disk is open.
                    if self.asking.is_none() {
                        self.scene.prompt = None;
                    }
                    // The login service comes next. It sets the console to text,
                    // and the kernel then shows the console's own picture for
                    // one refresh, whoever holds the screen: it must be ours.
                    if rest == "basic" {
                        self.screens.paint_console(&self.scene, &self.fonts);
                    }
                }
                let _ = stream.write_all(b"ok\n");
            }
            "newroot" => {
                let ok = std::os::unix::fs::chroot(rest).is_ok()
                    && std::env::set_current_dir("/").is_ok();
                self.rooted |= ok;
                let _ = stream.write_all(if ok { b"ok\n" } else { b"fail\n" });
            }
            "ask" => {
                if self.released || !self.screens.shown() || self.vt.is_none() {
                    let _ = stream.write_all(b"fail\n");
                } else {
                    self.queue.push(Request {
                        message: rest.to_string(),
                        echo: false,
                        reply: Reply::Client(stream),
                    });
                }
            }
            "deactivate" => {
                if self.released {
                    let _ = stream.write_all(b"ok\n");
                } else {
                    self.boot.finish();
                    self.spring.omega = 14.0;
                    self.scene.prompt = None;
                    if self.letting_go.is_empty() {
                        self.letting_go_since = self.seconds();
                    }
                    self.letting_go.push(stream);
                }
            }
            "quit" => {
                self.quit(rest == "text");
                let _ = stream.write_all(b"ok\n");
                return false;
            }
            "ping" => {
                let _ = stream.write_all(if self.screens.shown() {
                    b"shown\n"
                } else {
                    b"waiting\n"
                });
            }
            _ => {
                let _ = stream.write_all(b"fail\n");
            }
        }
        true
    }

    fn release(&mut self) {
        self.screens.release();
        if let Some(vt) = &self.vt {
            vt.give_back(false);
        }
        self.released = true;
        let _ = std::fs::remove_file(ipc::PID_FILE);
        let _ = std::fs::remove_file("/run/plymouth/pid");
        for mut stream in self.letting_go.drain(..) {
            let _ = stream.write_all(b"ok\n");
        }
        let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        let memory: Vec<&str> = status
            .lines()
            .filter(|l| l.starts_with("VmRSS") || l.starts_with("VmHWM"))
            .collect();
        log(&format!(
            "released the screen at {:.2} s, {}",
            self.seconds(),
            memory.join(", ").replace('\t', " ")
        ));
        self.save();
    }

    fn save(&mut self) {
        if let Some(frames) = &mut self.screens.frames
            && !frames.is_empty()
        {
            let _ = std::fs::create_dir_all("/run/nexus-splash");
            let _ = std::fs::write("/run/nexus-splash/frames.log", frames.join("\n") + "\n");
        }
        if !self.rooted || self.boot.arrived.last().is_none_or(Option::is_none) {
            return;
        }
        let times = self.boot.measured().to_text();
        let _ = std::fs::create_dir_all("/var/lib/nexus");
        if let Err(err) = image::write_atomic(Path::new(crate::TIMES), times.as_bytes()) {
            log(&format!("cannot keep the boot times: {err}"));
        }
        // Only an installed system has the image; never create one.
        if Path::new(crate::BOOT_IMAGE).exists() {
            let colours = std::fs::read_to_string(crate::CONF)
                .ok()
                .and_then(|t| Colours::parse_conf(&t))
                .unwrap_or(self.scene.colours);
            let data = image::cpio(&colours.to_conf(), Some(&times));
            if let Err(err) = image::write_atomic(Path::new(crate::BOOT_IMAGE), &data) {
                log(&format!("cannot update the start-up image: {err}"));
            }
        }
    }

    fn quit(&mut self, text: bool) {
        if !self.released {
            self.release();
        }
        if text {
            // Close the graphics card first: the console sets the screen up
            // again when it turns back to text, and only then. Kept open, our
            // pictures would go away afterwards and leave the screen black.
            self.screens = Screens::default();
            vt::restore(true);
        }
        log("quit");
    }

    fn next_request(&mut self) {
        if self.asking.is_some() {
            return;
        }
        if self.queue.is_empty()
            && self.rooted
            && !self.released
            && let Some(r) = password::pending_agent_request(&self.agent_done)
        {
            if let Reply::Agent { file, .. } = &r.reply {
                self.agent_done.push(file.clone());
            }
            self.queue.push(r);
        }
        if self.queue.is_empty() || !self.screens.shown() {
            return;
        }
        let request = self.queue.remove(0);
        let wrong = self.answered.contains(&request.message);
        let t = self.seconds();
        let label =
            if request.message.contains("unlock disk") || request.message.contains("passphrase") {
                self.words.disk_password.to_string()
            } else {
                request.message.trim_end_matches([' ', ':']).to_string()
            };
        log(if wrong {
            "wrong password, asking again"
        } else {
            "asking for a password"
        });
        self.scene.prompt = Some(Prompt {
            label,
            status: if wrong {
                self.words.wrong_password.into()
            } else {
                String::new()
            },
            layout: keyboard_label(self.words),
            shake: wrong.then_some(t),
            ..Prompt::default()
        });
        self.asking = Some(Asking {
            request,
            secret: Secret::new(),
            since: t,
        });
    }

    fn keys(&mut self) {
        let Some(vt) = &self.vt else { return };
        let mut input = zeroize::Zeroizing::new([0u8; 128]);
        let n = vt.read(&mut input[..]);
        let t = self.seconds();
        let Some(asking) = &mut self.asking else {
            return;
        };
        if n == 0 {
            return;
        }
        let done = asking.secret.keys(&input[..n]);
        if let Some(p) = &mut self.scene.prompt {
            p.dots = asking.secret.characters();
            if asking.request.echo {
                p.shown = Some(String::from_utf8_lossy(asking.secret.bytes()).into_owned());
            }
            if p.dots > 0 && !done {
                p.status.clear();
            }
        }
        if done && let Some(asking) = self.asking.take() {
            self.waited += t - asking.since;
            self.answered.push(asking.request.message.clone());
            asking.request.answer(&asking.secret);
            if let Some(p) = &mut self.scene.prompt {
                p.status = self.words.unlocking.into();
                p.shake = None;
            }
        }
    }

    /// The model up to the moment the next picture is shown. Returns whether
    /// anything is in motion.
    fn advance(&mut self) -> bool {
        let t = self
            .screens
            .next_time()
            .saturating_sub(self.start)
            .as_secs_f64();
        let dt = t - self.last;
        self.last = t.max(self.last);
        let goal = self.boot.goal(self.boot_time());
        // Nothing moves until there is a picture to see it on.
        if self.screens.shown() {
            self.spring.advance(goal, dt);
        }
        self.scene.ring = self.spring.x;
        if let (Some(vt), Some(p), true) = (&self.vt, &mut self.scene.prompt, self.asking.is_some())
        {
            let caps = vt.caps_lock();
            let (on, wrong) = (self.words.caps_lock, self.words.wrong_password);
            let both = format!("{wrong} · {on}");
            if caps && (p.status.is_empty() || p.status == wrong) {
                p.status = if p.status.is_empty() { on.into() } else { both };
            } else if !caps && p.status == on {
                p.status.clear();
            } else if !caps && p.status == both {
                p.status = wrong.into();
            }
        }
        !self.spring.settled(goal) || self.scene.moving(t)
    }
}

fn load(paths: &[&str]) -> String {
    paths
        .iter()
        .find_map(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default()
}

/// Runs until told to quit. `ready` is called once commands can be sent.
pub fn run(listener: UnixListener, ready: impl FnOnce()) {
    let begun = now();
    guard_console();
    let _ = listener.set_nonblocking(true);
    let colours =
        Colours::parse_conf(&load(&["/etc/nexus/splash.conf", crate::CONF])).unwrap_or_default();
    let times = Times::parse(&load(&["/etc/nexus/splash-times", crate::TIMES])).unwrap_or_default();
    let vt = Vt::open();
    if let Some(vt) = &vt {
        vt.take();
        vt.set_background(colours.background);
    }
    let _ = std::fs::create_dir_all("/run/nexus-splash");
    let pid = std::process::id().to_string();
    let _ = std::fs::write(ipc::PID_FILE, &pid);
    // The compositor and systemd's console agent look for Plymouth's file.
    let _ = std::fs::create_dir_all("/run/plymouth");
    let _ = std::fs::write("/run/plymouth/pid", &pid);
    let netlink = uevents();
    let mut screens = Screens::new(super::cmdline_has("nexus.splash.debug"));
    screens.scan();
    let mut daemon = Daemon {
        screens,
        fonts: Fonts::load(),
        scene: Scene::new(colours),
        boot: Boot::new(times),
        spring: Spring::default(),
        vt,
        words: words(),
        start: now(),
        waited: 0.0,
        last: 0.0,
        asking: None,
        queue: Vec::new(),
        answered: Vec::new(),
        agent_done: Vec::new(),
        letting_go: Vec::new(),
        letting_go_since: 0.0,
        released: false,
        rooted: false,
        heard: 0.0,
    };
    log(&format!("started in {} ms", (now() - begun).as_millis()));
    ready();
    let mut scanned = now();
    loop {
        if STOP.load(Ordering::SeqCst) {
            daemon.quit(true);
            return;
        }
        daemon.next_request();
        let mut moving = false;
        if !daemon.released {
            moving = daemon.advance();
            let t = daemon.last;
            daemon
                .screens
                .submit(&daemon.scene, &daemon.fonts, t, moving);
            if !daemon.letting_go.is_empty()
                && ((daemon.spring.x >= 1.0 && daemon.screens.flushed())
                    || daemon.seconds() - daemon.letting_go_since > 1.2
                    || !daemon.screens.shown())
            {
                daemon.release();
                continue;
            }
            // A boot that stops reporting is stuck: show the console.
            if daemon.asking.is_none() && daemon.seconds() - daemon.heard - daemon.waited > 300.0 {
                log("no news for 300 s");
                daemon.quit(true);
                return;
            }
        }
        let card_fds = if daemon.released {
            Vec::new()
        } else {
            daemon.screens.fds()
        };
        let mut fds = vec![
            listener.as_raw_fd(),
            netlink.as_ref().map_or(-1, AsRawFd::as_raw_fd),
            daemon
                .vt
                .as_ref()
                .filter(|_| daemon.asking.is_some())
                .map_or(-1, Vt::fd),
        ];
        fds.extend(&card_fds);
        let mut wait = if daemon.released {
            Duration::from_secs(3600)
        } else {
            Duration::from_millis(if daemon.screens.any() { 200 } else { 50 })
        };
        if !daemon.released
            && let Some(w) = daemon.screens.wait(moving)
        {
            wait = wait.min(w);
        }
        let ready = poll(&fds, Some(wait));
        if ready[2] {
            daemon.keys();
        }
        for i in 0..card_fds.len() {
            if ready[3 + i] {
                daemon.screens.events(i, moving);
            }
        }
        if ready[1]
            && let Some(netlink) = &netlink
            && graphics_event(netlink)
            && !daemon.released
        {
            daemon.screens.scan();
        }
        if !daemon.released
            && !daemon.screens.shown()
            && now() - scanned > Duration::from_millis(250)
        {
            scanned = now();
            daemon.screens.scan();
        }
        if ready[0] {
            while let Ok((stream, _)) = listener.accept() {
                let _ = stream.set_nonblocking(false);
                if !daemon.command(stream) {
                    return;
                }
            }
        }
    }
}
