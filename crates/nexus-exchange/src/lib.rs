//! Clipboard and drag and drop with several MIME types at once, to and from
//! any program. winit offers neither on Wayland, so this binds its own data
//! device on the window's connection, with its own seat objects for the
//! serials the protocol asks for.
//!
//! The only `unsafe` here turns winit's display and surface pointers into
//! `wayland-client` objects.

mod icon;

use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::time::Duration;
use wayland_backend::client::{Backend, ObjectId, WaylandError};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_data_device, wl_data_device_manager, wl_data_offer,
    wl_data_source, wl_keyboard, wl_pointer, wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface,
};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop};

pub const URI_LIST: &str = "text/uri-list";
pub const GNOME_FILES: &str = "x-special/gnome-copied-files";
pub const PLAIN: &str = "text/plain;charset=utf-8";
/// Nothing larger is taken from another program.
const MOST: u64 = 8 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Copy,
    Move,
}

/// What a drag does to the windows of this program.
#[derive(Debug, Clone, PartialEq)]
pub enum Drag {
    /// Over the window registered as `window`, at its coordinates.
    Over {
        window: u64,
        x: f32,
        y: f32,
    },
    Leave,
    /// The files let go here, as a URI list.
    Drop {
        window: u64,
        x: f32,
        y: f32,
        uris: Vec<u8>,
        action: Action,
    },
    /// A drag started here has ended.
    Ended,
}

/// MIME types with their bytes.
pub type Contents = Vec<(String, Vec<u8>)>;

struct Offer {
    offer: wl_data_offer::WlDataOffer,
    mimes: Vec<String>,
}

#[derive(Default)]
struct State {
    serial_key: u32,
    serial_button: u32,
    /// The surface the pointer is on: where a drag starts from.
    pointer_on: Option<wl_surface::WlSurface>,
    /// The surface with the keyboard. We listen to the pointer later than the
    /// window does, and nobody repeats that it was on it already; a click has
    /// brought the keyboard there too.
    keys_on: Option<wl_surface::WlSurface>,
    offers: HashMap<ObjectId, Offer>,
    selection: Option<ObjectId>,
    /// The offer of the drag over one of our windows.
    over: Option<(ObjectId, u64, f32, f32)>,
    enter_serial: u32,
    action: Option<Action>,
    wanted: Option<Action>,
    /// Shift and Ctrl as last reported.
    held: (bool, bool),
    windows: Vec<(ObjectId, u64)>,
}

fn lock(m: &Mutex<State>) -> MutexGuard<'_, State> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

type Events = Arc<dyn Fn(Drag) + Send + Sync>;

struct Worker {
    state: Arc<Mutex<State>>,
    events: Events,
}

/// What a source hands out when asked.
struct Source(Arc<Contents>);

pub struct Exchange {
    conn: Connection,
    qh: QueueHandle<Worker>,
    state: Arc<Mutex<State>>,
    manager: wl_data_device_manager::WlDataDeviceManager,
    device: wl_data_device::WlDataDevice,
    compositor: wl_compositor::WlCompositor,
    shm: wl_shm::WlShm,
    next: AtomicU32,
}

impl Exchange {
    /// Join the connection of `window`. `events` is called from another
    /// thread. `None` when this is not Wayland.
    pub fn new(
        window: &(impl HasDisplayHandle + HasWindowHandle + ?Sized),
        events: impl Fn(Drag) + Send + Sync + 'static,
    ) -> Option<Arc<Self>> {
        let RawDisplayHandle::Wayland(display) = window.display_handle().ok()?.as_raw() else {
            return None;
        };
        // SAFETY: the pointer is the live wl_display of the running window
        // system; winit keeps it open until the program ends.
        let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
        let conn = Connection::from_backend(backend);
        let (globals, mut queue) = registry_queue_init::<Worker>(&conn).ok()?;
        let qh = queue.handle();
        let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=5, ()).ok()?;
        let manager: wl_data_device_manager::WlDataDeviceManager =
            globals.bind(&qh, 3..=3, ()).ok()?;
        let compositor = globals.bind(&qh, 1..=4, ()).ok()?;
        let shm = globals.bind(&qh, 1..=1, ()).ok()?;
        let device = manager.get_data_device(&seat, &qh, ());
        let state = Arc::new(Mutex::new(State::default()));
        let mut worker = Worker {
            state: state.clone(),
            events: Arc::new(events),
        };
        let (woken, wake) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC).ok()?;
        let (done, ended) = mpsc::channel();
        std::thread::Builder::new()
            .name("exchange".into())
            .spawn(move || {
                listen(&mut queue, &mut worker, &woken);
                drop(queue);
                let _ = done.send(());
            })
            .ok()?;
        lock_any(&LISTENING).push(Listening { wake, ended });
        let _ = conn.flush();
        Some(Arc::new(Exchange {
            conn,
            qh,
            state,
            manager,
            device,
            compositor,
            shm,
            next: AtomicU32::new(1),
        }))
    }

    /// Name a window for [`Drag`] events.
    pub fn register(&self, window: &(impl HasWindowHandle + ?Sized)) -> Option<u64> {
        let RawWindowHandle::Wayland(handle) = window.window_handle().ok()?.as_raw() else {
            return None;
        };
        // SAFETY: the live wl_surface of this window, on the same connection.
        let id = unsafe {
            ObjectId::from_ptr(
                wl_surface::WlSurface::interface(),
                handle.surface.as_ptr().cast(),
            )
        }
        .ok()?;
        let mut state = lock(&self.state);
        if let Some(w) = state.windows.iter().find(|w| w.0 == id) {
            return Some(w.1);
        }
        let n = u64::from(self.next.fetch_add(1, Ordering::Relaxed));
        state.windows.push((id, n));
        Some(n)
    }

    fn source(&self, contents: &Arc<Contents>) -> wl_data_source::WlDataSource {
        let source = self
            .manager
            .create_data_source(&self.qh, Source(contents.clone()));
        for (mime, _) in contents.iter() {
            source.offer(mime.clone());
        }
        source
    }

    /// Put `contents` on the clipboard. Works after a key or button press in
    /// one of our windows.
    pub fn copy(&self, contents: Contents) {
        let source = self.source(&Arc::new(contents));
        let serial = {
            let s = lock(&self.state);
            // The newer of the two.
            s.serial_key.max(s.serial_button)
        };
        self.device.set_selection(Some(&source), serial);
        let _ = self.conn.flush();
    }

    /// The MIME types on the clipboard now.
    pub fn offered(&self) -> Vec<String> {
        let state = lock(&self.state);
        state
            .selection
            .as_ref()
            .and_then(|id| state.offers.get(id))
            .map(|o| o.mimes.clone())
            .unwrap_or_default()
    }

    /// The first of `wanted` on the clipboard. Blocks while the other program
    /// writes, so call it from a thread.
    pub fn paste(&self, wanted: &[&str]) -> Option<(String, Vec<u8>)> {
        let (mime, pipe) = {
            let state = lock(&self.state);
            let offer = state.offers.get(state.selection.as_ref()?)?;
            let mime = wanted
                .iter()
                .find(|w| offer.mimes.iter().any(|m| m == *w))?;
            (mime.to_string(), receive(&offer.offer, mime)?)
        };
        let _ = self.conn.flush();
        Some((mime, read_all(pipe)?))
    }

    /// Start dragging what `contents` holds, from the window under the
    /// pointer. Call while the button is down. `count` is drawn on the icon.
    pub fn drag(&self, contents: Contents, count: usize) -> bool {
        let (origin, serial) = {
            let s = lock(&self.state);
            (
                s.pointer_on.clone().or_else(|| s.keys_on.clone()),
                s.serial_button,
            )
        };
        let Some(origin) = origin else { return false };
        let source = self.source(&Arc::new(contents));
        source.set_actions(
            wl_data_device_manager::DndAction::Copy | wl_data_device_manager::DndAction::Move,
        );
        let icon = icon::surface(&self.compositor, &self.shm, &self.qh, count);
        self.device
            .start_drag(Some(&source), &origin, icon.as_ref(), serial);
        if let Some(icon) = &icon {
            icon.commit();
        }
        let _ = self.conn.flush();
        true
    }

    /// Whether Shift and Ctrl are down, as far as the compositor tells.
    pub fn held(&self) -> (bool, bool) {
        lock(&self.state).held
    }

    /// What a drop at the last [`Drag::Over`] point would do; `None` refuses it.
    pub fn accept(&self, wanted: Option<Action>) {
        let mut state = lock(&self.state);
        state.wanted = wanted;
        let serial = state.enter_serial;
        if let Some((id, ..)) = &state.over
            && let Some(o) = state.offers.get(id)
        {
            answer(&o.offer, &o.mimes, serial, wanted);
        }
        drop(state);
        let _ = self.conn.flush();
    }
}

/// Our thread, to be ended before the window system frees the display.
struct Listening {
    wake: OwnedFd,
    ended: mpsc::Receiver<()>,
}

static LISTENING: Mutex<Vec<Listening>> = Mutex::new(Vec::new());

fn lock_any<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Stop listening. A program calls this before it leaves its event loop: that
/// frees the display, and a thread still waiting on it would read freed memory.
pub fn stop() {
    for Listening { wake, ended } in std::mem::take(&mut *lock_any(&LISTENING)) {
        // The other end closing is the signal.
        drop(wake);
        // It may be handing an event to the thread we are on: no endless wait.
        let _ = ended.recv_timeout(Duration::from_millis(500));
    }
}

/// `blocking_dispatch` until the display fails or `woken` closes.
fn listen(queue: &mut EventQueue<Worker>, worker: &mut Worker, woken: &OwnedFd) {
    use rustix::event::{PollFd, PollFlags, poll};
    loop {
        if queue.dispatch_pending(worker).is_err() || queue.flush().is_err() {
            return;
        }
        // None: more events have come in the meantime.
        let Some(guard) = queue.prepare_read() else {
            continue;
        };
        let display = guard.connection_fd();
        let mut fds = [
            PollFd::new(&display, PollFlags::IN),
            PollFd::new(woken, PollFlags::IN),
        ];
        match poll(&mut fds, None) {
            Err(rustix::io::Errno::INTR) => continue,
            Err(_) => return,
            Ok(_) if !fds[1].revents().is_empty() => return,
            Ok(_) => {}
        }
        match guard.read() {
            Err(WaylandError::Io(e)) if e.kind() != std::io::ErrorKind::WouldBlock => return,
            Err(WaylandError::Protocol(_)) => return,
            _ => {}
        }
    }
}

fn answer(
    offer: &wl_data_offer::WlDataOffer,
    mimes: &[String],
    serial: u32,
    wanted: Option<Action>,
) {
    use wl_data_device_manager::DndAction as D;
    let takes = wanted.filter(|_| mimes.iter().any(|m| m == URI_LIST));
    offer.accept(serial, takes.map(|_| URI_LIST.to_owned()));
    let (all, preferred) = match takes {
        Some(Action::Copy) => (D::Copy, D::Copy),
        Some(Action::Move) => (D::Copy | D::Move, D::Move),
        None => (D::empty(), D::empty()),
    };
    offer.set_actions(all, preferred);
}

fn receive(offer: &wl_data_offer::WlDataOffer, mime: &str) -> Option<File> {
    let (read, write) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC).ok()?;
    offer.receive(mime.to_owned(), write.as_fd());
    Some(File::from(read))
}

fn read_all(pipe: File) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    pipe.take(MOST).read_to_end(&mut data).ok()?;
    Some(data)
}

impl Worker {
    fn over(&self, x: f64, y: f64) {
        let mut state = lock(&self.state);
        let Some(over) = &mut state.over else { return };
        (over.2, over.3) = (x as f32, y as f32);
        let (window, x, y) = (over.1, over.2, over.3);
        drop(state);
        (self.events)(Drag::Over { window, x, y });
    }

    fn dropped(&self, conn: &Connection) {
        let mut state = lock(&self.state);
        let Some((id, window, x, y)) = state.over.take() else {
            return;
        };
        let action = state.action.or(state.wanted);
        let Some(o) = state.offers.remove(&id) else {
            return;
        };
        drop(state);
        let pipe = action.and_then(|_| receive(&o.offer, URI_LIST));
        let _ = conn.flush();
        let (Some(action), Some(pipe)) = (action, pipe) else {
            o.offer.destroy();
            (self.events)(Drag::Leave);
            return;
        };
        // Our own source answers on this thread, so read on another.
        let events = self.events.clone();
        let conn = conn.clone();
        std::thread::spawn(move || {
            match read_all(pipe) {
                Some(uris) => {
                    o.offer.finish();
                    events(Drag::Drop {
                        window,
                        x,
                        y,
                        uris,
                        action,
                    });
                }
                None => events(Drag::Leave),
            }
            o.offer.destroy();
            let _ = conn.flush();
        });
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Worker {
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

impl Dispatch<wl_seat::WlSeat, ()> for Worker {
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
        {
            if c.contains(wl_seat::Capability::Pointer) {
                seat.get_pointer(qh, ());
            }
            if c.contains(wl_seat::Capability::Keyboard) {
                seat.get_keyboard(qh, ());
            }
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for Worker {
    fn event(
        w: &mut Self,
        _: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Enter { surface, .. } => lock(&w.state).pointer_on = Some(surface),
            wl_pointer::Event::Button { serial, .. } => lock(&w.state).serial_button = serial,
            _ => {}
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for Worker {
    fn event(
        w: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Enter {
                serial, surface, ..
            } => {
                let mut s = lock(&w.state);
                s.serial_key = serial;
                s.keys_on = Some(surface);
            }
            wl_keyboard::Event::Key { serial, .. } => {
                lock(&w.state).serial_key = serial;
            }
            // The usual places of Shift and Control among the modifiers.
            wl_keyboard::Event::Modifiers { mods_depressed, .. } => {
                lock(&w.state).held = (mods_depressed & 1 != 0, mods_depressed & 4 != 0);
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_data_device::WlDataDevice, ()> for Worker {
    fn event(
        w: &mut Self,
        _: &wl_data_device::WlDataDevice,
        event: wl_data_device::Event,
        _: &(),
        conn: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wl_data_device::Event as E;
        match event {
            E::DataOffer { id } => {
                lock(&w.state).offers.insert(
                    id.id(),
                    Offer {
                        offer: id,
                        mimes: Vec::new(),
                    },
                );
            }
            E::Selection { id } => {
                let mut s = lock(&w.state);
                let new = id.map(|o| o.id());
                if let Some(old) = std::mem::replace(&mut s.selection, new.clone())
                    && Some(&old) != new.as_ref()
                    && let Some(o) = s.offers.remove(&old)
                {
                    o.offer.destroy();
                }
            }
            E::Enter {
                serial,
                surface,
                x,
                y,
                id: Some(offer),
            } => {
                let mut s = lock(&w.state);
                let window = s.windows.iter().find(|w| w.0 == surface.id()).map(|w| w.1);
                s.enter_serial = serial;
                s.action = None;
                s.over = window.map(|n| (offer.id(), n, 0.0, 0.0));
                // Until the program says otherwise, moving is offered.
                s.wanted = Some(Action::Move);
                if let Some(o) = s.offers.get(&offer.id()) {
                    answer(&o.offer, &o.mimes, serial, s.wanted);
                }
                drop(s);
                w.over(x, y);
            }
            E::Motion { x, y, .. } => w.over(x, y),
            E::Leave => {
                let mut s = lock(&w.state);
                let gone = s.over.take();
                if let Some((id, ..)) = &gone
                    && let Some(o) = s.offers.remove(id)
                {
                    o.offer.destroy();
                }
                drop(s);
                if gone.is_some() {
                    (w.events)(Drag::Leave);
                }
            }
            E::Drop => w.dropped(conn),
            _ => {}
        }
    }

    wayland_client::event_created_child!(Worker, wl_data_device::WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (wl_data_offer::WlDataOffer, ()),
    ]);
}

impl Dispatch<wl_data_offer::WlDataOffer, ()> for Worker {
    fn event(
        w: &mut Self,
        offer: &wl_data_offer::WlDataOffer,
        event: wl_data_offer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_offer::Event::Offer { mime_type } => {
                if let Some(o) = lock(&w.state).offers.get_mut(&offer.id()) {
                    o.mimes.push(mime_type);
                }
            }
            wl_data_offer::Event::Action {
                dnd_action: WEnum::Value(a),
            } => {
                use wl_data_device_manager::DndAction as D;
                lock(&w.state).action = if a.contains(D::Move) {
                    Some(Action::Move)
                } else if a.contains(D::Copy) {
                    Some(Action::Copy)
                } else {
                    None
                };
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_data_source::WlDataSource, Source> for Worker {
    fn event(
        w: &mut Self,
        source: &wl_data_source::WlDataSource,
        event: wl_data_source::Event,
        data: &Source,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_source::Event::Send { mime_type, fd } => {
                let contents = data.0.clone();
                // A slow reader must not hold this thread.
                std::thread::spawn(move || {
                    if let Some((_, bytes)) = contents.iter().find(|c| c.0 == mime_type) {
                        let _ = File::from(fd).write_all(bytes);
                    }
                });
            }
            wl_data_source::Event::Cancelled => {
                source.destroy();
                (w.events)(Drag::Ended);
            }
            // The receiver moves or copies; nothing is deleted here.
            wl_data_source::Event::DndFinished => {
                source.destroy();
                (w.events)(Drag::Ended);
            }
            _ => {}
        }
    }
}

delegate_noop!(Worker: ignore wl_data_device_manager::WlDataDeviceManager);
delegate_noop!(Worker: ignore wl_compositor::WlCompositor);
delegate_noop!(Worker: ignore wl_shm::WlShm);
delegate_noop!(Worker: ignore wl_shm_pool::WlShmPool);
delegate_noop!(Worker: ignore wl_buffer::WlBuffer);
delegate_noop!(Worker: ignore wl_surface::WlSurface);
