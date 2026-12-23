//! Wayland protocol glue that is not specific to a shell.

use crate::state::{ClientState, Nexus};
use smithay::{
    backend::{allocator::dmabuf::Dmabuf, renderer::utils::on_commit_buffer_handler},
    delegate_compositor, delegate_data_device, delegate_dmabuf, delegate_fractional_scale,
    delegate_output, delegate_seat, delegate_shm, delegate_viewporter,
    input::{Seat, SeatHandler, SeatState, pointer::CursorImageStatus},
    reexports::wayland_server::{
        Client, Resource,
        protocol::{wl_buffer::WlBuffer, wl_surface::WlSurface},
    },
    wayland::{
        buffer::BufferHandler,
        compositor::{
            CompositorClientState, CompositorHandler, CompositorState, get_parent,
            is_sync_subsurface, with_states,
        },
        dmabuf::{DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier},
        fractional_scale::{FractionalScaleHandler, with_fractional_scale},
        output::OutputHandler,
        selection::{
            SelectionHandler,
            data_device::{
                ClientDndGrabHandler, DataDeviceHandler, DataDeviceState, ServerDndGrabHandler,
                set_data_device_focus,
            },
        },
        shm::{ShmHandler, ShmState},
    },
};

impl CompositorHandler for Nexus {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.compositor_state
    }

    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        // Every client we accept gets `ClientState`; the fallback only guards
        // against a future insertion path forgetting it.
        static FALLBACK: std::sync::OnceLock<CompositorClientState> = std::sync::OnceLock::new();
        match client.get_data::<ClientState>() {
            Some(data) => &data.compositor,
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
        self.popups.commit(surface);
        self.window_commit(surface, &root);
        self.layer_commit(&root);
        self.popup_commit(surface);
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
    type KeyboardFocus = WlSurface;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Nexus> {
        &mut self.seat_state
    }

    // The host desktop draws the cursor while we are nested.
    fn cursor_image(&mut self, _: &Seat<Self>, _: CursorImageStatus) {}

    fn focus_changed(&mut self, seat: &Seat<Self>, focused: Option<&WlSurface>) {
        let client = focused.and_then(|s| self.display.get_client(s.id()).ok());
        set_data_device_focus(&self.display, seat, client);
    }
}

impl SelectionHandler for Nexus {
    type SelectionUserData = ();
}

impl DataDeviceHandler for Nexus {
    fn data_device_state(&self) -> &DataDeviceState {
        &self.data_device_state
    }
}

impl ClientDndGrabHandler for Nexus {}
impl ServerDndGrabHandler for Nexus {}
impl OutputHandler for Nexus {}

impl FractionalScaleHandler for Nexus {
    fn new_fractional_scale(&mut self, surface: WlSurface) {
        let Some(output) = &self.output else { return };
        let scale = output.current_scale().fractional_scale();
        with_states(&surface, |states| {
            with_fractional_scale(states, |f| f.set_preferred_scale(scale));
        });
    }
}

delegate_compositor!(Nexus);
delegate_shm!(Nexus);
delegate_dmabuf!(Nexus);
delegate_seat!(Nexus);
delegate_data_device!(Nexus);
delegate_output!(Nexus);
delegate_viewporter!(Nexus);
delegate_fractional_scale!(Nexus);
