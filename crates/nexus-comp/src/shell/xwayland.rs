//! X11 applications, through Xwayland.
//!
//! Smithay 0.7.1 offers no way to start Xwayland only when a client connects
//! (the Wayland side of the server must be created by `XWayland::spawn`), so it
//! is started once, with the compositor.

use crate::{state::Nexus, window::Place};
use smithay::{
    delegate_xwayland_shell, desktop,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Rectangle},
    wayland::{
        selection::{
            SelectionTarget,
            data_device::{
                clear_data_device_selection, current_data_device_selection_userdata,
                request_data_device_client_selection, set_data_device_selection,
            },
            primary_selection::{
                clear_primary_selection, current_primary_selection_userdata,
                request_primary_client_selection, set_primary_selection,
            },
        },
        xwayland_shell::{XWaylandShellHandler, XWaylandShellState},
    },
    xwayland::{
        X11Surface, X11Wm, XWayland, XWaylandEvent, XwmHandler,
        xwm::{Reorder, ResizeEdge as X11Edge, WmWindowProperty, XwmId},
    },
};
use std::{os::fd::OwnedFd, process::Stdio};

impl Nexus {
    /// The arrow over the X11 root and over windows that name no pointer;
    /// without this the X server shows its old cross.
    pub fn x_root_cursor(&mut self) {
        let Some(arrow) = self.cursor.x11() else {
            return;
        };
        if let Some(wm) = self.xwm.as_mut()
            && let Err(err) = wm.set_cursor(&arrow.pixels, arrow.size.into(), arrow.hotspot.into())
        {
            tracing::warn!("cannot set the X11 pointer: {err}");
        }
    }

    /// Start the X server; `startup` runs once it is ready (or has failed).
    pub fn start_xwayland(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        let (xwayland, client) = XWayland::spawn(
            &self.display,
            None,
            std::iter::empty::<(String, String)>(),
            true,
            Stdio::null(),
            Stdio::null(),
            |_| {},
        )?;
        self.handle
            .insert_source(xwayland, move |event, _, state| {
                match event {
                    XWaylandEvent::Ready {
                        x11_socket,
                        display_number,
                    } => match X11Wm::start_wm(state.handle.clone(), x11_socket, client.clone()) {
                        Ok(wm) => {
                            state.xwm = Some(wm);
                            state.x_display = Some(display_number);
                            state.x_root_cursor();
                            tracing::info!(display = display_number, "xwayland ready");
                        }
                        Err(err) => tracing::error!("cannot manage X11 windows: {err}"),
                    },
                    XWaylandEvent::Error => tracing::error!("Xwayland failed to start"),
                }
                let command = std::mem::take(&mut state.startup);
                state.spawn(&command);
                state.notify_ready();
            })?;
        Ok(())
    }

    fn x_window(&self, x: &X11Surface) -> Option<u64> {
        self.windows
            .iter()
            .find(|w| w.inner.x11_surface() == Some(x))
            .map(|w| w.id)
    }

    fn x_gone(&mut self, x: &X11Surface) {
        self.x_popups.retain(|p| p != x);
        if let Some(id) = self.x_window(x) {
            self.remove_window(id);
        }
        self.schedule_redraw();
    }
}

impl XWaylandShellHandler for Nexus {
    fn xwayland_shell_state(&mut self) -> &mut XWaylandShellState {
        &mut self.xwayland_shell_state
    }

    /// The pairing can arrive after the surface's first buffer, and a quiet X11
    /// program may never commit again: map it now.
    fn surface_associated(&mut self, _: XwmId, surface: WlSurface, _: X11Surface) {
        self.window_commit(&surface, &surface);
        self.schedule_redraw();
    }
}

impl XwmHandler for Nexus {
    fn xwm_state(&mut self, _: XwmId) -> &mut X11Wm {
        // Only called for events of a running window manager. Should that ever
        // be untrue, say so and leave; the session starts a fresh compositor.
        let Some(wm) = self.xwm.as_mut() else {
            tracing::error!("X11 event without a window manager");
            std::process::exit(70);
        };
        wm
    }

    fn new_window(&mut self, _: XwmId, _: X11Surface) {}
    fn new_override_redirect_window(&mut self, _: XwmId, _: X11Surface) {}

    fn map_window_request(&mut self, _: XwmId, window: X11Surface) {
        if let Err(err) = window.set_mapped(true) {
            tracing::debug!("cannot map X11 window: {err}");
            return;
        }
        if self.x_window(&window).is_none() {
            self.add_window(desktop::Window::new_x11_window(window));
        }
    }

    fn mapped_override_redirect_window(&mut self, _: XwmId, window: X11Surface) {
        self.x_popups.push(window);
        self.schedule_redraw();
    }

    fn unmapped_window(&mut self, _: XwmId, window: X11Surface) {
        self.x_gone(&window);
        if !window.is_override_redirect() {
            let _ = window.set_mapped(false);
        }
    }

    fn destroyed_window(&mut self, _: XwmId, window: X11Surface) {
        self.x_gone(&window);
    }

    fn configure_request(
        &mut self,
        _: XwmId,
        window: X11Surface,
        _x: Option<i32>,
        _y: Option<i32>,
        w: Option<u32>,
        h: Option<u32>,
        _: Option<Reorder>,
    ) {
        let placed = self
            .x_window(&window)
            .and_then(|id| self.window(id))
            .is_some_and(|w| w.mapped && (w.place != Place::Floating || w.fullscreen));
        let mut geo = window.geometry();
        if !placed {
            // Position is ours to choose; size is the client's.
            if let Some(w) = w {
                geo.size.w = w.clamp(1, 16_000) as i32;
            }
            if let Some(h) = h {
                geo.size.h = h.clamp(1, 16_000) as i32;
            }
        }
        if let Err(err) = window.configure(geo) {
            tracing::debug!("X11 configure failed: {err}");
        }
    }

    fn configure_notify(
        &mut self,
        _: XwmId,
        _: X11Surface,
        _: Rectangle<i32, Logical>,
        _: Option<u32>,
    ) {
        self.schedule_redraw();
    }

    fn property_notify(&mut self, _: XwmId, window: X11Surface, _: WmWindowProperty) {
        if let Some(surface) = window.wl_surface() {
            self.names_changed(&surface);
        }
    }

    fn maximize_request(&mut self, _: XwmId, window: X11Surface) {
        if let Some(id) = self.x_window(&window) {
            self.set_maximized(id, true);
        }
    }

    fn unmaximize_request(&mut self, _: XwmId, window: X11Surface) {
        if let Some(id) = self.x_window(&window) {
            self.set_maximized(id, false);
        }
    }

    fn fullscreen_request(&mut self, _: XwmId, window: X11Surface) {
        if let Some(id) = self.x_window(&window) {
            self.set_fullscreen(id, true);
        }
    }

    fn unfullscreen_request(&mut self, _: XwmId, window: X11Surface) {
        if let Some(id) = self.x_window(&window) {
            self.set_fullscreen(id, false);
        }
    }

    fn minimize_request(&mut self, _: XwmId, window: X11Surface) {
        if let Some(id) = self.x_window(&window) {
            self.set_minimized(id, true);
        }
    }

    fn unminimize_request(&mut self, _: XwmId, window: X11Surface) {
        if let Some(id) = self.x_window(&window) {
            self.activate(id);
        }
    }

    fn resize_request(&mut self, _: XwmId, window: X11Surface, _: u32, edge: X11Edge) {
        let pressed = self.seat.get_pointer().is_some_and(|p| p.is_grabbed());
        if pressed && let Some(id) = self.x_window(&window) {
            let e = crate::layout::Edges {
                left: matches!(edge, X11Edge::Left | X11Edge::TopLeft | X11Edge::BottomLeft),
                right: matches!(
                    edge,
                    X11Edge::Right | X11Edge::TopRight | X11Edge::BottomRight
                ),
                top: matches!(edge, X11Edge::Top | X11Edge::TopLeft | X11Edge::TopRight),
                bottom: matches!(
                    edge,
                    X11Edge::Bottom | X11Edge::BottomLeft | X11Edge::BottomRight
                ),
            };
            let pos = self.pointer_location();
            self.release_client_grab();
            self.start_resize(id, e, pos, crate::pointer::BTN_LEFT);
        }
    }

    fn move_request(&mut self, _: XwmId, window: X11Surface, _: u32) {
        let pressed = self.seat.get_pointer().is_some_and(|p| p.is_grabbed());
        if pressed && let Some(id) = self.x_window(&window) {
            let pos = self.pointer_location();
            self.release_client_grab();
            self.start_move(id, pos, crate::pointer::BTN_LEFT);
        }
    }

    fn allow_selection_access(&mut self, xwm: XwmId, _: SelectionTarget) -> bool {
        // Only while an X11 window holds the keyboard, and never past the lock.
        !self.guarded() && matches!(
            self.keyboard_focus(),
            Some(crate::focus::Focus::X11(x, _)) if x.xwm_id() == Some(xwm)
        )
    }

    fn send_selection(
        &mut self,
        _: XwmId,
        target: SelectionTarget,
        mime_type: String,
        fd: OwnedFd,
    ) {
        if target == SelectionTarget::Clipboard
            && let Some(Some(text)) = current_data_device_selection_userdata(&self.seat).as_deref()
        {
            return crate::remote::give(text.clone(), fd);
        }
        let result = match target {
            SelectionTarget::Clipboard => {
                request_data_device_client_selection(&self.seat, mime_type, fd)
                    .map_err(|e| e.to_string())
            }
            SelectionTarget::Primary => request_primary_client_selection(&self.seat, mime_type, fd)
                .map_err(|e| e.to_string()),
        };
        if let Err(err) = result {
            tracing::debug!("selection for X11 failed: {err}");
        }
    }

    fn new_selection(&mut self, _: XwmId, target: SelectionTarget, mime_types: Vec<String>) {
        if self.guarded() {
            return;
        }
        match target {
            SelectionTarget::Clipboard => {
                self.remote_copied(mime_types.clone());
                set_data_device_selection(&self.display, &self.seat, mime_types, None);
            }
            SelectionTarget::Primary => {
                set_primary_selection(&self.display, &self.seat, mime_types, None);
            }
        }
    }

    fn cleared_selection(&mut self, _: XwmId, target: SelectionTarget) {
        match target {
            SelectionTarget::Clipboard => {
                // Only what an X11 program set.
                if matches!(
                    current_data_device_selection_userdata(&self.seat).as_deref(),
                    Some(None)
                ) {
                    clear_data_device_selection(&self.display, &self.seat);
                }
            }
            SelectionTarget::Primary => {
                if current_primary_selection_userdata(&self.seat).is_some() {
                    clear_primary_selection(&self.display, &self.seat);
                }
            }
        }
    }

    fn disconnected(&mut self, _: XwmId) {
        tracing::warn!("Xwayland went away");
        self.xwm = None;
        self.x_display = None;
        self.x_popups.clear();
    }
}

delegate_xwayland_shell!(Nexus);
