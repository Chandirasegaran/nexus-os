//! Turns window state into render elements, front to back.

use crate::{
    state::Nexus,
    window::{CLOSE_W, Frame, SnapshotPart, TITLEBAR, Window, outer},
};
use shell_core::theme::{Color, Theme};
use smithay::{
    backend::renderer::{
        element::{
            Id, Kind,
            solid::SolidColorRenderElement,
            surface::{WaylandSurfaceRenderElement, render_elements_from_surface_tree},
            texture::TextureRenderElement,
            utils::RescaleRenderElement,
        },
        gles::{GlesRenderer, GlesTexture},
        utils::RendererSurfaceStateUserData,
    },
    desktop::{PopupManager, layer_map_for_output},
    render_elements,
    utils::{Logical, Physical, Point, Rectangle, Scale},
    wayland::{
        compositor::{TraversalAction, with_surface_tree_downward},
        shell::wlr_layer::Layer,
    },
};
use std::time::Duration;

render_elements! {
    pub Element<=GlesRenderer>;
    Layer=WaylandSurfaceRenderElement<GlesRenderer>,
    Window=RescaleRenderElement<WaylandSurfaceRenderElement<GlesRenderer>>,
    Solid=RescaleRenderElement<SolidColorRenderElement>,
    Ghost=RescaleRenderElement<TextureRenderElement<GlesTexture>>,
}

/// Premultiplied RGBA for the renderer.
fn color(c: Color) -> [f32; 4] {
    let [r, g, b, a] = c.to_f32();
    [r * a, g * a, b * a, a]
}

/// How a window is drawn this frame.
#[derive(Clone, Copy)]
struct Pose {
    scale: Scale<f64>,
    center: Point<i32, Physical>,
    alpha: f32,
}

impl Pose {
    fn new(rect: Rectangle<i32, Logical>, scale: f64, alpha: f32, output_scale: f64) -> Self {
        let r = rect.to_f64().to_physical(output_scale);
        Self {
            scale: Scale::from(scale),
            center: (r.loc + r.size.downscale(2.0).to_point()).to_i32_round(),
            alpha,
        }
    }
}

pub fn elements(state: &mut Nexus, renderer: &mut GlesRenderer, now: Duration) -> Vec<Element> {
    let Some(output) = state.output.clone() else {
        return Vec::new();
    };
    let s = output.current_scale().fractional_scale();
    let mut out: Vec<Element> = Vec::new();

    let layers = layer_map_for_output(&output);
    let layer_elements =
        |renderer: &mut GlesRenderer, out: &mut Vec<Element>, wanted: [Layer; 2]| {
            for layer in wanted {
                for surface in layers.layers_on(layer).rev() {
                    let Some(geo) = layers.layer_geometry(surface) else {
                        continue;
                    };
                    let loc = geo.loc.to_f64().to_physical(s).to_i32_round();
                    let found: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                        render_elements_from_surface_tree(
                            renderer,
                            surface.wl_surface(),
                            loc,
                            s,
                            1.0,
                            Kind::Unspecified,
                        );
                    out.extend(found.into_iter().map(Element::Layer));
                }
            }
        };

    layer_elements(renderer, &mut out, [Layer::Overlay, Layer::Top]);

    // Closing windows are drawn over the remaining ones.
    state.closing.retain(|c| !c.anim.is_done(now));
    for c in state.closing.iter_mut().rev() {
        let pose = Pose::new(
            outer(c.rect, c.decorated),
            c.anim.scale(now),
            c.anim.alpha(now),
            s,
        );
        tracing::debug!(
            id = c.id,
            kind = "close",
            scale = pose.scale.x,
            alpha = pose.alpha,
            "anim"
        );
        if c.decorated {
            frame_elements(&mut c.frame, c.rect, pose, s, &mut out);
        }
        for part in c.parts.iter().rev() {
            ghost_element(renderer, part, c.rect.loc, pose, s, &mut out);
        }
    }

    for w in state.windows.iter_mut().rev().filter(|w| w.mapped) {
        let (scale, alpha) = match &w.anim {
            Some(a) => (a.scale(now), a.alpha(now)),
            None => (1.0, 1.0),
        };
        if w.anim.is_some() {
            tracing::debug!(id = w.id, kind = "open", scale, alpha, "anim");
        }
        if w.anim.is_some_and(|a| a.is_done(now)) {
            w.anim = None;
        }
        let pose = Pose::new(w.outer(), scale, alpha, s);
        window_elements(renderer, w, pose, s, &mut out);
    }

    layer_elements(renderer, &mut out, [Layer::Bottom, Layer::Background]);
    out
}

fn window_elements(
    renderer: &mut GlesRenderer,
    w: &mut Window,
    pose: Pose,
    s: f64,
    out: &mut Vec<Element>,
) {
    let Some(surface) = w.surface().cloned() else {
        return;
    };
    let origin = w.surface_origin().to_f64().to_physical(s).to_i32_round();

    let popups = PopupManager::popups_for_surface(&surface).map(|(popup, at)| {
        let at = w.inner.geometry().loc + at - popup.geometry().loc;
        let at: Point<i32, Physical> = at.to_f64().to_physical(s).to_i32_round();
        (popup.wl_surface().clone(), origin + at)
    });
    let trees: Vec<_> = popups.chain([(surface.clone(), origin)]).collect();
    for (surface, loc) in trees {
        let found: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
            render_elements_from_surface_tree(
                renderer,
                &surface,
                loc,
                s,
                pose.alpha,
                Kind::Unspecified,
            );
        out.extend(found.into_iter().map(|e| {
            Element::Window(RescaleRenderElement::from_element(
                e,
                pose.center,
                pose.scale,
            ))
        }));
    }
    if w.decorated() {
        let rect = w.rect();
        frame_elements(&mut w.frame, rect, pose, s, out);
    }
}

/// Title bar with a close button.
fn frame_elements(
    frame: &mut Frame,
    rect: Rectangle<i32, Logical>,
    pose: Pose,
    s: f64,
    out: &mut Vec<Element>,
) {
    let close = TITLEBAR / 3;
    frame
        .close
        .update((close, close), color(Color::rgb(0xE8785A)));
    frame
        .bar
        .update((rect.size.w, TITLEBAR), color(Theme::LIGHT.panel));
    let bar_loc = Point::<i32, Logical>::from((rect.loc.x, rect.loc.y - TITLEBAR));
    let close_loc =
        bar_loc + Point::from((rect.size.w - (CLOSE_W + close) / 2, (TITLEBAR - close) / 2));
    for (buffer, loc) in [(&frame.close, close_loc), (&frame.bar, bar_loc)] {
        let e = SolidColorRenderElement::from_buffer(
            buffer,
            loc.to_f64().to_physical(s).to_i32_round(),
            s,
            pose.alpha,
            Kind::Unspecified,
        );
        out.push(Element::Solid(RescaleRenderElement::from_element(
            e,
            pose.center,
            pose.scale,
        )));
    }
}

fn ghost_element(
    renderer: &mut GlesRenderer,
    part: &SnapshotPart,
    window_loc: Point<i32, Logical>,
    pose: Pose,
    s: f64,
    out: &mut Vec<Element>,
) {
    use smithay::backend::renderer::Renderer;
    let loc = (window_loc + part.offset).to_f64().to_physical(s);
    let e = TextureRenderElement::from_static_texture(
        part.id.clone(),
        renderer.context_id(),
        loc,
        part.texture.clone(),
        part.buffer_scale,
        part.transform,
        Some(pose.alpha),
        Some(part.src),
        Some(part.size),
        None,
        Kind::Unspecified,
    );
    out.push(Element::Ghost(RescaleRenderElement::from_element(
        e,
        pose.center,
        pose.scale,
    )));
}

/// Remember what each window looks like, so it can still be drawn closing
/// after its client has gone. Only texture handles are copied.
pub fn take_snapshots(state: &mut Nexus, renderer: &GlesRenderer) {
    use smithay::backend::renderer::Renderer;
    let context = renderer.context_id();
    for w in state.windows.iter_mut().filter(|w| w.mapped) {
        let Some(root) = w.surface().cloned() else {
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

/// Whether another frame is needed to carry an animation on.
pub fn animating(state: &Nexus) -> bool {
    !state.closing.is_empty() || state.windows.iter().any(|w| w.anim.is_some())
}
