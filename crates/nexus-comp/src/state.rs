//! Compositor state: protocol globals, outputs and the frame clock.

use crate::{
    backend::Backend,
    config::Config,
    cursor::Cursor,
    focus::Focus,
    gestures::Recognizer,
    ipc::Ipc,
    layout::{Rect, Split},
    shortcuts::{CtrlTwice, WinTap},
    window::{Closing, Window},
    workspaces::{Driven, Workspaces},
};
use nexus_motion::Policy;
use smithay::{
    desktop::{PopupManager, layer_map_for_output},
    input::{Seat, SeatState, keyboard::XkbConfig},
    output::Output,
    reexports::{
        calloop::{
            EventLoop, Interest, LoopHandle, LoopSignal, Mode, PostAction,
            generic::Generic,
            timer::{TimeoutAction, Timer},
        },
        wayland_server::{
            Client, Display, DisplayHandle,
            backend::{ClientData, ClientId, DisconnectReason, GlobalId},
        },
    },
    utils::{Clock, Logical, Monotonic, Point, Rectangle},
    wayland::{
        compositor::{CompositorClientState, CompositorState},
        cursor_shape::CursorShapeManagerState,
        dmabuf::{DmabufGlobal, DmabufState},
        foreign_toplevel_list::ForeignToplevelListState,
        fractional_scale::FractionalScaleManagerState,
        idle_inhibit::IdleInhibitManagerState,
        idle_notify::IdleNotifierState,
        input_method::InputMethodManagerState,
        keyboard_shortcuts_inhibit::KeyboardShortcutsInhibitState,
        output::OutputManagerState,
        pointer_constraints::PointerConstraintsState,
        pointer_gestures::PointerGesturesState,
        presentation::PresentationState,
        relative_pointer::RelativePointerManagerState,
        security_context::SecurityContextState,
        selection::{
            data_device::DataDeviceState, ext_data_control,
            primary_selection::PrimarySelectionState, wlr_data_control,
        },
        session_lock::{LockSurface, SessionLockManagerState, SessionLocker},
        shell::{
            wlr_layer::WlrLayerShellState,
            xdg::{XdgShellState, decoration::XdgDecorationState},
        },
        shm::ShmState,
        single_pixel_buffer::SinglePixelBufferState,
        socket::ListeningSocketSource,
        text_input::TextInputManagerState,
        viewporter::ViewporterState,
        alpha_modifier::AlphaModifierState,
        virtual_keyboard::VirtualKeyboardManagerState,
        xdg_activation::XdgActivationState,
        xdg_foreign::XdgForeignState,
        xwayland_shell::XWaylandShellState,
    },
};
use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    sync::Arc,
    time::{Duration, Instant},
};

/// Shortest time between two frames (the winit backend has no vsync).
const FRAME: Duration = Duration::from_micros(16_667);
/// Written in `$XDG_RUNTIME_DIR` once a frame is on screen.
const DISPLAY_READY: &str = "nexus-display-ready";

/// Panels of an output that is going away.
fn close_layers(output: &Output) {
    let mut map = layer_map_for_output(output);
    let layers: Vec<_> = map.layers().cloned().collect();
    for layer in layers {
        layer.layer_surface().send_close();
        map.unmap_layer(&layer);
    }
}

#[derive(Default)]
pub struct ClientState {
    pub compositor: CompositorClientState,
    /// Came through a security context: privileged globals are hidden.
    pub sandboxed: bool,
    /// Set for programs the compositor started itself.
    pub role: crate::lockdown::Role,
    /// Whether it may capture the screen.
    pub rights: crate::capture::Rights,
}

impl ClientData for ClientState {
    fn initialized(&self, _: ClientId) {}
    fn disconnected(&self, _: ClientId, _: DisconnectReason) {}
}

/// Filter for privileged globals.
/// Whether `client` is the lock or the login screen, which may have their
/// wallpaper faded by the graphics card.
pub fn is_cover(client: &Client) -> bool {
    use crate::lockdown::Role;
    client
        .get_data::<ClientState>()
        .is_some_and(|c| matches!(c.role, Role::Locker | Role::Greeter))
}

/// Whether `client` is the lock program the compositor started.
pub fn is_locker(client: &Client) -> bool {
    client
        .get_data::<ClientState>()
        .is_some_and(|c| c.role == crate::lockdown::Role::Locker)
}

pub fn trusted(client: &Client) -> bool {
    client
        .get_data::<ClientState>()
        .is_none_or(|c| !c.sandboxed)
}

/// One monitor: its place in the global space and its workspaces.
pub struct Screen {
    pub output: Output,
    pub workspaces: Workspaces,
    /// Seam positions, per workspace id.
    pub splits: HashMap<u64, Split>,
    /// The joined workspaces, and which have been looked at.
    pub joins: HashMap<u64, crate::join::Joined>,
    pub seen: HashSet<u64>,
    pub lock_surface: Option<LockSurface>,
    /// False once its monitor is unplugged and no other is left to take over.
    pub connected: bool,
    pub global: Option<GlobalId>,
}

impl Screen {
    pub fn name(&self) -> String {
        self.output.name()
    }

    pub fn rect(&self) -> Rect {
        let size = self
            .output
            .current_mode()
            .map(|m| {
                self.output
                    .current_transform()
                    .transform_size(m.size)
                    .to_f64()
                    .to_logical(self.output.current_scale().fractional_scale())
                    .to_i32_round()
            })
            .unwrap_or_default();
        Rectangle::new(self.output.current_location(), size)
    }

    /// The screen minus what panels have reserved, in global coordinates.
    pub fn work_area(&self) -> Rect {
        let mut zone = layer_map_for_output(&self.output).non_exclusive_zone();
        if zone.size.w <= 0 || zone.size.h <= 0 {
            return self.rect();
        }
        zone.loc += self.output.current_location();
        zone
    }

    pub fn split(&self, workspace: u64) -> Split {
        self.splits.get(&workspace).copied().unwrap_or_default()
    }
}

pub struct Nexus {
    pub config: Config,
    pub display: DisplayHandle,
    pub handle: LoopHandle<'static, Nexus>,
    pub loop_signal: LoopSignal,
    pub socket_name: OsString,
    started: Instant,
    pub clock: Clock<Monotonic>,

    pub compositor_state: CompositorState,
    pub xdg_shell_state: XdgShellState,
    pub _decoration_state: XdgDecorationState,
    pub layer_shell_state: WlrLayerShellState,
    pub shm_state: ShmState,
    pub seat_state: SeatState<Nexus>,
    pub data_device_state: DataDeviceState,
    pub primary_selection_state: PrimarySelectionState,
    pub wlr_data_control_state: wlr_data_control::DataControlState,
    pub ext_data_control_state: ext_data_control::DataControlState,
    pub dmabuf_state: DmabufState,
    pub dmabuf_global: Option<DmabufGlobal>,
    pub activation_state: XdgActivationState,
    pub idle_notifier_state: IdleNotifierState<Nexus>,
    pub wellbeing: crate::wellbeing::Wellbeing,
    pub idle_inhibitors:
        HashSet<smithay::reexports::wayland_server::protocol::wl_surface::WlSurface>,
    pub session_lock_state: SessionLockManagerState,
    pub foreign_list_state: ForeignToplevelListState,
    pub xdg_foreign_state: XdgForeignState,
    pub shortcuts_inhibit_state: KeyboardShortcutsInhibitState,
    pub xwayland_shell_state: XWaylandShellState,
    /// Globals that only need to stay alive.
    pub _globals: Globals,
    pub popups: PopupManager,
    pub seat: Seat<Nexus>,

    /// Set by the backend at start, left to right.
    pub screens: Vec<Screen>,
    /// `None` only while the backend is drawing.
    pub backend: Option<Backend>,

    /// Stacking order, bottom first.
    pub windows: Vec<Window>,
    /// Ids, most recently focused first.
    pub mru: Vec<u64>,
    pub focused: Option<u64>,
    pub closing: Vec<Closing>,
    pub next_id: u64,
    pub overview: Driven,
    /// Windows the user has put somewhere in the overview, until it closes.
    pub overview_moved: HashMap<u64, crate::render::overview::Moved>,
    /// Overview windows on their way to a new place.
    pub overview_slides: HashMap<u64, crate::window::RectAnim>,
    /// How far each screen's overview grid is scrolled, by screen name.
    pub overview_scroll: HashMap<String, f64>,
    /// The overview window the keyboard is on.
    pub overview_selected: Option<u64>,
    /// The ring around it is shown: from the first key until the mouse moves.
    pub overview_ring: bool,
    /// A finger scrolling the overview grid: slot, where it started and
    /// last was, and whether it has moved enough to be a scroll.
    pub overview_touch: Option<(smithay::backend::input::TouchSlot, f64, f64, bool)>,
    pub switcher: Option<crate::wm::Switcher>,
    /// Windows hidden by "show desktop", to bring back.
    pub desktop_hidden: Vec<u64>,
    pub grab: Option<crate::pointer::Grab>,
    /// What the pointer was over when it was last told.
    pub pointer_over: crate::pointer::Over,
    /// The right button went down on the empty desktop.
    pub desktop_press: bool,
    pub snap_hint: Option<crate::window::RectAnim>,
    /// Joined workspaces remembered between sessions.
    pub join_store: crate::join::Store,
    /// A dragged gap has moved and the windows have not yet followed.
    pub seam_moved: bool,
    /// When a gap was last pressed, for telling a double click.
    pub seam_pressed: Option<Duration>,
    /// The gap the pointer is on: screen, workspace and which.
    pub seam_hover: Option<(usize, u64, crate::layout::Seam)>,
    /// The workspace maps, while a window is in hand.
    pub strip: Option<crate::strip::Strip>,
    pub icon_rects: HashMap<String, Rect>,
    pub cursor: Cursor,
    pub gestures: Recognizer,
    /// The screen on which a touch gesture started, if any.
    pub gesture_screen: Option<usize>,
    pub touch: crate::touch::TouchRouter,
    pub win_tap: WinTap,
    /// Win+P was pressed and Win is still down.
    pub projecting: bool,
    pub ctrl_twice: CtrlTwice,
    /// Since when the screen is dimmed around the pointer to show where it is.
    pub spotlight: Option<Duration>,
    pub spotlight_hole: Option<smithay::backend::renderer::element::memory::MemoryRenderBuffer>,
    /// Windows to draw small over the shell's preview surface.
    pub previews: Vec<nexus_ipc::Preview>,
    pub suppressed_keys: HashSet<u32>,
    pub held_keys: HashSet<u32>,
    pub corner_timer: Option<smithay::reexports::calloop::RegistrationToken>,
    pub corner_at: Option<usize>,
    pub last_click: Option<(Duration, Point<f64, Logical>, u64)>,
    pub dnd_icon: Option<smithay::reexports::wayland_server::protocol::wl_surface::WlSurface>,

    pub locked: bool,
    /// The keymap is being changed: what it does to the lights does not count.
    pub keeping_locks: bool,
    /// Settings is waiting for a new shortcut.
    pub recording: Option<crate::recorder::Recording>,
    /// Idle for a while: a shade lies over the desktop until the next input.
    pub dimmed: bool,
    pub locker: Option<SessionLocker>,
    pub guard: crate::lockdown::Guard,
    /// Running the login screen and nothing else.
    pub greeter: bool,
    pub greeter_failed: bool,
    /// Drawn in a window of another desktop, as the tests do.
    pub nested: bool,

    pub ipc: Ipc,
    pub gfx: crate::render::Graphics,
    pub hdr: crate::hdr::State,
    /// Output and work areas at the last layout, to re-fit placed windows.
    pub last_areas: Vec<(Rect, Rect)>,
    /// What the surfaces were last told.
    pub told_scales: crate::scale::Seen,
    pub xwm: Option<smithay::xwayland::X11Wm>,
    pub x_display: Option<u32>,
    /// Override-redirect X11 windows: menus and tooltips.
    pub x_popups: Vec<smithay::xwayland::X11Surface>,
    /// Command to start once X11 is ready.
    pub startup: Vec<String>,
    pub screencopies: Vec<crate::screencopy::Pending>,
    pub captures: crate::capture::Captures,
    /// Set while drawing a picture that leaves this computer's screen, which
    /// must not show the in-use marks.
    pub capturing: bool,

    /// The finger that is acting as the pointer.
    pub pointer_touch: Option<smithay::backend::input::TouchSlot>,
    /// The boot picture, while it is still handing over to the desktop.
    pub intro: Option<crate::render::intro::Intro>,
    /// Time of the last input event.
    last_input: Duration,

    pub frames: u64,
    frame_pending: bool,
    last_frame: Duration,

    /// Night light colour temperature in kelvin; 0 is off.
    pub night: u32,
    /// The screens are shown in grey.
    pub grey: bool,
    /// The monitor arrangement asked for while running; it wins over the
    /// settings file.
    pub wanted: crate::monitors::Wanted,
    /// Until when each screen shows its number.
    pub identify: Option<Duration>,
    /// Another computer at this session.
    pub remote: crate::remote::Remote,
    /// The key being handled came from there.
    pub remote_typing: bool,
    /// A held key that repeats its action: key code and its timer.
    pub repeating: Option<(u32, smithay::reexports::calloop::RegistrationToken)>,
}

pub struct Globals {
    _output: OutputManagerState,
    _viewporter: ViewporterState,
    _alpha: AlphaModifierState,
    _fractional: FractionalScaleManagerState,
    _relative: RelativePointerManagerState,
    _constraints: PointerConstraintsState,
    _gestures: PointerGesturesState,
    _idle_inhibit: IdleInhibitManagerState,
    _text_input: TextInputManagerState,
    _input_method: InputMethodManagerState,
    _virtual_keyboard: VirtualKeyboardManagerState,
    _presentation: PresentationState,
    _single_pixel: SinglePixelBufferState,
    _cursor_shape: CursorShapeManagerState,
    _security_context: SecurityContextState,
}

impl Nexus {
    pub fn new(
        event_loop: &EventLoop<'static, Nexus>,
        display: Display<Nexus>,
        config: Config,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let dh = display.handle();
        let handle = event_loop.handle();
        let clock = Clock::<Monotonic>::new();

        let mut seat_state = SeatState::new();
        let mut seat: Seat<Nexus> = seat_state.new_wl_seat(&dh, "seat0");
        let xkb = XkbConfig {
            layout: &config.keyboard.layout,
            variant: &config.keyboard.variant,
            options: config.keyboard.options.clone(),
            ..Default::default()
        };
        let (delay, rate) = config.keyboard.repeat();
        if let Err(err) = seat.add_keyboard(xkb, delay, rate) {
            tracing::warn!("bad keyboard settings, using defaults: {err}");
            seat.add_keyboard(Default::default(), delay, rate)?;
        }
        seat.add_pointer();

        let socket = ListeningSocketSource::new_auto()?;
        let socket_name = socket.socket_name().to_os_string();
        handle.insert_source(socket, |stream, _, state: &mut Nexus| {
            let data = ClientState {
                rights: crate::capture::rights(&stream, state.config.test_capture),
                ..Default::default()
            };
            if let Err(err) = state.display.insert_client(stream, Arc::new(data)) {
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

        let primary_selection_state = PrimarySelectionState::new::<Self>(&dh);
        let wlr_data_control_state = wlr_data_control::DataControlState::new::<Self, _>(
            &dh,
            Some(&primary_selection_state),
            trusted,
        );
        let ext_data_control_state = ext_data_control::DataControlState::new::<Self, _>(
            &dh,
            Some(&primary_selection_state),
            trusted,
        );
        let globals = Globals {
            _output: OutputManagerState::new_with_xdg_output::<Self>(&dh),
            _viewporter: ViewporterState::new::<Self>(&dh),
            _alpha: AlphaModifierState::new::<Self>(&dh),
            _fractional: FractionalScaleManagerState::new::<Self>(&dh),
            _relative: RelativePointerManagerState::new::<Self>(&dh),
            _constraints: PointerConstraintsState::new::<Self>(&dh),
            _gestures: PointerGesturesState::new::<Self>(&dh),
            _idle_inhibit: IdleInhibitManagerState::new::<Self>(&dh),
            _text_input: TextInputManagerState::new::<Self>(&dh),
            _input_method: InputMethodManagerState::new::<Self, _>(&dh, trusted),
            _virtual_keyboard: VirtualKeyboardManagerState::new::<Self, _>(&dh, trusted),
            _presentation: PresentationState::new::<Self>(&dh, clock.id() as u32),
            _single_pixel: SinglePixelBufferState::new::<Self>(&dh),
            _cursor_shape: CursorShapeManagerState::new::<Self>(&dh),
            _security_context: SecurityContextState::new::<Self, _>(&dh, trusted),
        };
        crate::screencopy::create_global(&dh);
        crate::capture::create_globals(&dh);
        let ipc = Ipc::new(&handle, &socket_name)?;

        Ok(Self {
            cursor: Cursor::load(config.pointer.size, config.motion != Policy::Full),
            loop_signal: event_loop.get_signal(),
            socket_name,
            started: Instant::now(),
            clock,
            compositor_state: CompositorState::new::<Self>(&dh),
            xdg_shell_state: XdgShellState::new::<Self>(&dh),
            _decoration_state: XdgDecorationState::new::<Self>(&dh),
            layer_shell_state: WlrLayerShellState::new_with_filter::<Self, _>(&dh, trusted),
            shm_state: ShmState::new::<Self>(&dh, vec![]),
            data_device_state: DataDeviceState::new::<Self>(&dh),
            primary_selection_state,
            wlr_data_control_state,
            ext_data_control_state,
            dmabuf_state: DmabufState::new(),
            dmabuf_global: None,
            activation_state: XdgActivationState::new::<Self>(&dh),
            idle_notifier_state: IdleNotifierState::new(&dh, handle.clone()),
            wellbeing: Default::default(),
            idle_inhibitors: HashSet::new(),
            session_lock_state: SessionLockManagerState::new::<Self, _>(&dh, is_locker),
            foreign_list_state: ForeignToplevelListState::new_with_filter::<Self>(&dh, trusted),
            xdg_foreign_state: XdgForeignState::new::<Self>(&dh),
            shortcuts_inhibit_state: KeyboardShortcutsInhibitState::new::<Self>(&dh),
            xwayland_shell_state: XWaylandShellState::new::<Self>(&dh),
            _globals: globals,
            popups: PopupManager::default(),
            seat_state,
            seat,
            display: dh,
            handle,
            screens: Vec::new(),
            backend: None,
            windows: Vec::new(),
            mru: Vec::new(),
            focused: None,
            closing: Vec::new(),
            next_id: 1,
            overview: Driven::new(0.0),
            overview_moved: HashMap::new(),
            overview_slides: HashMap::new(),
            overview_scroll: HashMap::new(),
            overview_selected: None,
            overview_ring: false,
            overview_touch: None,
            switcher: None,
            desktop_hidden: Vec::new(),
            grab: None,
            pointer_over: Default::default(),
            desktop_press: false,
            snap_hint: None,
            join_store: crate::join::Store::load(),
            seam_moved: false,
            seam_pressed: None,
            seam_hover: None,
            strip: None,
            icon_rects: HashMap::new(),
            gestures: Recognizer::default(),
            gesture_screen: None,
            touch: Default::default(),
            win_tap: WinTap::default(),
            projecting: false,
            ctrl_twice: CtrlTwice::default(),
            spotlight: None,
            spotlight_hole: None,
            previews: Vec::new(),
            suppressed_keys: HashSet::new(),
            held_keys: HashSet::new(),
            corner_timer: None,
            corner_at: None,
            last_click: None,
            dnd_icon: None,
            locked: false,
            keeping_locks: false,
            recording: None,
            dimmed: false,
            locker: None,
            guard: Default::default(),
            greeter: false,
            greeter_failed: false,
            nested: false,
            ipc,
            gfx: Default::default(),
            hdr: Default::default(),
            last_areas: Vec::new(),
            told_scales: Default::default(),
            xwm: None,
            x_display: None,
            x_popups: Vec::new(),
            startup: Vec::new(),
            screencopies: Vec::new(),
            captures: Default::default(),
            capturing: false,
            pointer_touch: None,
            intro: None,
            last_input: Duration::ZERO,
            config,
            frames: 0,
            frame_pending: false,
            last_frame: Duration::ZERO,
            night: 0,
            grey: false,
            wanted: Default::default(),
            identify: None,
            repeating: None,
            remote: Default::default(),
            remote_typing: false,
        })
    }

    /// Time since start: the clock handed to `nexus-motion`.
    pub fn now(&self) -> Duration {
        self.started.elapsed()
    }

    pub fn keyboard_focus(&self) -> Option<Focus> {
        self.seat.get_keyboard()?.current_focus()
    }

    pub fn spawn(&self, command: &[String]) {
        let Some((program, args)) = command.split_first() else {
            return;
        };
        let mut cmd = std::process::Command::new(program);
        cmd.args(args)
            .env_remove(crate::NOTIFY_ENV)
            .env("WAYLAND_DISPLAY", &self.socket_name)
            .env(nexus_ipc::SOCKET_ENV, self.ipc.path())
            .envs(self.cursor.environment());
        match self.x_display {
            Some(n) => cmd.env("DISPLAY", format!(":{n}")),
            None => cmd.env_remove("DISPLAY"),
        };
        hears_signals(&mut cmd);
        nexus_ipc::expendable(&mut cmd);
        match cmd.spawn() {
            // Wait on a thread so the child never stays a zombie.
            Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
            Err(err) => tracing::error!("cannot start {program}: {err}"),
        }
    }

    /// An animated pointer was drawn: draw again when its next picture is due.
    /// Nothing else keeps it turning, so a pointer that is not drawn (hidden,
    /// screens off) costs nothing.
    pub fn turn_cursor(&mut self, wait: Duration) {
        if self.cursor.waiting {
            return;
        }
        let timer = Timer::from_duration(wait);
        let armed = self.handle.insert_source(timer, |_, _, state| {
            state.cursor.waiting = false;
            state.schedule_redraw();
            TimeoutAction::Drop
        });
        match armed {
            Ok(_) => self.cursor.waiting = true,
            Err(err) => tracing::error!("cannot set a timer: {err}"),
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
                    crate::backend::redraw(state);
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
            .filter(|w| !smithay::utils::IsAlive::alive(&w.inner))
            .map(|w| w.id)
            .collect();
        for id in dead {
            self.remove_window(id);
        }
        // A dragged gap is followed once per frame instead.
        if !matches!(self.grab, Some(crate::pointer::Grab::Seam { .. })) {
            self.rejoin();
        }
        let before = self.x_popups.len();
        self.x_popups.retain(|x| x.alive());
        if before != self.x_popups.len() {
            self.schedule_redraw();
        }
        self.popups.cleanup();
        for screen in &self.screens {
            layer_map_for_output(&screen.output).cleanup();
        }
        self.sync_work_area();
        self.sync_scales();
        self.refresh_pointer();
        crate::capture::refresh(self);
        self.wellbeing_sync();
        self.publish();
        if let Err(err) = self.display.flush_clients() {
            tracing::warn!("flush failed: {err}");
        }
    }

    /// Add an output to the right of the existing ones.
    pub fn add_screen(&mut self, output: Output) {
        self.screens.push(Screen {
            output,
            workspaces: Workspaces::default(),
            splits: HashMap::new(),
            joins: HashMap::new(),
            seen: HashSet::new(),
            lock_surface: None,
            connected: true,
            global: None,
        });
    }

    /// A monitor arrived. It takes over from unplugged ones.
    pub fn attach_screen(&mut self, output: Output, global: GlobalId) {
        let name = output.name();
        if let Some(i) = self.screens.iter().position(|s| s.name() == name) {
            // The same socket again: keep its workspaces.
            let old = std::mem::replace(&mut self.screens[i].output, output);
            close_layers(&old);
            if let Some(old) = self.screens[i].global.replace(global) {
                self.display.remove_global::<Nexus>(old);
            }
            self.screens[i].connected = true;
            self.screens[i].lock_surface = None;
        } else {
            self.add_screen(output);
            if let Some(screen) = self.screens.last_mut() {
                screen.global = Some(global);
            }
        }
        let new = self.screen_index(&name);
        while let Some(gone) = self.screens.iter().position(|s| !s.connected) {
            let to = self.screens[new.min(self.screens.len() - 1)].name();
            self.remove_screen(gone, &to);
        }
    }

    /// A monitor left. Its windows move to another one; the last monitor is
    /// only marked, so that there is always somewhere for windows to be.
    pub fn detach_screen(&mut self, name: &str) {
        let Some(i) = self.screens.iter().position(|s| s.name() == name) else {
            return;
        };
        match self
            .screens
            .iter()
            .position(|s| s.connected && s.name() != name)
        {
            Some(to) => {
                let to = self.screens[to].name();
                self.remove_screen(i, &to);
            }
            None => self.screens[i].connected = false,
        }
    }

    fn remove_screen(&mut self, i: usize, to: &str) {
        let gone = self.screens.remove(i);
        close_layers(&gone.output);
        if let Some(global) = gone.global.clone() {
            self.display.remove_global::<Nexus>(global);
        }
        let target = self.screen_index(to);
        let work = self.screens[target].work_area();
        let workspace = self.screens[target].workspaces.active_id();
        let shift = work.loc - gone.rect().loc;
        let name = gone.name();
        let mut moved = Vec::new();
        for w in self.windows.iter_mut().filter(|w| w.screen == name) {
            w.screen = to.to_owned();
            w.workspace = workspace;
            for loc in [&mut w.loc, &mut w.floating.loc] {
                *loc += shift;
                // Keep a corner of it within reach.
                loc.x = loc
                    .x
                    .clamp(work.loc.x, work.loc.x + (work.size.w - 80).max(0));
                loc.y = loc
                    .y
                    .clamp(work.loc.y, work.loc.y + (work.size.h - 40).max(0));
            }
            moved.push(w.id);
        }
        for c in self.closing.iter_mut().filter(|c| c.screen == name) {
            c.screen = to.to_owned();
        }
        self.grab = None;
        self.snap_hint = None;
        for id in moved {
            self.arrange(id, false);
        }
        tracing::info!(name, to, "windows moved");
    }

    /// Put the monitors side by side, or where the configuration says, and
    /// carry the windows with them.
    pub fn arrange_screens(&mut self) {
        let mut x = 0;
        for i in 0..self.screens.len() {
            let screen = &self.screens[i];
            let name = screen.name();
            let old = screen.rect().loc;
            // The nested backend shares one window and places screens itself.
            // (Unless it is a test of where screens stand.)
            let asked = (self.config.test_input
                || matches!(self.backend, None | Some(Backend::Drm(_))))
                .then(|| self.wanted.get(&name).map(|w| (w.x, w.y)))
                .flatten();
            let new: Point<i32, Logical> = asked
                .or_else(|| self.config.monitors.get(&name).and_then(|m| m.position))
                .map_or((x, 0).into(), Into::into);
            screen
                .output
                .change_current_state(None, None, None, Some(new));
            // One nobody has placed comes after all the others.
            x = x.max(new.x + screen.rect().size.w);
            layer_map_for_output(&screen.output).arrange();
            if let Some(lock) = &screen.lock_surface {
                let size = screen.rect().size;
                lock.with_pending_state(|s| {
                    s.size = Some((size.w.max(0) as u32, size.h.max(0) as u32).into());
                });
                lock.send_configure();
            }
            let shift = new - old;
            if shift != Point::default() {
                for w in self.windows.iter_mut().filter(|w| w.screen == name) {
                    w.loc += shift;
                    w.floating.loc += shift;
                }
            }
        }
        if let Some(pointer) = self.seat.get_pointer() {
            let at = pointer.current_location();
            let inside = self.clamp_to_screens(at);
            if inside != at {
                self.pointer_moved(inside, self.now().as_millis() as u32);
            }
        }
        self.sync_work_area();
    }

    /// Forget keys and drags: their releases will not reach us.
    pub fn release_input(&mut self) {
        self.stop_repeating();
        self.win_tap.cancel();
        self.ctrl_twice.cancel();
        self.spotlight = None;
        self.held_keys.clear();
        self.suppressed_keys.clear();
        self.switcher = None;
        self.grab = None;
        self.snap_hint = None;
    }

    /// The first picture is on screen.
    pub fn display_ready(&mut self) {
        tracing::info!("first frame on screen");
        crate::lockdown::greeter::reached(crate::lockdown::greeter::ON_SCREEN);
        if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
            let marker = std::path::Path::new(&dir).join(DISPLAY_READY);
            if let Err(err) = std::fs::write(&marker, "") {
                tracing::warn!("cannot write {}: {err}", marker.display());
            }
        }
    }

    /// Tell the session that clients can connect.
    pub fn notify_ready(&self) {
        let Some(path) = std::env::var_os(crate::NOTIFY_ENV) else {
            return;
        };
        let mut message = format!(
            "READY=1\nWAYLAND_DISPLAY={}\n{}={}\n",
            self.socket_name.to_string_lossy(),
            nexus_ipc::SOCKET_ENV,
            self.ipc.path().display(),
        );
        if let Some(n) = self.x_display {
            message.push_str(&format!("DISPLAY=:{n}\n"));
        }
        let sent = std::os::unix::net::UnixDatagram::unbound()
            .and_then(|s| s.send_to(message.as_bytes(), path));
        if let Err(err) = sent {
            tracing::warn!("cannot tell the session we are ready: {err}");
        }
    }

    /// Dim, lock and turn the screens off when nothing has happened for a while.
    pub fn watch_idle(&mut self, wait: Duration) {
        let inserted =
            self.handle
                .insert_source(Timer::from_duration(wait), |_, _, state: &mut Nexus| {
                    let idle = state.now().saturating_sub(state.last_input);
                    state.idle_inhibitors.retain(smithay::utils::IsAlive::alive);
                    let now = state.config.power.after(idle);
                    if state.idle_inhibitors.is_empty() {
                        if now.dim && !state.dimmed {
                            state.dimmed = true;
                            state.schedule_redraw();
                        }
                        if now.lock && !state.locked {
                            state.lock_now();
                        }
                        if now.off {
                            crate::backend::drm::set_screens(state, false);
                        }
                    }
                    TimeoutAction::ToDuration(now.next)
                });
        if let Err(err) = inserted {
            tracing::warn!("cannot watch for idle time: {err}");
        }
    }

    pub fn scale_of(&self, name: &str) -> f64 {
        match self.wanted.get(name) {
            Some(w) if w.scale.is_finite() && w.scale >= 1.0 => w.scale.min(3.0),
            _ => self.config.scale_of(name),
        }
    }

    pub fn transform_of(&self, name: &str) -> smithay::utils::Transform {
        self.wanted
            .get(name)
            .and_then(|w| w.transform.as_deref())
            .and_then(crate::monitors::parse_transform)
            .unwrap_or_else(|| self.config.transform_of(name))
    }

    /// The nits of SDR white if the monitor `name` is to be in HDR.
    pub fn hdr_wanted(&self, name: &str) -> Option<u32> {
        let wanted = self.wanted.get(name);
        let configured = self.config.monitors.get(name);
        let on = wanted.and_then(|w| w.hdr).unwrap_or_else(|| {
            self.config.test_hdr == Some(true) || configured.is_some_and(|c| c.hdr)
        });
        let (low, high, standard) = crate::hdr::color::SDR_NITS;
        on.then(|| {
            wanted
                .and_then(|w| w.sdr_nits)
                .or_else(|| configured.and_then(|c| c.sdr_nits))
                .unwrap_or(standard)
                .clamp(low, high)
        })
    }

    pub fn has_touch(&self) -> bool {
        match &self.backend {
            Some(Backend::Drm(d)) => d.has_touch(),
            Some(Backend::Winit(_)) => self.seat.get_touch().is_some(),
            None => false,
        }
    }

    pub fn osk_open(&self, si: usize) -> bool {
        self.screens.get(si).is_some_and(|s| {
            layer_map_for_output(&s.output)
                .layers()
                .any(|l| crate::shell::layer::role(l.namespace()) == "nexus-keyboard")
        })
    }

    /// Light the monitors as asked, all of it or nothing.
    pub fn configure_outputs(
        &mut self,
        outputs: Vec<nexus_ipc::OutputSetting>,
    ) -> Result<(), String> {
        for o in &outputs {
            if let Some(t) = &o.transform
                && crate::monitors::parse_transform(t).is_none()
            {
                return Err(format!("unknown transform {t:?}"));
            }
        }
        let wanted: crate::monitors::Wanted = outputs
            .into_iter()
            .map(|mut o| {
                // What is left out stays as it was.
                if let Some(before) = self.wanted.get(&o.name) {
                    o.hdr = o.hdr.or(before.hdr);
                    o.sdr_nits = o.sdr_nits.or(before.sdr_nits);
                }
                (o.name.clone(), o)
            })
            .collect();
        let connected = crate::backend::monitors(self);
        let stays_lit = connected.iter().any(|m| {
            wanted
                .get(&m.name)
                .is_none_or(|w| w.enabled && w.mirror_of.is_none())
        });
        if !stays_lit {
            return Err("that would leave every screen dark".into());
        }
        let main = |w: &crate::monitors::Wanted| {
            w.values().find(|o| o.primary).map(|o| o.name.clone())
        };
        let had_main = main(&self.wanted).is_some();
        let before = std::mem::replace(&mut self.wanted, wanted);
        if let Err(err) = crate::backend::apply_monitors(self) {
            tracing::warn!("screen layout refused, going back: {err}");
            self.wanted = before;
            if let Err(err) = crate::backend::apply_monitors(self) {
                tracing::error!("cannot go back to the old layout: {err}");
            }
            return Err(err);
        }
        // Signing in, before anyone has touched anything: the pointer, and so
        // the first windows, begin on the main screen.
        if !had_main
            && self.last_input == Duration::ZERO
            && let Some(name) = main(&self.wanted)
            && let Some(s) = self.screens.iter().find(|s| s.name() == name)
        {
            let r = s.rect().to_f64();
            let middle = (r.loc.x + r.size.w / 2.0, r.loc.y + r.size.h / 2.0).into();
            self.pointer_moved(middle, self.now().as_millis() as u32);
        }
        Ok(())
    }

    /// Each screen shows its number for three seconds.
    pub fn identify_screens(&mut self) {
        const SHOWN: Duration = Duration::from_secs(3);
        self.identify = Some(self.now() + SHOWN);
        self.schedule_redraw();
        let gone = self.handle.insert_source(
            Timer::from_duration(SHOWN),
            |_, _, state: &mut Nexus| {
                // Asked again meanwhile: its own timer takes it away.
                if state.identify.is_some_and(|until| until <= state.now()) {
                    state.identify = None;
                    state.schedule_redraw();
                }
                TimeoutAction::Drop
            },
        );
        if let Err(err) = gone {
            tracing::warn!("cannot time the screen numbers: {err}");
            self.identify = None;
        }
    }

    pub fn stop_repeating(&mut self) {
        if let Some((_, timer)) = self.repeating.take() {
            self.handle.remove(timer);
        }
    }

    pub fn screen_index(&self, name: &str) -> usize {
        self.screens
            .iter()
            .position(|s| s.name() == name)
            .unwrap_or(0)
    }

    pub fn screen_at(&self, pos: Point<f64, Logical>) -> usize {
        self.screens
            .iter()
            .position(|s| s.rect().to_f64().contains(pos))
            .unwrap_or(0)
    }

    pub fn pointer_location(&self) -> Point<f64, Logical> {
        self.seat
            .get_pointer()
            .map(|p| p.current_location())
            .unwrap_or_default()
    }

    /// The screen new things should appear on.
    pub fn current_screen(&self) -> usize {
        self.screen_at(self.pointer_location())
    }

    pub fn window(&self, id: u64) -> Option<&Window> {
        self.windows.iter().find(|w| w.id == id)
    }

    pub fn window_mut(&mut self, id: u64) -> Option<&mut Window> {
        self.windows.iter_mut().find(|w| w.id == id)
    }

    pub fn index_of_surface(
        &self,
        surface: &smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
    ) -> Option<usize> {
        self.windows
            .iter()
            .position(|w| w.surface().as_ref() == Some(surface))
    }

    /// Note activity for idle notification.
    pub fn activity(&mut self) {
        self.wellbeing_input();
        self.last_input = self.now();
        crate::backend::drm::set_screens(self, true);
        if std::mem::take(&mut self.dimmed) {
            self.schedule_redraw();
        }
        let seat = self.seat.clone();
        self.idle_notifier_state.notify_activity(&seat);
    }

    pub fn reload_config(&mut self) {
        let config = Config::load();
        if let Some(keyboard) = self.seat.get_keyboard() {
            let xkb = XkbConfig {
                layout: &config.keyboard.layout,
                variant: &config.keyboard.variant,
                options: config.keyboard.options.clone(),
                ..Default::default()
            };
            // Caps Lock and Num Lock stay as the person left them.
            let kept = keyboard.modifier_state();
            self.keeping_locks = true;
            if let Err(err) = keyboard.set_xkb_config(self, xkb) {
                tracing::warn!("bad keyboard settings, keeping the old ones: {err}");
            }
            self.keeping_locks = false;
            self.set_locks(kept.caps_lock, kept.num_lock);
            let (delay, rate) = config.keyboard.repeat();
            keyboard.change_repeat_info(rate, delay);
        }
        let calm = config.motion != Policy::Full;
        if self.cursor.configure(config.pointer.size, calm) {
            self.x_root_cursor();
            self.schedule_redraw();
        }
        // The environment switches and output layout are fixed at start.
        self.config.theme = config.theme;
        self.config.shortcuts = config.shortcuts;
        self.config.hot_corners = config.hot_corners;
        self.config.keyboard = config.keyboard;
        self.config.monitors = config.monitors;
        self.config.pointer = config.pointer;
        self.config.touchpad = config.touchpad;
        self.config.power = config.power;
        self.config.windows = config.windows;
        self.config.gestures = config.gestures;
        self.config.touch = config.touch;
        self.config.scale = config.scale;
        self.wellbeing_reload();
        crate::backend::drm::reload(self);
        crate::backend::winit::reload(self);
        tracing::info!("configuration reloaded");
    }

    pub fn layout_name(&mut self) -> String {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return String::new();
        };
        keyboard.with_xkb_state(self, |ctx| {
            let xkb = ctx.xkb().lock().unwrap_or_else(|e| e.into_inner());
            xkb.layout_name(xkb.active_layout()).to_owned()
        })
    }
}

/// Programs we start hear every signal again: this process holds back the ones
/// it reads itself, and a child would keep that and never hear "please stop".
pub(crate) fn hears_signals(cmd: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: only async-signal-safe calls between fork and exec.
    #[allow(unsafe_code)]
    unsafe {
        cmd.pre_exec(|| {
            let mut none = std::mem::MaybeUninit::<libc::sigset_t>::uninit();
            libc::sigemptyset(none.as_mut_ptr());
            if libc::sigprocmask(libc::SIG_SETMASK, none.as_ptr(), std::ptr::null_mut()) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}
