//! HDR and 10-bit colour. See `docs/hdr.md`.

mod head;

pub mod color;
pub mod edid;
pub mod kms;
pub mod protocol;
pub mod render;
pub mod shaders;

pub use head::Head;

use crate::{render::Element, state::Nexus};
use color::Source;
use smithay::{
    backend::renderer::{
        Color32F,
        element::{Id, RenderElement},
        gles::{GlesRenderer, Uniform},
    },
    utils::{Physical, Size, Transform},
    wayland::compositor::{TraversalAction, with_surface_tree_downward},
};
use std::collections::{BTreeMap, HashMap};

/// The screens in HDR now, and what their surfaces hold.
#[derive(Default)]
pub struct State {
    /// By output name, the nits of SDR white.
    pub on: BTreeMap<String, u32>,
    canvases: HashMap<String, Option<render::Canvas>>,
    /// Surfaces that said they are not sRGB.
    pub surfaces: HashMap<Id, Described>,
    pub watchers: protocol::Watchers,
}

/// What clipped window contents are told in linear light.
pub struct Decode {
    /// HDR content gets its gain for the first HDR screen's brightness.
    sdr: f32,
    surfaces: HashMap<Id, Described>,
}

impl Decode {
    pub fn uniforms(&self, id: &Id) -> [Uniform<'static>; 4] {
        let source = self.surfaces.get(id).map(|d| d.source).unwrap_or_default();
        shaders::decode_uniforms(source, self.sdr)
    }
}

/// What a surface told us about its pixels.
#[derive(Debug, Clone, Copy, Default)]
pub struct Described {
    pub source: Source,
    /// The brightest it says it holds, in nits.
    pub max_nits: f32,
}

impl State {
    pub fn source(&self, id: &Id) -> Source {
        self.surfaces.get(id).map(|d| d.source).unwrap_or_default()
    }

    /// What the clip shader needs to know while elements are built.
    pub fn decode(&self) -> Decode {
        Decode {
            sdr: self.on.values().next().map_or(color::SDR_NITS.2, |n| *n) as f32,
            surfaces: self.surfaces.clone(),
        }
    }

    /// The brightest content now, in SDR whites of `sdr` nits; 1 without any.
    pub fn peak(&self, sdr: f32) -> f32 {
        self.surfaces
            .values()
            .map(|d| d.max_nits / sdr)
            .fold(1.0, f32::max)
    }

    /// The nits of SDR white on the screen `name`, if it is in HDR.
    pub fn sdr(&self, name: &str) -> Option<u32> {
        self.on.get(name).copied()
    }

    /// Forget a screen's picture.
    pub fn drop_canvas(&mut self, name: &str) {
        self.canvases.remove(name);
    }
}

/// Build elements in linear light.
fn linear<E>(
    state: &mut Nexus,
    renderer: &mut GlesRenderer,
    build: impl FnOnce(&mut Nexus, &mut GlesRenderer) -> Vec<E>,
) -> Vec<E> {
    state.gfx.linear = true;
    let elements = build(state, renderer);
    state.gfx.linear = false;
    elements
}

/// What to draw on the HDR monitor `name` in place of the elements `build`
/// makes: one element, the monitor's signal.
#[allow(clippy::too_many_arguments)]
pub fn for_monitor<E: RenderElement<GlesRenderer>>(
    state: &mut Nexus,
    renderer: &mut GlesRenderer,
    name: &str,
    size: Size<i32, Physical>,
    scale: f64,
    sdr: u32,
    clear: Color32F,
    build: impl FnOnce(&mut Nexus, &mut GlesRenderer) -> Vec<E>,
) -> Result<Element, Box<dyn std::error::Error>> {
    let programs = state.gfx.hdr(renderer).ok_or("no HDR shaders")?;
    let elements = linear(state, renderer, build);
    let look = render::Look {
        size,
        scale,
        transform: Transform::Normal,
        sdr: sdr as f32,
        clear,
        grey: crate::render::grey_white(state),
    };
    let slot = state.hdr.canvases.entry(name.to_owned()).or_default();
    let surfaces = &state.hdr.surfaces;
    let canvas = render::Canvas::compose(slot, renderer, &programs, &look, &elements, |id| {
        surfaces.get(id).map(|d| d.source).unwrap_or_default()
    })?;
    Ok(Element::Hdr(canvas.for_monitor(&programs, sdr as f32)))
}

/// What to draw for a screenshot of an HDR screen: one element, already turned
/// as `look` says, so it is drawn without a turn. `slot` may be kept, so that
/// only changes count as damage.
pub fn for_screenshot(
    state: &mut Nexus,
    renderer: &mut GlesRenderer,
    slot: &mut Option<render::Canvas>,
    look: render::Look,
    build: impl FnOnce(&mut Nexus, &mut GlesRenderer) -> Vec<Element>,
) -> Result<Element, Box<dyn std::error::Error>> {
    let programs = state.gfx.hdr(renderer).ok_or("no HDR shaders")?;
    let elements = linear(state, renderer, build);
    let hdr = &state.hdr;
    let canvas = render::Canvas::compose(slot, renderer, &programs, &look, &elements, |id| {
        hdr.source(id)
    })?;
    Ok(Element::Hdr(
        canvas.for_screenshot(&programs, hdr.peak(look.sdr)),
    ))
}

/// Whether the SDR screen `name` shows something that is not sRGB, and must be
/// composed in linear light and brought down to come out right.
pub fn needs_linear(state: &Nexus, name: &str) -> bool {
    !state.hdr.surfaces.is_empty()
        && state
            .windows
            .iter()
            .filter(|w| w.screen == name && w.mapped && state.visible(w))
            .filter_map(|w| w.surface())
            .any(|root| {
                let mut found = false;
                with_surface_tree_downward(
                    &root,
                    (),
                    |_, _, _| TraversalAction::DoChildren(()),
                    |surface, _, _| {
                        found |= state
                            .hdr
                            .surfaces
                            .contains_key(&Id::from_wayland_resource(surface));
                    },
                    |_, _, _| true,
                );
                found
            })
}
