//! Application windows and their popups.

use crate::state::Nexus;
use smithay::{
    backend::renderer::utils::with_renderer_surface_state,
    delegate_xdg_decoration, delegate_xdg_shell,
    desktop::{PopupKind, find_popup_root_surface, get_popup_toplevel_coords},
    reexports::{
        wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode,
        wayland_server::protocol::{wl_output::WlOutput, wl_seat::WlSeat, wl_surface::WlSurface},
    },
    utils::Serial,
    wayland::shell::xdg::{
        PopupSurface, PositionerState, ToplevelSurface, XdgShellHandler, XdgShellState,
        decoration::XdgDecorationHandler,
    },
};

impl XdgShellHandler for Nexus {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.xdg_shell_state
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        self.add_window(surface);
    }

    fn toplevel_destroyed(&mut self, surface: ToplevelSurface) {
        if let Some(i) = self.index_of_surface(surface.wl_surface()) {
            let id = self.windows[i].id;
            self.remove_window(id);
        }
    }

    fn new_popup(&mut self, surface: PopupSurface, positioner: PositionerState) {
        self.place_popup(&surface, positioner);
        if let Err(err) = self.popups.track_popup(PopupKind::Xdg(surface)) {
            tracing::debug!("popup without a parent: {err}");
        }
    }

    fn reposition_request(
        &mut self,
        surface: PopupSurface,
        positioner: PositionerState,
        token: u32,
    ) {
        self.place_popup(&surface, positioner);
        surface.send_repositioned(token);
    }

    fn popup_destroyed(&mut self, _: PopupSurface) {
        self.schedule_redraw();
    }

    // Popup grabs (click outside to dismiss) arrive in phase 1.
    fn grab(&mut self, _: PopupSurface, _: WlSeat, _: Serial) {}

    fn move_request(&mut self, surface: ToplevelSurface, _: WlSeat, serial: Serial) {
        self.client_move(surface.wl_surface(), serial);
    }

    fn maximize_request(&mut self, surface: ToplevelSurface) {
        if let Some(i) = self.index_of_surface(surface.wl_surface()) {
            let id = self.windows[i].id;
            self.set_maximized(id, true);
        }
        // The protocol wants an answer even before the window is shown.
        if surface.is_initial_configure_sent() {
            surface.send_configure();
        }
    }

    fn unmaximize_request(&mut self, surface: ToplevelSurface) {
        if let Some(i) = self.index_of_surface(surface.wl_surface()) {
            let id = self.windows[i].id;
            self.set_maximized(id, false);
        }
    }

    fn fullscreen_request(&mut self, surface: ToplevelSurface, _: Option<WlOutput>) {
        // Phase 1.
        if surface.is_initial_configure_sent() {
            surface.send_configure();
        }
    }
}

impl XdgDecorationHandler for Nexus {
    fn new_decoration(&mut self, toplevel: ToplevelSurface) {
        server_side(&toplevel);
    }

    fn request_mode(&mut self, toplevel: ToplevelSurface, _: Mode) {
        server_side(&toplevel);
    }

    fn unset_mode(&mut self, toplevel: ToplevelSurface) {
        server_side(&toplevel);
    }
}

fn server_side(toplevel: &ToplevelSurface) {
    toplevel.with_pending_state(|state| state.decoration_mode = Some(Mode::ServerSide));
    if toplevel.is_initial_configure_sent() {
        toplevel.send_configure();
    }
}

impl Nexus {
    /// Initial configure, mapping and unmapping of toplevels.
    pub fn window_commit(&mut self, surface: &WlSurface, root: &WlSurface) {
        let Some(i) = self.index_of_surface(root) else {
            return;
        };
        self.windows[i].inner.on_commit();
        if surface != root {
            return;
        }
        let Some(toplevel) = self.windows[i].inner.toplevel() else {
            return;
        };
        if !toplevel.is_initial_configure_sent() {
            toplevel.send_configure();
            return;
        }
        let has_buffer =
            with_renderer_surface_state(surface, |s| s.buffer().is_some()).unwrap_or(false);
        match (self.windows[i].mapped, has_buffer) {
            (false, true) => self.map_window(i),
            (true, false) => self.unmap_window(i),
            _ => {}
        }
    }

    pub fn popup_commit(&mut self, surface: &WlSurface) {
        if let Some(PopupKind::Xdg(popup)) = self.popups.find_popup(surface)
            && !popup.is_initial_configure_sent()
            && let Err(err) = popup.send_configure()
        {
            tracing::debug!("popup configure failed: {err}");
        }
    }

    /// Keep a popup on screen.
    fn place_popup(&self, popup: &PopupSurface, positioner: PositionerState) {
        let kind = PopupKind::Xdg(popup.clone());
        let window = find_popup_root_surface(&kind)
            .ok()
            .and_then(|root| self.index_of_surface(&root));
        popup.with_pending_state(|state| {
            state.positioner = positioner;
            state.geometry = match window {
                Some(i) => {
                    let mut target = self.output_rect();
                    target.loc -= self.windows[i].loc + get_popup_toplevel_coords(&kind);
                    positioner.get_unconstrained_geometry(target)
                }
                None => positioner.get_geometry(),
            };
        });
    }
}

delegate_xdg_shell!(Nexus);
delegate_xdg_decoration!(Nexus);
