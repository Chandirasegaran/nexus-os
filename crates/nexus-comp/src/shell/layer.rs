//! Panels, wallpapers and other layer-shell surfaces.

use crate::{focus::Focus, state::Nexus};
use smithay::{
    delegate_layer_shell,
    desktop::{LayerSurface as DesktopLayer, PopupKind, WindowSurfaceType, layer_map_for_output},
    output::Output,
    reexports::wayland_server::protocol::{wl_output::WlOutput, wl_surface::WlSurface},
    wayland::{
        compositor::with_states,
        shell::{
            wlr_layer::{
                KeyboardInteractivity, Layer, LayerSurface, LayerSurfaceData, WlrLayerShellHandler,
                WlrLayerShellState,
            },
            xdg::PopupSurface,
        },
    },
};

/// The screen in `nexus-taskbar@HDMI-A-1`.
fn named_output(namespace: &str) -> Option<&str> {
    let (role, output) = namespace.split_once('@')?;
    role.starts_with("nexus-").then_some(output)
}

/// What a surface is, without the screen it names.
pub fn role(namespace: &str) -> &str {
    namespace.split_once('@').map_or(namespace, |(role, _)| role)
}

impl WlrLayerShellHandler for Nexus {
    fn shell_state(&mut self) -> &mut WlrLayerShellState {
        &mut self.layer_shell_state
    }

    fn new_layer_surface(
        &mut self,
        surface: LayerSurface,
        wanted: Option<WlOutput>,
        _: Layer,
        namespace: String,
    ) {
        // Our shell also names the screen in the namespace: its toolkit may
        // not know a new screen's name yet and then asks for none.
        let named = named_output(&namespace).and_then(|name| {
            self.screens
                .iter()
                .find(|s| s.name() == name)
                .map(|s| s.output.clone())
        });
        let output = named
            .or_else(|| wanted.as_ref().and_then(Output::from_resource))
            .or_else(|| {
                self.screens
                    .get(self.current_screen())
                    .map(|s| s.output.clone())
            });
        let Some(output) = output else {
            surface.send_close();
            return;
        };
        let layer = DesktopLayer::new(surface, namespace);
        if let Err(err) = layer_map_for_output(&output).map_layer(&layer) {
            tracing::warn!("cannot map panel: {err}");
        }
    }

    fn new_popup(&mut self, _parent: LayerSurface, popup: PopupSurface) {
        let _ = self.popups.track_popup(PopupKind::Xdg(popup));
    }

    fn layer_destroyed(&mut self, surface: LayerSurface) {
        self.prompt_gone(surface.wl_surface());
        for screen in &self.screens {
            let mut map = layer_map_for_output(&screen.output);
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
        let found = self.screens.iter().find_map(|screen| {
            let mut map = layer_map_for_output(&screen.output);
            let layer = map
                .layer_for_surface(surface, WindowSurfaceType::TOPLEVEL)
                .cloned()?;
            map.arrange();
            Some(layer)
        });
        let Some(layer) = found else { return };
        if self.greeter
            && smithay::backend::renderer::utils::with_renderer_surface_state(surface, |s| {
                s.buffer().is_some()
            })
            .unwrap_or(false)
        {
            crate::lockdown::greeter::reached(crate::lockdown::greeter::DRAWN);
        }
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
        // A launcher or search box that insists on the keyboard gets it.
        let state = layer.cached_state();
        self.prompt_commit(surface, state.layer);
        if state.keyboard_interactivity == KeyboardInteractivity::Exclusive
            && matches!(state.layer, Layer::Top | Layer::Overlay)
        {
            let target = Focus::Wayland(surface.clone());
            if self.keyboard_focus().as_ref() != Some(&target) {
                self.set_keyboard_focus(Some(target));
            }
        } else if state.keyboard_interactivity == KeyboardInteractivity::None
            && self.keyboard_focus().as_ref() == Some(&Focus::Wayland(surface.clone()))
        {
            self.focus_top();
        }
        self.sync_work_area();
    }
}

delegate_layer_shell!(Nexus);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_namespace_names_the_screen() {
        assert_eq!(named_output("nexus-taskbar@HDMI-A-1"), Some("HDMI-A-1"));
        assert_eq!(named_output("nexus-osd"), None);
        assert_eq!(named_output("waybar@HDMI-A-1"), None);
        assert_eq!(role("nexus-keyboard@eDP-1"), "nexus-keyboard");
        assert_eq!(role("nexus-mark"), "nexus-mark");
    }
}
