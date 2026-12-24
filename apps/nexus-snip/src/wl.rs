//! The overlay's own Wayland connection: layer surfaces drawn in shared
//! memory, one viewport each so that a buffer can have the screen's own pixels.

use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    fs::{MemfdFlags, ftruncate, memfd_create},
    mm::{MapFlags, ProtFlags, mmap, munmap},
};
use std::{collections::VecDeque, ffi::c_void, os::fd::AsFd, time::Duration};
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle, WEnum, delegate_noop,
    globals::{GlobalList, GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer, wl_callback, wl_compositor, wl_keyboard, wl_output, wl_pointer, wl_region,
        wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface,
    },
};
use wayland_protocols::wp::{
    cursor_shape::v1::client::{
        wp_cursor_shape_device_v1::{self, Shape as Cursor},
        wp_cursor_shape_manager_v1,
    },
    viewporter::client::{wp_viewport, wp_viewporter},
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{self, Layer},
    zwlr_layer_surface_v1::{self, Anchor, KeyboardInteractivity},
};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[derive(Debug)]
pub enum Event {
    /// The surface has its size and may be drawn.
    Configured(usize),
    /// The last picture is on the screen.
    Frame,
    Enter(usize, f64, f64),
    Motion(f64, f64),
    Button(bool),
    /// An evdev key code, with Shift and Ctrl.
    Key { code: u32, shift: bool },
    Ctrl(bool),
    Closed,
}

struct Buffer {
    buffer: wl_buffer::WlBuffer,
    ptr: *mut c_void,
    len: usize,
    busy: bool,
}

impl Drop for Buffer {
    fn drop(&mut self) {
        self.buffer.destroy();
        // SAFETY: mapped with this length, and no slice outlives the owner.
        let _ = unsafe { munmap(self.ptr, self.len) };
    }
}

pub struct Surface {
    surface: wl_surface::WlSurface,
    layer: zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
    viewport: wp_viewport::WpViewport,
    buffers: Vec<Buffer>,
    /// Pixels of the buffers.
    pub pixels: (u32, u32),
    /// Logical size the compositor gave.
    pub size: (u32, u32),
    pub frame_pending: bool,
}

#[derive(Default)]
struct State {
    events: VecDeque<Event>,
    outputs: Vec<(wl_output::WlOutput, String)>,
    surfaces: Vec<Option<Surface>>,
    shift: bool,
    ctrl: bool,
    enter_serial: u32,
}

pub struct Wl {
    conn: Connection,
    queue: EventQueue<State>,
    qh: QueueHandle<State>,
    state: State,
    compositor: wl_compositor::WlCompositor,
    shm: wl_shm::WlShm,
    layers: zwlr_layer_shell_v1::ZwlrLayerShellV1,
    viewporter: wp_viewporter::WpViewporter,
    cursor: Option<wp_cursor_shape_device_v1::WpCursorShapeDeviceV1>,
}

/// How a surface sits on its screen.
pub enum Place {
    /// All of it, taking the keyboard.
    Cover,
    /// A small square in the middle that clicks go through.
    Middle { side: u32, keyboard: bool },
}

impl Wl {
    pub fn connect() -> Result<Self> {
        let conn = Connection::connect_to_env()?;
        let (globals, mut queue) = registry_queue_init::<State>(&conn)?;
        let qh = queue.handle();
        let mut state = State::default();
        let compositor = globals.bind(&qh, 4..=6, ())?;
        let shm = globals.bind(&qh, 1..=1, ())?;
        let layers = globals.bind(&qh, 1..=4, ())?;
        let viewporter = globals.bind(&qh, 1..=1, ())?;
        let cursor = cursor_device(&globals, &qh);
        for global in globals.contents().clone_list() {
            if global.interface == "wl_output" {
                let id = state.outputs.len();
                let output = globals.registry().bind::<wl_output::WlOutput, _, _>(
                    global.name,
                    global.version.min(4),
                    &qh,
                    id,
                );
                state.outputs.push((output, String::new()));
            }
        }
        queue.roundtrip(&mut state)?;
        queue.roundtrip(&mut state)?;
        Ok(Self {
            conn,
            queue,
            qh,
            state,
            compositor,
            shm,
            layers,
            viewporter,
            cursor,
        })
    }

    /// A new surface on the screen `name`; its number names it in events.
    pub fn surface(&mut self, name: &str, place: &Place, pixels: (u32, u32)) -> usize {
        let index = self.state.surfaces.len();
        let output = self
            .state
            .outputs
            .iter()
            .find(|o| o.1 == name)
            .map(|o| o.0.clone());
        let surface = self.compositor.create_surface(&self.qh, ());
        let layer = self.layers.get_layer_surface(
            &surface,
            output.as_ref(),
            Layer::Overlay,
            "nexus-snip".into(),
            &self.qh,
            index,
        );
        layer.set_exclusive_zone(-1);
        let keyboard = match place {
            Place::Cover => {
                layer.set_anchor(Anchor::all());
                layer.set_size(0, 0);
                true
            }
            Place::Middle { side, keyboard } => {
                layer.set_size(*side, *side);
                // No clicks: they belong to what is being photographed.
                let empty = self.compositor.create_region(&self.qh, ());
                surface.set_input_region(Some(&empty));
                empty.destroy();
                *keyboard
            }
        };
        layer.set_keyboard_interactivity(if keyboard {
            KeyboardInteractivity::Exclusive
        } else {
            KeyboardInteractivity::None
        });
        let viewport = self.viewporter.get_viewport(&surface, &self.qh, ());
        surface.commit();
        self.state.surfaces.push(Some(Surface {
            surface,
            layer,
            viewport,
            buffers: Vec::new(),
            pixels,
            size: (0, 0),
            frame_pending: false,
        }));
        index
    }

    pub fn get(&self, index: usize) -> Option<&Surface> {
        self.state.surfaces.get(index)?.as_ref()
    }

    /// Draw into a free buffer and show it. False when both are still shown.
    pub fn present(&mut self, index: usize, draw: impl FnOnce(&mut [u8], u32, u32)) -> bool {
        let Some(Some(s)) = self.state.surfaces.get_mut(index) else {
            return false;
        };
        let (w, h) = s.pixels;
        let len = w as usize * h as usize * 4;
        if s.size.0 == 0 || len == 0 {
            return false;
        }
        let free = match s.buffers.iter().position(|b| !b.busy) {
            Some(i) => i,
            None if s.buffers.len() < 2 => {
                match buffer(&self.shm, &self.qh, index, s.buffers.len(), w, h) {
                    Ok(b) => s.buffers.push(b),
                    Err(err) => {
                        eprintln!("nexus-snip: no buffer: {err}");
                        return false;
                    }
                }
                s.buffers.len() - 1
            }
            None => return false,
        };
        let b = &mut s.buffers[free];
        // SAFETY: mapped for `len` bytes, and the compositor is not reading a
        // buffer that is not busy.
        draw(
            unsafe { std::slice::from_raw_parts_mut(b.ptr.cast::<u8>(), b.len) },
            w,
            h,
        );
        b.busy = true;
        s.viewport.set_destination(s.size.0 as i32, s.size.1 as i32);
        s.surface.attach(Some(&b.buffer), 0, 0);
        s.surface.damage_buffer(0, 0, w as i32, h as i32);
        s.surface.frame(&self.qh, index);
        s.frame_pending = true;
        s.surface.commit();
        true
    }

    pub fn close(&mut self, index: usize) {
        if let Some(s) = self.state.surfaces.get_mut(index).and_then(Option::take) {
            s.layer.destroy();
            s.viewport.destroy();
            s.surface.destroy();
        }
    }

    /// Close everything and wait until the compositor has heard.
    pub fn close_all(&mut self) {
        for i in 0..self.state.surfaces.len() {
            self.close(i);
        }
        let _ = self.queue.roundtrip(&mut self.state);
    }

    pub fn crosshair(&self, on: bool) {
        if let Some(c) = &self.cursor {
            let shape = if on { Cursor::Crosshair } else { Cursor::Default };
            c.set_shape(self.state.enter_serial, shape);
        }
    }

    /// The next event, waiting at most `timeout`.
    pub fn next(&mut self, timeout: Option<Duration>) -> Result<Option<Event>> {
        loop {
            self.queue.dispatch_pending(&mut self.state)?;
            if let Some(e) = self.state.events.pop_front() {
                return Ok(Some(e));
            }
            self.conn.flush()?;
            let Some(guard) = self.queue.prepare_read() else {
                continue;
            };
            let fd = guard.connection_fd();
            let mut fds = [PollFd::from_borrowed_fd(fd.as_fd(), PollFlags::IN)];
            let timeout = timeout.and_then(|t| Timespec::try_from(t).ok());
            match poll(&mut fds, timeout.as_ref()) {
                Ok(0) => return Ok(None),
                Ok(_) => {
                    guard.read()?;
                }
                Err(rustix::io::Errno::INTR) => {}
                Err(err) => return Err(err.into()),
            }
        }
    }
}

fn cursor_device(
    globals: &GlobalList,
    qh: &QueueHandle<State>,
) -> Option<wp_cursor_shape_device_v1::WpCursorShapeDeviceV1> {
    let manager: wp_cursor_shape_manager_v1::WpCursorShapeManagerV1 =
        globals.bind(qh, 1..=1, ()).ok()?;
    let seat: wl_seat::WlSeat = globals.bind(qh, 1..=7, ()).ok()?;
    let pointer = seat.get_pointer(qh, ());
    Some(manager.get_pointer(&pointer, qh, ()))
}

fn buffer(
    shm: &wl_shm::WlShm,
    qh: &QueueHandle<State>,
    surface: usize,
    nth: usize,
    w: u32,
    h: u32,
) -> Result<Buffer> {
    let len = w as usize * h as usize * 4;
    let fd = memfd_create("nexus-snip", MemfdFlags::CLOEXEC)?;
    ftruncate(&fd, len as u64)?;
    // SAFETY: a fresh mapping of a file of this length.
    let ptr = unsafe {
        mmap(
            std::ptr::null_mut(),
            len,
            ProtFlags::READ | ProtFlags::WRITE,
            // All pages at once: faster than a fault for each.
            MapFlags::SHARED | MapFlags::POPULATE,
            &fd,
            0,
        )?
    };
    let pool = shm.create_pool(fd.as_fd(), i32::try_from(len)?, qh, ());
    let buffer = pool.create_buffer(
        0,
        w as i32,
        h as i32,
        w as i32 * 4,
        wl_shm::Format::Xrgb8888,
        qh,
        (surface, nth),
    );
    pool.destroy();
    Ok(Buffer {
        buffer,
        ptr,
        len,
        busy: false,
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

impl Dispatch<wl_output::WlOutput, usize> for State {
    fn event(
        state: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event
            && let Some(o) = state.outputs.get_mut(*index)
        {
            o.1 = name;
        }
    }
}

impl Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, usize> for State {
    fn event(
        state: &mut Self,
        layer: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwlr_layer_surface_v1::Event as E;
        match event {
            E::Configure {
                serial,
                width,
                height,
            } => {
                layer.ack_configure(serial);
                if let Some(Some(s)) = state.surfaces.get_mut(*index) {
                    s.size = (width, height);
                    state.events.push_back(Event::Configured(*index));
                }
            }
            E::Closed => state.events.push_back(Event::Closed),
            _ => {}
        }
    }
}

impl Dispatch<wl_callback::WlCallback, usize> for State {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        event: wl_callback::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = event
            && let Some(Some(s)) = state.surfaces.get_mut(*index)
        {
            s.frame_pending = false;
            state.events.push_back(Event::Frame);
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, (usize, usize)> for State {
    fn event(
        state: &mut Self,
        _: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        at: &(usize, usize),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event
            && let Some(Some(s)) = state.surfaces.get_mut(at.0)
            && let Some(b) = s.buffers.get_mut(at.1)
        {
            b.busy = false;
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(
        _: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(c),
        } = event
            && c.contains(wl_seat::Capability::Keyboard)
        {
            seat.get_keyboard(qh, ());
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for State {
    fn event(
        state: &mut Self,
        _: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wl_pointer::Event as E;
        match event {
            E::Enter {
                serial,
                surface,
                surface_x,
                surface_y,
            } => {
                state.enter_serial = serial;
                let at = state.index_of(&surface);
                if let Some(i) = at {
                    state.events.push_back(Event::Enter(i, surface_x, surface_y));
                }
            }
            E::Motion {
                surface_x,
                surface_y,
                ..
            } => state
                .events
                .push_back(Event::Motion(surface_x, surface_y)),
            E::Button {
                button: 0x110,
                state: WEnum::Value(s),
                ..
            } => state
                .events
                .push_back(Event::Button(s == wl_pointer::ButtonState::Pressed)),
            _ => {}
        }
    }
}

impl State {
    fn index_of(&self, surface: &wl_surface::WlSurface) -> Option<usize> {
        self.surfaces
            .iter()
            .position(|s| s.as_ref().is_some_and(|s| &s.surface == surface))
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for State {
    fn event(
        state: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wl_keyboard::Event as E;
        match event {
            E::Key {
                key,
                state: WEnum::Value(wl_keyboard::KeyState::Pressed),
                ..
            } => state.events.push_back(Event::Key {
                code: key,
                shift: state.shift,
            }),
            E::Modifiers { mods_depressed, .. } => {
                state.shift = mods_depressed & 1 != 0;
                let ctrl = mods_depressed & 4 != 0;
                if ctrl != state.ctrl {
                    state.ctrl = ctrl;
                    state.events.push_back(Event::Ctrl(ctrl));
                }
            }
            _ => {}
        }
    }
}

delegate_noop!(State: ignore wl_compositor::WlCompositor);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore wl_surface::WlSurface);
delegate_noop!(State: ignore wl_region::WlRegion);
delegate_noop!(State: ignore zwlr_layer_shell_v1::ZwlrLayerShellV1);
delegate_noop!(State: ignore wp_viewporter::WpViewporter);
delegate_noop!(State: ignore wp_viewport::WpViewport);
delegate_noop!(State: ignore wp_cursor_shape_manager_v1::WpCursorShapeManagerV1);
delegate_noop!(State: ignore wp_cursor_shape_device_v1::WpCursorShapeDeviceV1);
