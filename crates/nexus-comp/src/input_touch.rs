//! Touch routing glue between `touch::TouchRouter` and Wayland / pointer state.

use crate::{
    focus::Focus,
    pointer::{BTN_LEFT, Hit},
    state::Nexus,
    touch::{Edge, TouchAction, TouchContext},
};
use smithay::{
    backend::input::{ButtonState, TouchSlot},
    input::touch::{DownEvent, MotionEvent as TouchMotion, UpEvent},
    utils::{Logical, Point, SERIAL_COUNTER},
};

impl Nexus {
    pub fn touch_down(&mut self, slot: TouchSlot, pos: Point<f64, Logical>, time: u32) {
        self.end_spotlight();
        let now = self.now();
        let ctx = self.touch_context(pos);
        let actions = self
            .touch
            .down(i32::from(slot), pos.x, pos.y, now, time, ctx);
        self.dispatch_touch(actions);
    }

    pub fn touch_motion(&mut self, slot: TouchSlot, pos: Point<f64, Logical>, time: u32) {
        let ctx = self.touch_context(pos);
        let actions = self
            .touch
            .motion(i32::from(slot), pos.x, pos.y, time, ctx);
        self.dispatch_touch(actions);
    }

    pub fn touch_up(&mut self, slot: TouchSlot, time: u32) {
        let actions = self.touch.up(i32::from(slot), time);
        self.dispatch_touch(actions);
    }

    pub fn touch_frame(&mut self) {
        if !self.touch.is_holding()
            && !self.touch.is_suppressing()
            && let Some(touch) = self.seat.get_touch()
        {
            touch.frame(self);
        }
    }

    pub fn touch_cancel(&mut self, time: u32) {
        self.overview_touch = None;
        let actions = self.touch.cancel(time);
        self.dispatch_touch(actions);
    }

    fn touch_context(&self, pos: Point<f64, Logical>) -> TouchContext {
        let si = self.screen_at(pos);
        let r = self
            .screens
            .get(si)
            .map_or_else(Default::default, |s| s.rect());
        let g = &self.config.gestures;
        TouchContext {
            screen_rect: (r.loc.x, r.loc.y, r.size.w, r.size.h),
            guarded: self.guarded(),
            fullscreen: self.has_fullscreen(si),
            osk_open: self.osk_open(si),
            edge_swipes: self.config.touch.edge_swipes,
            gestures_enabled: g.workspaces || g.overview || g.desktop,
        }
    }

    fn dispatch_touch(&mut self, actions: Vec<TouchAction>) {
        for action in actions {
            match action {
                TouchAction::Down { slot, x, y, time } => {
                    let slot = TouchSlot::from(u32::try_from(slot).ok());
                    self.deliver_touch_down(slot, (x, y).into(), time);
                }
                TouchAction::Motion { slot, x, y, time } => {
                    let slot = TouchSlot::from(u32::try_from(slot).ok());
                    self.deliver_touch_motion(slot, (x, y).into(), time);
                }
                TouchAction::Up { slot, time } => {
                    let slot = TouchSlot::from(u32::try_from(slot).ok());
                    self.deliver_touch_up(slot, time);
                }
                TouchAction::Frame => {
                    if let Some(touch) = self.seat.get_touch() {
                        touch.frame(self);
                    }
                }
                TouchAction::CancelClient => {
                    if let Some(touch) = self.seat.get_touch() {
                        touch.cancel(self);
                    }
                    if self.pointer_touch.take().is_some() {
                        let time = self.now().as_millis() as u32;
                        self.button(BTN_LEFT, ButtonState::Released, time);
                    }
                }
                TouchAction::SwipeBegin {
                    fingers,
                    screen_at,
                    time,
                } => {
                    self.gesture_screen = Some(self.screen_at(screen_at.into()));
                    self.swipe_begin(fingers, time);
                }
                TouchAction::SwipeUpdate { dx, dy, time } => self.swipe_update(dx, dy, time),
                TouchAction::SwipeEnd { cancelled, time } => self.swipe_end(cancelled, time),
                TouchAction::EdgeSwipe { edge, screen_at } => self.edge_swipe(edge, screen_at),
            }
        }
        self.schedule_redraw();
    }

    fn edge_swipe(&mut self, edge: Edge, screen_at: (f64, f64)) {
        let si = self.screen_at(screen_at.into());
        let output = self.screens.get(si).map(|s| s.name());
        match edge {
            Edge::Right => {
                tracing::info!(?output, "edge swipe: quick settings");
                self.ipc.action_on("quick-settings", output);
            }
            Edge::Left => {
                tracing::info!(?output, "edge swipe: overview");
                self.overview_set(true);
            }
            Edge::Bottom => {
                tracing::info!(?output, "edge swipe: start");
                self.ipc.action_on("start", output);
            }
        }
    }

    /// Touches go to the program under the finger. On our own title bars and
    /// borders the first finger works as the pointer.
    fn deliver_touch_down(&mut self, slot: TouchSlot, pos: Point<f64, Logical>, time: u32) {
        // A finger on the empty overview grid scrolls it; a tap there
        // still closes the overview, as a click does.
        if self.overview_open()
            && self.overview_touch.is_none()
            && self.pointer_touch.is_none()
            && matches!(self.hit(pos), Hit::Nothing)
            && self.screens.get(self.screen_at(pos)).is_some_and(|screen| {
                crate::layout::overview_viewport(screen.work_area()).contains(pos)
            })
        {
            self.overview_touch = Some((slot, pos.y, pos.y, false));
            return;
        }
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
    }

    fn deliver_touch_motion(&mut self, slot: TouchSlot, pos: Point<f64, Logical>, time: u32) {
        if let Some((held, start, last, moved)) = self.overview_touch
            && held == slot
        {
            let moved = moved || (pos.y - start).abs() > 12.0;
            if moved {
                let si = self.screen_at(pos);
                self.overview_scroll_by(si, last - pos.y);
            }
            self.overview_touch = Some((slot, start, pos.y, moved));
            return;
        }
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

    fn deliver_touch_up(&mut self, slot: TouchSlot, time: u32) {
        if let Some((held, _, _, moved)) = self.overview_touch
            && held == slot
        {
            self.overview_touch = None;
            if !moved {
                self.overview_set(false);
            }
            return;
        }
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
}
