//! Keyboard and pointer, for any input backend.

use crate::{
    state::{Drag, Nexus},
    window::{CLOSE_W, TITLEBAR},
};
use smithay::{
    backend::input::{
        AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, InputBackend, InputEvent,
        KeyState, KeyboardKeyEvent, PointerAxisEvent, PointerButtonEvent,
    },
    desktop::{WindowSurfaceType, layer_map_for_output},
    input::{
        keyboard::{FilterResult, Keysym},
        pointer::{AxisFrame, ButtonEvent, MotionEvent},
    },
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Point, SERIAL_COUNTER, Serial},
    wayland::shell::wlr_layer::{KeyboardInteractivity, Layer},
};

const BTN_LEFT: u32 = 0x110;

/// What is under the pointer.
enum Hit {
    Surface {
        surface: WlSurface,
        at: Point<f64, Logical>,
        window: Option<u64>,
        focusable: bool,
    },
    Titlebar {
        window: u64,
        close: bool,
    },
    Nothing,
}

impl Nexus {
    pub fn input<B: InputBackend>(&mut self, event: InputEvent<B>) {
        match event {
            InputEvent::Keyboard { event } => {
                let Some(keyboard) = self.seat.get_keyboard() else {
                    return;
                };
                let pressed = event.state() == KeyState::Pressed;
                keyboard.input::<(), _>(
                    self,
                    event.key_code(),
                    event.state(),
                    SERIAL_COUNTER.next_serial(),
                    event.time_msec(),
                    |state, mods, key| {
                        if pressed && mods.alt && key.modified_sym() == Keysym::F4 {
                            state.close_focused();
                            FilterResult::Intercept(())
                        } else {
                            FilterResult::Forward
                        }
                    },
                );
            }
            InputEvent::PointerMotionAbsolute { event } => {
                let screen = self.output_rect().size;
                let pos = event.position_transformed(screen);
                self.pointer_moved(pos, event.time_msec());
            }
            InputEvent::PointerButton { event } => {
                self.button(event.button_code(), event.state(), event.time_msec());
            }
            InputEvent::PointerAxis { event } => {
                let Some(pointer) = self.seat.get_pointer() else {
                    return;
                };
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
            _ => {}
        }
    }

    fn pointer_moved(&mut self, pos: Point<f64, Logical>, time: u32) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let serial = SERIAL_COUNTER.next_serial();
        if let Some(drag) = &self.drag {
            let loc = (pos + drag.grip).to_i32_round();
            let id = drag.id;
            if let Some(w) = self.windows.iter_mut().find(|w| w.id == id) {
                w.loc = loc;
            }
            self.schedule_redraw();
        }
        let focus = match (self.drag.is_some(), self.hit(pos)) {
            (false, Hit::Surface { surface, at, .. }) => Some((surface, at)),
            _ => None,
        };
        pointer.motion(
            self,
            focus,
            &MotionEvent {
                location: pos,
                serial,
                time,
            },
        );
        pointer.frame(self);
    }

    fn button(&mut self, button: u32, state: ButtonState, time: u32) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let serial = SERIAL_COUNTER.next_serial();
        if state == ButtonState::Released && self.drag.as_ref().is_some_and(|d| d.button == button)
        {
            self.drag = None;
            return;
        }
        if state == ButtonState::Pressed && !pointer.is_grabbed() {
            let pos = pointer.current_location();
            let logo = self
                .seat
                .get_keyboard()
                .is_some_and(|k| k.modifier_state().logo);
            match self.hit(pos) {
                Hit::Titlebar { window, close } => {
                    self.focus(Some(window));
                    if button == BTN_LEFT {
                        if close {
                            self.close_focused();
                        } else {
                            self.start_drag(window, pos, button);
                        }
                    }
                    return;
                }
                Hit::Surface {
                    window: Some(id), ..
                } => {
                    self.focus(Some(id));
                    if logo && button == BTN_LEFT {
                        self.start_drag(id, pos, button);
                        // Take the pointer away from the client while dragging.
                        self.pointer_moved(pos, time);
                        return;
                    }
                }
                Hit::Surface {
                    surface,
                    focusable: true,
                    ..
                } => {
                    if let Some(keyboard) = self.seat.get_keyboard() {
                        keyboard.set_focus(self, Some(surface), serial);
                    }
                }
                _ => {}
            }
        }
        pointer.button(
            self,
            &ButtonEvent {
                button,
                state,
                serial,
                time,
            },
        );
        pointer.frame(self);
    }

    fn start_drag(&mut self, id: u64, pos: Point<f64, Logical>, button: u32) {
        // Dragging a maximized window restores it under the pointer.
        if self
            .windows
            .iter()
            .any(|w| w.id == id && w.restore.is_some())
        {
            self.set_maximized(id, false);
            if let Some(w) = self.windows.iter_mut().find(|w| w.id == id) {
                w.loc = (pos.x as i32 - 100, pos.y as i32 + TITLEBAR / 2).into();
            }
        }
        if let Some(w) = self.windows.iter().find(|w| w.id == id) {
            self.drag = Some(Drag {
                id,
                grip: w.loc.to_f64() - pos,
                button,
            });
        }
    }

    /// A client with its own frame asks to be moved.
    pub fn client_move(&mut self, surface: &WlSurface, serial: Serial) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        if !pointer.has_grab(serial) {
            return;
        }
        let Some(i) = self.index_of_surface(surface) else {
            return;
        };
        let (id, pos) = (self.windows[i].id, pointer.current_location());
        pointer.unset_grab(self, serial, 0);
        self.start_drag(id, pos, BTN_LEFT);
        self.pointer_moved(pos, 0);
    }

    fn hit(&self, pos: Point<f64, Logical>) -> Hit {
        if let Some(hit) = self.hit_layer(pos, [Layer::Overlay, Layer::Top]) {
            return hit;
        }
        for w in self.windows.iter().rev().filter(|w| w.mapped) {
            let origin = w.surface_origin();
            if let Some((surface, at)) = w
                .inner
                .surface_under(pos - origin.to_f64(), WindowSurfaceType::ALL)
            {
                return Hit::Surface {
                    surface,
                    at: (at + origin).to_f64(),
                    window: Some(w.id),
                    focusable: true,
                };
            }
            let bar = w.outer();
            if w.decorated() && bar.to_f64().contains(pos) && pos.y < f64::from(w.loc.y) {
                return Hit::Titlebar {
                    window: w.id,
                    close: pos.x >= f64::from(bar.loc.x + bar.size.w - CLOSE_W),
                };
            }
        }
        self.hit_layer(pos, [Layer::Bottom, Layer::Background])
            .unwrap_or(Hit::Nothing)
    }

    fn hit_layer(&self, pos: Point<f64, Logical>, wanted: [Layer; 2]) -> Option<Hit> {
        let map = layer_map_for_output(self.output.as_ref()?);
        for layer in wanted {
            let Some(surface) = map.layer_under(layer, pos) else {
                continue;
            };
            let geo = map.layer_geometry(surface)?;
            if let Some((found, at)) =
                surface.surface_under(pos - geo.loc.to_f64(), WindowSurfaceType::ALL)
            {
                let focusable =
                    surface.cached_state().keyboard_interactivity != KeyboardInteractivity::None;
                return Some(Hit::Surface {
                    surface: found,
                    at: (at + geo.loc).to_f64(),
                    window: None,
                    focusable,
                });
            }
        }
        None
    }
}
