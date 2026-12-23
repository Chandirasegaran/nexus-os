//! Compositor state and window management.

use crate::{
    backend::Backend,
    config::Config,
    window::{Anim, Closing, TITLEBAR, Window},
};
use nexus_motion::motion;
use smithay::{
    desktop::{self, PopupManager, layer_map_for_output},
    input::{Seat, SeatState},
    output::Output,
    reexports::{
        calloop::{
            EventLoop, Interest, LoopHandle, LoopSignal, Mode, PostAction,
            generic::Generic,
            timer::{TimeoutAction, Timer},
        },
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::{
            Display, DisplayHandle,
            backend::{ClientData, ClientId, DisconnectReason},
            protocol::wl_surface::WlSurface,
        },
    },
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER},
    wayland::{
        compositor::{CompositorClientState, CompositorState},
        dmabuf::{DmabufGlobal, DmabufState},
        fractional_scale::FractionalScaleManagerState,
        output::OutputManagerState,
        selection::data_device::DataDeviceState,
        shell::{
            wlr_layer::WlrLayerShellState,
            xdg::{ToplevelSurface, XdgShellState, decoration::XdgDecorationState},
        },
        shm::ShmState,
        socket::ListeningSocketSource,
        viewporter::ViewporterState,
    },
};
use std::{
    ffi::OsString,
    sync::Arc,
    time::{Duration, Instant},
};

/// Shortest time between two frames (the winit backend has no vsync).
const FRAME: Duration = Duration::from_micros(16_667);

#[derive(Default)]
pub struct ClientState {
    pub compositor: CompositorClientState,
}

impl ClientData for ClientState {
    fn initialized(&self, _: ClientId) {}
    fn disconnected(&self, _: ClientId, _: DisconnectReason) {}
}

/// A window being moved by the pointer.
pub struct Drag {
    pub id: u64,
    /// Window location minus pointer location.
    pub grip: Point<f64, Logical>,
    pub button: u32,
}

pub struct Nexus {
    pub config: Config,
    pub display: DisplayHandle,
    pub handle: LoopHandle<'static, Nexus>,
    pub loop_signal: LoopSignal,
    pub socket_name: OsString,
    started: Instant,

    pub compositor_state: CompositorState,
    pub xdg_shell_state: XdgShellState,
    pub _decoration_state: XdgDecorationState,
    pub layer_shell_state: WlrLayerShellState,
    pub shm_state: ShmState,
    pub seat_state: SeatState<Nexus>,
    pub data_device_state: DataDeviceState,
    pub dmabuf_state: DmabufState,
    pub dmabuf_global: Option<DmabufGlobal>,
    pub _output_manager_state: OutputManagerState,
    pub _viewporter_state: ViewporterState,
    pub _fractional_scale_state: FractionalScaleManagerState,
    pub popups: PopupManager,
    pub seat: Seat<Nexus>,

    /// Set by the backend at start.
    pub output: Option<Output>,
    /// `None` only while the backend is drawing.
    pub backend: Option<Backend>,

    /// Stacking order, bottom first.
    pub windows: Vec<Window>,
    pub closing: Vec<Closing>,
    next_id: u64,
    pub drag: Option<Drag>,
    /// Work area at the last layout, to re-fit maximized windows.
    work: Rectangle<i32, Logical>,

    pub frames: u64,
    frame_pending: bool,
    last_frame: Duration,
}

impl Nexus {
    pub fn new(
        event_loop: &EventLoop<'static, Nexus>,
        display: Display<Nexus>,
        config: Config,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let dh = display.handle();
        let handle = event_loop.handle();

        let mut seat_state = SeatState::new();
        let mut seat: Seat<Nexus> = seat_state.new_wl_seat(&dh, "seat0");
        seat.add_keyboard(Default::default(), 300, 30)?;
        seat.add_pointer();

        let socket = ListeningSocketSource::new_auto()?;
        let socket_name = socket.socket_name().to_os_string();
        handle.insert_source(socket, |stream, _, state: &mut Nexus| {
            if let Err(err) = state
                .display
                .insert_client(stream, Arc::new(ClientState::default()))
            {
                tracing::warn!("could not accept client: {err}");
            }
        })?;
        handle.insert_source(
            Generic::new(display, Interest::READ, Mode::Level),
            |_, display, state: &mut Nexus| {
                // SAFETY: the display is never dropped while the source lives.
                if let Err(err) = unsafe { display.get_mut().dispatch_clients(state) } {
                    tracing::warn!("client dispatch failed: {err}");
                }
                Ok(PostAction::Continue)
            },
        )?;

        Ok(Self {
            config,
            loop_signal: event_loop.get_signal(),
            socket_name,
            started: Instant::now(),
            compositor_state: CompositorState::new::<Self>(&dh),
            xdg_shell_state: XdgShellState::new::<Self>(&dh),
            _decoration_state: XdgDecorationState::new::<Self>(&dh),
            layer_shell_state: WlrLayerShellState::new::<Self>(&dh),
            shm_state: ShmState::new::<Self>(&dh, vec![]),
            data_device_state: DataDeviceState::new::<Self>(&dh),
            dmabuf_state: DmabufState::new(),
            dmabuf_global: None,
            _output_manager_state: OutputManagerState::new_with_xdg_output::<Self>(&dh),
            _viewporter_state: ViewporterState::new::<Self>(&dh),
            _fractional_scale_state: FractionalScaleManagerState::new::<Self>(&dh),
            popups: PopupManager::default(),
            seat_state,
            seat,
            display: dh,
            handle,
            output: None,
            backend: None,
            windows: Vec::new(),
            closing: Vec::new(),
            next_id: 1,
            drag: None,
            work: Rectangle::default(),
            frames: 0,
            frame_pending: false,
            last_frame: Duration::ZERO,
        })
    }

    /// Time since start: the clock handed to `nexus-motion`.
    pub fn now(&self) -> Duration {
        self.started.elapsed()
    }

    pub fn spawn(&self, command: &[String]) {
        let Some((program, args)) = command.split_first() else {
            return;
        };
        match std::process::Command::new(program)
            .args(args)
            .env("WAYLAND_DISPLAY", &self.socket_name)
            .env_remove("DISPLAY")
            .spawn()
        {
            // Wait on a thread so the child never stays a zombie.
            Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
            Err(err) => tracing::error!("cannot start {program}: {err}"),
        }
    }

    pub fn log_frames(&self) -> Result<(), Box<dyn std::error::Error>> {
        if !self.config.debug_frames {
            return Ok(());
        }
        let mut last = 0;
        let second = Duration::from_secs(1);
        self.handle
            .insert_source(Timer::from_duration(second), move |_, _, state| {
                tracing::info!("frames/s={} total={}", state.frames - last, state.frames);
                last = state.frames;
                TimeoutAction::ToDuration(second)
            })?;
        Ok(())
    }

    /// Ask for one frame. Nothing is drawn unless somebody calls this.
    pub fn schedule_redraw(&mut self) {
        if self.frame_pending {
            return;
        }
        let wait = (self.last_frame + FRAME).saturating_sub(self.now());
        let inserted =
            self.handle
                .insert_source(Timer::from_duration(wait), |_, _, state: &mut Nexus| {
                    if let Some(backend) = &state.backend {
                        backend.request_redraw();
                    }
                    TimeoutAction::Drop
                });
        match inserted {
            Ok(_) => self.frame_pending = true,
            Err(err) => tracing::error!("cannot schedule a frame: {err}"),
        }
    }

    /// Called by the backend when it has drawn.
    pub fn frame_done(&mut self, now: Duration) {
        self.frame_pending = false;
        self.last_frame = now;
    }

    pub fn after_dispatch(&mut self) {
        // Windows whose client vanished without a destroy request.
        let dead: Vec<u64> = self
            .windows
            .iter()
            .filter(|w| !w.inner.toplevel().is_some_and(ToplevelSurface::alive))
            .map(|w| w.id)
            .collect();
        for id in dead {
            self.remove_window(id);
        }
        self.popups.cleanup();
        if let Some(output) = &self.output {
            let mut map = layer_map_for_output(output);
            map.cleanup();
        }
        self.sync_work_area();
        if let Err(err) = self.display.flush_clients() {
            tracing::warn!("flush failed: {err}");
        }
    }

    pub fn output_rect(&self) -> Rectangle<i32, Logical> {
        let size = self
            .output
            .as_ref()
            .and_then(|o| {
                Some(
                    o.current_mode()?
                        .size
                        .to_f64()
                        .to_logical(o.current_scale().fractional_scale())
                        .to_i32_round(),
                )
            })
            .unwrap_or_default();
        Rectangle::new((0, 0).into(), size)
    }

    /// The screen minus what panels have reserved.
    pub fn work_area(&self) -> Rectangle<i32, Logical> {
        match &self.output {
            Some(output) => layer_map_for_output(output).non_exclusive_zone(),
            None => self.output_rect(),
        }
    }

    /// Re-fit maximized windows when a panel or the output changes.
    pub fn sync_work_area(&mut self) {
        let work = self.work_area();
        if work == self.work {
            return;
        }
        self.work = work;
        for i in 0..self.windows.len() {
            if self.windows[i].restore.is_some() {
                self.fit_maximized(i);
            }
        }
        self.schedule_redraw();
    }

    pub fn index_of_surface(&self, surface: &WlSurface) -> Option<usize> {
        self.windows
            .iter()
            .position(|w| w.surface() == Some(surface))
    }

    pub fn add_window(&mut self, surface: ToplevelSurface) {
        let id = self.next_id;
        self.next_id += 1;
        self.windows.push(Window {
            id,
            inner: desktop::Window::new_wayland_window(surface),
            loc: (0, 0).into(),
            mapped: false,
            restore: None,
            maximize_wanted: false,
            anim: None,
            frame: Default::default(),
            snapshot: Vec::new(),
        });
    }

    /// First buffer arrived: place the window and animate it in.
    pub fn map_window(&mut self, i: usize) {
        let now = self.now();
        let work = self.work_area();
        let motion = self.config.motion(motion::WINDOW_OPEN);
        let cascade = (self.windows.iter().filter(|w| w.mapped).count() % 8) as i32 * 32;
        let w = &mut self.windows[i];
        w.mapped = true;
        let size = w.inner.geometry().size;
        let top = if w.decorated() { TITLEBAR } else { 0 };
        w.loc = (
            work.loc.x + ((work.size.w - size.w) / 2 + cascade).max(0),
            work.loc.y + ((work.size.h - size.h - top) / 2 + cascade).max(0) + top,
        )
            .into();
        w.anim = Some(Anim::open(motion, now));
        let id = w.id;
        tracing::info!(id, ?size, loc = ?w.loc, "window opened");
        if w.maximize_wanted {
            self.set_maximized(id, true);
        }
        self.focus(Some(id));
    }

    /// The window left the screen: start the close animation.
    pub fn unmap_window(&mut self, i: usize) {
        let now = self.now();
        let motion = self.config.motion(motion::WINDOW_CLOSE);
        let w = &mut self.windows[i];
        if !w.mapped {
            return;
        }
        w.mapped = false;
        let size = w.snapshot_size();
        let decorated = w.decorated();
        if !w.snapshot.is_empty() {
            let anim = Anim::close(motion, now, w.anim.as_ref());
            self.closing.push(Closing {
                id: w.id,
                rect: Rectangle::new(w.loc, size),
                decorated,
                frame: std::mem::take(&mut w.frame),
                parts: std::mem::take(&mut w.snapshot),
                anim,
            });
        }
        w.anim = None;
        tracing::info!(id = w.id, "window closed");
        if self.drag.as_ref().is_some_and(|d| d.id == w.id) {
            self.drag = None;
        }
        self.focus_top();
        self.schedule_redraw();
    }

    pub fn remove_window(&mut self, id: u64) {
        if let Some(i) = self.windows.iter().position(|w| w.id == id) {
            self.unmap_window(i);
            self.windows.remove(i);
        }
    }

    pub fn focus_top(&mut self) {
        let id = self.windows.iter().rev().find(|w| w.mapped).map(|w| w.id);
        self.focus(id);
    }

    /// Raise a window and give it the keyboard.
    pub fn focus(&mut self, id: Option<u64>) {
        if let Some(i) = id.and_then(|id| self.windows.iter().position(|w| w.id == id)) {
            let w = self.windows.remove(i);
            self.windows.push(w);
        }
        for w in &self.windows {
            w.inner.set_activated(Some(w.id) == id);
            if let Some(t) = w.inner.toplevel()
                && t.is_initial_configure_sent()
            {
                t.send_pending_configure();
            }
        }
        let surface = id.and_then(|_| self.windows.last()?.surface().cloned());
        if let Some(keyboard) = self.seat.get_keyboard() {
            keyboard.set_focus(self, surface, SERIAL_COUNTER.next_serial());
        }
        self.schedule_redraw();
    }

    pub fn close_focused(&mut self) {
        if let Some(t) = self
            .windows
            .iter()
            .rev()
            .find(|w| w.mapped)
            .and_then(|w| w.inner.toplevel())
        {
            t.send_close();
        }
    }

    pub fn set_maximized(&mut self, id: u64, on: bool) {
        let Some(i) = self.windows.iter().position(|w| w.id == id) else {
            return;
        };
        let w = &mut self.windows[i];
        if !w.mapped {
            w.maximize_wanted = on;
            return;
        }
        if on {
            w.restore.get_or_insert(w.loc);
            self.fit_maximized(i);
        } else if let Some(loc) = w.restore.take() {
            w.loc = loc;
            if let Some(t) = w.inner.toplevel() {
                t.with_pending_state(|s| {
                    s.states.unset(xdg_toplevel::State::Maximized);
                    s.size = None;
                });
                t.send_configure();
            }
        }
        self.schedule_redraw();
    }

    fn fit_maximized(&mut self, i: usize) {
        let work = self.work_area();
        let w = &mut self.windows[i];
        let top = if w.decorated() { TITLEBAR } else { 0 };
        w.loc = (work.loc.x, work.loc.y + top).into();
        if let Some(t) = w.inner.toplevel() {
            t.with_pending_state(|s| {
                s.states.set(xdg_toplevel::State::Maximized);
                s.size = Some((work.size.w, work.size.h - top).into());
            });
            t.send_configure();
        }
        tracing::info!(
            id = w.id,
            width = work.size.w,
            height = work.size.h - top,
            "maximized"
        );
    }
}

impl Window {
    fn snapshot_size(&self) -> smithay::utils::Size<i32, Logical> {
        let size = self.inner.geometry().size;
        if size.w > 0 && size.h > 0 {
            return size;
        }
        self.snapshot.first().map(|p| p.size).unwrap_or_default()
    }
}
