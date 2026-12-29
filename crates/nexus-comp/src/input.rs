//! Keyboard, shortcuts, gestures and event dispatch for any input backend.

use crate::{
    focus::Focus,
    gestures::Step,
    layout::{self, ArrowResult, Direction, Snap},
    pointer::{BTN_LEFT, BTN_RIGHT, Hit},
    recorder,
    shortcuts::{Action, Mods, combo_name},
    state::{Nexus, Screen},
    touch::{Turn, clamp_inside, map_position, pick_screen},
    window::Place,
};
use smithay::{
    desktop::{WindowSurfaceType, layer_map_for_output},
    backend::input::{
        AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, GestureBeginEvent,
        GestureEndEvent, GesturePinchUpdateEvent as _, GestureSwipeUpdateEvent as _, InputBackend,
        InputEvent, KeyState, KeyboardKeyEvent, Keycode, PointerAxisEvent, PointerButtonEvent,
        PointerMotionEvent, Switch, SwitchState, SwitchToggleEvent as _,
        TabletToolButtonEvent as _, TabletToolTipEvent as _, TabletToolTipState, TouchEvent as _,
    },
    input::{
        keyboard::{FilterResult, Keysym},
        pointer::{
            AxisFrame, GestureHoldBeginEvent, GestureHoldEndEvent, GesturePinchBeginEvent,
            GesturePinchEndEvent, GesturePinchUpdateEvent, GestureSwipeBeginEvent,
            GestureSwipeEndEvent, GestureSwipeUpdateEvent,
        },
    },
    reexports::calloop::timer::{TimeoutAction, Timer},
    utils::{Logical, Point, SERIAL_COUNTER, Transform},
    wayland::{keyboard_shortcuts_inhibit::KeyboardShortcutsInhibitorSeat, seat::WaylandFocus},
};

use std::time::Duration;

/// `XF86Switch_VT_1`.
const XF86_VT_1: u32 = 0x1008_fe01;
const BTN_MIDDLE: u32 = 0x112;

/// Input devices that libinput can tie to one named monitor.
pub trait OutputBound {
    fn bound_output(&self) -> Option<&str> {
        None
    }
}

impl OutputBound for smithay::reexports::input::Device {
    fn bound_output(&self) -> Option<&str> {
        self.output_name()
    }
}

impl OutputBound for smithay::backend::winit::WinitVirtualDevice {}

fn turn_of(transform: Transform) -> Turn {
    match transform {
        Transform::_90 => Turn::R90,
        Transform::_180 => Turn::R180,
        Transform::_270 => Turn::R270,
        _ => Turn::Normal,
    }
}

/// How much further than it says a device scrolls. Only two fingers on a
/// touchpad follow the setting. Never 0, which would end the scrolling, and
/// never backwards.
fn scroll_factor(source: AxisSource, wanted: f64) -> f64 {
    if source == AxisSource::Finger && wanted.is_finite() {
        wanted.clamp(0.1, 4.0)
    } else {
        1.0
    }
}

impl Nexus {
    pub fn input<B: InputBackend>(&mut self, event: InputEvent<B>)
    where
        B::Device: OutputBound,
    {
        self.activity();
        self.leave_stopped();
        match event {
            InputEvent::Keyboard { event } => {
                self.key(event.key_code(), event.state(), event.time_msec());
            }
            InputEvent::PointerMotion { event } => {
                self.pointer_relative(event.delta(), event.delta_unaccel(), event.time());
            }
            InputEvent::PointerMotionAbsolute { event } => {
                let pos = self.absolute_pointer(&event);
                let delta = pos - self.pointer_location();
                if delta.x != 0.0 || delta.y != 0.0 {
                    self.pointer_relative(delta, delta, event.time());
                }
            }
            InputEvent::PointerButton { event } => {
                self.button(event.button_code(), event.state(), event.time_msec());
            }
            InputEvent::PointerAxis { event } => {
                self.before_scroll();
                let source = event.source();
                if self.wheel_scrolls_overview() {
                    // The wheel and two fingers scroll the grid, not the
                    // window under it.
                    let amount = event
                        .amount(Axis::Vertical)
                        .unwrap_or_else(|| event.amount_v120(Axis::Vertical).unwrap_or(0.0) * 15.0 / 120.0)
                        * scroll_factor(source, self.config.touchpad.scroll_speed);
                    let delta = match source {
                        AxisSource::Finger | AxisSource::Continuous => amount,
                        _ => amount * 4.0,
                    };
                    let si = self.screen_at(self.pointer_location());
                    self.overview_scroll_by(si, delta);
                    return;
                }
                let Some(pointer) = self.seat.get_pointer() else {
                    return;
                };
                let factor = scroll_factor(source, self.config.touchpad.scroll_speed);
                let mut frame = AxisFrame::new(event.time_msec()).source(source);
                for axis in [Axis::Horizontal, Axis::Vertical] {
                    let v120 = event.amount_v120(axis);
                    let amount = event
                        .amount(axis)
                        .unwrap_or_else(|| v120.unwrap_or(0.0) * 15.0 / 120.0)
                        * factor;
                    if amount != 0.0 {
                        frame = frame.value(axis, amount);
                        if let Some(v120) = v120 {
                            frame = frame.v120(axis, v120 as i32);
                        }
                    } else if source == AxisSource::Finger {
                        frame = frame.stop(axis);
                    }
                }
                pointer.axis(self, frame);
                pointer.frame(self);
            }
            InputEvent::GestureSwipeBegin { event } => {
                self.gesture_screen = None;
                self.swipe_begin(event.fingers(), event.time_msec());
            }
            InputEvent::GestureSwipeUpdate { event } => {
                self.swipe_update(event.delta_x(), event.delta_y(), event.time_msec());
            }
            InputEvent::GestureSwipeEnd { event } => {
                self.swipe_end(event.cancelled(), event.time_msec());
            }
            InputEvent::GesturePinchBegin { event } => {
                if let Some(pointer) = self.seat.get_pointer() {
                    pointer.gesture_pinch_begin(
                        self,
                        &GesturePinchBeginEvent {
                            serial: SERIAL_COUNTER.next_serial(),
                            time: event.time_msec(),
                            fingers: event.fingers(),
                        },
                    );
                }
            }
            InputEvent::GesturePinchUpdate { event } => {
                if let Some(pointer) = self.seat.get_pointer() {
                    pointer.gesture_pinch_update(
                        self,
                        &GesturePinchUpdateEvent {
                            time: event.time_msec(),
                            delta: event.delta(),
                            scale: event.scale(),
                            rotation: event.rotation(),
                        },
                    );
                }
            }
            InputEvent::GesturePinchEnd { event } => {
                if let Some(pointer) = self.seat.get_pointer() {
                    pointer.gesture_pinch_end(
                        self,
                        &GesturePinchEndEvent {
                            serial: SERIAL_COUNTER.next_serial(),
                            time: event.time_msec(),
                            cancelled: event.cancelled(),
                        },
                    );
                }
            }
            InputEvent::GestureHoldBegin { event } => {
                if let Some(pointer) = self.seat.get_pointer() {
                    pointer.gesture_hold_begin(
                        self,
                        &GestureHoldBeginEvent {
                            serial: SERIAL_COUNTER.next_serial(),
                            time: event.time_msec(),
                            fingers: event.fingers(),
                        },
                    );
                }
            }
            InputEvent::GestureHoldEnd { event } => {
                if let Some(pointer) = self.seat.get_pointer() {
                    pointer.gesture_hold_end(
                        self,
                        &GestureHoldEndEvent {
                            serial: SERIAL_COUNTER.next_serial(),
                            time: event.time_msec(),
                            cancelled: event.cancelled(),
                        },
                    );
                }
            }
            InputEvent::SwitchToggle { event } => {
                if event.switch() == Some(Switch::Lid) {
                    let closed = event.state() == SwitchState::On;
                    tracing::info!(closed, "lid");
                    if closed {
                        self.lock_now();
                    }
                    crate::backend::drm::set_lid(self, closed);
                }
            }
            InputEvent::TouchDown { event } => {
                let pos = self.absolute_for_device(&event);
                self.touch_down(event.slot(), pos, event.time_msec());
            }
            InputEvent::TouchMotion { event } => {
                let pos = self.absolute_for_device(&event);
                self.touch_motion(event.slot(), pos, event.time_msec());
            }
            InputEvent::TouchUp { event } => self.touch_up(event.slot(), event.time_msec()),
            InputEvent::TouchFrame { .. } => self.touch_frame(),
            InputEvent::TouchCancel { event } => self.touch_cancel(event.time_msec()),
            // A pen works as an absolute pointer; its tip is the left button.
            InputEvent::TabletToolAxis { event } => {
                let pos = self.absolute_for_device(&event);
                self.pointer_to(pos, Event::time(&event));
            }
            InputEvent::TabletToolProximity { event } => {
                let pos = self.absolute_for_device(&event);
                self.pointer_to(pos, Event::time(&event));
            }
            InputEvent::TabletToolTip { event } => {
                let pos = self.absolute_for_device(&event);
                self.pointer_to(pos, Event::time(&event));
                let state = match event.tip_state() {
                    TabletToolTipState::Down => ButtonState::Pressed,
                    TabletToolTipState::Up => ButtonState::Released,
                };
                self.button(BTN_LEFT, state, event.time_msec());
            }
            InputEvent::TabletToolButton { event } => {
                // Barrel buttons: right and middle click.
                let button = if event.button() == 0x14b {
                    BTN_RIGHT
                } else {
                    BTN_MIDDLE
                };
                self.button(button, event.button_state(), event.time_msec());
            }
            _ => {}
        }
    }

    /// Where an absolute pointer points: the single screen with its turn, else
    /// spread over all screens.
    fn absolute_pointer<B: InputBackend>(
        &self,
        event: &impl AbsolutePositionEvent<B>,
    ) -> Point<f64, Logical> {
        if self.screens.len() == 1 {
            return self.absolute_on_screen(event, 0);
        }
        let right = self
            .screens
            .iter()
            .map(|s| s.rect().loc.x + s.rect().size.w)
            .max()
            .unwrap_or(0);
        let bottom = self
            .screens
            .iter()
            .map(|s| s.rect().loc.y + s.rect().size.h)
            .max()
            .unwrap_or(0);
        event.position_transformed((right, bottom).into())
    }

    /// Where a touch or pen points on its own monitor.
    fn absolute_for_device<B: InputBackend>(
        &self,
        event: &impl AbsolutePositionEvent<B>,
    ) -> Point<f64, Logical>
    where
        B::Device: OutputBound,
    {
        let device = event.device();
        let names: Vec<String> = self.screens.iter().map(Screen::name).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let si = pick_screen(device.bound_output(), &refs).unwrap_or(0);
        self.absolute_on_screen(event, si)
    }

    fn absolute_on_screen<B: InputBackend>(
        &self,
        event: &impl AbsolutePositionEvent<B>,
        si: usize,
    ) -> Point<f64, Logical> {
        let Some(screen) = self.screens.get(si) else {
            return Point::default();
        };
        const RES: i32 = 1_000_000;
        let u = event.x_transformed(RES) / f64::from(RES);
        let v = event.y_transformed(RES) / f64::from(RES);
        let r = screen.rect();
        let rect = (r.loc.x, r.loc.y, r.size.w, r.size.h);
        let turn = turn_of(screen.output.current_transform());
        clamp_inside(map_position(u, v, rect, turn), rect).into()
    }

    pub fn pointer_to(&mut self, pos: Point<f64, Logical>, time: u64) {
        let delta = pos - self.pointer_location();
        if delta.x != 0.0 || delta.y != 0.0 {
            self.pointer_relative(delta, delta, time);
        }
    }

    pub fn swipe_begin(&mut self, fingers: u32, time: u32) {
        let now = self.now();
        let open = self.overview_open();
        if !self.guarded() && self.gestures.begin(fingers, open, now) {
            return;
        }
        if let Some(pointer) = self.seat.get_pointer() {
            pointer.gesture_swipe_begin(
                self,
                &GestureSwipeBeginEvent {
                    serial: SERIAL_COUNTER.next_serial(),
                    time,
                    fingers,
                },
            );
        }
    }

    pub fn swipe_update(&mut self, dx: f64, dy: f64, time: u32) {
        if self.gestures.active() {
            let step = self.gestures.update(dx, dy, self.now());
            self.gesture_step(step);
        } else if let Some(pointer) = self.seat.get_pointer() {
            pointer.gesture_swipe_update(
                self,
                &GestureSwipeUpdateEvent {
                    time,
                    delta: (dx, dy).into(),
                },
            );
        }
    }

    pub fn swipe_end(&mut self, cancelled: bool, time: u32) {
        if self.gestures.active() {
            let step = self.gestures.end(cancelled);
            self.gesture_step(step);
        } else if let Some(pointer) = self.seat.get_pointer() {
            pointer.gesture_swipe_end(
                self,
                &GestureSwipeEndEvent {
                    serial: SERIAL_COUNTER.next_serial(),
                    time,
                    cancelled,
                },
            );
        }
        self.gesture_screen = None;
    }

    fn gesture_step(&mut self, step: Step) {
        let si = self.gesture_screen.unwrap_or_else(|| self.current_screen());
        let allowed = &self.config.gestures;
        match step {
            Step::WorkspaceDrag(_) | Step::WorkspaceEnd(_) if !allowed.workspaces => return,
            Step::OverviewDrag(_) | Step::OverviewEnd(_) if !allowed.overview => return,
            Step::ShowDesktop if !allowed.desktop => return,
            Step::None => return,
            Step::WorkspaceDrag(offset) => {
                if let Some(s) = self.screens.get_mut(si) {
                    s.workspaces.drag(offset);
                }
            }
            Step::WorkspaceEnd(delta) => {
                if let Some(s) = self.screens.get(si) {
                    let to = (s.workspaces.active() as i32 + delta).max(0) as usize;
                    self.switch_workspace(si, to);
                }
            }
            Step::OverviewDrag(value) => {
                self.switcher = None;
                self.overview.hold(value);
            }
            Step::OverviewEnd(open) => self.overview_set(open),
            Step::ShowDesktop => {
                if self.desktop_hidden.is_empty() {
                    self.toggle_show_desktop();
                }
            }
        }
        self.schedule_redraw();
    }

    pub fn key(&mut self, code: Keycode, state: KeyState, time: u32) {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let pressed = state == KeyState::Pressed;
        let inhibited = self
            .keyboard_focus()
            .and_then(|f| f.wl_surface().map(|s| s.into_owned()))
            .and_then(|s| self.seat.keyboard_shortcuts_inhibitor_for_surface(&s))
            .is_some_and(|i| i.is_active());
        let serial = SERIAL_COUNTER.next_serial();
        let action = keyboard.input::<Option<Action>, _>(
            self,
            code,
            state,
            serial,
            time,
            |state, modifiers, handle| {
                // Ctrl+Alt+F1 to F12 switch the text consoles.
                let console = handle.modified_sym().raw();
                if pressed && (XF86_VT_1..XF86_VT_1 + 12).contains(&console) {
                    state.suppressed_keys.insert(code.raw());
                    // Not from another computer: it would see nothing afterwards.
                    if !state.remote_typing {
                        crate::backend::drm::change_vt(state, (console - XF86_VT_1 + 1) as i32);
                    }
                    return FilterResult::Intercept(None);
                }
                let sym = handle
                    .raw_latin_sym_or_raw_current_sym()
                    .unwrap_or_else(|| handle.modified_sym());
                let mods = Mods {
                    logo: modifiers.logo,
                    ctrl: modifiers.ctrl,
                    alt: modifiers.alt,
                    shift: modifiers.shift,
                };
                let result = state.filter_key(code, sym, mods, pressed, inhibited);
                // Releases still go through, so no key stays down in it.
                if matches!(result, FilterResult::Forward) && pressed && state.typing_to_stopped() {
                    state.suppressed_keys.insert(code.raw());
                    return FilterResult::Intercept(None);
                }
                result
            },
        );
        if let Some(action) = action.flatten() {
            // The shell is told when Win is let go again.
            if matches!(&action, Action::Shell(name) if name == "project-screen")
                && keyboard.modifier_state().logo
            {
                self.projecting = true;
            }
            self.ipc.key_ran(&action);
            self.run_action(&action);
            if action.repeats_held() && pressed {
                self.repeat(code.raw(), action);
            }
        }
        // Letting go of Alt picks the highlighted window.
        if self.switcher.is_some() && !keyboard.modifier_state().alt {
            self.switcher_commit();
        }
        if self.projecting && !keyboard.modifier_state().logo {
            self.projecting = false;
            self.ipc.action("project-screen-release");
        }
    }

    fn typing_to_stopped(&self) -> bool {
        let surface = match self.keyboard_focus() {
            Some(Focus::Wayland(s) | Focus::X11(_, s)) => s,
            None => return false,
        };
        crate::stopped::surface_stopped(&self.display, &surface)
    }

    fn before_scroll(&mut self) {
        self.win_tap.cancel();
        self.ctrl_twice.cancel();
        self.end_spotlight();
    }

    /// Wheel steps in 120ths of a notch, as the remote desktop gives them.
    pub(crate) fn wheel(&mut self, axis: Axis, source: AxisSource, v120: f64, time: u32) {
        self.before_scroll();
        self.leave_stopped();
        if axis == Axis::Vertical && self.wheel_scrolls_overview() {
            let si = self.screen_at(self.pointer_location());
            self.overview_scroll_by(si, v120 * 60.0 / 120.0);
            return;
        }
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let frame = AxisFrame::new(time)
            .source(source)
            .value(axis, v120 * 15.0 / 120.0)
            .v120(axis, v120 as i32);
        pointer.axis(self, frame);
        pointer.frame(self);
    }

    /// Do `action` again and again while key `raw` stays down.
    fn repeat(&mut self, raw: u32, action: Action) {
        let timer = Timer::from_duration(Duration::from_millis(400));
        let inserted = self
            .handle
            .insert_source(timer, move |_, _, state: &mut Nexus| {
                state.run_action(&action);
                TimeoutAction::ToDuration(Duration::from_millis(100))
            });
        match inserted {
            Ok(token) => self.repeating = Some((raw, token)),
            Err(err) => tracing::warn!("cannot repeat the key: {err}"),
        }
    }

    fn filter_key(
        &mut self,
        code: Keycode,
        sym: Keysym,
        mods: Mods,
        pressed: bool,
        inhibited: bool,
    ) -> FilterResult<Option<Action>> {
        let raw = code.raw();
        let is_super = matches!(sym, Keysym::Super_L | Keysym::Super_R);
        let others = self.held_keys.iter().any(|k| *k != raw);
        if pressed {
            self.end_spotlight();
        }
        let is_ctrl = matches!(sym, Keysym::Control_L | Keysym::Control_R);
        let now = self.now();
        if self.ctrl_twice.key(is_ctrl, pressed, others, now)
            && self.config.pointer.find_pointer
            && !inhibited
            && !self.guarded()
            && !self.greeter
        {
            self.find_pointer();
        }
        // Any new key, or letting go of the held one, ends the repeating.
        if pressed || self.repeating.as_ref().is_some_and(|r| r.0 == raw) {
            self.stop_repeating();
        }
        if pressed {
            self.held_keys.insert(raw);
        } else {
            self.held_keys.remove(&raw);
        }
        let recording = self.recording_now();
        if recording {
            // Win let go after a recorded shortcut must not open Start.
            self.win_tap.cancel();
        }
        // The client saw Win go down, so it must see the release: run the action
        // on the side and forward the key.
        if !recording
            && self.win_tap.key(is_super, pressed, others) && !inhibited && !self.guarded() {
            tracing::info!(name = "start", "action");
            self.ipc.action("start");
        }
        if !pressed {
            return if self.suppressed_keys.remove(&raw) {
                FilterResult::Intercept(None)
            } else {
                FilterResult::Forward
            };
        }
        if recording {
            // Locking and the secure menu work even now; they end the wait.
            let kept = self
                .config
                .shortcuts
                .get(mods, sym)
                .is_some_and(Action::beats_inhibit);
            match recorder::read_key(sym, mods) {
                recorder::Key::Modifier => return FilterResult::Forward,
                _ if kept => self.end_recording(None),
                recorder::Key::Cancel => {
                    self.end_recording(None);
                    self.suppressed_keys.insert(raw);
                    return FilterResult::Intercept(None);
                }
                recorder::Key::Take => {
                    self.end_recording(Some(combo_name(mods, sym)));
                    self.suppressed_keys.insert(raw);
                    return FilterResult::Intercept(None);
                }
            }
        }
        let mut action = None;
        if sym == Keysym::Escape && self.switcher.is_some() {
            self.switcher = None;
            self.schedule_redraw();
        } else if sym == Keysym::Escape && self.overview_open() {
            self.overview_set(false);
        } else if self.overview_open()
            && !self.panel_has_keys()
            && !inhibited
            && !mods.logo
            && !mods.ctrl
            && !mods.alt
            && self.overview_key(sym, mods.shift)
        {
            // Chosen and scrolled in the overview; nothing reaches the
            // window under it.
        } else {
            action = self.config.shortcuts.get(mods, sym).cloned();
            // The menu key with no window in front is the desktop's.
            if action.is_none()
                && sym == Keysym::Menu
                && mods == Mods::default()
                && self.keyboard_focus().is_none()
            {
                action = Some(Action::Shell("desktop-menu".into()));
            }
            if let Some(a) = &action
                && ((self.guarded() && !a.works_locked())
                    || (self.greeter && !matches!(a, Action::NextLayout)) || (inhibited && !a.beats_inhibit()))
            {
                action = None;
            }
            if action.is_none() {
                return FilterResult::Forward;
            }
        }
        self.suppressed_keys.insert(raw);
        FilterResult::Intercept(action)
    }

    /// Whether Start, search or another panel over the overview has the
    /// keyboard: what is typed there is not for the grid behind it.
    fn panel_has_keys(&self) -> bool {
        let Some(Focus::Wayland(surface)) = self.keyboard_focus() else {
            return false;
        };
        self.screens.iter().any(|s| {
            layer_map_for_output(&s.output)
                .layer_for_surface(&surface, WindowSurfaceType::ALL)
                .is_some()
        })
    }

    /// Whether the wheel turns the overview's grid: not over a panel.
    fn wheel_scrolls_overview(&self) -> bool {
        self.overview_open()
            && !matches!(self.hit(self.pointer_location()), Hit::Surface { .. })
    }

    /// A plain key while the overview is open. True when it was used:
    /// arrows and Tab choose a window, Page Up and Down scroll a page,
    /// Enter opens the chosen one.
    fn overview_key(&mut self, sym: Keysym, shift: bool) -> bool {
        let si = self.current_screen();
        let Some(screen) = self.screens.get(si) else {
            return false;
        };
        let shape = crate::render::overview::shape(self, screen);
        let cols = shape.cols.max(1) as isize;
        let page_rows = ((shape.page / 180.0).floor() as isize).max(1);
        match sym {
            Keysym::Left => self.overview_select(-1),
            Keysym::Right => self.overview_select(1),
            Keysym::Up => self.overview_select(-cols),
            Keysym::Down => self.overview_select(cols),
            Keysym::Tab | Keysym::ISO_Left_Tab => {
                self.overview_select(if shift { -1 } else { 1 })
            }
            Keysym::Prior => {
                self.overview_scroll_by(si, -shape.page * 0.9);
                self.overview_select(-cols * page_rows);
            }
            Keysym::Next => {
                self.overview_scroll_by(si, shape.page * 0.9);
                self.overview_select(cols * page_rows);
            }
            Keysym::Home => self.overview_select(isize::MIN / 2),
            Keysym::End => self.overview_select(isize::MAX / 2),
            Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                self.overview_activate()
            }
            _ => return false,
        }
        true
    }

    pub fn run_action(&mut self, action: &Action) {
        if (self.guarded() && !action.works_locked())
            || (self.greeter && !matches!(action, Action::NextLayout))
        {
            return;
        }
        if !action.repeats_in_switcher() {
            self.switcher = None;
        }
        let focused = self.focused;
        match action {
            Action::Close => self.close_focused(),
            Action::SnapLeft => self.arrow(Direction::Left),
            Action::SnapRight => self.arrow(Direction::Right),
            Action::SnapUp => self.arrow(Direction::Up),
            Action::SnapDown => self.arrow(Direction::Down),
            Action::OutputLeft => {
                if let Some(id) = focused {
                    self.move_to_screen(id, Direction::Left);
                }
            }
            Action::OutputRight => {
                if let Some(id) = focused {
                    self.move_to_screen(id, Direction::Right);
                }
            }
            Action::OutputUp => {
                if let Some(id) = focused {
                    self.move_to_screen(id, Direction::Up);
                }
            }
            Action::OutputDown => {
                if let Some(id) = focused {
                    self.move_to_screen(id, Direction::Down);
                }
            }
            Action::ShowDesktop => self.toggle_show_desktop(),
            Action::MinimizeAll => self.minimize_all(),
            Action::RestoreAll => self.restore_all(),
            Action::SwitchNext => self.switcher_step(true),
            Action::SwitchPrevious => self.switcher_step(false),
            Action::Overview => {
                let open = !self.overview_open();
                self.overview_set(open);
            }
            Action::WorkspaceNew => self.workspace_new(),
            Action::WorkspaceClose => self.workspace_close(),
            Action::WorkspaceLeft => self.workspace_relative(-1),
            Action::WorkspaceRight => self.workspace_relative(1),
            Action::NextLayout => {
                if let Some(keyboard) = self.seat.get_keyboard() {
                    keyboard.with_xkb_state(self, |mut ctx| ctx.cycle_next_layout());
                    let layout = self.layout_name();
                    tracing::info!(layout, "keyboard layout");
                    self.ipc.action(&format!("layout-changed {layout}"));
                }
            }
            Action::Fullscreen => {
                if let Some(id) = focused {
                    let on = !self.window(id).is_some_and(|w| w.fullscreen);
                    self.set_fullscreen(id, on);
                }
            }
            Action::Join => self.join_toggle(self.current_screen()),
            Action::GapLeft => self.join_gap(-0.02, 0.0),
            Action::GapRight => self.join_gap(0.02, 0.0),
            Action::GapUp => self.join_gap(0.0, -0.02),
            Action::GapDown => self.join_gap(0.0, 0.02),
            Action::AlwaysOnTop => {
                if let Some(id) = focused {
                    let above = !self.window(id).is_some_and(|w| w.above);
                    self.set_above(id, above);
                }
            }
            Action::Shell(name) if name == "desktop-menu" => {
                let pos = self.pointer_location();
                self.desktop_menu(pos);
            }
            // Never left to the shell: it may not be running.
            Action::Shell(name) if name == "lock" => self.lock_now(),
            Action::Shell(name) => {
                tracing::info!(name, "action");
                // Brightness keys change the screen the pointer is on.
                let output = name
                    .starts_with("brightness-")
                    .then(|| self.screens.get(self.current_screen()))
                    .flatten()
                    .map(|s| s.output.name());
                self.ipc.action_on(name, output);
            }
        }
        self.schedule_redraw();
    }

    fn arrow(&mut self, dir: Direction) {
        let Some(id) = self.focused else {
            // Win+Down left nothing focused; Win+Up brings the window back.
            if dir == Direction::Up
                && let Some(id) = self
                    .mru
                    .iter()
                    .copied()
                    .find(|id| self.window(*id).is_some_and(|w| w.minimized))
            {
                self.activate(id);
            }
            return;
        };
        let Some(w) = self.window(id) else { return };
        if w.fullscreen {
            if dir == Direction::Down {
                self.set_fullscreen(id, false);
            }
            return;
        }
        let current = match w.place {
            Place::Floating => None,
            Place::Maximized => Some(Snap::Maximize),
            Place::Snapped(z) => Some(Snap::Zone(z)),
            Place::Joined => match dir {
                Direction::Up => return self.set_place(id, Place::Maximized),
                Direction::Down => return self.set_minimized(id, true),
                Direction::Left => return self.join_step(id, -1),
                Direction::Right => return self.join_step(id, 1),
            },
        };
        match layout::arrow(current, dir) {
            ArrowResult::Snap(zone) => self.snap(id, zone),
            ArrowResult::Maximize => self.set_place(id, Place::Maximized),
            ArrowResult::Restore => self.set_place(id, Place::Floating),
            ArrowResult::Minimize => self.set_minimized(id, true),
            ArrowResult::Nothing => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{AxisSource, scroll_factor};

    #[test]
    fn scrolling_never_stops_or_turns_round() {
        let fingers = |wanted| scroll_factor(AxisSource::Finger, wanted);
        assert_eq!((fingers(0.5), fingers(1.0), fingers(2.0)), (0.5, 1.0, 2.0));
        assert_eq!((fingers(0.0), fingers(-3.0), fingers(99.0)), (0.1, 0.1, 4.0));
        assert_eq!(fingers(f64::NAN), 1.0);
    }

    #[test]
    fn a_mouse_wheel_does_not_follow_the_touchpad() {
        for source in [AxisSource::Wheel, AxisSource::WheelTilt, AxisSource::Continuous] {
            assert_eq!(scroll_factor(source, 3.0), 1.0);
        }
    }
}
