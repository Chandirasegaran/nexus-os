//! Application windows and their popups.

use crate::{focus::Focus, layout::Rect, state::Nexus};
use smithay::{
    backend::renderer::utils::with_renderer_surface_state,
    delegate_xdg_decoration, delegate_xdg_shell,
    desktop::{
        self, PopupKeyboardGrab, PopupKind, PopupPointerGrab, PopupUngrabStrategy,
        find_popup_root_surface, get_popup_toplevel_coords,
    },
    input::{Seat, pointer::Focus as PointerGrabFocus},
    reexports::{
        wayland_protocols::xdg::{
            decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode, shell::server::xdg_toplevel,
        },
        wayland_server::protocol::{wl_output::WlOutput, wl_seat::WlSeat, wl_surface::WlSurface},
    },
    utils::Serial,
    wayland::shell::xdg::{
        PopupSurface, PositionerState, ToplevelSurface, XdgShellHandler, XdgShellState,
        decoration::XdgDecorationHandler,
    },
};

impl Nexus {
    fn id_of(&self, surface: &ToplevelSurface) -> Option<u64> {
        self.index_of_surface(surface.wl_surface())
            .map(|i| self.windows[i].id)
    }
}

impl XdgShellHandler for Nexus {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.xdg_shell_state
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        self.add_window(desktop::Window::new_wayland_window(surface));
    }

    fn toplevel_destroyed(&mut self, surface: ToplevelSurface) {
        if let Some(id) = self.id_of(&surface) {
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

    /// Menus: keyboard and pointer stay with the popup until a click outside.
    fn grab(&mut self, surface: PopupSurface, seat: WlSeat, serial: Serial) {
        let Some(seat) = Seat::<Nexus>::from_resource(&seat) else {
            return;
        };
        let kind = PopupKind::Xdg(surface);
        let Ok(root) = find_popup_root_surface(&kind) else {
            return;
        };
        let is_known = self.index_of_surface(&root).is_some()
            || self.screens.iter().any(|s| {
                desktop::layer_map_for_output(&s.output)
                    .layer_for_surface(&root, desktop::WindowSurfaceType::TOPLEVEL)
                    .is_some()
            });
        if !is_known || self.guarded() {
            return;
        }
        let Ok(mut grab) =
            self.popups
                .grab_popup::<Nexus>(Focus::Wayland(root), kind, &seat, serial)
        else {
            return;
        };
        if let Some(keyboard) = seat.get_keyboard() {
            if keyboard.is_grabbed()
                && !(keyboard.has_grab(serial)
                    || keyboard.has_grab(grab.previous_serial().unwrap_or(serial)))
            {
                grab.ungrab(PopupUngrabStrategy::All);
                return;
            }
            keyboard.set_focus(self, grab.current_grab(), serial);
            keyboard.set_grab(self, PopupKeyboardGrab::new(&grab), serial);
        }
        if let Some(pointer) = seat.get_pointer() {
            if pointer.is_grabbed()
                && !(pointer.has_grab(serial)
                    || pointer.has_grab(grab.previous_serial().unwrap_or_else(|| grab.serial())))
            {
                grab.ungrab(PopupUngrabStrategy::All);
                return;
            }
            pointer.set_grab(
                self,
                PopupPointerGrab::new(&grab),
                serial,
                PointerGrabFocus::Keep,
            );
        }
    }

    fn move_request(&mut self, surface: ToplevelSurface, _: WlSeat, serial: Serial) {
        self.client_grab(surface.wl_surface(), serial, None);
    }

    fn resize_request(
        &mut self,
        surface: ToplevelSurface,
        _: WlSeat,
        serial: Serial,
        edges: xdg_toplevel::ResizeEdge,
    ) {
        self.client_grab(surface.wl_surface(), serial, Some(edges));
    }

    fn maximize_request(&mut self, surface: ToplevelSurface) {
        if let Some(id) = self.id_of(&surface) {
            self.set_maximized(id, true);
        }
        // The protocol wants an answer even before the window is shown.
        if surface.is_initial_configure_sent() {
            surface.send_configure();
        }
    }

    fn unmaximize_request(&mut self, surface: ToplevelSurface) {
        if let Some(id) = self.id_of(&surface) {
            self.set_maximized(id, false);
        }
        if surface.is_initial_configure_sent() {
            surface.send_configure();
        }
    }

    fn fullscreen_request(&mut self, surface: ToplevelSurface, _: Option<WlOutput>) {
        if let Some(id) = self.id_of(&surface) {
            self.set_fullscreen(id, true);
        }
        if surface.is_initial_configure_sent() {
            surface.send_configure();
        }
    }

    fn unfullscreen_request(&mut self, surface: ToplevelSurface) {
        if let Some(id) = self.id_of(&surface) {
            self.set_fullscreen(id, false);
        }
        if surface.is_initial_configure_sent() {
            surface.send_configure();
        }
    }

    fn minimize_request(&mut self, surface: ToplevelSurface) {
        if let Some(id) = self.id_of(&surface) {
            self.set_minimized(id, true);
        }
    }

    fn title_changed(&mut self, surface: ToplevelSurface) {
        self.names_changed(surface.wl_surface());
    }

    fn app_id_changed(&mut self, surface: ToplevelSurface) {
        self.names_changed(surface.wl_surface());
    }
}

impl XdgDecorationHandler for Nexus {
    fn new_decoration(&mut self, toplevel: ToplevelSurface) {
        self.decoration(&toplevel, Mode::ServerSide);
    }

    /// Apps with tabs in their title strip draw their own frame.
    fn request_mode(&mut self, toplevel: ToplevelSurface, mode: Mode) {
        self.decoration(&toplevel, mode);
    }

    fn unset_mode(&mut self, toplevel: ToplevelSurface) {
        self.decoration(&toplevel, Mode::ServerSide);
    }
}

impl Nexus {
    fn decoration(&mut self, toplevel: &ToplevelSurface, mode: Mode) {
        toplevel.with_pending_state(|state| state.decoration_mode = Some(mode));
        if toplevel.is_initial_configure_sent() {
            toplevel.send_configure();
        }
    }

    pub fn names_changed(&mut self, surface: &WlSurface) {
        let Some(i) = self.index_of_surface(surface) else {
            return;
        };
        let w = &mut self.windows[i];
        if !w.refresh_names() {
            return;
        }
        if let Some(handle) = &w.foreign {
            handle.send_title(&w.title);
            handle.send_app_id(&w.app_id);
            handle.send_done();
        }
        self.schedule_redraw();
    }

    /// Initial configure, mapping and unmapping of toplevels.
    pub fn window_commit(&mut self, surface: &WlSurface, root: &WlSurface) {
        let Some(i) = self.index_of_surface(root) else {
            return;
        };
        self.windows[i].inner.on_commit();
        if surface != root {
            return;
        }
        if let Some(toplevel) = self.windows[i].inner.toplevel()
            && !toplevel.is_initial_configure_sent()
        {
            toplevel.send_configure();
            return;
        }
        let has_buffer =
            with_renderer_surface_state(surface, |s| s.buffer().is_some()).unwrap_or(false);
        match (self.windows[i].mapped, has_buffer) {
            (false, true) => self.map_window(i),
            (true, false) => self.unmap_window(i),
            (true, true) => {
                let id = self.windows[i].id;
                self.resize_commit(id);
            }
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

    /// Keep a popup on screen, and clear of the bars.
    fn place_popup(&self, popup: &PopupSurface, positioner: PositionerState) {
        let kind = PopupKind::Xdg(popup.clone());
        let window = find_popup_root_surface(&kind)
            .ok()
            .and_then(|root| self.index_of_surface(&root));
        // Walking to the parent locks this popup's state, so it must happen
        // before `with_pending_state` takes the same lock (a client could
        // freeze us otherwise).
        let target = window.filter(|_| !self.screens.is_empty()).map(|i| {
            let w = &self.windows[i];
            let screen = &self.screens[self.screen_index(&w.screen)];
            let mut target = popup_room(screen.rect(), screen.work_area(), w.fullscreen);
            target.loc -= w.loc + get_popup_toplevel_coords(&kind);
            target
        });
        popup.with_pending_state(|state| {
            state.positioner = positioner;
            state.geometry = match target {
                Some(target) => positioner.get_unconstrained_geometry(target),
                None => positioner.get_geometry(),
            };
        });
    }
}

/// Where a window's menus may be: between the bars, which are drawn above them,
/// unless the window fills the whole screen itself.
fn popup_room(screen: Rect, work: Rect, fullscreen: bool) -> Rect {
    if fullscreen { screen } else { work }
}

delegate_xdg_shell!(Nexus);
delegate_xdg_decoration!(Nexus);

#[cfg(test)]
mod tests {
    use super::*;
    use smithay::{
        reexports::wayland_protocols::xdg::shell::server::xdg_positioner::{
            Anchor, ConstraintAdjustment, Gravity,
        },
        utils::Rectangle,
    };

    fn r(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rectangle::new((x, y).into(), (w, h).into())
    }

    /// A menu 300 high that hangs from a button at `y`, as browsers ask for one.
    fn menu(y: i32, room: Rect) -> Rect {
        let positioner = PositionerState {
            rect_size: (200, 300).into(),
            anchor_rect: r(500, y, 20, 20),
            anchor_edges: Anchor::BottomLeft,
            gravity: Gravity::BottomRight,
            constraint_adjustment: ConstraintAdjustment::FlipY
                | ConstraintAdjustment::SlideY
                | ConstraintAdjustment::ResizeY,
            ..Default::default()
        };
        positioner.get_unconstrained_geometry(room)
    }

    #[test]
    fn a_menu_ends_above_the_task_bar() {
        let (screen, work) = (r(0, 0, 1280, 800), r(0, 32, 1280, 708));
        // It would fit on the screen, but not above the bar: it opens upwards.
        let geo = menu(460, popup_room(screen, work, false));
        assert_eq!((geo.loc.y, geo.size.h), (160, 300));
        // Asked for from behind the bar, in a window dragged low.
        let geo = menu(760, popup_room(screen, work, false));
        assert_eq!(geo.loc.y + geo.size.h, 740);
        // A window that fills the screen has no bar to keep clear of.
        let geo = menu(460, popup_room(screen, work, true));
        assert_eq!(geo.loc.y, 480);
    }
}
