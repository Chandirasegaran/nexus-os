//! Keyboard, shortcuts, gestures and event dispatch for any input backend.

use crate::{
    focus::Focus,
    gestures::Step,
    layout::{self, ArrowResult, Direction, Snap},
    pointer::{BTN_LEFT, BTN_RIGHT, Hit},
    recorder,
    shortcuts::{Action, Mods, combo_name},
    state::Nexus,
    window::Place,
};
use smithay::{
    backend::input::{
        AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, GestureBeginEvent,
        GestureEndEvent, GesturePinchUpdateEvent as _, GestureSwipeUpdateEvent as _, InputBackend,
        InputEvent, KeyState, KeyboardKeyEvent, Keycode, PointerAxisEvent, PointerButtonEvent,
        PointerMotionEvent, Switch, SwitchState, SwitchToggleEvent as _,
        TabletToolButtonEvent as _, TabletToolTipEvent as _, TabletToolTipState, TouchEvent as _,
        TouchSlot,
    },
    input::{
        keyboard::{FilterResult, Keysym},
        pointer::{
            AxisFrame, GestureHoldBeginEvent, GestureHoldEndEvent, GesturePinchBeginEvent,
            GesturePinchEndEvent, GesturePinchUpdateEvent, GestureSwipeBeginEvent,
            GestureSwipeEndEvent, GestureSwipeUpdateEvent,
        },
        touch::{DownEvent, MotionEvent as TouchMotion, UpEvent},
    },
    reexports::calloop::timer::{TimeoutAction, Timer},
    utils::{Logical, Point, SERIAL_COUNTER},
    wayland::{keyboard_shortcuts_inhibit::KeyboardShortcutsInhibitorSeat, seat::WaylandFocus},
};

use std::time::Duration;

/// `XF86Switch_VT_1`.
const XF86_VT_1: u32 = 0x1008_fe01;
const BTN_MIDDLE: u32 = 0x112;

impl Nexus {
    pub fn input<B: InputBackend>(&mut self, event: InputEvent<B>) {
        self.activity();
        match event {
            InputEvent::Keyboard { event } => {
                self.key(event.key_code(), event.state(), event.time_msec());
            }
            InputEvent::PointerMotion { event } => {
                self.pointer_relative(event.delta(), event.delta_unaccel(), event.time());
            }
            InputEvent::PointerMotionAbsolute { event } => {
                // Spread the device over all screens.
                let right = self
                    .screens
                    .iter()
                    .map(|s| s.rect().loc.x + s.rect().size.w)
                    .max()
                    .unwrap_or(0);
                let height = self
                    .screens
                    .iter()
                    .map(|s| s.rect().size.h)
                    .max()
                    .unwrap_or(0);
                let pos = event.position_transformed((right, height).into());
                let delta = pos - self.pointer_location();
                if delta.x != 0.0 || delta.y != 0.0 {
                    self.pointer_relative(delta, delta, event.time());
                }
            }
            InputEvent::PointerButton { event } => {
                self.button(event.button_code(), event.state(), event.time_msec());
            }
            InputEvent::PointerAxis { event } => {
                let Some(pointer) = self.seat.get_pointer() else {
                    return;
                };
                self.win_tap.cancel();
                let source = event.source();
                let mut frame = AxisFrame::new(event.time_msec()).source(source);
                for axis in [Axis::Horizontal, Axis::Vertical] {
                    let v120 = event.amount_v120(axis);
                    let amount = event
                        .amount(axis)
                        .unwrap_or_else(|| v120.unwrap_or(0.0) * 15.0 / 120.0);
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
                let pos = self.absolute(&event);
                self.touch_down(event.slot(), pos, event.time_msec());
            }
            InputEvent::TouchMotion { event } => {
                let pos = self.absolute(&event);
                self.touch_motion(event.slot(), pos, event.time_msec());
            }
            InputEvent::TouchUp { event } => self.touch_up(event.slot(), event.time_msec()),
            InputEvent::TouchFrame { .. } => {
                if let Some(touch) = self.seat.get_touch() {
                    touch.frame(self);
                }
            }
            InputEvent::TouchCancel { .. } => {
                if let Some(touch) = self.seat.get_touch() {
                    touch.cancel(self);
                }
                self.pointer_touch = None;
            }
            // A pen works as an absolute pointer; its tip is the left button.
            InputEvent::TabletToolAxis { event } => {
                let pos = self.absolute(&event);
                self.pointer_to(pos, Event::time(&event));
            }
            InputEvent::TabletToolProximity { event } => {
                let pos = self.absolute(&event);
                self.pointer_to(pos, Event::time(&event));
            }
            InputEvent::TabletToolTip { event } => {
                let pos = self.absolute(&event);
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

    /// Where an absolute device points, spread over all screens.
    fn absolute<B: InputBackend>(
        &self,
        event: &impl AbsolutePositionEvent<B>,
    ) -> Point<f64, Logical> {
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

    fn pointer_to(&mut self, pos: Point<f64, Logical>, time: u64) {
        let delta = pos - self.pointer_location();
        if delta.x != 0.0 || delta.y != 0.0 {
            self.pointer_relative(delta, delta, time);
        }
    }

    /// Touches go to the program under the finger. On our own title bars and
    /// borders the first finger works as the pointer.
    fn touch_down(&mut self, slot: TouchSlot, pos: Point<f64, Logical>, time: u32) {
        let serial = SERIAL_COUNTER.next_serial();
        match self.hit(pos) {
            Hit::Surface {
                surface,
                at,
                window,
                focusable,
            } => {
                if let Some(id) = window {
                    self.focus(Some(id));
                } else if focusable && !self.locked {
                    self.set_keyboard_focus(Some(Focus::Wayland(surface.clone())));
                }
                if let Some(touch) = self.seat.get_touch() {
                    touch.down(
                        self,
                        Some((surface, at)),
                        &DownEvent {
                            slot,
                            location: pos,
                            serial,
                            time,
                        },
                    );
                }
            }
            _ if self.pointer_touch.is_none() => {
                self.pointer_touch = Some(slot);
                self.pointer_to(pos, u64::from(time) * 1000);
                self.button(BTN_LEFT, ButtonState::Pressed, time);
            }
            _ => {}
        }
        self.schedule_redraw();
    }

    fn touch_motion(&mut self, slot: TouchSlot, pos: Point<f64, Logical>, time: u32) {
        if self.pointer_touch == Some(slot) {
            self.pointer_to(pos, u64::from(time) * 1000);
        } else if let Some(touch) = self.seat.get_touch() {
            // The grab made at touch-down keeps the original surface.
            touch.motion(
                self,
                None,
                &TouchMotion {
                    slot,
                    location: pos,
                    time,
                },
            );
        }
    }

    fn touch_up(&mut self, slot: TouchSlot, time: u32) {
        if self.pointer_touch == Some(slot) {
            self.pointer_touch = None;
            self.button(BTN_LEFT, ButtonState::Released, time);
        } else if let Some(touch) = self.seat.get_touch() {
            touch.up(
                self,
                &UpEvent {
                    slot,
                    serial: SERIAL_COUNTER.next_serial(),
                    time,
                },
            );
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
    }

    fn gesture_step(&mut self, step: Step) {
        let si = self.current_screen();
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
                    crate::backend::drm::change_vt(state, (console - XF86_VT_1 + 1) as i32);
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
                state.filter_key(code, sym, mods, pressed, inhibited)
            },
        );
        if let Some(action) = action.flatten() {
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
                    self.move_to_screen(id, -1);
                }
            }
            Action::OutputRight => {
                if let Some(id) = focused {
                    self.move_to_screen(id, 1);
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
