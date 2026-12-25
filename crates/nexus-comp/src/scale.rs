//! Every surface is told which screen it is on and how large that screen draws,
//! again whenever that changes: a client that is not told keeps painting for the
//! old size, and its picture is stretched and soft.

use crate::state::Nexus;
use smithay::{
    desktop::{PopupKind, WindowSurfaceType, find_popup_root_surface, layer_map_for_output},
    output::Output,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    wayland::{
        compositor::{SurfaceData, send_surface_state, with_states, with_surface_tree_downward},
        fractional_scale::with_fractional_scale,
    },
};

/// Which screens there are, how large they draw, and which windows they show.
pub type Seen = (Vec<(String, f64)>, Vec<(u64, String)>);

/// Nothing is sent twice: each of these remembers what it said.
fn tell(surface: &WlSurface, data: &SurfaceData, screen: &Output) {
    let scale = screen.current_scale();
    with_fractional_scale(data, |f| f.set_preferred_scale(scale.fractional_scale()));
    send_surface_state(
        surface,
        data,
        scale.integer_scale(),
        screen.current_transform(),
    );
}

impl Nexus {
    /// The screen a surface belongs to; `root` is the top of its tree.
    fn screen_showing(&self, root: &WlSurface) -> Option<usize> {
        let root = self
            .popups
            .find_popup(root)
            .and_then(|p: PopupKind| find_popup_root_surface(&p).ok())
            .unwrap_or_else(|| root.clone());
        if let Some(i) = self.index_of_surface(&root) {
            return Some(self.screen_index(&self.windows[i].screen));
        }
        self.screens.iter().position(|s| {
            s.lock_surface
                .as_ref()
                .is_some_and(|l| *l.wl_surface() == root)
                || layer_map_for_output(&s.output)
                    .layer_for_surface(&root, WindowSurfaceType::TOPLEVEL)
                    .is_some()
        })
    }

    fn on_screen(&self, surface: &WlSurface, data: &SurfaceData, at: usize) {
        for (i, screen) in self.screens.iter().enumerate() {
            if i == at {
                screen.output.enter(surface);
                tell(surface, data, &screen.output);
            } else {
                screen.output.leave(surface);
            }
        }
    }

    /// Before a surface's picture is used: it may be new.
    pub fn scale_commit(&self, surface: &WlSurface, root: &WlSurface) {
        if let Some(at) = self.screen_showing(root).filter(|i| *i < self.screens.len()) {
            with_states(surface, |data| self.on_screen(surface, data, at));
        }
    }

    /// Tell everybody, when a screen's size or a window's screen has changed.
    pub fn sync_scales(&mut self) {
        let same = self.told_scales.0.len() == self.screens.len()
            && self.told_scales.1.len() == self.windows.len()
            && self.screens.iter().zip(&self.told_scales.0).all(|(s, t)| {
                s.output.current_scale().fractional_scale() == t.1 && s.output.name() == t.0
            })
            && self
                .windows
                .iter()
                .zip(&self.told_scales.1)
                .all(|(w, t)| w.id == t.0 && w.screen == t.1);
        if same {
            return;
        }
        self.told_scales = (
            self.screens
                .iter()
                .map(|s| {
                    let scale = s.output.current_scale().fractional_scale();
                    (s.output.name(), scale)
                })
                .collect(),
            self.windows
                .iter()
                .map(|w| (w.id, w.screen.clone()))
                .collect(),
        );
        if self.screens.is_empty() {
            return;
        }
        for w in &self.windows {
            let at = self.screen_index(&w.screen);
            w.inner.with_surfaces(|s, data| self.on_screen(s, data, at));
        }
        for (at, screen) in self.screens.iter().enumerate() {
            // Not while the map is held: whoever is told may ask for it.
            let layers: Vec<_> = layer_map_for_output(&screen.output)
                .layers()
                .cloned()
                .collect();
            for layer in layers {
                layer.with_surfaces(|s, data| self.on_screen(s, data, at));
            }
            if let Some(lock) = &screen.lock_surface {
                with_surface_tree_downward(
                    lock.wl_surface(),
                    (),
                    |_, _, ()| smithay::wayland::compositor::TraversalAction::DoChildren(()),
                    |s, data, ()| self.on_screen(s, data, at),
                    |_, _, ()| true,
                );
            }
        }
        self.schedule_redraw();
    }
}
