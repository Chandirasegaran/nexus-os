//! The wallpaper of the lock and login screens, drawn by the graphics card.
//!
//! The sharp and the blurred picture are handed to the window manager once,
//! each as a surface of its own below the window's. To fade from one to the
//! other only a number is sent. Where the window manager cannot do this (it
//! offers it to the lock and login programs alone), [`active`] stays false and
//! the window draws the wallpaper itself.

use iced::{advanced::image::Handle, widget::image};
use std::{
    any::Any,
    cell::{OnceCell, RefCell},
    ffi::c_void,
    fs::File,
    io::Write,
    os::fd::{AsFd, FromRawFd},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
    backend::{Backend, ObjectId},
    delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::WlBuffer, wl_compositor::WlCompositor, wl_region::WlRegion,
        wl_registry::WlRegistry, wl_shm, wl_shm_pool::WlShmPool,
        wl_subcompositor::WlSubcompositor, wl_subsurface::WlSubsurface, wl_surface::WlSurface,
    },
};
use wayland_protocols::wp::{
    alpha_modifier::v1::client::{
        wp_alpha_modifier_surface_v1::WpAlphaModifierSurfaceV1,
        wp_alpha_modifier_v1::WpAlphaModifierV1,
    },
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};

/// What the screens want to see under them.
#[derive(Clone)]
pub(super) struct Want {
    pub sharp: image::Handle,
    pub soft: image::Handle,
    /// The colour laid over both, and how much of it over each.
    pub tone: [u8; 3],
    pub shade: (f32, f32),
}

static WANT: Mutex<Option<Want>> = Mutex::new(None);
/// How much of the blurred picture shows, as the bits of an `f32`.
static FADE: AtomicU32 = AtomicU32::new(0);
/// The application's own scale ("larger text"), as the bits of an `f32`.
static SCALE: AtomicU32 = AtomicU32::new(0);
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// Ask for the graphics card's help. Call once, before the windows are made.
pub fn install() {
    let _ = iced_tiny_skia::UNDER.set(under);
}

/// The window manager draws the wallpaper.
pub(super) fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

pub fn scale(factor: f32) {
    SCALE.store(factor.to_bits(), Ordering::Relaxed);
}

pub(super) fn show(want: Want, fade: f32) {
    FADE.store(fade.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    if let Ok(mut slot) = WANT.lock() {
        *slot = Some(want);
    }
}

struct Nothing;

impl Dispatch<WlRegistry, GlobalListContents> for Nothing {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Nothing: ignore WlCompositor);
delegate_noop!(Nothing: ignore WlSubcompositor);
delegate_noop!(Nothing: ignore wl_shm::WlShm);
delegate_noop!(Nothing: ignore WlShmPool);
delegate_noop!(Nothing: ignore WlBuffer);
delegate_noop!(Nothing: ignore WlSurface);
delegate_noop!(Nothing: ignore WlSubsurface);
delegate_noop!(Nothing: ignore WlRegion);
delegate_noop!(Nothing: ignore WpViewporter);
delegate_noop!(Nothing: ignore WpViewport);
delegate_noop!(Nothing: ignore WpAlphaModifierV1);
delegate_noop!(Nothing: ignore WpAlphaModifierSurfaceV1);

/// The connection of the toolkit, with a queue of our own on it.
struct Link {
    connection: Connection,
    queue: RefCell<EventQueue<Nothing>>,
    compositor: WlCompositor,
    subcompositor: WlSubcompositor,
    shm: wl_shm::WlShm,
    viewporter: WpViewporter,
    alpha: WpAlphaModifierV1,
}

impl Link {
    fn new(display: *mut c_void) -> Option<Self> {
        // SAFETY: the toolkit's own libwayland display, which lives as long as
        // any of its windows. A foreign backend never disconnects it.
        let backend = unsafe { Backend::from_foreign_display(display.cast()) };
        let connection = Connection::from_backend(backend);
        let (globals, queue) = registry_queue_init::<Nothing>(&connection).ok()?;
        let handle = queue.handle();
        let link = Self {
            compositor: globals.bind(&handle, 4..=6, ()).ok()?,
            subcompositor: globals.bind(&handle, 1..=1, ()).ok()?,
            shm: globals.bind(&handle, 1..=1, ()).ok()?,
            viewporter: globals.bind(&handle, 1..=1, ()).ok()?,
            alpha: globals.bind(&handle, 1..=1, ()).ok()?,
            connection,
            queue: RefCell::new(queue),
        };
        Some(link)
    }
}

thread_local! {
    /// Looked for once; `None` when the window manager offers no such thing.
    /// Never dropped: at exit the toolkit has closed the display by then, and
    /// taking the queue apart would crash.
    static LINK: OnceCell<Option<&'static Link>> = const { OnceCell::new() };
}

fn link(display: *mut c_void) -> Option<&'static Link> {
    LINK.with(|slot| {
        *slot.get_or_init(|| {
            let link: Option<&'static Link> =
                Link::new(display).map(|l| &*Box::leak(Box::new(l)));
            ACTIVE.store(link.is_some(), Ordering::Relaxed);
            eprintln!(
                "nexus: the wallpaper is drawn by {}",
                if link.is_some() { "the graphics card" } else { "this program" }
            );
            link
        })
    })
}

/// One picture under a window.
struct Layer {
    surface: WlSurface,
    place: WlSubsurface,
    viewport: WpViewport,
    buffer: Option<WlBuffer>,
}

impl Layer {
    fn new(link: &Link, parent: &WlSurface) -> Self {
        let handle = link.queue.borrow().handle();
        let surface = link.compositor.create_surface(&handle, ());
        let place = link
            .subcompositor
            .get_subsurface(&surface, parent, &handle, ());
        // Below the window; each one made later lies above the one before.
        place.place_below(parent);
        place.set_desync();
        // Nothing is ever clicked here.
        let none = link.compositor.create_region(&handle, ());
        surface.set_input_region(Some(&none));
        none.destroy();
        let viewport = link.viewporter.get_viewport(&surface, &handle, ());
        Self {
            surface,
            place,
            viewport,
            buffer: None,
        }
    }

    /// Show `pixels` (BGRX) of `size`, the part `source` of it, `dest` large.
    fn attach(
        &mut self,
        link: &Link,
        pixels: &[u8],
        size: (u32, u32),
        source: (f64, f64, f64, f64),
        dest: (i32, i32),
    ) -> std::io::Result<()> {
        let handle = link.queue.borrow().handle();
        // SAFETY: a constant name and a flag; the result is checked.
        let fd = unsafe { libc::memfd_create(c"nexus-wall".as_ptr(), libc::MFD_CLOEXEC) };
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: a new descriptor that nothing else owns.
        let mut file = unsafe { File::from_raw_fd(fd) };
        // Written, not mapped: the pages are the window manager's alone.
        file.write_all(pixels)?;
        let length = i32::try_from(pixels.len()).map_err(std::io::Error::other)?;
        let pool = link.shm.create_pool(file.as_fd(), length, &handle, ());
        let (w, h) = (size.0 as i32, size.1 as i32);
        let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Xrgb8888, &handle, ());
        pool.destroy();
        self.surface.attach(Some(&buffer), 0, 0);
        self.surface.damage_buffer(0, 0, w, h);
        self.viewport
            .set_source(source.0, source.1, source.2, source.3);
        self.viewport.set_destination(dest.0, dest.1);
        if let Some(old) = self.buffer.replace(buffer) {
            old.destroy();
        }
        Ok(())
    }
}

impl Drop for Layer {
    fn drop(&mut self) {
        self.viewport.destroy();
        self.place.destroy();
        self.surface.destroy();
        if let Some(buffer) = &self.buffer {
            buffer.destroy();
        }
    }
}

/// What a window keeps of its wallpaper.
struct Ground {
    link: &'static Link,
    sharp: Layer,
    soft: Layer,
    alpha: WpAlphaModifierSurfaceV1,
    built: Option<Built>,
    /// As last sent.
    fade: Option<u32>,
}

#[derive(PartialEq)]
struct Built {
    sharp: iced::advanced::image::Id,
    soft: iced::advanced::image::Id,
    tone: [u8; 3],
    shade: (u32, u32),
    size: (u32, u32),
    dest: (i32, i32),
}

impl Drop for Ground {
    fn drop(&mut self) {
        self.alpha.destroy();
    }
}

fn under(
    kept: &mut Option<Box<dyn Any>>,
    display: *mut c_void,
    surface: *mut c_void,
    size: Option<(u32, u32)>,
    scale_factor: f32,
) {
    let Some(link) = link(display) else {
        return;
    };
    // What the window manager said to our objects is of no interest.
    let _ = link.queue.borrow_mut().dispatch_pending(&mut Nothing);
    let Some(size) = size.filter(|s| s.0 > 0 && s.1 > 0) else {
        return;
    };
    let Some(want) = WANT.lock().ok().and_then(|w| w.clone()) else {
        return;
    };
    if kept.is_none() {
        // SAFETY: the toolkit's live `wl_surface`, checked to be one.
        let parent = unsafe { ObjectId::from_ptr(WlSurface::interface(), surface.cast()) }
            .ok()
            .and_then(|id| WlSurface::from_id(&link.connection, id).ok());
        let Some(parent) = parent else {
            return;
        };
        let sharp = Layer::new(link, &parent);
        let soft = Layer::new(link, &parent);
        let handle = link.queue.borrow().handle();
        let alpha = link.alpha.get_surface(&soft.surface, &handle, ());
        *kept = Some(Box::new(Ground {
            link,
            sharp,
            soft,
            alpha,
            built: None,
            fade: None,
        }));
    }
    let Some(ground) = kept.as_mut().and_then(|k| k.downcast_mut::<Ground>()) else {
        return;
    };
    let app = f32::from_bits(SCALE.load(Ordering::Relaxed));
    let wayland = scale_factor / if app > 0.0 { app } else { 1.0 };
    let dest = (
        (size.0 as f32 / wayland).round() as i32,
        (size.1 as f32 / wayland).round() as i32,
    );
    if let Err(err) = ground.build(&want, size, dest) {
        eprintln!("nexus: the wallpaper is not shown: {err}");
        return;
    }
    let fade = (f64::from(f32::from_bits(FADE.load(Ordering::Relaxed))) * f64::from(u32::MAX)) as u32;
    if ground.fade != Some(fade) {
        ground.fade = Some(fade);
        ground.alpha.set_multiplier(fade);
        ground.soft.surface.commit();
    }
}

impl Ground {
    fn build(&mut self, want: &Want, size: (u32, u32), dest: (i32, i32)) -> std::io::Result<()> {
        let built = Built {
            sharp: want.sharp.id(),
            soft: want.soft.id(),
            tone: want.tone,
            shade: (want.shade.0.to_bits(), want.shade.1.to_bits()),
            size,
            dest,
        };
        if self.built.as_ref() == Some(&built) {
            return Ok(());
        }
        let (Handle::Rgba { .. }, Handle::Rgba { .. }) = (&want.sharp, &want.soft) else {
            return Err(std::io::Error::other("not a picture in memory"));
        };
        let link = self.link;
        // The blurred one is small already: the card stretches it.
        if let Handle::Rgba { width, height, pixels, .. } = &want.soft {
            let pixels = shaded(pixels, want.tone, want.shade.1);
            let source = covering((*width, *height), size);
            self.soft
                .attach(link, &pixels, (*width, *height), source, dest)?;
        }
        if let Handle::Rgba { width, height, pixels, .. } = &want.sharp {
            // At the screen's own size, so that it looks as it always did.
            let scaled = scaled(pixels, (*width, *height), size)
                .ok_or_else(|| std::io::Error::other("cannot scale the picture"))?;
            let pixels = shaded(&scaled, want.tone, want.shade.0);
            let whole = (0.0, 0.0, f64::from(size.0), f64::from(size.1));
            self.sharp.attach(link, &pixels, size, whole, dest)?;
        }
        self.sharp.surface.commit();
        // Its new picture and the fade go together.
        self.fade = None;
        self.built = Some(built);
        Ok(())
    }
}

/// The part of a `from` picture that covers `to` without being stretched.
fn covering(from: (u32, u32), to: (u32, u32)) -> (f64, f64, f64, f64) {
    let (fw, fh) = (f64::from(from.0), f64::from(from.1));
    let scale = (f64::from(to.0) / fw).max(f64::from(to.1) / fh);
    let (w, h) = ((f64::from(to.0) / scale).min(fw), (f64::from(to.1) / scale).min(fh));
    ((fw - w) / 2.0, (fh - h) / 2.0, w, h)
}

/// RGBA `pixels` scaled to cover `to`.
fn scaled(pixels: &[u8], from: (u32, u32), to: (u32, u32)) -> Option<Vec<u8>> {
    let picture = tiny_skia::PixmapRef::from_bytes(pixels, from.0, from.1)?;
    let mut out = tiny_skia::Pixmap::new(to.0, to.1)?;
    let scale = (to.0 as f32 / from.0 as f32).max(to.1 as f32 / from.1 as f32);
    out.draw_pixmap(
        0,
        0,
        picture,
        &tiny_skia::PixmapPaint {
            quality: tiny_skia::FilterQuality::Bilinear,
            ..Default::default()
        },
        tiny_skia::Transform::from_row(
            scale,
            0.0,
            0.0,
            scale,
            (to.0 as f32 - from.0 as f32 * scale) / 2.0,
            (to.1 as f32 - from.1 as f32 * scale) / 2.0,
        ),
        None,
    );
    Some(out.take())
}

/// RGBA pixels with `amount` of `tone` over them, as BGRX.
fn shaded(pixels: &[u8], tone: [u8; 3], amount: f32) -> Vec<u8> {
    let a = (amount.clamp(0.0, 1.0) * 255.0).round() as u32;
    let mix = |c: u8, t: u8| ((u32::from(c) * (255 - a) + u32::from(t) * a + 127) / 255) as u8;
    let mut out = vec![0; pixels.len()];
    for (to, p) in out
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(pixels.as_chunks::<4>().0)
    {
        *to = [mix(p[2], tone[2]), mix(p[1], tone[1]), mix(p[0], tone[0]), 255];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picture_covers_the_screen_and_takes_the_shade() {
        // 16:10 on 16:9: the top and bottom are cut.
        let (x, y, w, h) = covering((192, 120), (1920, 1080));
        assert_eq!((x, w), (0.0, 192.0));
        assert!((h - 108.0).abs() < 1e-9 && (y - 6.0).abs() < 1e-9);
        assert_eq!(shaded(&[200, 100, 50, 255], [0, 0, 0], 0.5), [25, 50, 100, 255]);
        assert_eq!(shaded(&[0, 0, 0, 255], [255, 255, 255], 1.0), [255, 255, 255, 255]);
        assert_eq!(scaled(&[9, 8, 7, 255], (1, 1), (3, 2)).unwrap().len(), 24);
    }
}
