//! Another computer at this session (docs/remote-desktop.md).
//!
//! `nexus-remoted` gets pictures and gives input over a socket made here and
//! handed to the child, so no other program can. It has no Wayland connection.
//! What may be seen and done is decided here:
//! - while locked, the picture and the input are the lock screen's;
//! - while the password window is open, the picture is black and input is dropped;
//! - while another session or console is in front, nothing is drawn or typed;
//! - text consoles cannot be switched from the other side.

use crate::{
    capture::picture_stale,
    hdr::{self, render::Look},
    lockdown::{restart_delay, wait_or_kill},
    render,
    state::Nexus,
};
use nexus_ipc::{
    Event,
    remote::{Act, FD_ENV, Show, receive, send},
};
use shell_core::theme::WALLPAPER;
use smithay::{
    backend::{
        allocator::Fourcc,
        input::{Axis, AxisSource, ButtonState, KeyState},
        renderer::{
            Bind, ExportMem, Offscreen,
            damage::OutputDamageTracker,
            element::{
                Element as _, Id,
                utils::{Relocate, RelocateRenderElement},
            },
            gles::{GlesRenderer, GlesTexture},
            utils::CommitCounter,
        },
    },
    input::keyboard::{Keycode, xkb},
    reexports::calloop::channel,
    utils::{Physical, Point, Rectangle, Scale, Size, Transform},
    wayland::selection::{
        SelectionTarget,
        data_device::{request_data_device_client_selection, set_data_device_selection},
    },
};
use std::{
    collections::HashSet,
    io::{self, BufReader, Read, Write},
    os::{
        fd::{AsRawFd, BorrowedFd, OwnedFd},
        unix::{net::UnixStream, process::CommandExt},
    },
    path::PathBuf,
    process::Command,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

const PROGRAM: &str = "/usr/libexec/nexus-remoted";
/// The most clipboard text passed either way.
const CLIP: usize = nexus_ipc::remote::LINE / 8;
const TEXT: [&str; 3] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];
const KEY_BACKSPACE: u32 = 14;
const KEY_TAB: u32 = 15;
const KEY_ENTER: u32 = 28;
const KEY_SHIFT: u32 = 42;
const KEY_CAPS: u32 = 58;
const KEY_NUM: u32 = 69;
const KEY_ALTGR: u32 = 100;

#[derive(Default)]
pub struct Remote {
    link: Option<Link>,
    failures: u32,
}

/// What a pointer picture is made of: when this is the same, so is the picture.
type Shape = Vec<(Id, CommitCounter, Size<i32, Physical>)>;

/// The running `nexus-remoted`.
struct Link {
    id: u32,
    out: mpsc::Sender<Vec<u8>>,
    /// Who is signed in from another computer.
    from: Option<String>,
    /// The widest pointer their program takes; 0 draws it into the picture.
    pointer: u32,
    /// What they were last told of the pointer's shape.
    shape: Option<Shape>,
    /// Where they put the pointer, or where it was when they came.
    at: Option<Point<i32, Physical>>,
    /// It was moved from there by this computer's own mouse or pad: then it is
    /// drawn into the picture, as not every program moves its pointer when told.
    moved_here: bool,
    picture: Option<Picture>,
    size: (u32, u32),
    /// A picture is on its way and not yet passed on.
    waiting: bool,
    /// Something was drawn meanwhile.
    missed: bool,
    keys: HashSet<u32>,
    buttons: HashSet<u32>,
}

struct Picture {
    texture: GlesTexture,
    tracker: OutputDamageTracker,
    screen: String,
    size: Size<i32, Physical>,
    /// The scale it was drawn at; a new one draws everything again.
    scale: f64,
    /// Lock and password window as drawn: a change draws everything again.
    shows: (bool, bool),
}

fn line(message: &Show) -> Vec<u8> {
    let mut out = Vec::new();
    // Writing to a Vec does not fail.
    let _ = send(&mut out, message);
    out
}

/// The file the root helper makes while remote access is on.
fn on_file(nested: bool) -> PathBuf {
    if nested && let Some(path) = std::env::var_os("NEXUS_REMOTE_ON_FILE") {
        return path.into();
    }
    nexus_ipc::remote::on_file(rustix::process::getuid().as_raw())
}

/// The keys that write `ch` in `layout`, the modifier first.
fn keys_for(keymap: &xkb::Keymap, layout: u32, ch: char) -> Option<Vec<u32>> {
    let plain = match ch {
        '\n' | '\r' => Some(KEY_ENTER),
        '\t' => Some(KEY_TAB),
        '\u{8}' => Some(KEY_BACKSPACE),
        _ => None,
    };
    if let Some(code) = plain {
        return Some(vec![code]);
    }
    let modifiers = [None, Some(KEY_SHIFT), Some(KEY_ALTGR)];
    for (level, held) in modifiers.into_iter().enumerate() {
        for code in keymap.min_keycode().raw()..=keymap.max_keycode().raw() {
            let writes = keymap
                .key_get_syms_by_level(Keycode::new(code), layout, level as u32)
                .iter()
                .any(|sym| sym.key_char() == Some(ch));
            if writes && code > 8 {
                return Some(held.into_iter().chain([code - 8]).collect());
            }
        }
    }
    None
}

impl Nexus {
    /// Who is connected from another computer.
    pub fn remote_from(&self) -> Option<String> {
        self.remote.link.as_ref()?.from.clone()
    }

    fn remote_viewed(&self) -> bool {
        self.remote_from().is_some()
    }

    /// Start `nexus-remoted`, if remote access is on and it is not running.
    pub fn start_remote(&mut self) {
        if self.greeter || self.remote.link.is_some() || !on_file(self.nested).exists() {
            return;
        }
        let program = match std::env::var("NEXUS_REMOTED") {
            Ok(other) if self.nested => other,
            _ => PROGRAM.into(),
        };
        if let Err(err) = self.spawn_remote(&program) {
            tracing::warn!("cannot start {program}: {err}");
        }
    }

    fn spawn_remote(&mut self, program: &str) -> io::Result<()> {
        let (ours, theirs) = UnixStream::pair()?;
        let reader = ours.try_clone()?;
        let fd = theirs.as_raw_fd();
        let mut cmd = Command::new(program);
        cmd.env(FD_ENV, fd.to_string())
            .env_remove(crate::NOTIFY_ENV)
            .env_remove("LD_PRELOAD")
            .env_remove("LD_AUDIT")
            .env_remove("LD_LIBRARY_PATH");
        // A real session asks the real root helper, whatever the environment says.
        if !self.nested {
            cmd.env_remove("DBUS_SYSTEM_BUS_ADDRESS");
        }
        // SAFETY: only an async-signal-safe fcntl between fork and exec, on a
        // descriptor that stays open until after `spawn`.
        unsafe {
            cmd.pre_exec(move || {
                let fd = BorrowedFd::borrow_raw(fd);
                rustix::io::fcntl_setfd(fd, rustix::io::FdFlags::empty()).map_err(Into::into)
            });
        }
        crate::state::hears_signals(&mut cmd);
        let child = cmd.spawn()?;
        let id = child.id();

        let (out, queued) = mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            let mut to = ours;
            while let Ok(bytes) = queued.recv() {
                if to.write_all(&bytes).is_err() {
                    break;
                }
            }
            // The other end leaves when this closes, whoever still reads.
            let _ = to.shutdown(std::net::Shutdown::Both);
        });
        // Bounded: a flood of input waits in the socket, not here.
        let (acts, received) = channel::sync_channel::<Option<Act>>(256);
        std::thread::spawn(move || {
            let mut from = BufReader::new(reader);
            while let Ok(Some(act)) = receive::<Act>(&mut from) {
                if acts.send(Some(act)).is_err() {
                    return;
                }
            }
            let _ = acts.send(None);
        });
        self.handle
            .insert_source(received, move |event, _, state: &mut Nexus| {
                if state.remote.link.as_ref().is_none_or(|l| l.id != id) {
                    return;
                }
                match event {
                    channel::Event::Msg(Some(act)) => state.remote_act(act),
                    // It has gone or talks nonsense: nothing more of it counts.
                    channel::Event::Msg(None) | channel::Event::Closed => state.remote_left(),
                }
            })
            .map_err(|e| io::Error::other(e.to_string()))?;

        let (ended, end) = channel::channel::<bool>();
        let started = Instant::now();
        std::thread::spawn(move || {
            let success = wait_or_kill(id);
            drop(child);
            let _ = ended.send(success);
        });
        self.handle
            .insert_source(end, move |event, _, state: &mut Nexus| {
                let channel::Event::Msg(success) = event else {
                    return;
                };
                if state.remote.link.as_ref().is_some_and(|l| l.id == id) {
                    state.remote_left();
                    state.remote.link = None;
                }
                // Success means it was switched off.
                if !success {
                    if started.elapsed() > Duration::from_secs(60) {
                        state.remote.failures = 0;
                    }
                    let wait = restart_delay(state.remote.failures).max(Duration::from_secs(1));
                    state.remote.failures += 1;
                    state.after(wait, |state| state.start_remote());
                }
            })
            .map_err(|e| io::Error::other(e.to_string()))?;
        self.remote.link = Some(Link {
            id,
            out,
            from: None,
            pointer: 0,
            shape: None,
            at: None,
            moved_here: false,
            picture: None,
            size: (0, 0),
            waiting: false,
            missed: false,
            keys: HashSet::new(),
            buttons: HashSet::new(),
        });
        // It has to know the size before anybody connects.
        self.remote_size();
        Ok(())
    }

    fn remote_screen(&self) -> Option<(usize, Size<i32, Physical>)> {
        let primary = |i: &usize| {
            let name = self.screens[*i].name();
            self.wanted.get(&name).is_some_and(|w| w.primary)
        };
        let index = (0..self.screens.len()).find(primary).unwrap_or(0);
        let output = &self.screens.get(index)?.output;
        let size = output.current_transform().transform_size(output.current_mode()?.size);
        Some((index, size))
    }

    /// The pointer on the screen `index`, in the picture's pixels.
    fn remote_pointer_at(&self, index: usize) -> Option<Point<i32, Physical>> {
        let screen = &self.screens[index];
        let scale = screen.output.current_scale().fractional_scale();
        let at = self.pointer_location().to_i32_round::<i32>() - screen.rect().loc;
        screen
            .rect()
            .contains(self.pointer_location().to_i32_round())
            .then(|| at.to_f64().to_physical(scale).to_i32_round())
    }

    /// Whether the pointer was moved here since they last moved it.
    fn remote_watch_pointer(&mut self) {
        let Some(here) = self
            .remote_screen()
            .and_then(|(index, _)| self.remote_pointer_at(index))
        else {
            return;
        };
        if let Some(link) = &mut self.remote.link
            && *link.at.get_or_insert(here) != here
        {
            link.moved_here = true;
        }
    }

    /// Whether the pointer goes to them as a shape of its own, not in the picture.
    fn remote_pointer_apart(&self) -> bool {
        self.remote
            .link
            .as_ref()
            .is_some_and(|l| l.pointer > 0 && !l.moved_here)
    }

    /// Say how large the picture is, when that changed.
    fn remote_size(&mut self) {
        let Some((_, size)) = self.remote_screen() else {
            return;
        };
        let size = (size.w.max(0) as u32, size.h.max(0) as u32);
        if let Some(link) = &mut self.remote.link
            && link.size != size
        {
            link.size = size;
            link.picture = None;
            let _ = link.out.send(line(&Show::Screen { w: size.0, h: size.1 }));
        }
    }

    pub fn remote_disconnect(&mut self) {
        if let Some(link) = &self.remote.link {
            let _ = link.out.send(line(&Show::Disconnect));
        }
    }

    fn remote_announce(&mut self) {
        let from = self.remote_from();
        self.ipc.broadcast(&Event::Remote { from });
    }

    /// The other side is gone: let go of what it held.
    fn remote_left(&mut self) {
        self.remote_release();
        let Some(link) = &mut self.remote.link else {
            return;
        };
        let was = link.from.take().is_some();
        link.picture = None;
        link.waiting = false;
        link.missed = false;
        if was {
            tracing::info!("remote connection ended");
            self.remote_announce();
        }
    }

    fn remote_release(&mut self) {
        let Some(link) = &mut self.remote.link else {
            return;
        };
        let keys: Vec<u32> = link.keys.drain().collect();
        let buttons: Vec<u32> = link.buttons.drain().collect();
        for code in keys {
            self.remote_key_now(code, false);
        }
        for button in buttons {
            let time = self.now().as_millis() as u32;
            self.button(button, ButtonState::Released, time);
        }
    }

    /// Whether the other side may type and point now.
    fn remote_may_act(&self) -> bool {
        self.remote_viewed()
            && crate::backend::in_front(self)
            && (self.locked || self.guard.secure.is_none())
    }

    fn remote_key_now(&mut self, code: u32, down: bool) {
        let state = if down { KeyState::Pressed } else { KeyState::Released };
        let time = self.now().as_millis() as u32;
        let before = std::mem::replace(&mut self.remote_typing, true);
        // Kernel codes are 8 below those of the keymap.
        self.key(Keycode::new(code + 8), state, time);
        self.remote_typing = before;
    }

    fn remote_key(&mut self, code: u32, down: bool) {
        let Some(link) = &mut self.remote.link else {
            return;
        };
        // Releases only of what it pressed; a key already down stays as it is.
        let changed = if down {
            (1..256).contains(&code) && link.keys.insert(code)
        } else {
            link.keys.remove(&code)
        };
        if changed {
            self.remote_key_now(code, down);
        }
    }

    fn remote_char(&mut self, ch: char) {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let keys = keyboard.with_xkb_state(self, |context| {
            let Ok(xkb) = context.xkb().lock() else {
                return None;
            };
            let layout = xkb.active_layout().0;
            // SAFETY: the keymap is only read while the lock is held.
            keys_for(unsafe { xkb.keymap() }, layout, ch)
        });
        let Some(keys) = keys else {
            return;
        };
        for code in &keys {
            self.remote_key(*code, true);
        }
        for code in keys.iter().rev() {
            self.remote_key(*code, false);
        }
    }

    fn remote_act(&mut self, act: Act) {
        match act {
            Act::Connected { from, pointer } => {
                let from: String = from.chars().filter(|c| !c.is_control()).take(64).collect();
                tracing::info!(%from, "remote connection");
                if let Some(link) = &mut self.remote.link {
                    link.from = Some(from);
                    link.pointer = pointer;
                    link.shape = None;
                    link.at = None;
                    link.moved_here = false;
                    link.picture = None;
                    link.waiting = false;
                }
                // Somebody is here: the screens' power and the idle clock.
                self.activity();
                self.remote_announce();
                self.schedule_redraw();
                return;
            }
            Act::Disconnected => return self.remote_left(),
            Act::Seen => {
                let missed = self.remote.link.as_mut().is_some_and(|l| {
                    l.waiting = false;
                    std::mem::take(&mut l.missed)
                });
                if missed {
                    self.schedule_redraw();
                }
                return;
            }
            _ => {}
        }
        if !self.remote_may_act() {
            return;
        }
        self.activity();
        let time = self.now().as_millis() as u32;
        match act {
            Act::Key { code, down } => self.remote_key(code, down),
            Act::Char { ch, down: true } => self.remote_char(ch),
            Act::Locks { caps, num } => {
                let Some(now) = self.seat.get_keyboard().map(|k| k.modifier_state()) else {
                    return;
                };
                for (code, differs) in
                    [(KEY_CAPS, caps != now.caps_lock), (KEY_NUM, num != now.num_lock)]
                {
                    if differs {
                        self.remote_key(code, true);
                        self.remote_key(code, false);
                    }
                }
            }
            Act::Move { x, y } => {
                let Some((index, _)) = self.remote_screen() else {
                    return;
                };
                let screen = &self.screens[index];
                let scale = screen.output.current_scale().fractional_scale();
                let rect = screen.rect();
                let at = (
                    f64::from(rect.loc.x) + (f64::from(x) / scale).min(f64::from(rect.size.w - 1)),
                    f64::from(rect.loc.y) + (f64::from(y) / scale).min(f64::from(rect.size.h - 1)),
                );
                self.pointer_to(at.into(), u64::from(time));
                if let Some(now) = self.remote_pointer_at(index)
                    && let Some(link) = &mut self.remote.link
                {
                    link.at = Some(now);
                    link.moved_here = false;
                }
            }
            Act::Button { button, down } if (0x110..=0x114).contains(&button) => {
                let Some(link) = &mut self.remote.link else {
                    return;
                };
                let changed = if down {
                    link.buttons.insert(button)
                } else {
                    link.buttons.remove(&button)
                };
                if changed {
                    let state = if down { ButtonState::Pressed } else { ButtonState::Released };
                    self.button(button, state, time);
                }
            }
            Act::Wheel { x, y } => {
                for (axis, steps) in [(Axis::Horizontal, x), (Axis::Vertical, y)] {
                    let steps = steps.clamp(-1200, 1200);
                    if steps != 0 {
                        self.wheel(axis, AxisSource::Wheel, f64::from(steps), time);
                    }
                }
            }
            Act::Clipboard { text } => self.remote_paste(text),
            _ => {}
        }
    }

    /// Text copied on the other computer.
    fn remote_paste(&mut self, text: String) {
        if self.guarded() || text.len() > CLIP {
            return;
        }
        let types: Vec<String> = TEXT.iter().map(|t| (*t).to_owned()).collect();
        if let Some(xwm) = self.xwm.as_mut() {
            let _ = xwm.new_selection(SelectionTarget::Clipboard, Some(types.clone()));
        }
        set_data_device_selection(&self.display, &self.seat, types, Some(Arc::from(text)));
    }

    /// A program here copied something offered as `types`.
    pub fn remote_copied(&mut self, types: Vec<String>) {
        if !self.remote_viewed() {
            return;
        }
        let Some(kind) = TEXT.iter().find(|t| types.iter().any(|o| o == *t)) else {
            return;
        };
        // The selection is in place only once this request is done with.
        self.after(Duration::ZERO, move |state| {
            if state.guarded() || !state.remote_viewed() {
                return;
            }
            let (Some(link), Ok((from, to))) = (&state.remote.link, io::pipe()) else {
                return;
            };
            let out = link.out.clone();
            if request_data_device_client_selection(&state.seat, (*kind).into(), to.into()).is_ok() {
                std::thread::spawn(move || {
                    let mut text = String::new();
                    if from.take(CLIP as u64 + 1).read_to_string(&mut text).is_ok()
                        && text.len() <= CLIP
                    {
                        let _ = out.send(line(&Show::Clipboard { text }));
                    }
                });
            }
        });
    }
}

/// Write the other computer's text to a program here that pastes it.
pub fn give(text: Arc<str>, to: OwnedFd) {
    std::thread::spawn(move || std::fs::File::from(to).write_all(text.as_bytes()));
}

/// Send what changed since the last picture. Called by the backend while drawing.
pub fn run(state: &mut Nexus, renderer: &mut GlesRenderer) {
    if !state.remote_viewed() {
        return;
    }
    state.remote_size();
    state.remote_watch_pointer();
    let shows = (state.locked, !state.locked && state.guard.secure.is_some());
    // Behind the password window nothing is held down, and no old text waits.
    if state.guarded()
        && state.remote.link.as_ref().is_some_and(|l| {
            l.picture.as_ref().is_some_and(|p| p.shows != shows)
        })
    {
        state.remote_release();
        if let Some(link) = &state.remote.link {
            let _ = link.out.send(line(&Show::Clipboard { text: String::new() }));
        }
    }
    let Some(link) = &mut state.remote.link else {
        return;
    };
    if link.waiting {
        link.missed = true;
        return;
    }
    let picture = link.picture.take();
    match draw(state, renderer, picture, shows) {
        Ok((picture, mut messages)) => {
            match pointer(state, renderer, shows.1) {
                Ok(news) => messages.extend(news),
                Err(err) => tracing::warn!("cannot draw the pointer for the other computer: {err}"),
            }
            if let Some(link) = &mut state.remote.link {
                link.picture = Some(picture);
                if !messages.is_empty() {
                    link.waiting = true;
                    for message in messages {
                        let _ = link.out.send(message);
                    }
                    let _ = link.out.send(line(&Show::End));
                }
            }
        }
        Err(err) => tracing::warn!("cannot draw for the other computer: {err}"),
    }
}

/// The pointer's shape for them, when it changed. None while the pointer is in
/// the picture, behind the password window (`hidden`) or on another screen.
fn pointer(
    state: &mut Nexus,
    renderer: &mut GlesRenderer,
    hidden: bool,
) -> Result<Option<Vec<u8>>, Box<dyn std::error::Error>> {
    let (index, _) = state.remote_screen().ok_or("no screen")?;
    let Some(most) = state.remote.link.as_ref().map(|l| l.pointer).filter(|p| *p > 0) else {
        return Ok(None);
    };
    let show = !hidden && state.remote_pointer_apart() && state.remote_pointer_at(index).is_some();
    let now = state.now();
    let (elements, hot) = render::pointer_apart(state, renderer, now, index, false);
    let scale = Scale::from(state.screens[index].output.current_scale().fractional_scale());
    let elements = if show { elements } else { Vec::new() };
    let shape: Shape = elements
        .iter()
        .map(|e| (e.id().clone(), e.current_commit(), e.geometry(scale).size))
        .collect();
    let Some(link) = &mut state.remote.link else {
        return Ok(None);
    };
    if link.shape.as_ref() == Some(&shape) {
        return Ok(None);
    }
    link.shape = Some(shape);
    let hidden_shape = line(&Show::Pointer { w: 0, h: 0, x: 0, y: 0 });
    let Some(area) = elements
        .iter()
        .map(|e| e.geometry(scale))
        .reduce(|a, b| a.merge(b))
        .filter(|a| a.size.w > 0 && a.size.h > 0 && a.size.w <= 1024 && a.size.h <= 1024)
    else {
        return Ok(Some(hidden_shape));
    };
    let moved: Vec<_> = elements
        .into_iter()
        .map(|e| RelocateRenderElement::from_element(e, (-area.loc.x, -area.loc.y), Relocate::Relative))
        .collect();
    let mut texture: GlesTexture =
        renderer.create_buffer(Fourcc::Abgr8888, (area.size.w, area.size.h).into())?;
    let mut target = renderer.bind(&mut texture)?;
    OutputDamageTracker::new(area.size, scale, Transform::Normal).render_output(
        renderer,
        &mut target,
        0,
        &moved,
        [0.0, 0.0, 0.0, 0.0],
    )?;
    let mapping = renderer.copy_framebuffer(
        &target,
        Rectangle::from_size((area.size.w, area.size.h).into()),
        Fourcc::Abgr8888,
    )?;
    let bytes = area.size.w as usize * area.size.h as usize * 4;
    let drawn = renderer.map_texture(&mapping)?.get(..bytes).ok_or("short read")?;
    let spot = hot - area.loc;
    let Some(fit) = fit_pointer(drawn, area.size.w, area.size.h, (spot.x, spot.y), most as i32)
    else {
        return Ok(Some(hidden_shape));
    };
    let mut message = line(&Show::Pointer {
        w: fit.w as u32,
        h: fit.h as u32,
        x: fit.hot.0 as u32,
        y: fit.hot.1 as u32,
    });
    message.extend_from_slice(&fit.rgba);
    Ok(Some(message))
}

struct Fitted {
    w: i32,
    h: i32,
    hot: (i32, i32),
    rgba: Vec<u8>,
}

/// A shape without its clear border, no wider or higher than `most`, still
/// with its hot spot. `None` when nothing of it shows.
fn fit_pointer(rgba: &[u8], w: i32, h: i32, hot: (i32, i32), most: i32) -> Option<Fitted> {
    let shows = |x: i32, y: i32| rgba[(y * w + x) as usize * 4 + 3] != 0;
    let left = (0..w).find(|&x| (0..h).any(|y| shows(x, y)))?;
    let right = (0..w).rev().find(|&x| (0..h).any(|y| shows(x, y)))?;
    let top = (0..h).find(|&y| (0..w).any(|x| shows(x, y)))?;
    let bottom = (0..h).rev().find(|&y| (0..w).any(|x| shows(x, y)))?;
    // The hot spot belongs to the shape, also where it is clear.
    let hot = (hot.0.clamp(0, w - 1), hot.1.clamp(0, h - 1));
    let span = |from: i32, to: i32, spot: i32| {
        let (from, to) = (from.min(spot), to.max(spot));
        let size = (to - from + 1).min(most);
        // What has to go is cut off the far end, as far as the hot spot lets.
        (from.max(spot - size + 1), size)
    };
    let (x, width) = span(left, right, hot.0);
    let (y, height) = span(top, bottom, hot.1);
    let mut out = Vec::with_capacity((width * height * 4) as usize);
    for row in y..y + height {
        let start = (row * w + x) as usize * 4;
        out.extend_from_slice(&rgba[start..start + width as usize * 4]);
    }
    Some(Fitted {
        w: width,
        h: height,
        hot: (hot.0 - x, hot.1 - y),
        rgba: out,
    })
}

type Drawn = (Picture, Vec<Vec<u8>>);

fn draw(
    state: &mut Nexus,
    renderer: &mut GlesRenderer,
    picture: Option<Picture>,
    shows: (bool, bool),
) -> Result<Drawn, Box<dyn std::error::Error>> {
    let (index, size) = state.remote_screen().ok_or("no screen")?;
    let name = state.screens[index].name();
    let scale = state.screens[index].output.current_scale().fractional_scale();
    let hidden = shows.1;
    let kept = picture.filter(|p| {
        p.screen == name && !picture_stale((p.size, p.scale), (size, scale)) && p.shows == shows
    });
    let (mut picture, age) = match kept {
        Some(picture) => (picture, 1),
        None => {
            let texture = renderer.create_buffer(Fourcc::Abgr8888, (size.w, size.h).into())?;
            let tracker = OutputDamageTracker::new(size, scale, Transform::Normal);
            let picture = Picture {
                texture,
                tracker,
                screen: name.clone(),
                size,
                scale,
                shows,
            };
            (picture, 0)
        }
    };
    let now = state.now();
    let apart = state.remote_pointer_apart();
    let build = |state: &mut Nexus, renderer: &mut GlesRenderer| {
        render::without_marks(state, |state| {
            let mut all = if apart {
                render::pointer_apart(state, renderer, now, index, true).0
            } else {
                Vec::new()
            };
            all.extend(render::elements(state, renderer, now, Some(index), !apart));
            all
        })
    };
    let linear = state
        .hdr
        .sdr(&name)
        .or_else(|| hdr::needs_linear(state, &name).then_some(hdr::color::SDR_NITS.2));
    let elements = match linear {
        _ if hidden => Vec::new(),
        Some(sdr) => {
            let look = Look {
                size,
                scale,
                transform: state.screens[index].output.current_transform(),
                sdr: sdr as f32,
                clear: WALLPAPER.to_f32().into(),
                // As for every capture: the grey evening is for this screen only.
                grey: None,
            };
            vec![hdr::for_screenshot(state, renderer, &mut None, look, build)?]
        }
        None => build(state, renderer),
    };
    let clear = if hidden {
        [0.0, 0.0, 0.0, 1.0]
    } else {
        WALLPAPER.to_f32()
    };
    let mut target = renderer.bind(&mut picture.texture)?;
    let result = picture
        .tracker
        .render_output(renderer, &mut target, age, &elements, clear)?;
    let full = Rectangle::from_size(size);
    let mut parts: Vec<Rectangle<i32, Physical>> = result
        .damage
        .map(|d| d.iter().filter_map(|r| r.intersection(full)).collect())
        .unwrap_or_default();
    parts.retain(|r| r.size.w > 0 && r.size.h > 0);
    if parts.len() > 8 {
        parts = parts.into_iter().reduce(|a, b| a.merge(b)).into_iter().collect();
    }
    let mut messages = Vec::with_capacity(parts.len());
    for part in parts {
        let mapping = renderer.copy_framebuffer(
            &target,
            Rectangle::new((part.loc.x, part.loc.y).into(), (part.size.w, part.size.h).into()),
            Fourcc::Abgr8888,
        )?;
        let pixels = renderer.map_texture(&mapping)?;
        let bytes = part.size.w as usize * part.size.h as usize * 4;
        let mut message = line(&Show::Tile {
            x: part.loc.x as u32,
            y: part.loc.y as u32,
            w: part.size.w as u32,
            h: part.size.h as u32,
        });
        message.extend_from_slice(pixels.get(..bytes).ok_or("short read")?);
        messages.push(message);
    }
    drop(target);
    Ok((picture, messages))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `w` x `h` clear, with the pixels named by `drawn` opaque.
    fn shape(w: i32, h: i32, drawn: &[(i32, i32)]) -> Vec<u8> {
        let mut rgba = vec![0; (w * h * 4) as usize];
        for &(x, y) in drawn {
            rgba[(y * w + x) as usize * 4 + 3] = 255;
        }
        rgba
    }

    #[test]
    fn a_pointer_loses_its_clear_border_and_keeps_its_hot_spot() {
        let fit = fit_pointer(&shape(8, 8, &[(2, 3), (4, 5)]), 8, 8, (2, 3), 96).unwrap();
        assert_eq!((fit.w, fit.h, fit.hot, fit.rgba.len()), (3, 3, (0, 0), 36));
        assert_eq!((fit.rgba[3], fit.rgba[35]), (255, 255));
        // A hot spot outside what is drawn widens the shape to it.
        let fit = fit_pointer(&shape(8, 8, &[(4, 4)]), 8, 8, (1, 4), 96).unwrap();
        assert_eq!((fit.w, fit.hot), (4, (0, 0)));
        assert!(fit_pointer(&shape(8, 8, &[]), 8, 8, (0, 0), 96).is_none());
    }

    #[test]
    fn a_pointer_too_large_for_them_is_cut_around_its_hot_spot() {
        let all: Vec<_> = (0..64).flat_map(|y| (0..64).map(move |x| (x, y))).collect();
        let drawn = shape(64, 64, &all);
        for hot in [(0, 0), (32, 40), (63, 63)] {
            let fit = fit_pointer(&drawn, 64, 64, hot, 32).unwrap();
            assert_eq!((fit.w, fit.h, fit.rgba.len()), (32, 32, 32 * 32 * 4), "{hot:?}");
            assert!((0..32).contains(&fit.hot.0) && (0..32).contains(&fit.hot.1), "{hot:?}");
        }
    }
}
