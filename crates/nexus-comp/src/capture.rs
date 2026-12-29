//! Screen capture: `ext-image-copy-capture-v1` with sources for whole screens
//! and single windows. Frames are drawn offscreen, only when something in them
//! changed, and never while the screen is locked. Only our own portal, chooser
//! and shell are offered these globals (see [`rights`]).

use crate::{
    hdr::{self, render::Look},
    render,
    state::{ClientState, Nexus},
};
use shell_core::theme::WALLPAPER;
use smithay::{
    backend::{
        allocator::{Buffer as _, Fourcc, dmabuf::Dmabuf},
        renderer::{
            Bind, ExportMem, Offscreen,
            damage::OutputDamageTracker,
            gles::{GlesRenderer, GlesTexture},
        },
    },
    output::Output,
    reexports::{
        wayland_protocols::ext::{
            image_capture_source::v1::server::{
                ext_foreign_toplevel_image_capture_source_manager_v1::{
                    self as toplevel_manager,
                    ExtForeignToplevelImageCaptureSourceManagerV1 as ToplevelManager,
                },
                ext_image_capture_source_v1::{self as source_proto, ExtImageCaptureSourceV1},
                ext_output_image_capture_source_manager_v1::{
                    self as output_manager, ExtOutputImageCaptureSourceManagerV1 as OutputManager,
                },
            },
            image_copy_capture::v1::server::{
                ext_image_copy_capture_cursor_session_v1::{
                    self as cursor_proto, ExtImageCopyCaptureCursorSessionV1 as CursorSession,
                },
                ext_image_copy_capture_frame_v1::{
                    self as frame_proto, ExtImageCopyCaptureFrameV1 as Frame, FailureReason,
                },
                ext_image_copy_capture_manager_v1::{
                    self as copy_manager, ExtImageCopyCaptureManagerV1 as CopyManager,
                },
                ext_image_copy_capture_session_v1::{
                    self as session_proto, ExtImageCopyCaptureSessionV1 as Session,
                },
            },
        },
        wayland_server::{
            Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
            backend::ClientId,
            protocol::{wl_buffer::WlBuffer, wl_output, wl_shm},
        },
    },
    utils::{Physical, Rectangle, Size, Transform},
    wayland::{
        dmabuf::get_dmabuf,
        foreign_toplevel_list::ForeignToplevelHandle,
        shm::{with_buffer_contents, with_buffer_contents_mut},
    },
};
use std::{
    os::unix::net::UnixStream,
    sync::{Mutex, MutexGuard},
};

const MAX_SESSIONS: usize = 64;

/// What a connecting program may do with the screen.
#[derive(Debug, Clone, Copy, Default)]
pub struct Rights {
    pub capture: bool,
    /// Its captures are shares the user should see marked on screen.
    pub marked: bool,
    /// Its captures are over, not paused, once the screen locks.
    pub ends_on_lock: bool,
}

/// Decide by the program at the other end of the socket: one of our own
/// binaries, from the directory this compositor runs from, not traced and not
/// started with preloaded code.
///
/// This stops other programs using capture directly. It does not stop a program
/// of the same user that is set on getting in (the peer's memory and start-up
/// environment are its own to change); only a sandbox does that.
pub fn rights(stream: &UnixStream, open_for_tests: bool) -> Rights {
    let own = rights_of(stream).unwrap_or_default();
    if open_for_tests {
        return Rights {
            capture: true,
            marked: false,
            ..own
        };
    }
    own
}

fn rights_of(stream: &UnixStream) -> Option<Rights> {
    let peer = rustix::net::sockopt::socket_peercred(stream).ok()?;
    if peer.uid != rustix::process::getuid() {
        return None;
    }
    let proc = format!("/proc/{}", peer.pid.as_raw_nonzero());
    let exe = std::fs::read_link(format!("{proc}/exe")).ok()?;
    let exe = exe.to_str()?.trim_end_matches(" (deleted)");
    let own = std::env::current_exe().ok()?;
    let name = exe
        .strip_prefix(own.parent()?.to_str()?)?
        .strip_prefix('/')?;
    let marked = match name {
        "nexus-portal" => true,
        "nexus-portal-chooser" | "nexus-shell" | "nexus-snip" => false,
        _ => return None,
    };
    let status = std::fs::read_to_string(format!("{proc}/status")).ok()?;
    let traced = status
        .lines()
        .find_map(|l| l.strip_prefix("TracerPid:"))
        .is_none_or(|v| v.trim() != "0");
    // Unreadable once a program has made itself undumpable, which is as good.
    let preloaded = std::fs::read(format!("{proc}/environ")).is_ok_and(|env| {
        env.split(|b| *b == 0)
            .any(|v| v.starts_with(b"LD_PRELOAD=") || v.starts_with(b"LD_AUDIT="))
    });
    (!traced && !preloaded).then_some(Rights {
        capture: true,
        marked,
        ends_on_lock: name == "nexus-snip",
    })
}

pub fn may_capture(client: &Client) -> bool {
    client
        .get_data::<ClientState>()
        .is_some_and(|c| !c.sandboxed && c.rights.capture)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    Screen(String),
    Window(u64),
    Gone,
}

/// The render device and the formats it can write, each with its modifiers.
pub type Formats = (u64, Vec<(Fourcc, Vec<u64>)>);

#[derive(Default)]
pub struct Captures {
    sessions: Vec<Capture>,
    next: u64,
    /// The GPU's device number and formats, when buffers can be shared with it.
    pub dmabuf: Option<Formats>,
}

impl Captures {
    pub fn is_empty(&self) -> bool {
        self.sessions.is_empty()
    }

    /// What is being shared right now, for the frame drawn around it.
    pub fn shared(&self) -> impl Iterator<Item = &Source> {
        self.sessions
            .iter()
            .filter(|s| s.marked && !s.stopped)
            .map(|s| &s.source)
    }
}

struct Capture {
    id: u64,
    session: Session,
    source: Source,
    cursors: bool,
    marked: bool,
    ends_on_lock: bool,
    size: Size<i32, Physical>,
    /// The scale the kept picture was drawn at. A new scale with the same
    /// size still needs a new picture: places are worked out with it.
    scale: f64,
    stopped: bool,
    frame: Option<Frame>,
    /// Buffer of a frame the client asked to have captured.
    wanted: Option<WlBuffer>,
    /// The last picture and what it was drawn from, to tell what changed.
    kept: Option<(GlesTexture, OutputDamageTracker)>,
    /// The linear picture of an HDR source.
    hdr: Option<hdr::render::Canvas>,
}

pub struct FrameData {
    session: u64,
    state: Mutex<(Option<WlBuffer>, bool)>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub fn create_globals(dh: &DisplayHandle) {
    dh.create_global::<Nexus, OutputManager, _>(1, ());
    dh.create_global::<Nexus, ToplevelManager, _>(1, ());
    dh.create_global::<Nexus, CopyManager, _>(1, ());
}

macro_rules! global {
    ($interface:ty) => {
        impl GlobalDispatch<$interface, ()> for Nexus {
            fn bind(
                _: &mut Self,
                _: &DisplayHandle,
                _: &Client,
                resource: New<$interface>,
                _: &(),
                data_init: &mut DataInit<'_, Self>,
            ) {
                data_init.init(resource, ());
            }

            fn can_view(client: Client, _: &()) -> bool {
                may_capture(&client)
            }
        }
    };
}
global!(OutputManager);
global!(ToplevelManager);
global!(CopyManager);

impl Dispatch<OutputManager, ()> for Nexus {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &OutputManager,
        request: output_manager::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let output_manager::Request::CreateSource { source, output } = request {
            let name = Output::from_resource(&output)
                .and_then(|o| state.screens.iter().find(|s| s.output == o))
                .map(|s| Source::Screen(s.name()));
            data_init.init(source, name.unwrap_or(Source::Gone));
        }
    }
}

impl Dispatch<ToplevelManager, ()> for Nexus {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ToplevelManager,
        request: toplevel_manager::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let toplevel_manager::Request::CreateSource {
            source,
            toplevel_handle,
        } = request
        {
            let wanted =
                ForeignToplevelHandle::from_resource(&toplevel_handle).map(|h| h.identifier());
            let found = state
                .windows
                .iter()
                .find(|w| wanted.is_some() && w.foreign.as_ref().map(|f| f.identifier()) == wanted)
                .map(|w| Source::Window(w.id));
            data_init.init(source, found.unwrap_or(Source::Gone));
        }
    }
}

impl Dispatch<ExtImageCaptureSourceV1, Source> for Nexus {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ExtImageCaptureSourceV1,
        _: source_proto::Request,
        _: &Source,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

impl Dispatch<CopyManager, ()> for Nexus {
    fn request(
        state: &mut Self,
        client: &Client,
        manager: &CopyManager,
        request: copy_manager::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        use copy_manager::Request;
        match request {
            Request::CreateSession {
                session,
                source,
                options,
            } => {
                let Ok(options) = options.into_result() else {
                    manager.post_error(copy_manager::Error::InvalidOption, "unknown option");
                    return;
                };
                state.captures.next += 1;
                let id = state.captures.next;
                let session = data_init.init(session, id);
                let source = source.data::<Source>().cloned().unwrap_or(Source::Gone);
                if state.captures.sessions.len() >= MAX_SESSIONS
                    || size_of(state, &source).is_none()
                {
                    session.stopped();
                    return;
                }
                let rights = client
                    .get_data::<ClientState>()
                    .map(|c| c.rights)
                    .unwrap_or_default();
                state.captures.sessions.push(Capture {
                    id,
                    session,
                    source,
                    cursors: options.contains(copy_manager::Options::PaintCursors),
                    marked: rights.marked,
                    ends_on_lock: rights.ends_on_lock,
                    size: Size::default(),
                    scale: 0.0,
                    stopped: false,
                    frame: None,
                    wanted: None,
                    kept: None,
                    hdr: None,
                });
                refresh(state);
                state.schedule_redraw();
            }
            Request::CreatePointerCursorSession { session, .. } => {
                // We paint the pointer into the picture when asked; a separate
                // pointer stream is not offered and never enters.
                data_init.init(session, ());
            }
            _ => {}
        }
    }
}

impl Dispatch<CursorSession, ()> for Nexus {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &CursorSession,
        request: cursor_proto::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let cursor_proto::Request::GetCaptureSession { session } = request {
            data_init.init(session, 0u64).stopped();
        }
    }
}

impl Dispatch<Session, u64> for Nexus {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &Session,
        request: session_proto::Request,
        id: &u64,
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let session_proto::Request::CreateFrame { frame } = request {
            let frame = data_init.init(
                frame,
                FrameData {
                    session: *id,
                    state: Mutex::new((None, false)),
                },
            );
            if let Some(c) = state.captures.sessions.iter_mut().find(|c| c.id == *id) {
                if c.frame.as_ref().is_some_and(Resource::is_alive) {
                    resource
                        .post_error(session_proto::Error::DuplicateFrame, "one frame at a time");
                } else {
                    c.frame = Some(frame);
                }
            }
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, _: &Session, id: &u64) {
        let before = state.captures.sessions.len();
        state.captures.sessions.retain(|c| c.id != *id);
        if before != state.captures.sessions.len() {
            state.schedule_redraw();
        }
    }
}

impl Dispatch<Frame, FrameData> for Nexus {
    fn request(
        state: &mut Self,
        _: &Client,
        frame: &Frame,
        request: frame_proto::Request,
        data: &FrameData,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        use frame_proto::Request;
        let mut inner = lock(&data.state);
        match request {
            Request::AttachBuffer { buffer } if !inner.1 => inner.0 = Some(buffer),
            Request::DamageBuffer {
                x,
                y,
                width,
                height,
            } if !inner.1 => {
                if x < 0 || y < 0 || width <= 0 || height <= 0 {
                    frame.post_error(frame_proto::Error::InvalidBufferDamage, "bad damage");
                }
            }
            Request::Capture => {
                if inner.1 {
                    frame.post_error(frame_proto::Error::AlreadyCaptured, "already captured");
                    return;
                }
                let Some(buffer) = inner.0.clone() else {
                    frame.post_error(frame_proto::Error::NoBuffer, "no buffer");
                    return;
                };
                inner.1 = true;
                let capture = state
                    .captures
                    .sessions
                    .iter_mut()
                    .find(|c| c.id == data.session && !c.stopped);
                match capture {
                    None => frame.failed(FailureReason::Stopped),
                    Some(c) if !fits(&buffer, c.size) => {
                        frame.failed(FailureReason::BufferConstraints);
                    }
                    Some(c) => {
                        c.wanted = Some(buffer);
                        state.schedule_redraw();
                    }
                }
            }
            Request::AttachBuffer { .. } | Request::DamageBuffer { .. } => {
                frame.post_error(frame_proto::Error::AlreadyCaptured, "already captured");
            }
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, frame: &Frame, data: &FrameData) {
        if let Some(c) = state
            .captures
            .sessions
            .iter_mut()
            .find(|c| c.id == data.session)
            && c.frame.as_ref() == Some(frame)
        {
            c.frame = None;
            c.wanted = None;
        }
    }
}

fn fits(buffer: &WlBuffer, size: Size<i32, Physical>) -> bool {
    if let Ok(dmabuf) = get_dmabuf(buffer) {
        return dmabuf.width() as i32 == size.w
            && dmabuf.height() as i32 == size.h
            && matches!(dmabuf.format().code, Fourcc::Xrgb8888 | Fourcc::Argb8888);
    }
    with_buffer_contents(buffer, |_, _, b| {
        matches!(
            b.format,
            wl_shm::Format::Xrgb8888 | wl_shm::Format::Argb8888
        ) && b.width == size.w
            && b.height == size.h
            && b.stride == size.w * 4
    })
    .unwrap_or(false)
}

/// The source's size in pixels and its scale, or `None` once it is gone.
fn size_of(state: &Nexus, source: &Source) -> Option<(Size<i32, Physical>, f64)> {
    let screen = |name: &str| {
        state
            .screens
            .iter()
            .find(|s| s.connected && s.name() == name)
    };
    match source {
        Source::Screen(name) => {
            let s = screen(name)?;
            let size = s
                .output
                .current_transform()
                .transform_size(s.output.current_mode()?.size);
            Some((size, s.output.current_scale().fractional_scale()))
        }
        Source::Window(id) => {
            let w = state.window(*id).filter(|w| w.mapped)?;
            let scale =
                screen(&w.screen).map_or(1.0, |s| s.output.current_scale().fractional_scale());
            let size: Size<i32, Physical> = w
                .inner
                .geometry()
                .size
                .to_f64()
                .to_physical(scale)
                .to_i32_round();
            Some(((size.w.max(1), size.h.max(1)).into(), scale))
        }
        Source::Gone => None,
    }
}

/// Whether a kept picture no longer matches its source. The scale counts
/// as much as the size: at 125 % the picture keeps its pixels, but every
/// place in it is worked out with the new scale.
pub fn picture_stale(
    kept: (Size<i32, Physical>, f64),
    now: (Size<i32, Physical>, f64),
) -> bool {
    kept != now
}

/// Stop sessions whose screen or window is gone, and tell the rest when its
/// size changes. Cheap when nothing is being captured.
pub fn refresh(state: &mut Nexus) {
    if state.captures.is_empty() {
        return;
    }
    let mut sessions = std::mem::take(&mut state.captures.sessions);
    let mut ended = false;
    for c in sessions.iter_mut().filter(|c| !c.stopped) {
        let locked_out = c.ends_on_lock && state.guarded();
        match size_of(state, &c.source).filter(|_| !locked_out) {
            None => {
                c.stopped = true;
                ended = true;
                c.kept = None;
                if c.wanted.take().is_some()
                    && let Some(f) = &c.frame
                {
                    f.failed(FailureReason::Stopped);
                }
                c.session.stopped();
            }
            Some((size, scale)) if picture_stale((c.size, c.scale), (size, scale)) => {
                let resized = size != c.size;
                c.size = size;
                c.scale = scale;
                // Drawn again from nothing, so the whole picture is damage
                // and no place from the old scale survives.
                c.kept = None;
                if resized {
                    if c.wanted.take().is_some()
                        && let Some(f) = &c.frame
                    {
                        f.failed(FailureReason::BufferConstraints);
                    }
                    constraints(&state.captures.dmabuf, &c.session, size);
                }
            }
            Some(_) => {}
        }
    }
    state.captures.sessions = sessions;
    if ended {
        state.schedule_redraw();
    }
}

fn constraints(dmabuf: &Option<Formats>, session: &Session, size: Size<i32, Physical>) {
    session.buffer_size(size.w as u32, size.h as u32);
    session.shm_format(wl_shm::Format::Xrgb8888);
    session.shm_format(wl_shm::Format::Argb8888);
    if let Some((device, formats)) = dmabuf {
        session.dmabuf_device(device.to_ne_bytes().to_vec());
        for (code, modifiers) in formats {
            let bytes = modifiers.iter().flat_map(|m| m.to_ne_bytes()).collect();
            session.dmabuf_format(*code as u32, bytes);
        }
    }
    session.done();
}

/// Serve waiting frames whose picture changed. Called by the backend while
/// drawing.
pub fn run(state: &mut Nexus, renderer: &mut GlesRenderer) {
    refresh(state);
    if state.guarded() || state.captures.is_empty() {
        return;
    }
    let mut sessions = std::mem::take(&mut state.captures.sessions);
    for c in sessions.iter_mut().filter(|c| !c.stopped) {
        if c.wanted.is_none() {
            continue;
        }
        if let Err(err) = serve(state, renderer, c) {
            tracing::warn!("screen capture failed: {err}");
            c.wanted = None;
            c.kept = None;
            if let Some(f) = &c.frame {
                f.failed(FailureReason::Unknown);
            }
        }
        if let Source::Window(id) = c.source {
            render::frame_callbacks(state, id);
        }
    }
    state.captures.sessions = sessions;
}

fn serve(
    state: &mut Nexus,
    renderer: &mut GlesRenderer,
    c: &mut Capture,
) -> Result<(), Box<dyn std::error::Error>> {
    let (size, scale) = size_of(state, &c.source).ok_or("source went away")?;
    let now = state.now();
    let (elements, clear) = match &c.source {
        Source::Screen(name) => {
            let index = state.screen_index(name);
            let cursors = c.cursors;
            let build = |state: &mut Nexus, renderer: &mut GlesRenderer| {
                render::without_marks(state, |state| {
                    render::elements(state, renderer, now, Some(index), cursors)
                })
            };
            let clear = WALLPAPER.to_f32();
            let linear = state.hdr.sdr(name).or_else(|| {
                hdr::needs_linear(state, name).then_some(hdr::color::SDR_NITS.2)
            });
            let elements = match linear {
                Some(sdr) => {
                    let look = Look {
                        size,
                        scale,
                        transform: Transform::Normal,
                        sdr: sdr as f32,
                        clear: clear.into(),
                        grey: None,
                    };
                    vec![hdr::for_screenshot(
                        state, renderer, &mut c.hdr, look, build,
                    )?]
                }
                None => {
                    c.hdr = None;
                    build(state, renderer)
                }
            };
            (elements, clear)
        }
        Source::Window(id) => {
            let id = *id;
            let cursors = c.cursors;
            let build = |state: &mut Nexus, renderer: &mut GlesRenderer| {
                render::window_capture(state, renderer, now, id, cursors)
            };
            let sdr = state.window(id).and_then(|w| state.hdr.sdr(&w.screen));
            let elements = match sdr {
                Some(sdr) => {
                    let look = Look {
                        size,
                        scale,
                        transform: Transform::Normal,
                        sdr: sdr as f32,
                        clear: [0.0; 4].into(),
                        grey: None,
                    };
                    vec![hdr::for_screenshot(
                        state, renderer, &mut c.hdr, look, build,
                    )?]
                }
                None => {
                    c.hdr = None;
                    build(state, renderer)
                }
            };
            (elements, [0.0; 4])
        }
        Source::Gone => return Err("no source".into()),
    };
    if picture_stale((c.size, c.scale), (size, scale)) {
        c.size = size;
        c.scale = scale;
        c.kept = None;
    }
    let age = usize::from(c.kept.is_some());
    if c.kept.is_none() {
        let texture: GlesTexture =
            renderer.create_buffer(Fourcc::Abgr8888, (size.w, size.h).into())?;
        let tracker = OutputDamageTracker::new(size, scale, Transform::Normal);
        c.kept = Some((texture, tracker));
    }
    let Some((texture, tracker)) = &mut c.kept else {
        return Err("no picture".into());
    };
    let mut target = renderer.bind(texture)?;
    let damage = tracker
        .render_output(renderer, &mut target, age, &elements, clear)?
        .damage
        .cloned()
        .unwrap_or_default();
    // Nothing changed: the frame waits for the next draw that changes it.
    if age != 0 && damage.is_empty() {
        return Ok(());
    }
    let Some(buffer) = c.wanted.take() else {
        return Ok(());
    };
    if let Ok(dmabuf) = get_dmabuf(&buffer) {
        drop(target);
        into_dmabuf(renderer, dmabuf.clone(), size, scale, &elements, clear)?;
    } else {
        let whole = Rectangle::from_size((size.w, size.h).into());
        let mapping = renderer.copy_framebuffer(&target, whole, Fourcc::Abgr8888)?;
        drop(target);
        let pixels = renderer.map_texture(&mapping)?;
        into_shm(&buffer, pixels, size)?;
    }
    let Some(frame) = &c.frame else {
        return Ok(());
    };
    frame.transform(wl_output::Transform::Normal);
    if age == 0 {
        frame.damage(0, 0, size.w, size.h);
    } else {
        for d in damage {
            frame.damage(d.loc.x, d.loc.y, d.size.w, d.size.h);
        }
    }
    let t: std::time::Duration = state.clock.now().into();
    let secs = t.as_secs();
    frame.presentation_time((secs >> 32) as u32, secs as u32, t.subsec_nanos());
    frame.ready();
    Ok(())
}

fn into_dmabuf(
    renderer: &mut GlesRenderer,
    mut dmabuf: Dmabuf,
    size: Size<i32, Physical>,
    scale: f64,
    elements: &[render::Element],
    clear: [f32; 4],
) -> Result<(), Box<dyn std::error::Error>> {
    let mut target = renderer.bind(&mut dmabuf)?;
    let mut tracker = OutputDamageTracker::new(size, scale, Transform::Normal);
    let sync = tracker
        .render_output(renderer, &mut target, 0, elements, clear)?
        .sync;
    sync.wait()?;
    Ok(())
}

/// Write a picture read back as ABGR into a client's XRGB shared memory.
pub fn into_shm(
    buffer: &WlBuffer,
    pixels: &[u8],
    size: Size<i32, Physical>,
) -> Result<(), Box<dyn std::error::Error>> {
    let want = size.w as usize * size.h as usize * 4;
    if pixels.len() < want {
        return Err("short read".into());
    }
    with_buffer_contents_mut(buffer, |ptr, len, b| {
        let offset = b.offset.max(0) as usize;
        if len < offset.saturating_add(want) {
            return Err("buffer too small");
        }
        // SAFETY: the range was just checked against the pool's length.
        let out = unsafe { std::slice::from_raw_parts_mut(ptr.add(offset), want) };
        for (to, from) in out
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(pixels[..want].as_chunks::<4>().0)
        {
            *to = [from[2], from[1], from[0], 255];
        }
        Ok(())
    })??;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_scale_makes_the_kept_picture_stale() {
        // The reported fault: 125 % keeps the size, so a size-only check
        // kept drawing with the old scale and the share tore apart.
        let size: Size<i32, Physical> = (1920, 1080).into();
        assert!(!picture_stale((size, 1.0), (size, 1.0)));
        for scale in [1.25, 1.5, 2.0, 1.0] {
            assert!(picture_stale((size, 1.0), (size, scale)) || scale == 1.0);
        }
        assert!(picture_stale((size, 1.25), (size, 1.0)), "and back");
        assert!(picture_stale((size, 1.25), ((1280, 720).into(), 1.25)));
    }
}
