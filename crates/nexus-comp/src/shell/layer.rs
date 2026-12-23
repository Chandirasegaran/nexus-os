//! Panels, wallpapers and other layer-shell surfaces.

use crate::state::Nexus;
use smithay::{
    delegate_layer_shell,
    desktop::{LayerSurface as DesktopLayer, PopupKind, WindowSurfaceType, layer_map_for_output},
    reexports::wayland_server::protocol::{wl_output::WlOutput, wl_surface::WlSurface},
    wayland::{
        compositor::with_states,
        shell::{
            wlr_layer::{
                Layer, LayerSurface, LayerSurfaceData, WlrLayerShellHandler, WlrLayerShellState,
            },
            xdg::PopupSurface,
        },
    },
};

impl WlrLayerShellHandler for Nexus {
    fn shell_state(&mut self) -> &mut WlrLayerShellState {
        &mut self.layer_shell_state
    }

    fn new_layer_surface(
        &mut self,
        surface: LayerSurface,
        _: Option<WlOutput>,
        _: Layer,
        namespace: String,
    ) {
        let Some(output) = &self.output else { return };
        let layer = DesktopLayer::new(surface, namespace);
        if let Err(err) = layer_map_for_output(output).map_layer(&layer) {
            tracing::warn!("cannot map panel: {err}");
        }
    }

    fn new_popup(&mut self, _parent: LayerSurface, popup: PopupSurface) {
        let _ = self.popups.track_popup(PopupKind::Xdg(popup));
    }

    fn layer_destroyed(&mut self, surface: LayerSurface) {
        if let Some(output) = self.output.clone() {
            let mut map = layer_map_for_output(&output);
            let found = map
                .layers()
                .find(|l| l.layer_surface() == &surface)
                .cloned();
            if let Some(layer) = found {
                map.unmap_layer(&layer);
            }
        }
        self.sync_work_area();
        self.focus_top();
    }
}

impl Nexus {
    pub fn layer_commit(&mut self, surface: &WlSurface) {
        let Some(output) = &self.output else { return };
        let mut map = layer_map_for_output(output);
        let Some(layer) = map
            .layer_for_surface(surface, WindowSurfaceType::TOPLEVEL)
            .cloned()
        else {
            return;
        };
        map.arrange();
        let sent = with_states(surface, |states| {
            states
                .data_map
                .get::<LayerSurfaceData>()
                .and_then(|d| d.lock().ok().map(|d| d.initial_configure_sent))
                .unwrap_or(false)
        });
        if !sent {
            layer.layer_surface().send_configure();
        }
        drop(map);
        self.sync_work_area();
    }
}

delegate_layer_shell!(Nexus);
