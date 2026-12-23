//! A Wayland client for `ext-image-copy-capture`: the screens and windows
//! there are, and pictures of them, one each time they change.

use crate::Target;
use rustix::{
    event::{PollFd, PollFlags, poll},
    fs::{MemfdFlags, ftruncate, memfd_create},
    mm::{MapFlags, ProtFlags, mmap, munmap},
};
use std::{
    error::Error,
    ffi::c_void,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop,
    event_created_child,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_buffer::WlBuffer, wl_output, wl_registry, wl_shm, wl_shm_pool::WlShmPool},
};
use wayland_protocols::ext::{
    foreign_toplevel_list::v1::client::{
        ext_foreign_toplevel_handle_v1::{self, ExtForeignToplevelHandleV1 as Handle},
        ext_foreign_toplevel_list_v1::{self, ExtForeignToplevelListV1 as List},
    },
    image_capture_source::v1::client::{
        ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1 as ToplevelSources,
        ext_image_capture_source_v1::ExtImageCaptureSourceV1 as Source,
        ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1 as OutputSources,
    },
    image_copy_capture::v1::client::{
        ext_image_copy_capture_frame_v1::{
            self, ExtImageCopyCaptureFrameV1 as Frame, FailureReason,
        },
        ext_image_copy_capture_manager_v1::{ExtImageCopyCaptureManagerV1 as Manager, Options},
        ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1 as Session},
    },
};

pub type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Screen {
    pub name: String,
    pub description: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Window {
    pub id: String,
    pub app_id: String,
    pub title: String,
}

/// What happened while waiting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// The stream has a new picture.
    Ready(usize),
    /// Its screen or window is gone.
    Stopped(usize),
    /// The window list changed.
    Windows,
    /// The other file descriptor became readable.
    Cancelled,
}

/// Shared memory the compositor writes a picture into.
struct Shm {
    ptr: *mut c_void,
    len: usize,
    width: i32,
    height: i32,
    buffer: WlBuffer,
}

impl Drop for Shm {
    fn drop(&mut self) {
        self.buffer.destroy();
        // SAFETY: mapped with this length, and no slice outlives the owner.
        let _ = unsafe { munmap(self.ptr, self.len) };
    }
}

struct Stream {
    session: Option<Session>,
    source: Source,
    size: (i32, i32),
    /// The constraints are complete.
    configured: bool,
    shm: Option<Shm>,
    frame: Option<Frame>,
    wanted: bool,
}

#[derive(Default)]
struct State {
    screens: Vec<(wl_output::WlOutput, Screen)>,
    windows: Vec<(Handle, Window)>,
    streams: Vec<Stream>,
    events: Vec<Event>,
}

pub struct Client {
    conn: Connection,
    queue: EventQueue<State>,
    state: State,
    shm: wl_shm::WlShm,
    screen_sources: OutputSources,
    window_sources: ToplevelSources,
    manager: Manager,
}

impl Client {
    pub fn connect() -> Result<Self> {
        let conn = Connection::connect_to_env()?;
        let (globals, mut queue) = registry_queue_init::<State>(&conn)?;
        let qh = queue.handle();
        let mut state = State::default();
        let missing = "this program may not capture the screen";
        let shm = globals.bind(&qh, 1..=1, ())?;
        let screen_sources = globals.bind(&qh, 1..=1, ()).map_err(|_| missing)?;
        let window_sources = globals.bind(&qh, 1..=1, ()).map_err(|_| missing)?;
        let manager = globals.bind(&qh, 1..=1, ()).map_err(|_| missing)?;
        let _list: List = globals.bind(&qh, 1..=1, ())?;
        for global in globals.contents().clone_list() {
            if global.interface == "wl_output" {
                let output = globals.registry().bind::<wl_output::WlOutput, _, _>(
                    global.name,
                    global.version.min(4),
                    &qh,
                    (),
                );
                state.screens.push((output, Screen::default()));
            }
        }
        queue.roundtrip(&mut state)?;
        queue.roundtrip(&mut state)?;
        state.events.clear();
        Ok(Self {
            conn,
            queue,
            state,
            shm,
            screen_sources,
            window_sources,
            manager,
        })
    }

    pub fn screens(&self) -> Vec<Screen> {
        let mut all: Vec<Screen> = self.state.screens.iter().map(|s| s.1.clone()).collect();
        all.sort_by_key(|s| (s.x, s.y));
        all
    }

    pub fn windows(&self) -> Vec<Window> {
        self.state.windows.iter().map(|w| w.1.clone()).collect()
    }

    /// Start capturing `target`; the number names it from now on.
    pub fn open(&mut self, target: &Target, cursors: bool) -> Result<usize> {
        let qh = self.queue.handle();
        let source = match target {
            Target::Screen { name } => {
                let (output, _) = self
                    .state
                    .screens
                    .iter()
                    .find(|s| s.1.name == *name)
                    .ok_or("no such screen")?;
                self.screen_sources.create_source(output, &qh, ())
            }
            Target::Window { id, .. } => {
                let (handle, _) = self
                    .state
                    .windows
                    .iter()
                    .find(|w| w.1.id == *id)
                    .ok_or("no such window")?;
                self.window_sources.create_source(handle, &qh, ())
            }
        };
        let index = self.state.streams.len();
        let options = if cursors {
            Options::PaintCursors
        } else {
            Options::empty()
        };
        let session = self.manager.create_session(&source, options, &qh, index);
        self.state.streams.push(Stream {
            session: Some(session),
            source,
            size: (0, 0),
            configured: false,
            shm: None,
            frame: None,
            wanted: false,
        });
        Ok(index)
    }

    /// Ask for the next picture: at once the first time, then when it changes.
    pub fn request(&mut self, index: usize) {
        if let Some(s) = self.state.streams.get_mut(index) {
            s.wanted = true;
        }
    }

    pub fn close(&mut self, index: usize) {
        if let Some(s) = self.state.streams.get_mut(index) {
            s.wanted = false;
            if let Some(frame) = s.frame.take() {
                frame.destroy();
            }
            if let Some(session) = s.session.take() {
                session.destroy();
                s.source.destroy();
            }
            s.shm = None;
        }
    }

    /// The stream's last picture: width, height and BGRX pixels.
    pub fn picture(&self, index: usize) -> Option<(i32, i32, &[u8])> {
        let shm = self.state.streams.get(index)?.shm.as_ref()?;
        // SAFETY: mapped for `len` bytes; the compositor writes only while a
        // frame is pending, and callers look between `Ready` and `request`.
        let data = unsafe { std::slice::from_raw_parts(shm.ptr.cast::<u8>(), shm.len) };
        Some((shm.width, shm.height, data))
    }

    fn start_frames(&mut self) -> Result<()> {
        let qh = self.queue.handle();
        for (index, s) in self.state.streams.iter_mut().enumerate() {
            let Some(session) = &s.session else { continue };
            if !s.wanted || !s.configured || s.frame.is_some() {
                continue;
            }
            let (width, height) = s.size;
            if s.shm.as_ref().is_none_or(|m| (m.width, m.height) != s.size) {
                s.shm = Some(allocate(&self.shm, &qh, width, height)?);
            }
            let Some(shm) = &s.shm else { continue };
            let frame = session.create_frame(&qh, index);
            frame.attach_buffer(&shm.buffer);
            frame.damage_buffer(0, 0, width, height);
            frame.capture();
            s.frame = Some(frame);
        }
        Ok(())
    }

    /// Block until something happens, or `cancel` becomes readable.
    pub fn wait(&mut self, cancel: Option<BorrowedFd<'_>>) -> Result<Vec<Event>> {
        loop {
            self.queue.dispatch_pending(&mut self.state)?;
            if !self.state.events.is_empty() {
                return Ok(std::mem::take(&mut self.state.events));
            }
            self.start_frames()?;
            self.queue.flush()?;
            let Some(guard) = self.conn.prepare_read() else {
                continue;
            };
            let wayland = guard.connection_fd();
            let mut fds = vec![PollFd::new(&wayland, PollFlags::IN)];
            if let Some(cancel) = &cancel {
                fds.push(PollFd::new(cancel, PollFlags::IN));
            }
            match poll(&mut fds, None) {
                Ok(_) => {}
                Err(rustix::io::Errno::INTR) => continue,
                Err(err) => return Err(err.into()),
            }
            if fds.get(1).is_some_and(|f| !f.revents().is_empty()) {
                return Ok(vec![Event::Cancelled]);
            }
            drop(fds);
            guard.read()?;
        }
    }
}

fn allocate(shm: &wl_shm::WlShm, qh: &QueueHandle<State>, width: i32, height: i32) -> Result<Shm> {
    if width <= 0 || height <= 0 || width > 16384 || height > 16384 {
        return Err("odd picture size".into());
    }
    let len = width as usize * height as usize * 4;
    let fd: OwnedFd = memfd_create("nexus-capture", MemfdFlags::CLOEXEC)?;
    ftruncate(&fd, len as u64)?;
    // SAFETY: a new shared mapping of a file of this length.
    let ptr = unsafe {
        mmap(
            std::ptr::null_mut(),
            len,
            ProtFlags::READ,
            MapFlags::SHARED,
            &fd,
            0,
        )?
    };
    let pool = shm.create_pool(fd.as_fd(), i32::try_from(len)?, qh, ());
    let buffer = pool.create_buffer(
        0,
        width,
        height,
        width * 4,
        wl_shm::Format::Xrgb8888,
        qh,
        (),
    );
    pool.destroy();
    Ok(Shm {
        ptr,
        len,
        width,
        height,
        buffer,
    })
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_output::WlOutput, ()> for State {
    fn event(
        state: &mut Self,
        output: &wl_output::WlOutput,
        event: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some((_, s)) = state.screens.iter_mut().find(|s| s.0 == *output) else {
            return;
        };
        match event {
            wl_output::Event::Geometry { x, y, .. } => (s.x, s.y) = (x, y),
            wl_output::Event::Mode {
                flags: WEnum::Value(flags),
                width,
                height,
                ..
            } if flags.contains(wl_output::Mode::Current) => (s.width, s.height) = (width, height),
            wl_output::Event::Name { name } => s.name = name,
            wl_output::Event::Description { description } => s.description = description,
            _ => {}
        }
    }
}

impl Dispatch<List, ()> for State {
    fn event(
        state: &mut Self,
        _: &List,
        event: ext_foreign_toplevel_list_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_foreign_toplevel_list_v1::Event::Toplevel { toplevel } = event {
            state.windows.push((toplevel, Window::default()));
        }
    }

    event_created_child!(State, List, [
        ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (Handle, ()),
    ]);
}

impl Dispatch<Handle, ()> for State {
    fn event(
        state: &mut Self,
        handle: &Handle,
        event: ext_foreign_toplevel_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_foreign_toplevel_handle_v1::Event as E;
        let Some(i) = state.windows.iter().position(|w| w.0.id() == handle.id()) else {
            return;
        };
        let w = &mut state.windows[i].1;
        match event {
            E::Identifier { identifier } => w.id = identifier,
            E::AppId { app_id } => w.app_id = app_id,
            E::Title { title } => w.title = title,
            E::Done => state.events.push(Event::Windows),
            E::Closed => {
                state.windows.remove(i).0.destroy();
                state.events.push(Event::Windows);
            }
            _ => {}
        }
    }
}

impl Dispatch<Session, usize> for State {
    fn event(
        state: &mut Self,
        _: &Session,
        event: ext_image_copy_capture_session_v1::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_session_v1::Event as E;
        let Some(s) = state.streams.get_mut(*index) else {
            return;
        };
        match event {
            E::BufferSize { width, height } => {
                s.configured = false;
                s.size = (width as i32, height as i32);
            }
            E::Done => s.configured = true,
            E::Stopped => {
                s.wanted = false;
                state.events.push(Event::Stopped(*index));
            }
            _ => {}
        }
    }
}

impl Dispatch<Frame, usize> for State {
    fn event(
        state: &mut Self,
        frame: &Frame,
        event: ext_image_copy_capture_frame_v1::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_frame_v1::Event as E;
        let Some(s) = state.streams.get_mut(*index) else {
            return;
        };
        match event {
            E::Ready => {
                s.frame = None;
                s.wanted = false;
                frame.destroy();
                state.events.push(Event::Ready(*index));
            }
            E::Failed { reason } => {
                s.frame = None;
                frame.destroy();
                // After a change of size the new constraints are already
                // here: try again. Anything else would only repeat.
                if reason != WEnum::Value(FailureReason::BufferConstraints) && s.wanted {
                    s.wanted = false;
                    state.events.push(Event::Stopped(*index));
                }
            }
            _ => {}
        }
    }
}

delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: WlShmPool);
delegate_noop!(State: ignore WlBuffer);
delegate_noop!(State: OutputSources);
delegate_noop!(State: ToplevelSources);
delegate_noop!(State: Source);
delegate_noop!(State: Manager);
