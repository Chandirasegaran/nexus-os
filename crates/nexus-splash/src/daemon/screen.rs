//! The screens. Real graphics drivers get two dumb buffers per output and page
//! flips; before one is there, the firmware's framebuffer (fbdev) shows the
//! same picture, paced by a timer.

use super::scene::{self, Rect, Scene};
use super::text::Fonts;
use super::{log, now};
use crate::colours::Colours;
use drm::Device as _;
use drm::buffer::{Buffer as _, DrmFourcc};
use drm::control::{
    Device as _, Event, Mode, ModeTypeFlags, PageFlipFlags, connector, crtc,
    dumbbuffer::DumbMapping, framebuffer,
};
use std::collections::HashMap;
use std::fs::File;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::time::Duration;

/// What a buffer holds: for every rectangle, where it is and which contents.
#[derive(Default)]
struct Painted {
    items: HashMap<u8, (Rect, u64)>,
    background: Option<Colours>,
}

struct Surface<'a> {
    pixels: &'a mut [u8],
    pitch: usize,
    w: u32,
    h: u32,
}

impl Surface<'_> {
    fn fill(&mut self, rect: Rect, c: crate::colours::Rgb) {
        let (x0, x1) = (
            rect.x.max(0) as usize,
            ((rect.x + rect.w as i32).max(0) as usize).min(self.w as usize),
        );
        let (y0, y1) = (
            rect.y.max(0) as usize,
            ((rect.y + rect.h as i32).max(0) as usize).min(self.h as usize),
        );
        if x0 >= x1 {
            return;
        }
        let row: Vec<u8> = [c.2, c.1, c.0, 255].repeat(x1 - x0);
        for y in y0..y1 {
            let at = y * self.pitch + x0 * 4;
            self.pixels[at..at + row.len()].copy_from_slice(&row);
        }
    }

    /// Copies an opaque RGBA picture as XRGB8888.
    fn copy(&mut self, rect: Rect, picture: &tiny_skia::Pixmap) {
        let mut row = vec![0u8; rect.w as usize * 4];
        for (y, line) in picture.data().chunks_exact(rect.w as usize * 4).enumerate() {
            let to_y = rect.y + y as i32;
            if to_y < 0 || to_y >= self.h as i32 {
                continue;
            }
            for (to, from) in row
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(line.as_chunks::<4>().0)
            {
                to.copy_from_slice(&[from[2], from[1], from[0], 255]);
            }
            let skip = (-rect.x).max(0) as usize;
            let x = rect.x.max(0) as usize;
            let n = (rect.w as usize - skip).min((self.w as usize).saturating_sub(x));
            let at = to_y as usize * self.pitch + x * 4;
            self.pixels[at..at + n * 4].copy_from_slice(&row[skip * 4..(skip + n) * 4]);
        }
    }

    /// Brings the buffer up to date. Returns whether anything changed.
    fn paint(&mut self, painted: &mut Painted, scene: &Scene, fonts: &Fonts, t: f64) -> bool {
        let items = scene::items(scene, self.w, self.h, t);
        let colours = scene.colours;
        let mut changed = false;
        if painted.background != Some(colours) {
            let all = Rect {
                x: 0,
                y: 0,
                w: self.w,
                h: self.h,
            };
            self.fill(all, colours.background);
            painted.items.clear();
            painted.background = Some(colours);
            changed = true;
        }
        let gone: Vec<u8> = painted
            .items
            .iter()
            .filter(|(id, (rect, _))| !items.iter().any(|i| i.id == **id && i.rect == *rect))
            .map(|(id, _)| *id)
            .collect();
        for id in gone {
            if let Some((rect, _)) = painted.items.remove(&id) {
                self.fill(rect, colours.background);
                changed = true;
            }
        }
        for item in &items {
            let key = item.key(&colours);
            if painted.items.get(&item.id).is_some_and(|(_, k)| *k == key) {
                continue;
            }
            if let Some(picture) = scene::render(item, &colours, fonts) {
                self.copy(item.rect, &picture);
                painted.items.insert(item.id, (item.rect, key));
                changed = true;
            }
        }
        changed
    }
}

struct Card(File);

impl AsFd for Card {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}
impl drm::Device for Card {}
impl drm::control::Device for Card {}

struct Buffer {
    map: DumbMapping<'static>,
    fb: framebuffer::Handle,
    pitch: usize,
    painted: Painted,
}

struct Output {
    crtc: crtc::Handle,
    connector: connector::Handle,
    name: String,
    mode: Mode,
    buffers: [Buffer; 2],
    front: usize,
    lit: bool,
    pending: bool,
    /// Seconds between two refreshes.
    period: f64,
    last_flip: Option<(Duration, u32)>,
    submitted: Duration,
    /// Flips that came back much faster than the refresh: this driver does
    /// not wait for the screen, so a timer has to.
    early: u8,
    timer: Option<Duration>,
}

impl Output {
    fn size(&self) -> (u32, u32) {
        let (w, h) = self.mode.size();
        (u32::from(w), u32::from(h))
    }

    fn paint(&mut self, index: usize, scene: &Scene, fonts: &Fonts, t: f64) -> bool {
        let (w, h) = self.size();
        let b = &mut self.buffers[index];
        let mut surface = Surface {
            pixels: &mut b.map,
            pitch: b.pitch,
            w,
            h,
        };
        surface.paint(&mut b.painted, scene, fonts, t)
    }

    /// Whether the buffer on screen shows something else than the scene.
    fn stale(&self, scene: &Scene, t: f64) -> bool {
        let (w, h) = self.size();
        let painted = &self.buffers[self.front].painted;
        let items = scene::items(scene, w, h, t);
        painted.background != Some(scene.colours)
            || painted.items.len() != items.len()
            || items
                .iter()
                .any(|i| painted.items.get(&i.id) != Some(&(i.rect, i.key(&scene.colours))))
    }
}

fn refresh_period(mode: &Mode) -> f64 {
    let (_, _, htotal) = mode.hsync();
    let (_, _, vtotal) = mode.vsync();
    let clock = f64::from(mode.clock()) * 1000.0;
    if clock > 0.0 {
        f64::from(htotal) * f64::from(vtotal) / clock
    } else {
        1.0 / 60.0
    }
}

struct Kms {
    card: Card,
    path: String,
    outputs: Vec<Output>,
    master: bool,
}

impl Kms {
    fn open(path: &str) -> Option<Self> {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .ok()?;
        let card = Card(file);
        let res = card.resource_handles().ok()?;
        let mut outputs = Vec::new();
        let mut used: Vec<crtc::Handle> = Vec::new();
        for &handle in res.connectors() {
            let Ok(info) = card.get_connector(handle, true) else {
                continue;
            };
            if info.state() != connector::State::Connected || info.modes().is_empty() {
                continue;
            }
            let current = info
                .current_encoder()
                .and_then(|e| card.get_encoder(e).ok())
                .and_then(|e| e.crtc());
            let crtc = current.filter(|c| !used.contains(c)).or_else(|| {
                info.encoders()
                    .iter()
                    .filter_map(|&e| card.get_encoder(e).ok())
                    .flat_map(|e| res.filter_crtcs(e.possible_crtcs()))
                    .find(|c| !used.contains(c))
            });
            let Some(crtc) = crtc else { continue };
            // The firmware's (or the last program's) mode where there is one:
            // no mode change, no flash.
            let kept = card
                .get_crtc(crtc)
                .ok()
                .and_then(|c| c.mode())
                .filter(|m| info.modes().contains(m));
            // A mode asked for on the kernel command line wins.
            let of_type = |t| {
                info.modes()
                    .iter()
                    .find(|m| m.mode_type().contains(t))
                    .copied()
            };
            let mode = of_type(ModeTypeFlags::USERDEF)
                .or(kept)
                .or_else(|| of_type(ModeTypeFlags::PREFERRED))
                .unwrap_or(info.modes()[0]);
            let (w, h) = mode.size();
            let Some(buffers) = Self::buffer(&card, (w.into(), h.into()))
                .zip(Self::buffer(&card, (w.into(), h.into())))
            else {
                continue;
            };
            used.push(crtc);
            outputs.push(Output {
                crtc,
                connector: handle,
                name: format!("{:?}-{}", info.interface(), info.interface_id()),
                period: refresh_period(&mode),
                mode,
                buffers: [buffers.0, buffers.1],
                front: 0,
                lit: false,
                pending: false,
                last_flip: None,
                submitted: Duration::ZERO,
                early: 0,
                timer: None,
            });
        }
        if outputs.is_empty() {
            return None;
        }
        Some(Self {
            card,
            path: path.into(),
            outputs,
            master: false,
        })
    }

    fn buffer(card: &Card, size: (u32, u32)) -> Option<Buffer> {
        let dumb = card
            .create_dumb_buffer(size, DrmFourcc::Xrgb8888, 32)
            .ok()?;
        let fb = card.add_framebuffer(&dumb, 24, 32).ok()?;
        let pitch = dumb.pitch() as usize;
        // Lives as long as the card stays open.
        let dumb = Box::leak(Box::new(dumb));
        let map = card.map_dumb_buffer(dumb).ok()?;
        Some(Buffer {
            map,
            fb,
            pitch,
            painted: Painted::default(),
        })
    }
}

struct FbDev {
    pixels: *mut u8,
    length: usize,
    pitch: usize,
    w: u32,
    h: u32,
    painted: Painted,
    next: Duration,
    _file: File,
}

impl FbDev {
    fn open() -> Option<Self> {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/fb0")
            .ok()?;
        let mut var = [0u32; 40];
        let mut fix = [0u8; 80];
        // SAFETY: the buffers are as large as fb_var_screeninfo and
        // fb_fix_screeninfo.
        let ok = unsafe {
            libc::ioctl(file.as_raw_fd(), 0x4600 as libc::Ioctl, var.as_mut_ptr()) == 0
                && libc::ioctl(file.as_raw_fd(), 0x4602 as libc::Ioctl, fix.as_mut_ptr()) == 0
        };
        let (w, h, bpp) = (var[0], var[1], var[6]);
        let pitch = u32::from_ne_bytes(fix[48..52].try_into().ok()?) as usize;
        if !ok || bpp != 32 || w == 0 || h == 0 || pitch < w as usize * 4 {
            return None;
        }
        let length = pitch * h as usize;
        // SAFETY: mapping the framebuffer's visible memory.
        let pixels = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                length,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        (pixels != libc::MAP_FAILED).then(|| Self {
            pixels: pixels.cast(),
            length,
            pitch,
            w,
            h,
            painted: Painted::default(),
            next: Duration::ZERO,
            _file: file,
        })
    }

    fn paint(&mut self, scene: &Scene, fonts: &Fonts, t: f64) {
        // SAFETY: the mapping is `length` bytes and only this struct uses it.
        let pixels = unsafe { std::slice::from_raw_parts_mut(self.pixels, self.length) };
        Surface {
            pixels,
            pitch: self.pitch,
            w: self.w,
            h: self.h,
        }
        .paint(&mut self.painted, scene, fonts, t);
    }
}

impl Drop for FbDev {
    fn drop(&mut self) {
        // SAFETY: the mapping made in open().
        unsafe { libc::munmap(self.pixels.cast(), self.length) };
    }
}

/// A page flip, or a timer's frame, happened: the next picture is for this
/// moment (CLOCK_MONOTONIC).
#[derive(Default)]
pub struct Screens {
    cards: Vec<Kms>,
    fbdev: Option<FbDev>,
    /// Frame log, if the kernel command line asks for it.
    pub frames: Option<Vec<String>>,
}

fn card_paths() -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir("/dev/dri")
        .map(|d| {
            d.flatten()
                .map(|e| e.path().to_string_lossy().into_owned())
                .filter(|p| p.contains("/card"))
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

impl Screens {
    /// `log_frames` keeps the time between flips.
    pub fn new(log_frames: bool) -> Self {
        Self {
            frames: log_frames.then(Vec::new),
            ..Self::default()
        }
    }

    /// Takes up new graphics cards and drops the ones that went away.
    pub fn scan(&mut self) {
        let paths = card_paths();
        self.cards.retain(|k| {
            let there = paths.contains(&k.path) && k.card.resource_handles().is_ok();
            if !there {
                log(&format!("{} went away", k.path));
            }
            there
        });
        for path in &paths {
            if self.cards.iter().any(|k| k.path == *path) {
                continue;
            }
            if let Some(kms) = Kms::open(path) {
                let what: Vec<String> = kms
                    .outputs
                    .iter()
                    .map(|o| {
                        format!(
                            "{} {}x{} {:.3} Hz",
                            o.name,
                            o.size().0,
                            o.size().1,
                            1.0 / o.period
                        )
                    })
                    .collect();
                log(&format!("screen {path}: {}", what.join(", ")));
                self.cards.push(kms);
            }
        }
        if !paths.is_empty() {
            self.fbdev = None;
        } else if self.fbdev.is_none() {
            self.fbdev = FbDev::open();
            if let Some(f) = &self.fbdev {
                log(&format!("firmware framebuffer {}x{}", f.w, f.h));
            }
        }
    }

    /// Draws the picture into the console's framebuffer too. The kernel shows
    /// that one for a moment when the console is switched.
    pub fn paint_console(&self, scene: &Scene, fonts: &Fonts) {
        if let Some(mut console) = FbDev::open() {
            console.paint(scene, fonts, 0.0);
        }
    }

    pub fn any(&self) -> bool {
        !self.cards.is_empty() || self.fbdev.is_some()
    }

    /// Whether a picture of ours is on a screen.
    pub fn shown(&self) -> bool {
        self.fbdev.is_some() || self.cards.iter().any(|k| k.outputs.iter().any(|o| o.lit))
    }

    pub fn fds(&self) -> Vec<i32> {
        self.cards.iter().map(|k| k.card.0.as_raw_fd()).collect()
    }

    fn take_master(kms: &mut Kms) -> bool {
        if !kms.master {
            kms.master = kms.card.acquire_master_lock().is_ok();
        }
        kms.master
    }

    /// Starts whatever can start: the first picture of a screen, or a flip
    /// after a quiet time or a timer. `t` is the time the scene shows.
    pub fn submit(&mut self, scene: &Scene, fonts: &Fonts, t: f64, moving: bool) {
        let clock = now();
        if let Some(fb) = &mut self.fbdev
            && clock >= fb.next
        {
            fb.paint(scene, fonts, t);
            fb.next = clock + Duration::from_micros(16_667);
        }
        for kms in &mut self.cards {
            if !Self::take_master(kms) {
                continue;
            }
            for o in &mut kms.outputs {
                if !o.lit {
                    o.paint(o.front, scene, fonts, t);
                    let fb = o.buffers[o.front].fb;
                    match kms
                        .card
                        .set_crtc(o.crtc, Some(fb), (0, 0), &[o.connector], Some(o.mode))
                    {
                        Ok(()) => o.lit = true,
                        Err(err) => log(&format!("cannot set {}: {err}", o.name)),
                    }
                    continue;
                }
                if o.pending || o.timer.is_some_and(|due| clock < due) {
                    // A lost event must not stop the picture.
                    if o.pending && clock.saturating_sub(o.submitted) > Duration::from_secs(1) {
                        o.pending = false;
                    }
                    continue;
                }
                o.timer = None;
                if !moving && !o.stale(scene, t) {
                    o.last_flip = None;
                    continue;
                }
                let back = 1 - o.front;
                o.paint(back, scene, fonts, t);
                if kms
                    .card
                    .page_flip(o.crtc, o.buffers[back].fb, PageFlipFlags::EVENT, None)
                    .is_ok()
                {
                    o.front = back;
                    o.pending = true;
                    o.submitted = clock;
                } else {
                    o.timer = Some(clock + Duration::from_millis(16));
                }
            }
        }
    }

    /// Reads the flip events. Returns whether a screen is ready for its next
    /// picture.
    pub fn events(&mut self, index: usize, moving: bool) -> bool {
        let Some(kms) = self.cards.get_mut(index) else {
            return false;
        };
        let Ok(events) = kms.card.receive_events() else {
            return false;
        };
        let mut ready = false;
        for event in events {
            let Event::PageFlip(flip) = event else {
                continue;
            };
            let Some(o) = kms.outputs.iter_mut().find(|o| o.crtc == flip.crtc) else {
                continue;
            };
            o.pending = false;
            ready = true;
            if let Some((then, frame)) = o.last_flip {
                let gap = flip.duration.saturating_sub(then).as_secs_f64();
                if gap < 0.6 * o.period {
                    o.early = o.early.saturating_add(1);
                } else if o.early < 3 {
                    o.early = 0;
                }
                if let Some(frames) = &mut self.frames
                    && frames.len() < 40_000
                {
                    frames.push(format!(
                        "{} {} {} {:.0}",
                        o.name,
                        // Refreshes since the flip before: 1 is none missed.
                        flip.frame.wrapping_sub(frame),
                        flip.duration.saturating_sub(then).as_micros(),
                        o.period * 1e6
                    ));
                }
            }
            o.last_flip = moving.then_some((flip.duration, flip.frame));
            if o.early >= 3 {
                o.timer = Some(o.submitted + Duration::from_secs_f64(o.period));
            }
        }
        ready
    }

    /// The presentation time of the next picture.
    pub fn next_time(&self) -> Duration {
        let period = self
            .cards
            .iter()
            .flat_map(|k| &k.outputs)
            .map(|o| o.period)
            .fold(1.0 / 60.0, f64::min);
        now() + Duration::from_secs_f64(period)
    }

    /// How long the loop may sleep for the screens' sake.
    pub fn wait(&self, moving: bool) -> Option<Duration> {
        let clock = now();
        let mut out: Option<Duration> = None;
        let mut at_most = |d: Duration| out = Some(out.map_or(d, |o| o.min(d)));
        if moving && let Some(fb) = &self.fbdev {
            at_most(fb.next.saturating_sub(clock));
        }
        for o in self.cards.iter().flat_map(|k| &k.outputs) {
            if let Some(due) = o.timer {
                at_most(due.saturating_sub(clock));
            }
        }
        out
    }

    /// Whether every screen has been given the latest picture.
    pub fn flushed(&self) -> bool {
        self.cards
            .iter()
            .flat_map(|k| &k.outputs)
            .all(|o| !o.pending)
    }

    /// Gives up the right to set the screens but keeps the buffers, so the
    /// last picture stays until the next program draws.
    pub fn release(&mut self) {
        for kms in &mut self.cards {
            if kms.master && kms.card.release_master_lock().is_ok() {
                kms.master = false;
            }
        }
        self.fbdev = None;
    }
}
