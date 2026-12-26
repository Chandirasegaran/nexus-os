//! Wayland protocol glue that is not specific to a shell.

use crate::{
    focus::Focus,
    state::{ClientState, Nexus},
};
use smithay::{
    backend::{allocator::dmabuf::Dmabuf, renderer::utils::on_commit_buffer_handler},
    delegate_compositor, delegate_cursor_shape, delegate_data_control, delegate_data_device,
    delegate_dmabuf, delegate_ext_data_control, delegate_foreign_toplevel_list,
    delegate_fractional_scale, delegate_idle_inhibit, delegate_idle_notify,
    delegate_keyboard_shortcuts_inhibit, delegate_output, delegate_pointer_constraints,
    delegate_pointer_gestures, delegate_presentation, delegate_primary_selection,
    delegate_relative_pointer, delegate_seat, delegate_security_context, delegate_session_lock,
    delegate_shm, delegate_single_pixel_buffer, delegate_text_input_manager, delegate_viewporter,
    delegate_xdg_activation, delegate_xdg_foreign,
    reexports::wayland_protocols::wp::alpha_modifier::v1::server::{
        wp_alpha_modifier_surface_v1::WpAlphaModifierSurfaceV1,
        wp_alpha_modifier_v1::WpAlphaModifierV1,
    },
    wayland::alpha_modifier::{AlphaModifierState, AlphaModifierSurfaceUserData},
    desktop::PopupKind,
    input::{
        Seat, SeatHandler, SeatState,
        keyboard::LedState,
        pointer::{CursorImageStatus, PointerHandle},
    },
    output::Output,
    reexports::wayland_server::{
        Client, DataInit, DisplayHandle, GlobalDispatch, New, Resource,
        backend::ClientId,
        delegate_dispatch,
        protocol::{
            wl_buffer::WlBuffer, wl_data_source::WlDataSource, wl_output::WlOutput,
            wl_surface::WlSurface,
        },
    },
    utils::{Logical, Point, Rectangle},
    wayland::{
        buffer::BufferHandler,
        compositor::{
            CompositorClientState, CompositorHandler, CompositorState, get_parent,
            is_sync_subsurface, with_states,
        },
        dmabuf::{DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier},
        foreign_toplevel_list::{ForeignToplevelListHandler, ForeignToplevelListState},
        fractional_scale::{FractionalScaleHandler, with_fractional_scale},
        idle_inhibit::IdleInhibitHandler,
        idle_notify::{IdleNotifierHandler, IdleNotifierState},
        input_method::{InputMethodHandler, PopupSurface as ImPopup},
        keyboard_shortcuts_inhibit::{
            KeyboardShortcutsInhibitHandler, KeyboardShortcutsInhibitState,
            KeyboardShortcutsInhibitor,
        },
        output::OutputHandler,
        pointer_constraints::{PointerConstraintsHandler, with_pointer_constraint},
        seat::WaylandFocus,
        security_context::{
            SecurityContext, SecurityContextHandler, SecurityContextListenerSource,
        },
        selection::{
            SelectionHandler, SelectionSource, SelectionTarget,
            data_device::{
                ClientDndGrabHandler, DataDeviceHandler, DataDeviceState, ServerDndGrabHandler,
                set_data_device_focus,
            },
            ext_data_control,
            primary_selection::{
                PrimarySelectionHandler, PrimarySelectionState, set_primary_focus,
            },
            wlr_data_control,
        },
        session_lock::{LockSurface, SessionLockHandler, SessionLockManagerState, SessionLocker},
        shm::{ShmHandler, ShmState},
        tablet_manager::TabletSeatHandler,
        xdg_activation::{
            XdgActivationHandler, XdgActivationState, XdgActivationToken, XdgActivationTokenData,
        },
        xdg_foreign::{XdgForeignHandler, XdgForeignState},
    },
    xwayland::XWaylandClientData,
};
use std::{os::fd::OwnedFd, sync::Arc, time::Duration};

impl CompositorHandler for Nexus {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.compositor_state
    }

    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        static FALLBACK: std::sync::OnceLock<CompositorClientState> = std::sync::OnceLock::new();
        if let Some(data) = client.get_data::<ClientState>() {
            return &data.compositor;
        }
        match client.get_data::<XWaylandClientData>() {
            Some(data) => &data.compositor_state,
            None => FALLBACK.get_or_init(Default::default),
        }
    }

    fn commit(&mut self, surface: &WlSurface) {
        on_commit_buffer_handler::<Self>(surface);
        self.schedule_redraw();
        if is_sync_subsurface(surface) {
            return;
        }
        let mut root = surface.clone();
        while let Some(parent) = get_parent(&root) {
            root = parent;
        }
        crate::hdr::protocol::commit(self, surface);
        self.popups.commit(surface);
        self.window_commit(surface, &root);
        self.layer_commit(&root);
        self.popup_commit(surface);
        self.lock_commit(surface);
        self.scale_commit(surface, &root);
    }

    fn destroyed(&mut self, surface: &WlSurface) {
        crate::hdr::protocol::destroyed(self, surface);
        self.schedule_redraw();
    }
}

impl BufferHandler for Nexus {
    fn buffer_destroyed(&mut self, _: &WlBuffer) {}
}

impl ShmHandler for Nexus {
    fn shm_state(&self) -> &ShmState {
        &self.shm_state
    }
}

impl DmabufHandler for Nexus {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        &mut self.dmabuf_state
    }

    fn dmabuf_imported(&mut self, _: &DmabufGlobal, dmabuf: Dmabuf, notifier: ImportNotifier) {
        if self
            .backend
            .as_mut()
            .is_some_and(|b| b.import_dmabuf(&dmabuf))
        {
            let _ = notifier.successful::<Nexus>();
        } else {
            notifier.failed();
        }
    }
}

impl SeatHandler for Nexus {
    type KeyboardFocus = Focus;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Nexus> {
        &mut self.seat_state
    }

    fn cursor_image(&mut self, _: &Seat<Self>, image: CursorImageStatus) {
        self.cursor.status = image;
        self.schedule_redraw();
    }

    fn led_state_changed(&mut self, _: &Seat<Self>, leds: LedState) {
        // A new keymap starts with both off; they are put back right after.
        if self.keeping_locks {
            return;
        }
        crate::backend::drm::set_leds(self, leds);
        self.ipc
            .locks(leds.caps == Some(true), leds.num == Some(true));
    }

    fn focus_changed(&mut self, seat: &Seat<Self>, focused: Option<&Focus>) {
        let surface = focused.and_then(|f| f.wl_surface());
        self.recording_focus(surface.as_deref());
        let client = focused
            .and_then(|f| f.wl_surface())
            .and_then(|s| self.display.get_client(s.id()).ok());
        set_data_device_focus(&self.display, seat, client.clone());
        set_primary_focus(&self.display, seat, client);
    }
}

impl TabletSeatHandler for Nexus {}

impl SelectionHandler for Nexus {
    /// The text, when the selection came from another computer.
    type SelectionUserData = Option<std::sync::Arc<str>>;

    fn selection_allowed(&mut self, client: &ClientId) -> bool {
        self.clipboard_open_to(client)
    }

    fn new_selection(
        &mut self,
        ty: SelectionTarget,
        source: Option<SelectionSource>,
        _: Seat<Self>,
    ) {
        let types = source.map(|s| s.mime_types());
        if matches!(ty, SelectionTarget::Clipboard)
            && let Some(types) = &types
        {
            self.remote_copied(types.clone());
        }
        if let Some(xwm) = self.xwm.as_mut()
            && let Err(err) = xwm.new_selection(ty, types)
        {
            tracing::debug!("cannot offer the selection to X11: {err}");
        }
    }

    fn send_selection(
        &mut self,
        ty: SelectionTarget,
        mime_type: String,
        fd: OwnedFd,
        _: Seat<Self>,
        text: &Self::SelectionUserData,
    ) {
        if let Some(text) = text {
            return crate::remote::give(text.clone(), fd);
        }
        if let Some(xwm) = self.xwm.as_mut()
            && let Err(err) = xwm.send_selection(ty, mime_type, fd, self.handle.clone())
        {
            tracing::debug!("cannot read the X11 selection: {err}");
        }
    }
}

impl DataDeviceHandler for Nexus {
    fn data_device_state(&self) -> &DataDeviceState {
        &self.data_device_state
    }
}

impl PrimarySelectionHandler for Nexus {
    fn primary_selection_state(&self) -> &PrimarySelectionState {
        &self.primary_selection_state
    }
}

impl wlr_data_control::DataControlHandler for Nexus {
    fn data_control_state(&self) -> &wlr_data_control::DataControlState {
        &self.wlr_data_control_state
    }
}

impl ext_data_control::DataControlHandler for Nexus {
    fn data_control_state(&self) -> &ext_data_control::DataControlState {
        &self.ext_data_control_state
    }
}

impl ClientDndGrabHandler for Nexus {
    fn started(&mut self, _: Option<WlDataSource>, icon: Option<WlSurface>, _: Seat<Self>) {
        self.dnd_icon = icon;
        self.schedule_redraw();
    }

    fn dropped(&mut self, _: Option<WlSurface>, _: bool, _: Seat<Self>) {
        self.dnd_icon = None;
        self.schedule_redraw();
    }
}
impl ServerDndGrabHandler for Nexus {}
impl OutputHandler for Nexus {}

impl FractionalScaleHandler for Nexus {
    fn new_fractional_scale(&mut self, surface: WlSurface) {
        let Some(screen) = self.screens.get(self.current_screen()) else {
            return;
        };
        let scale = screen.output.current_scale().fractional_scale();
        with_states(&surface, |states| {
            with_fractional_scale(states, |f| f.set_preferred_scale(scale));
        });
    }
}

impl XdgActivationHandler for Nexus {
    fn activation_state(&mut self) -> &mut XdgActivationState {
        &mut self.activation_state
    }

    /// Only for the program in use: a key or click from before another window
    /// got the keyboard is no reason to come forward.
    fn token_created(&mut self, _: XdgActivationToken, data: XdgActivationTokenData) -> bool {
        data.serial.is_some_and(|(serial, seat)| {
            Seat::from_resource(&seat)
                .and_then(|seat: Seat<Self>| seat.get_keyboard())
                .is_some_and(|k| {
                    k.last_enter()
                        .is_none_or(|last| serial.is_no_older_than(&last))
                })
        })
    }

    fn request_activation(
        &mut self,
        token: XdgActivationToken,
        data: XdgActivationTokenData,
        surface: WlSurface,
    ) {
        // Only tokens made from a recent user action may steal focus.
        self.activation_state.remove_token(&token);
        // Or those a program gave to one that it started.
        let passed = data.user_data.get::<crate::ipc::Passed>().is_some();
        let recent = data.timestamp.elapsed() < Duration::from_secs(10);
        if recent
            && (data.serial.is_some() || passed)
            && !self.locked
            && let Some(i) = self.index_of_surface(&surface)
        {
            let id = self.windows[i].id;
            self.activate(id);
        }
    }
}

impl IdleNotifierHandler for Nexus {
    fn idle_notifier_state(&mut self) -> &mut IdleNotifierState<Self> {
        &mut self.idle_notifier_state
    }
}

impl IdleInhibitHandler for Nexus {
    fn inhibit(&mut self, surface: WlSurface) {
        self.idle_inhibitors.insert(surface);
        self.idle_notifier_state.set_is_inhibited(true);
    }

    fn uninhibit(&mut self, surface: WlSurface) {
        self.idle_inhibitors.remove(&surface);
        self.idle_inhibitors.retain(smithay::utils::IsAlive::alive);
        let on = !self.idle_inhibitors.is_empty();
        self.idle_notifier_state.set_is_inhibited(on);
    }
}

impl InputMethodHandler for Nexus {
    fn new_popup(&mut self, surface: ImPopup) {
        if let Err(err) = self.popups.track_popup(PopupKind::InputMethod(surface)) {
            tracing::debug!("input method popup: {err}");
        }
    }

    fn dismiss_popup(&mut self, surface: ImPopup) {
        if let Some(parent) = surface.get_parent().map(|p| p.surface.clone()) {
            let _ = smithay::desktop::PopupManager::dismiss_popup(
                &parent,
                &PopupKind::InputMethod(surface),
            );
        }
        self.schedule_redraw();
    }

    fn popup_repositioned(&mut self, _: ImPopup) {
        self.schedule_redraw();
    }

    fn parent_geometry(&self, parent: &WlSurface) -> Rectangle<i32, Logical> {
        self.index_of_surface(parent)
            .map(|i| self.windows[i].rect())
            .unwrap_or_default()
    }
}

impl KeyboardShortcutsInhibitHandler for Nexus {
    fn keyboard_shortcuts_inhibit_state(&mut self) -> &mut KeyboardShortcutsInhibitState {
        &mut self.shortcuts_inhibit_state
    }

    fn new_inhibitor(&mut self, inhibitor: KeyboardShortcutsInhibitor) {
        inhibitor.activate();
    }
}

impl PointerConstraintsHandler for Nexus {
    fn new_constraint(&mut self, surface: &WlSurface, pointer: &PointerHandle<Self>) {
        if pointer.current_focus().as_ref() == Some(surface) {
            with_pointer_constraint(surface, pointer, |c| {
                if let Some(c) = c {
                    c.activate();
                }
            });
        }
    }

    fn cursor_position_hint(
        &mut self,
        _: &WlSurface,
        _: &PointerHandle<Self>,
        _: Point<f64, Logical>,
    ) {
    }
}

impl ForeignToplevelListHandler for Nexus {
    fn foreign_toplevel_list_state(&mut self) -> &mut ForeignToplevelListState {
        &mut self.foreign_list_state
    }
}

impl XdgForeignHandler for Nexus {
    fn xdg_foreign_state(&mut self) -> &mut XdgForeignState {
        &mut self.xdg_foreign_state
    }
}

impl SecurityContextHandler for Nexus {
    fn context_created(&mut self, source: SecurityContextListenerSource, context: SecurityContext) {
        let inserted = self
            .handle
            .insert_source(source, move |stream, _, state: &mut Nexus| {
                tracing::info!(app = ?context.app_id, "sandboxed client");
                let data = ClientState {
                    sandboxed: true,
                    ..Default::default()
                };
                if let Err(err) = state.display.insert_client(stream, Arc::new(data)) {
                    tracing::warn!("could not accept sandboxed client: {err}");
                }
            });
        if let Err(err) = inserted {
            tracing::warn!("cannot listen for a sandbox: {err}");
        }
    }
}

impl SessionLockHandler for Nexus {
    fn lock_state(&mut self) -> &mut SessionLockManagerState {
        &mut self.session_lock_state
    }

    fn lock(&mut self, confirmation: SessionLocker) {
        // Only a program this compositor started can ask; see `lockdown`.
        self.enter_locked();
        self.guard.confirmed = false;
        // Confirmed once every screen shows a frame without any program.
        self.locker = Some(confirmation);
        self.schedule_redraw();
    }

    fn unlock(&mut self) {
        self.leave_locked();
    }

    fn new_surface(&mut self, surface: LockSurface, output: WlOutput) {
        let Some(output) = Output::from_resource(&output) else {
            return;
        };
        let Some(screen) = self.screens.iter_mut().find(|s| s.output == output) else {
            return;
        };
        let size = screen.rect().size;
        surface.with_pending_state(|s| {
            s.size = Some((size.w.max(0) as u32, size.h.max(0) as u32).into());
        });
        surface.send_configure();
        screen.lock_surface = Some(surface);
    }
}

impl Nexus {
    /// Give the lock screen the keyboard once it draws.
    fn lock_commit(&mut self, surface: &WlSurface) {
        if !self.locked
            || !self.screens.iter().any(|s| {
                s.lock_surface
                    .as_ref()
                    .is_some_and(|l| l.wl_surface() == surface)
            })
        {
            return;
        }
        let target = Focus::Wayland(surface.clone());
        if let Some(keyboard) = self.seat.get_keyboard()
            && !keyboard
                .current_focus()
                .is_some_and(|f| smithay::utils::IsAlive::alive(&f))
        {
            keyboard.set_focus(
                self,
                Some(target),
                smithay::utils::SERIAL_COUNTER.next_serial(),
            );
        }
    }
}

delegate_compositor!(Nexus);
delegate_shm!(Nexus);
delegate_dmabuf!(Nexus);
delegate_seat!(Nexus);
delegate_data_device!(Nexus);
delegate_primary_selection!(Nexus);
delegate_data_control!(Nexus);
delegate_ext_data_control!(Nexus);
delegate_output!(Nexus);
delegate_viewporter!(Nexus);

// wp_alpha_modifier, for the lock and login screens alone: smithay's own
// delegate would offer it to everyone.
impl GlobalDispatch<WpAlphaModifierV1, ()> for Nexus {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WpAlphaModifierV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, _: &()) -> bool {
        crate::state::is_cover(&client)
    }
}
delegate_dispatch!(Nexus: [WpAlphaModifierV1: ()] => AlphaModifierState);
delegate_dispatch!(Nexus: [WpAlphaModifierSurfaceV1: AlphaModifierSurfaceUserData] => AlphaModifierState);
delegate_fractional_scale!(Nexus);
delegate_xdg_activation!(Nexus);
delegate_idle_notify!(Nexus);
delegate_idle_inhibit!(Nexus);
delegate_relative_pointer!(Nexus);
delegate_pointer_constraints!(Nexus);
delegate_pointer_gestures!(Nexus);
delegate_text_input_manager!(Nexus);
// Input methods and virtual keyboards: see `lockdown::input_guard`.
delegate_presentation!(Nexus);
delegate_single_pixel_buffer!(Nexus);
delegate_cursor_shape!(Nexus);
delegate_session_lock!(Nexus);
delegate_foreign_toplevel_list!(Nexus);
delegate_xdg_foreign!(Nexus);
delegate_security_context!(Nexus);
delegate_keyboard_shortcuts_inhibit!(Nexus);
