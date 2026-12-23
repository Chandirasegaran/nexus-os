//! What a window last looked like, so it can still be drawn while closing.

use crate::state::Nexus;
use smithay::{
    backend::renderer::{
        Renderer,
        element::Id,
        gles::{GlesRenderer, GlesTexture},
        utils::RendererSurfaceStateUserData,
    },
    utils::{Logical, Point, Rectangle, Size, Transform},
    wayland::compositor::{TraversalAction, with_surface_tree_downward},
};

/// One surface of a window as it was last drawn.
pub struct SnapshotPart {
    pub id: Id,
    pub texture: GlesTexture,
    /// Relative to the window's `loc`.
    pub offset: Point<i32, Logical>,
    pub src: Rectangle<f64, Logical>,
    pub size: Size<i32, Logical>,
    pub buffer_scale: i32,
    pub transform: Transform,
}

/// Only texture handles are copied.
pub fn take(state: &mut Nexus, renderer: &GlesRenderer) {
    let context = renderer.context_id();
    for w in state.windows.iter_mut().filter(|w| w.mapped) {
        let Some(root) = w.surface() else {
            continue;
        };
        let geo = w.inner.geometry().loc;
        let mut parts = Vec::new();
        // Collect in drawing order, bottom first.
        with_surface_tree_downward(
            &root,
            Point::<i32, Logical>::from((-geo.x, -geo.y)),
            |_, states, at| {
                let view = states
                    .data_map
                    .get::<RendererSurfaceStateUserData>()
                    .and_then(|d| d.lock().ok()?.view());
                match view {
                    Some(view) => TraversalAction::DoChildren(*at + view.offset),
                    None => TraversalAction::SkipChildren,
                }
            },
            // `states` is already locked here; `with_states` would deadlock.
            |_, states, at| {
                let part = states
                    .data_map
                    .get::<RendererSurfaceStateUserData>()
                    .and_then(|data| {
                        let rs = data.lock().ok()?;
                        let view = rs.view()?;
                        Some(SnapshotPart {
                            id: Id::new(),
                            texture: rs.texture::<GlesTexture>(context.clone())?.clone(),
                            offset: *at + view.offset,
                            src: view.src,
                            size: view.dst,
                            buffer_scale: rs.buffer_scale(),
                            transform: rs.buffer_transform(),
                        })
                    });
                parts.extend(part);
            },
            |_, _, _| true,
        );
        // Keep ids stable so an unchanged window is not seen as damage.
        for (new, old) in parts.iter_mut().zip(&w.snapshot) {
            new.id = old.id.clone();
        }
        w.snapshot = parts;
    }
}
