//! The secure prompt: the password window of the program the compositor
//! started for it. While it is up every screen is dimmed, keyboard and pointer
//! reach nothing else, and nothing is drawn above it.

use super::Role;
use crate::{
    focus::Focus,
    state::{ClientState, Nexus},
};
use smithay::{
    backend::renderer::utils::with_renderer_surface_state,
    input::pointer::CursorImageStatus,
    reexports::wayland_server::{Resource, backend::ClientId, protocol::wl_surface::WlSurface},
    utils::SERIAL_COUNTER,
    wayland::shell::wlr_layer::Layer,
};
use std::time::Duration;

fn from_prompter(surface: &WlSurface) -> bool {
    surface
        .client()
        .is_some_and(|c| c.get_data::<ClientState>().is_some_and(|d| d.role == Role::Prompt))
}

impl Nexus {
    /// Locked, or asking for the administrator's password.
    pub fn guarded(&self) -> bool {
        self.locked || self.guard.secure.is_some()
    }

    /// Whether `client` may read or set the clipboard now: anyone on an open
    /// screen; while locked nobody; at the secure prompt only its window.
    pub fn clipboard_open_to(&self, client: &ClientId) -> bool {
        if !self.guarded() {
            return true;
        }
        !self.locked
            && self
                .display
                .backend_handle()
                .get_client_data(client.clone())
                .ok()
                .and_then(|data| data.downcast_arc::<ClientState>().ok())
                .is_some_and(|data| data.role == Role::Prompt)
    }

    /// Start the password window, and again whenever it ends: at once when it
    /// left on its own after a prompt, which clears what was typed into it.
    pub fn start_prompter(&mut self, failures: u32) {
        let program = super::own_program(self.nested, "NEXUS_ASK", "nexus-ask");
        let started = self.spawn_private(&program, Role::Prompt, move |state, ran, success| {
            let fine = ran > Duration::from_secs(60) || (success && ran > Duration::from_secs(1));
            if !fine {
                tracing::warn!("the password window program ended");
            }
            let failures = if fine { 0 } else { failures.saturating_add(1) };
            state.prompter_later(failures);
        });
        if let Err(err) = started {
            tracing::warn!("no password window: cannot start {program}: {err}");
            self.prompter_later(failures.saturating_add(1));
        }
    }

    fn prompter_later(&mut self, failures: u32) {
        let mut wait = super::prompter_delay(failures);
        // The tests do not wait a minute.
        if self.config.test_input {
            wait = wait.min(Duration::from_millis(200));
        }
        self.after(wait, move |state| state.start_prompter(failures));
    }

    /// A panel surface was committed: it may open or close the secure prompt.
    pub fn prompt_commit(&mut self, surface: &WlSurface, layer: Layer) {
        if !from_prompter(surface) {
            return;
        }
        let drawn =
            with_renderer_surface_state(surface, |s| s.buffer().is_some()).unwrap_or(false);
        match (&self.guard.secure, drawn && layer == Layer::Overlay) {
            (None, true) => self.enter_secure(surface.clone()),
            (Some(current), false) if current == surface => self.leave_secure(),
            _ => {}
        }
    }

    pub fn prompt_gone(&mut self, surface: &WlSurface) {
        if self.guard.secure.as_ref() == Some(surface) {
            self.leave_secure();
        }
    }

    fn enter_secure(&mut self, surface: WlSurface) {
        tracing::info!("secure prompt open");
        self.end_recording(None);
        self.release_input();
        self.overview.set(0.0);
        self.gestures = Default::default();
        self.gesture_screen = None;
        self.touch.reset();
        self.dnd_icon = None;
        self.cursor.status = CursorImageStatus::default_named();
        self.guard.secure = Some(surface);
        // Someone has to see it.
        crate::backend::drm::set_screens(self, true);
        if !self.locked {
            let serial = SERIAL_COUNTER.next_serial();
            let time = self.now().as_millis() as u32;
            if let Some(touch) = self.seat.get_touch() {
                touch.cancel(self);
            }
            self.pointer_touch = None;
            if let Some(pointer) = self.seat.get_pointer() {
                pointer.unset_grab(self, serial, time);
                let at = pointer.current_location();
                self.pointer_moved(at, time);
            }
            self.focus_prompt();
        }
        self.schedule_redraw();
    }

    /// Give the keyboard to the open prompt, past any grab.
    pub fn focus_prompt(&mut self) {
        if let Some(surface) = self.guard.secure.clone()
            && let Some(keyboard) = self.seat.get_keyboard()
        {
            keyboard.unset_grab(self);
            keyboard.set_focus(
                self,
                Some(Focus::Wayland(surface)),
                SERIAL_COUNTER.next_serial(),
            );
        }
    }

    fn leave_secure(&mut self) {
        tracing::info!("secure prompt closed");
        self.guard.secure = None;
        self.focus_top();
        self.schedule_redraw();
    }
}
