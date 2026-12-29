//! Turns window state into render elements, front to back.

mod apps;
pub mod decor;
pub mod intro;
pub mod night;
pub mod overview;
pub mod shaders;
pub mod spotlight;
pub mod snapshot;
pub mod switcher;

use crate::pointer::Grab;
use crate::capture::Source;
use crate::{
    layout::Rect,
    state::Nexus,
    window::{Place, RADIUS, Window, outer},
};
use crate::hdr::{Decode, color::Source as Pixels, render::Programs};
use decor::{Deco, Label, Look, Painter};
use shaders::{Rounded, Shaders};
use shell_core::theme::{Color, Theme};
use smithay::{
    backend::renderer::{
        Color32F, Renderer, Texture,
        element::{
            Element as _, Id, Kind,
            memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
            solid::SolidColorRenderElement,
            surface::{
                WaylandSurfaceRenderElement, WaylandSurfaceTexture,
                render_elements_from_surface_tree,
            },
            texture::TextureRenderElement,
            utils::{CropRenderElement, Relocate, RelocateRenderElement, RescaleRenderElement},
        },
        gles::{GlesRenderer, GlesTexProgram, GlesTexture, Uniform, element::PixelShaderElement},
    },
    desktop::{PopupManager, layer_map_for_output},
    input::pointer::CursorImageStatus,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    render_elements,
    utils::{Logical, Physical, Point, Rectangle, Scale},
    wayland::{compositor::with_states, shell::wlr_layer::Layer},
};
use std::{collections::HashMap, time::Duration};
use tiny_skia::{Pixmap, Transform as SkTransform};

render_elements! {
    pub Part<=GlesRenderer>;
    Surface=WaylandSurfaceRenderElement<GlesRenderer>,
    Rounded=Rounded<WaylandSurfaceRenderElement<GlesRenderer>>,
    Memory=MemoryRenderBufferRenderElement<GlesRenderer>,
    Shader=PixelShaderElement,
    Solid=SolidColorRenderElement,
    Ghost=Rounded<TextureRenderElement<GlesTexture>>,
    Night=night::Tint,
}

impl Graphics {
    /// The programs of HDR screens, compiled when one is first drawn.
    pub fn hdr(&mut self, renderer: &mut GlesRenderer) -> Option<Programs> {
        self.hdr
            .get_or_insert_with(|| {
                Programs::compile(renderer)
                    .inspect_err(|err| tracing::error!("HDR shaders unavailable: {err}"))
                    .ok()
            })
            .clone()
    }

    /// A colour as the picture being built takes it: sRGB, or linear light.
    fn colour(&self, [r, g, b]: [f32; 3]) -> [f32; 3] {
        if self.linear {
            // SDR colours are relative to SDR white, so its nits do not matter.
            Pixels::default().decode(1.0, [r, g, b])
        } else {
            [r, g, b]
        }
    }
}

render_elements! {
    pub Element<=GlesRenderer>;
    Flat=Part,
    Moved=RelocateRenderElement<RescaleRenderElement<Part>>,
    CroppedFlat=CropRenderElement<Part>,
    Cropped=CropRenderElement<RelocateRenderElement<RescaleRenderElement<Part>>>,
    Hdr=crate::hdr::render::Output,
}

/// Cut an element to a logical rectangle: the overview grid's window, or
/// a workspace thumbnail's edge. Nothing is drawn outside it.
fn crop_element(
    pass: &Pass,
    element: Element,
    clip: Rectangle<f64, Logical>,
) -> Option<Element> {
    let rect = Rectangle::new(
        (
            ((clip.loc.x - f64::from(pass.origin.x)) * pass.s).round() as i32,
            ((clip.loc.y - f64::from(pass.origin.y)) * pass.s).round() as i32,
        )
            .into(),
        (
            (clip.size.w * pass.s).round().max(1.0) as i32,
            (clip.size.h * pass.s).round().max(1.0) as i32,
        )
            .into(),
    );
    match element {
        Element::Flat(part) => CropRenderElement::from_element(part, pass.s, rect)
            .map(Element::CroppedFlat),
        Element::Moved(moved) => CropRenderElement::from_element(moved, pass.s, rect)
            .map(Element::Cropped),
        other => Some(other),
    }
}

/// Cut every element pushed since `start` to `clip`, dropping the ones
/// wholly outside it.
fn crop_since(
    pass: &Pass,
    elements: &mut Vec<Element>,
    start: usize,
    clip: Rectangle<f64, Logical>,
) {
    let tail: Vec<Element> = elements.drain(start..).collect();
    elements.extend(
        tail.into_iter()
            .filter_map(|element| crop_element(pass, element, clip)),
    );
}

/// GPU resources and caches that outlive a frame.
#[derive(Default)]
pub struct Graphics {
    shaders: Option<Option<Shaders>>,
    hdr: Option<Option<Programs>>,
    /// The elements being built are for an HDR screen.
    pub linear: bool,
    painter: Option<Painter>,
    switcher: Option<(String, MemoryRenderBuffer)>,
    strips: HashMap<String, (String, MemoryRenderBuffer)>,
    /// Stable ids, so unchanged flat colours are not seen as damage.
    solids: HashMap<String, (Id, [i32; 4])>,
    commit: usize,
    /// The night light over each screen, by its size: id, change count, white.
    night: HashMap<
        (i32, i32),
        (
            Id,
            smithay::backend::renderer::utils::CommitCounter,
            [f32; 3],
        ),
    >,
    grey_program: Option<Option<GlesTexProgram>>,
    /// The grey picture of each screen that needs no linear light.
    pub grey: HashMap<String, Option<crate::hdr::render::Plain>>,
    /// The ring around the overview's chosen window.
    overview_ring: Option<(PixelShaderElement, [i32; 3])>,
}

impl Graphics {
    fn shaders(&mut self, renderer: &mut GlesRenderer) -> Option<Shaders> {
        if self.linear {
            return self.hdr(renderer).map(|p| p.ui);
        }
        self.shaders
            .get_or_insert_with(|| {
                Shaders::compile(renderer, false)
                    .inspect_err(|err| tracing::error!("shaders unavailable: {err}"))
                    .ok()
            })
            .clone()
    }

    fn painter(&mut self) -> &mut Painter {
        self.painter.get_or_insert_with(Painter::new)
    }

    fn solid(&mut self, key: String, rect: Rectangle<i32, Physical>, color: [f32; 4]) -> Part {
        let [r, g, b, a] = color;
        let [r, g, b] = self.colour([r, g, b]);
        let bits = [r, g, b, a].map(|c| c.to_bits() as i32);
        let entry = self.solids.entry(key).or_insert_with(|| (Id::new(), bits));
        if entry.1 != bits {
            *entry = (Id::new(), bits);
        }
        Part::Solid(SolidColorRenderElement::new(
            entry.0.clone(),
            rect,
            self.commit,
            Color32F::from([r * a, g * a, b * a, a]),
            Kind::Unspecified,
        ))
    }
}

/// Everything a drawing pass needs to know.
struct Pass {
    now: Duration,
    /// Output scale.
    s: f64,
    /// Global position of the framebuffer's top left.
    origin: Point<i32, Logical>,
    shaders: Option<Shaders>,
    /// Set when drawing for an HDR screen.
    linear: Option<Decode>,
}

impl Pass {
    fn phys(&self, p: Point<i32, Logical>) -> Point<i32, Physical> {
        (p - self.origin)
            .to_f64()
            .to_physical(self.s)
            .to_i32_round()
    }
}

/// How one window is placed this frame: its own geometry `from` shown at `to`.
#[derive(Clone, Copy)]
struct Placement {
    from: Rect,
    to: Rectangle<f64, Logical>,
    alpha: f32,
}

impl Pass {
    fn wrap(&self, part: Part, p: &Placement) -> Element {
        let from = p.from.to_f64();
        let scale = Scale::from((
            p.to.size.w / from.size.w.max(1.0),
            p.to.size.h / from.size.h.max(1.0),
        ));
        let shift: Point<i32, Physical> = (p.to.loc - from.loc).to_physical(self.s).to_i32_round();
        Element::Moved(RelocateRenderElement::from_element(
            RescaleRenderElement::from_element(part, self.phys(p.from.loc), scale),
            shift,
            Relocate::Relative,
        ))
    }
}

fn lerp_rect(
    a: Rectangle<f64, Logical>,
    b: Rectangle<f64, Logical>,
    t: f64,
) -> Rectangle<f64, Logical> {
    let l = |x: f64, y: f64| x + (y - x) * t;
    Rectangle::new(
        (l(a.loc.x, b.loc.x), l(a.loc.y, b.loc.y)).into(),
        (
            l(a.size.w, b.size.w).max(1.0),
            l(a.size.h, b.size.h).max(1.0),
        )
            .into(),
    )
}

fn scaled_about_centre(r: Rectangle<f64, Logical>, k: f64) -> Rectangle<f64, Logical> {
    let (w, h) = (r.size.w * k, r.size.h * k);
    Rectangle::new(
        (
            r.loc.x + (r.size.w - w) / 2.0,
            r.loc.y + (r.size.h - h) / 2.0,
        )
            .into(),
        (w, h).into(),
    )
}

fn surface_tree(
    renderer: &mut GlesRenderer,
    surface: &WlSurface,
    at: Point<i32, Physical>,
    s: f64,
    alpha: f32,
) -> Vec<WaylandSurfaceRenderElement<GlesRenderer>> {
    render_elements_from_surface_tree(renderer, surface, at, s, alpha, Kind::Unspecified)
}

/// Uniforms that round a texture's corners to a window of size `win`.
fn clip_uniforms(
    rel: Point<f64, Logical>,
    size: (f64, f64),
    src: (f64, f64, f64, f64),
    tex: (f64, f64),
    win: (f64, f64),
    radius: f64,
) -> Vec<Uniform<'static>> {
    let (sx, sy, sw, sh) = src;
    let zw = (tex.0 / sw.max(1.0) * size.0, tex.1 / sh.max(1.0) * size.1);
    let xy = (
        rel.x - sx / sw.max(1.0) * size.0,
        rel.y - sy / sh.max(1.0) * size.1,
    );
    vec![
        Uniform::new("win", (win.0 as f32, win.1 as f32)),
        Uniform::new("map", (xy.0 as f32, xy.1 as f32, zw.0 as f32, zw.1 as f32)),
        Uniform::new("radius", radius as f32),
    ]
}

/// A persistent pixel shader element, rebuilt only when its numbers change.
fn pixel(
    slot: &mut Option<(PixelShaderElement, [i32; 3])>,
    program: &smithay::backend::renderer::gles::GlesPixelProgram,
    area: Rectangle<i32, Logical>,
    key: [i32; 3],
    alpha: f32,
    uniforms: Vec<Uniform<'static>>,
) -> PixelShaderElement {
    match slot {
        Some((element, old)) if *old == key => {
            element.resize(area, None);
            element.clone()
        }
        _ => {
            let element = PixelShaderElement::new(
                program.clone(),
                area,
                None,
                alpha,
                uniforms,
                Kind::Unspecified,
            );
            *slot = Some((element.clone(), key));
            element
        }
    }
}

const SHADOW_SPREAD: i32 = 64;

fn shadow(
    deco: &mut Deco,
    pass: &Pass,
    rect: Rect,
    radius: f64,
    alpha: f32,
) -> Option<PixelShaderElement> {
    let program = &pass.shaders.as_ref()?.shadow;
    let area = Rectangle::new(
        rect.loc - pass.origin - Point::from((SHADOW_SPREAD, SHADOW_SPREAD)),
        (
            rect.size.w + 2 * SHADOW_SPREAD,
            rect.size.h + 2 * SHADOW_SPREAD,
        )
            .into(),
    );
    Some(pixel(
        &mut deco.shadow,
        program,
        area,
        [
            area.size.w * 8191 + area.size.h,
            radius as i32,
            alpha.to_bits() as i32,
        ],
        alpha,
        vec![
            Uniform::new("area", (area.size.w as f32, area.size.h as f32)),
            Uniform::new(
                "box_",
                (
                    SHADOW_SPREAD as f32,
                    SHADOW_SPREAD as f32,
                    rect.size.w as f32,
                    rect.size.h as f32,
                ),
            ),
            Uniform::new("radius", radius as f32),
        ],
    ))
}

#[allow(clippy::too_many_arguments)]
fn outline(
    slot: &mut Option<(PixelShaderElement, [i32; 3])>,
    pass: &Pass,
    rect: Rect,
    color: Color,
    opacity: f32,
    radius: f64,
    width: f64,
    alpha: f32,
) -> Option<PixelShaderElement> {
    let program = &pass.shaders.as_ref()?.ring;
    let area = Rectangle::new(rect.loc - pass.origin, rect.size);
    let [r, g, b, _] = color.to_f32();
    let tint = i32::from_be_bytes([0, color.r, color.g, color.b]).wrapping_mul(0x4F1B_BCDD);
    Some(pixel(
        slot,
        program,
        area,
        [
            (area.size.w * 8191 + area.size.h) ^ tint,
            // Uniforms are only set on a new element, so all that changes
            // them is in the key; the boot disc changes its width.
            (radius as i32) << 16 | (width as i32 & 0xffff),
            alpha.to_bits() as i32,
        ],
        alpha,
        vec![
            Uniform::new("area", (area.size.w as f32, area.size.h as f32)),
            Uniform::new("color", (r, g, b, opacity)),
            Uniform::new("radius", radius as f32),
            Uniform::new("width", width as f32),
        ],
    ))
}

/// Popups, contents, title bar, ring and shadow of one window.
#[allow(clippy::too_many_arguments)]
fn window_parts(
    renderer: &mut GlesRenderer,
    pass: &Pass,
    gfx_painter: &mut Painter,
    w: &mut Window,
    place: Placement,
    active: bool,
    theme: Theme,
    out: &mut Vec<Element>,
) {
    let Some(surface) = w.surface() else {
        return;
    };
    let square = w.place == Place::Maximized || w.fullscreen;
    let radius = if square { 0.0 } else { RADIUS };
    let outer = place.from;
    let origin = pass.phys(w.surface_origin());
    let s = pass.s;

    for (popup, at) in PopupManager::popups_for_surface(&surface) {
        let at = w.loc + at - popup.geometry().loc;
        for e in surface_tree(renderer, popup.wl_surface(), pass.phys(at), s, place.alpha) {
            out.push(pass.wrap(Part::Surface(e), &place));
        }
    }

    if !w.fullscreen
        && !square
        && let Some(ring) = active
            .then(|| {
                outline(
                    &mut w.deco.ring,
                    pass,
                    outer,
                    theme.accent,
                    1.0,
                    radius,
                    2.0,
                    place.alpha,
                )
            })
            .flatten()
    {
        out.push(pass.wrap(Part::Shader(ring), &place));
    }

    let win_at = pass.phys(outer.loc);
    let win = (f64::from(outer.size.w), f64::from(outer.size.h));
    for e in surface_tree(renderer, &surface, origin, s, place.alpha) {
        let part = match (&pass.shaders, e.texture()) {
            (Some(shaders), WaylandSurfaceTexture::Texture(tex)) if radius > 0.0 => {
                let g = e.geometry(Scale::from(s));
                let src = e.src();
                let size = tex.size();
                let uniforms = clip_uniforms(
                    (g.loc - win_at).to_f64().to_logical(s),
                    (f64::from(g.size.w) / s, f64::from(g.size.h) / s),
                    (src.loc.x, src.loc.y, src.size.w, src.size.h),
                    (f64::from(size.w), f64::from(size.h)),
                    win,
                    radius,
                );
                let enabled = e.transform() == smithay::utils::Transform::Normal;
                let mut uniforms = uniforms;
                if let Some(linear) = &pass.linear {
                    uniforms.extend(linear.uniforms(e.id()));
                }
                Part::Rounded(Rounded {
                    inner: e,
                    program: shaders.clip.clone(),
                    uniforms,
                    enabled,
                })
            }
            _ => Part::Surface(e),
        };
        out.push(pass.wrap(part, &place));
    }

    if w.decorated() {
        let look = Look {
            width: outer.size.w,
            active,
            title: w.title.clone(),
            app_id: w.app_id.clone(),
            theme,
            maximized: w.place == Place::Maximized,
            radius: radius as i32,
            hover: w.deco.hover,
            pressed: w.deco.pressed,
            scale: s.ceil() as i32,
        };
        if let Some(buffer) = w.deco.title(gfx_painter, look) {
            match MemoryRenderBufferRenderElement::from_buffer(
                renderer,
                win_at.to_f64(),
                buffer,
                Some(place.alpha),
                None,
                None,
                Kind::Unspecified,
            ) {
                Ok(e) => out.push(pass.wrap(Part::Memory(e), &place)),
                Err(err) => tracing::warn!("title bar upload failed: {err}"),
            }
        }
    }

    if !w.fullscreen
        && !square
        && let Some(e) = shadow(&mut w.deco, pass, outer, radius, place.alpha)
    {
        out.push(pass.wrap(Part::Shader(e), &place));
    }
}

/// The rectangle a window is shown at, or `None` if it is not on screen.
fn placement(
    state: &Nexus,
    w: &Window,
    now: Duration,
    cells: &HashMap<u64, Rectangle<f64, Logical>>,
) -> Option<Placement> {
    if !w.mapped {
        return None;
    }
    let screen = &state.screens[state.screen_index(&w.screen)];
    let ws = &screen.workspaces;
    let index = ws.index_of(w.workspace)?;
    // A window in hand stays put while the workspaces slide under it.
    let in_hand = matches!(
        state.grab,
        Some(Grab::Move { id, moved: true, .. }) if id == w.id
    );
    let offset = if in_hand {
        0.0
    } else {
        index as f64 - ws.position.value(now)
    };
    if offset.abs() >= 1.0 {
        return None;
    }
    let hidden = w.hidden.value(now).clamp(0.0, 1.0);
    if hidden >= 1.0 || (w.minimized && !w.hidden.moving(now)) {
        return None;
    }
    let from = w.outer();
    let mut to = w.presented(now);
    let mut alpha = 1.0f32;
    if let Some(a) = &w.anim {
        to = scaled_about_centre(to, a.scale(now));
        alpha *= a.alpha(now);
    }
    let overview = state.overview.value(now).clamp(0.0, 1.0);
    if overview > 0.0
        && let Some(cell) = cells.get(&w.id)
    {
        to = lerp_rect(to, *cell, overview);
    }
    if hidden > 0.0 {
        let rect = screen.rect();
        // Towards the task bar icon, or the middle of the bottom edge.
        let target = state.icon_rects.get(&w.app_id).map_or_else(
            || {
                Rectangle::new(
                    (
                        rect.loc.x + rect.size.w / 2 - 20,
                        rect.loc.y + rect.size.h - 8,
                    )
                        .into(),
                    (40, 8).into(),
                )
            },
            |r| *r,
        );
        if state
            .config
            .motion
            .apply(nexus_motion::motion::MINIMIZE)
            .scale
            == 1.0
            && state.config.motion == nexus_motion::Policy::Full
        {
            to = lerp_rect(to, target.to_f64(), hidden);
        }
        alpha *= (1.0 - hidden * hidden) as f32;
    }
    to.loc.x += offset * f64::from(screen.rect().size.w + 40);
    // See-through over the maps, so that what is below can be seen.
    if in_hand && state.strip.as_ref().is_some_and(|s| s.over) {
        alpha *= 0.7;
    }
    Some(Placement { from, to, alpha })
}

/// What screen `si` shows now, the pointer included.
pub fn frame(
    state: &mut Nexus,
    renderer: &mut GlesRenderer,
    now: Duration,
    si: usize,
) -> Vec<Element> {
    let mut out = intro::elements(state, renderer, now, si)
        .unwrap_or_else(|| elements(state, renderer, now, Some(si), true));
    share_frames(state, &mut out, Some(si));
    let size = state.screens.get(si).and_then(|s| {
        let mode = s.output.current_mode()?;
        Some(s.output.current_transform().transform_size(mode.size))
    });
    if let Some(size) = size {
        warm(state, &mut out, size);
    }
    out
}

/// Draw for someone else's eyes: a screen capture leaves out the in-use marks.
pub fn without_marks<T>(state: &mut Nexus, draw: impl FnOnce(&mut Nexus) -> T) -> T {
    let before = std::mem::replace(&mut state.capturing, true);
    let out = draw(state);
    state.capturing = before;
    out
}

/// A thin red frame around every screen and window that is being shared. Only
/// for the real screens, never for a capture.
pub fn share_frames(state: &mut Nexus, out: &mut Vec<Element>, only: Option<usize>) {
    if state.locked {
        return;
    }
    let mut shared: Vec<Source> = state.captures.shared().cloned().collect();
    shared.dedup();
    let mut frames = Vec::new();
    for source in shared {
        for si in 0..state.screens.len() {
            if only.is_some_and(|o| o != si) {
                continue;
            }
            let screen = &state.screens[si];
            let origin: Point<i32, Logical> = match only {
                Some(_) => screen.output.current_location(),
                None => (0, 0).into(),
            };
            let s = screen.output.current_scale().fractional_scale();
            let rect = match &source {
                Source::Screen(name) if *name == screen.name() => screen.rect(),
                Source::Window(window) => {
                    let Some(w) = state
                        .window(*window)
                        .filter(|w| w.screen == screen.name() && state.visible(w))
                    else {
                        continue;
                    };
                    w.outer()
                }
                _ => continue,
            };
            let at = (rect.loc - origin).to_f64().to_physical(s).to_i32_round();
            let size: smithay::utils::Size<i32, Physical> =
                rect.size.to_f64().to_physical(s).to_i32_round();
            frames.push((si, Rectangle::new(at, size), (3.0 * s).round() as i32));
        }
    }
    for (index, (si, r, t)) in frames.into_iter().enumerate() {
        let (x, y, w, h) = (r.loc.x, r.loc.y, r.size.w, r.size.h);
        let sides = [
            (x, y, w, t),
            (x, y + h - t, w, t),
            (x, y + t, t, h - 2 * t),
            (x + w - t, y + t, t, h - 2 * t),
        ];
        for (side, (x, y, w, h)) in sides.into_iter().enumerate() {
            let part = state.gfx.solid(
                format!("share-{si}-{index}-{side}"),
                Rectangle::new((x, y).into(), (w.max(0), h.max(0)).into()),
                [0.90, 0.22, 0.21, 1.0],
            );
            out.insert(0, Element::Flat(part));
        }
    }
}

/// One window's contents and popups, with its top left at the origin.
pub fn window_capture(
    state: &mut Nexus,
    renderer: &mut GlesRenderer,
    now: Duration,
    id: u64,
    with_cursor: bool,
) -> Vec<Element> {
    let mut out = Vec::new();
    let Some((surface, geometry, loc, screen, visible)) = state.window(id).and_then(|w| {
        Some((
            w.surface()?,
            w.inner.geometry(),
            w.loc,
            w.screen.clone(),
            state.visible(w),
        ))
    }) else {
        return out;
    };
    let s = state.screens[state.screen_index(&screen)]
        .output
        .current_scale()
        .fractional_scale();
    let shaders = state.gfx.shaders(renderer);
    let inside = Rectangle::new(loc, geometry.size)
        .to_f64()
        .contains(state.pointer_location());
    if with_cursor && visible && inside && !state.locked {
        let pass = Pass {
            now,
            s,
            origin: loc,
            shaders: shaders.clone(),
            linear: state.gfx.linear.then(|| state.hdr.decode()),
        };
        cursor_elements(state, renderer, &pass, &mut out);
    }
    let pass = Pass {
        now,
        s,
        origin: (0, 0).into(),
        shaders,
        linear: state.gfx.linear.then(|| state.hdr.decode()),
    };
    let start = Point::<i32, Logical>::from((0, 0)) - geometry.loc;
    for (popup, offset) in PopupManager::popups_for_surface(&surface) {
        let at = offset - popup.geometry().loc;
        for e in surface_tree(renderer, popup.wl_surface(), pass.phys(at), pass.s, 1.0) {
            out.push(Element::Flat(Part::Surface(e)));
        }
    }
    for e in surface_tree(renderer, &surface, pass.phys(start), pass.s, 1.0) {
        out.push(Element::Flat(Part::Surface(e)));
    }
    out
}

/// Let a shared window that is not on screen go on drawing.
pub fn frame_callbacks(state: &mut Nexus, id: u64) {
    let now = state.now();
    if let Some(w) = state.window(id)
        && !state.visible(w)
    {
        let output = state.screens[state.screen_index(&w.screen)].output.clone();
        w.inner
            .send_frame(&output, now, None, |_, _| Some(output.clone()));
    }
}

/// The white the grey picture is tinted to, while the screens are grey.
pub fn grey_white(state: &Nexus) -> Option<[f32; 3]> {
    state.grey.then(|| match state.night {
        0 => [1.0; 3],
        kelvin => crate::monitors::white_point(kelvin),
    })
}

/// Screen `name`'s elements as one grey picture.
pub fn grey_frame<E: smithay::backend::renderer::element::RenderElement<GlesRenderer>>(
    state: &mut Nexus,
    renderer: &mut GlesRenderer,
    name: &str,
    size: smithay::utils::Size<i32, Physical>,
    scale: f64,
    elements: &[E],
) -> Result<Element, Box<dyn std::error::Error>> {
    let program = state.gfx.grey_program.get_or_insert_with(|| {
        crate::hdr::shaders::grey(renderer)
            .inspect_err(|err| tracing::error!("grey picture unavailable: {err}"))
            .ok()
    });
    let Some(program) = program.clone() else {
        // Better colour than nothing: the next frame is an ordinary one.
        state.grey = false;
        state.schedule_redraw();
        return Err("no grey shader".into());
    };
    let look = crate::hdr::render::Look {
        size,
        scale,
        transform: smithay::utils::Transform::Normal,
        sdr: crate::hdr::color::SDR_NITS.2 as f32,
        clear: shell_core::theme::WALLPAPER.to_f32().into(),
        grey: grey_white(state),
    };
    let slot = state.gfx.grey.entry(name.to_owned()).or_default();
    let output = crate::hdr::render::Plain::compose(slot, renderer, program, &look, elements)?;
    Ok(Element::Hdr(output))
}

/// Put the night light, if on, in front of a screen's elements.
pub fn warm(state: &mut Nexus, out: &mut Vec<Element>, size: smithay::utils::Size<i32, Physical>) {
    // A grey picture is tinted by its own pass, or the warmth would be lost.
    if state.night == 0 || state.grey {
        return;
    }
    let white = state.gfx.colour(crate::monitors::white_point(state.night));
    let entry = state
        .gfx
        .night
        .entry((size.w, size.h))
        .or_insert_with(|| (Id::new(), Default::default(), white));
    if entry.2 != white {
        entry.1.increment();
        entry.2 = white;
    }
    let tint = night::Tint {
        id: entry.0.clone(),
        commit: entry.1,
        area: Rectangle::from_size(size),
        white,
    };
    out.insert(0, Element::Flat(Part::Night(tint)));
}

/// Elements for the whole space, or for one screen when `only` is set.
pub fn elements(
    state: &mut Nexus,
    renderer: &mut GlesRenderer,
    now: Duration,
    only: Option<usize>,
    with_cursor: bool,
) -> Vec<Element> {
    let mut out: Vec<Element> = Vec::new();
    let Some(first) = state.screens.get(only.unwrap_or(0)) else {
        return out;
    };
    let origin = match only {
        Some(_) => first.output.current_location(),
        None => (0, 0).into(),
    };
    let s = first.output.current_scale().fractional_scale();
    finish_animations(state, now);
    let shaders = state.gfx.shaders(renderer);
    let pass = Pass {
        now,
        s,
        origin,
        shaders,
        linear: state.gfx.linear.then(|| state.hdr.decode()),
    };
    let screens: Vec<usize> = match only {
        Some(i) => vec![i],
        None => (0..state.screens.len()).collect(),
    };

    if with_cursor {
        cursor_elements(state, renderer, &pass, &mut out);
    }
    if !state.locked {
        spotlight::elements(state, renderer, &pass, &screens, &mut out);
    }
    if state.locked {
        for &si in &screens {
            lock_elements(state, renderer, &pass, si, &mut out);
        }
        return out;
    }
    if state.guard.secure.is_some() {
        for &si in &screens {
            prompt_elements(state, renderer, &pass, si, &mut out);
        }
    }
    if state.dimmed && state.guard.secure.is_none() {
        for &si in &screens {
            let screen = &state.screens[si];
            let (rect, name) = (screen.rect(), screen.name());
            out.push(shade(state, &pass, format!("idle-{name}"), rect, 0.5));
        }
    }
    switcher_elements(state, renderer, &pass, &screens, &mut out);
    for &si in &screens {
        screen_elements(state, renderer, &pass, si, &mut out);
    }
    out
}

fn finish_animations(state: &mut Nexus, now: Duration) {
    state.closing.retain(|c| !c.anim.is_done(now));
    for w in &mut state.windows {
        if w.anim.is_some_and(|a| a.is_done(now)) {
            w.anim = None;
        }
        if w.geometry_anim.is_some_and(|a| a.is_done(now)) {
            w.geometry_anim = None;
        }
    }
}

fn layer_elements(
    state: &Nexus,
    renderer: &mut GlesRenderer,
    pass: &Pass,
    si: usize,
    wanted: &[Layer],
    out: &mut Vec<Element>,
) {
    let screen = &state.screens[si];
    let at = screen.output.current_location();
    let map = layer_map_for_output(&screen.output);
    for layer in wanted {
        for surface in map.layers_on(*layer).rev() {
            // Drawn above everything by `prompt_elements`.
            if state.guard.secure.as_ref() == Some(surface.wl_surface()) {
                continue;
            }
            if state.capturing && surface.namespace().starts_with("nexus-mark") {
                continue;
            }
            let Some(geo) = map.layer_geometry(surface) else {
                continue;
            };
            for (popup, offset) in PopupManager::popups_for_surface(surface.wl_surface()) {
                let loc = at + geo.loc + offset - popup.geometry().loc;
                for e in surface_tree(renderer, popup.wl_surface(), pass.phys(loc), pass.s, 1.0) {
                    out.push(Element::Flat(Part::Surface(e)));
                }
            }
            for e in surface_tree(
                renderer,
                surface.wl_surface(),
                pass.phys(at + geo.loc),
                pass.s,
                1.0,
            ) {
                out.push(Element::Flat(Part::Surface(e)));
            }
        }
    }
}

/// The small live windows the shell's task bar preview asked for.
fn preview_elements(
    state: &mut Nexus,
    renderer: &mut GlesRenderer,
    pass: &Pass,
    si: usize,
    out: &mut Vec<Element>,
) {
    if state.previews.is_empty() {
        return;
    }
    let screen = &state.screens[si];
    let at = screen.output.current_location();
    let surface_at = {
        let map = layer_map_for_output(&screen.output);
        map.layers()
            .find(|l| crate::shell::layer::role(l.namespace()) == "nexus-preview")
            .and_then(|l| map.layer_geometry(l))
            .map(|geo| at + geo.loc)
    };
    let Some(surface_at) = surface_at else {
        return;
    };
    for item in state.previews.clone() {
        let Some(i) = state
            .windows
            .iter()
            .position(|w| w.id == item.id && w.mapped)
        else {
            continue;
        };
        let slot = Rectangle::new(
            (surface_at + Point::from((item.rect.x, item.rect.y))).to_f64(),
            (f64::from(item.rect.w.max(1)), f64::from(item.rect.h.max(1))).into(),
        );
        let painter = state.gfx.painter.get_or_insert_with(Painter::new);
        let theme = state.config.theme;
        // The task bar preview fits inside its slot as before; only the
        // workspace strip's little pictures are cut at their edge.
        thumbnail(
            renderer,
            pass,
            painter,
            &mut state.windows[i],
            slot,
            None,
            theme,
            out,
        );
    }
}

fn screen_elements(
    state: &mut Nexus,
    renderer: &mut GlesRenderer,
    pass: &Pass,
    si: usize,
    out: &mut Vec<Element>,
) {
    let now = pass.now;
    let overview = state.overview.value(now).clamp(0.0, 1.0);
    let rect = state.screens[si].rect();
    let name = state.screens[si].name();

    preview_elements(state, renderer, pass, si, out);
    identify_elements(state, pass, si, out);
    layer_elements(state, renderer, pass, si, &[Layer::Overlay], out);
    for x in state.x_popups.iter().rev() {
        let geo = x.geometry();
        if rect.contains(geo.loc)
            && let Some(surface) = x.wl_surface()
        {
            for e in surface_tree(renderer, &surface, pass.phys(geo.loc), pass.s, 1.0) {
                out.push(Element::Flat(Part::Surface(e)));
            }
        }
    }
    if !state.has_fullscreen(si) && overview == 0.0 {
        layer_elements(state, renderer, pass, si, &[Layer::Top], out);
    }

    // Closing windows are drawn over the remaining ones.
    let painter = state.gfx.painter.get_or_insert_with(Painter::new);
    for c in state.closing.iter_mut().rev().filter(|c| c.screen == name) {
        let from = outer(c.rect, c.decorated);
        let place = Placement {
            from,
            to: scaled_about_centre(from.to_f64(), c.anim.scale(now)),
            alpha: c.anim.alpha(now),
        };
        tracing::debug!(
            id = c.id,
            kind = "close",
            scale = c.anim.scale(now),
            alpha = place.alpha,
            "anim"
        );
        if c.decorated {
            let look = c.deco.title.as_ref().map(|(look, _)| look.clone());
            if let Some(look) = look
                && let Some(buffer) = c.deco.title(painter, look)
                && let Ok(e) = MemoryRenderBufferRenderElement::from_buffer(
                    renderer,
                    pass.phys(from.loc).to_f64(),
                    buffer,
                    Some(place.alpha),
                    None,
                    None,
                    Kind::Unspecified,
                )
            {
                out.push(pass.wrap(Part::Memory(e), &place));
            }
        }
        for part in c.parts.iter().rev() {
            let at = c.rect.loc + part.offset;
            let e = TextureRenderElement::from_static_texture(
                part.id.clone(),
                renderer.context_id(),
                pass.phys(at).to_f64(),
                part.texture.clone(),
                part.buffer_scale,
                part.transform,
                Some(place.alpha),
                Some(part.src),
                Some(part.size),
                None,
                Kind::Unspecified,
            );
            let size = part.texture.size();
            let scale = f64::from(part.buffer_scale.max(1));
            let uniforms = clip_uniforms(
                (at - from.loc).to_f64(),
                (f64::from(part.size.w), f64::from(part.size.h)),
                (
                    part.src.loc.x * scale,
                    part.src.loc.y * scale,
                    part.src.size.w * scale,
                    part.src.size.h * scale,
                ),
                (f64::from(size.w), f64::from(size.h)),
                (f64::from(from.size.w), f64::from(from.size.h)),
                RADIUS,
            );
            let mut uniforms = uniforms;
            if let Some(linear) = &pass.linear {
                uniforms.extend(linear.uniforms(e.id()));
            }
            match &pass.shaders {
                Some(shaders) => out.push(pass.wrap(
                    Part::Ghost(Rounded {
                        inner: e,
                        program: shaders.clip.clone(),
                        uniforms,
                        enabled: part.transform == smithay::utils::Transform::Normal,
                    }),
                    &place,
                )),
                None => break,
            }
        }
        if let Some(e) = shadow(&mut c.deco, pass, from, RADIUS, place.alpha) {
            out.push(pass.wrap(Part::Shader(e), &place));
        }
    }

    // The snap preview sits just behind the window being dragged.
    let dragged = state.grab.as_ref().and_then(|g| g.window());
    let drawn_dragged = dragged.is_some_and(|id| {
        state
            .window(id)
            .is_some_and(|w| w.screen == name && w.mapped)
    });
    strip_maps(state, renderer, pass, si, out);
    if !drawn_dragged {
        snap_hint_elements(state, pass, si, out);
    }
    seam_elements(state, pass, si, out);

    if overview == 0.0 && !state.overview_open() {
        state.overview_moved.clear();
        state.overview_slides.clear();
    }
    let cells: HashMap<u64, Rectangle<f64, Logical>> = if overview > 0.0 {
        overview::placements(state, &state.screens[si])
            .into_iter()
            .map(|(id, rect, _)| (id, rect))
            .collect()
    } else {
        HashMap::new()
    };
    if overview > 0.6 {
        // In front of the grid, behind the strip and the task bar: a soft
        // fade where more windows lie that way, and the chosen window's
        // ring. The next row is cut at the edge, so it can be seen.
        let view = crate::layout::overview_viewport(state.screens[si].work_area());
        let shape = overview::shape(state, &state.screens[si]);
        if shape.max_scroll > 0.0 {
            let steps = 12;
            let step_h = 4.0;
            for (edge, top) in [(shape.scroll > 1.0, true), (shape.scroll < shape.max_scroll - 1.0, false)] {
                if !edge {
                    continue;
                }
                for step in 0..steps {
                    let part = step as f64 / steps as f64;
                    let y = if top {
                        view.loc.y + step as f64 * step_h
                    } else {
                        view.loc.y + view.size.h - (step + 1) as f64 * step_h
                    };
                    let alpha = if top {
                        0.55 * (1.0 - part)
                    } else {
                        0.55 * part
                    } as f32
                        * overview as f32;
                    let rect = Rectangle::new(
                        pass.phys(
                            (view.loc.x.round() as i32, y.round() as i32).into(),
                        ),
                        (
                            (view.size.w * pass.s).round() as i32,
                            (step_h * pass.s).round().max(1.0) as i32,
                        )
                            .into(),
                    );
                    let solid = state.gfx.solid(
                        format!(
                            "overview-fade-{name}-{}-{step}",
                            if top { "top" } else { "bottom" }
                        ),
                        rect,
                        [0.03, 0.094, 0.07, alpha],
                    );
                    out.push(Element::Flat(solid));
                }
            }
        }
        if let Some(cell) = state
            .overview_selected
            .and_then(|id| cells.get(&id))
            && let Some(ring) = outline(
                &mut state.gfx.overview_ring,
                pass,
                Rectangle::new(
                    ((cell.loc.x - 6.0).round() as i32, (cell.loc.y - 6.0).round() as i32)
                        .into(),
                    (
                        (cell.size.w + 12.0).round() as i32,
                        (cell.size.h + 12.0).round() as i32,
                    )
                        .into(),
                ),
                state.config.theme.accent,
                1.0,
                14.0,
                3.0,
                overview as f32,
            )
            && let Some(cut) = crop_element(pass, Element::Flat(Part::Shader(ring)), view)
        {
            out.push(cut);
        }
    }
    let focused = state.focused;
    for i in (0..state.windows.len()).rev() {
        if state.windows[i].screen != name {
            continue;
        }
        let Some(place) = placement(state, &state.windows[i], now, &cells) else {
            continue;
        };
        let w = &state.windows[i];
        if let Some(a) = &w.anim {
            tracing::debug!(
                id = w.id,
                kind = "open",
                scale = a.scale(now),
                alpha = a.alpha(now),
                "anim"
            );
        }
        if let Some(a) = &w.geometry_anim {
            let r = a.value(now);
            tracing::debug!(
                id = w.id,
                kind = "move",
                x = r.loc.x,
                y = r.loc.y,
                w = r.size.w,
                h = r.size.h,
                "anim"
            );
        }
        let start = out.len();
        let painter = state.gfx.painter.get_or_insert_with(Painter::new);
        let w = &mut state.windows[i];
        let active = focused == Some(w.id);
        let theme = state.config.theme;
        if let Some(rect) = cells.get(&w.id) {
            let room = overview::name_rect(*rect);
            let label = Label {
                app_id: w.app_id.clone(),
                title: w.title.clone(),
                size: (room.size.w, room.size.h),
                scale: pass.s.ceil() as i32,
                theme,
            };
            // Not while the window is still flying there: the pill would swell.
            if overview > 0.6 && let Some(buffer) = w.deco.label(painter, label) {
                let shown = ((overview - 0.6) / 0.4) as f32;
                out.extend(memory(renderer, pass, buffer, room.loc, shown));
            }
        }
        window_parts(renderer, pass, painter, w, place, active, theme, out);
        if overview > 0.0
            && cells.contains_key(&state.windows[i].id)
            && dragged != Some(state.windows[i].id)
        {
            // Cut at the grid's window: scrolled-out pictures do not
            // cover the strip above or the task bar below. The one in
            // hand is not cut, so it can be carried to the strip.
            let view = crate::layout::overview_viewport(state.screens[si].work_area());
            crop_since(pass, out, start, view);
        }
        if drawn_dragged && dragged == Some(state.windows[i].id) {
            snap_hint_elements(state, pass, si, out);
        }
    }

    if overview > 0.0 {
        strip_elements(state, renderer, pass, si, overview as f32, out);
        let phys = Rectangle::new(
            pass.phys(rect.loc),
            rect.size.to_f64().to_physical(pass.s).to_i32_round(),
        );
        let dim = [0.03, 0.094, 0.07, 0.62 * overview as f32];
        state.gfx.commit += 1;
        let part = state
            .gfx
            .solid(format!("dim-{name}-{}", phys.size.w), phys, dim);
        out.push(Element::Flat(part));
    }

    layer_elements(
        state,
        renderer,
        pass,
        si,
        &[Layer::Bottom, Layer::Background],
        out,
    );
}

/// The accent line in the gap the pointer is on, between joined windows.
fn seam_elements(state: &mut Nexus, pass: &Pass, si: usize, out: &mut Vec<Element>) {
    let Some((screen, workspace, seam)) = state.seam_hover else {
        return;
    };
    if screen != si {
        return;
    }
    let Some(s) = state.screens.get(si) else {
        return;
    };
    let Some(join) = s
        .joins
        .get(&workspace)
        .filter(|_| s.workspaces.active_id() == workspace)
    else {
        return;
    };
    let lines = crate::layout::seam_lines(seam, &join.zones, s.work_area(), join.split);
    let accent = state.config.theme.accent;
    for r in lines {
        let mut cache = None;
        if let Some(e) = outline(&mut cache, pass, r, accent, 1.0, 2.0, 1e5, 1.0) {
            out.push(Element::Flat(Part::Shader(e)));
        }
    }
}

/// The workspace maps at the top, front to back: the word "New", the windows,
/// the maps and the strip behind them.
fn strip_maps(
    state: &mut Nexus,
    renderer: &mut GlesRenderer,
    pass: &Pass,
    si: usize,
    out: &mut Vec<Element>,
) {
    if state.strip.as_ref().is_none_or(|s| s.screen != si) {
        return;
    }
    let Some((outer, maps)) = state.strip_places(si) else {
        return;
    };
    let dragged = state.grab.as_ref().and_then(|g| g.window());
    let focused = state.focused;
    let Some(screen) = state.screens.get(si) else {
        return;
    };
    let (name, work) = (screen.name(), screen.work_area());
    let count = screen.workspaces.len();
    let current = screen.workspaces.active();
    let spaces: Vec<Option<u64>> = (0..maps.len()).map(|i| screen.workspaces.id(i)).collect();
    let theme = state.config.theme;
    let pale = Color::rgb(0x9DBBAE);
    let Some(strip) = &mut state.strip else {
        return;
    };
    // The springs bring the strip down; its parts move with it.
    let shift: Point<i32, Logical> =
        (0, strip.anim.value(pass.now).loc.y.round() as i32 - outer.loc.y).into();
    let moved = |mut r: Rect| {
        r.loc += shift;
        r
    };
    // (rectangle, colour, opacity, corner radius, line width)
    let mut shapes: Vec<(Rect, Color, f32, f64, f64)> = Vec::new();
    let mut label = None;
    for (i, &map) in maps.iter().enumerate() {
        let map = moved(map);
        if strip.hover != Some(i) && i == current {
            shapes.push((map, theme.accent, 1.0, 8.0, 2.0));
        }
        if let Some(ws) = spaces[i] {
            // Front windows first.
            for w in state.windows.iter().rev().filter(|w| {
                w.mapped && !w.minimized && w.screen == name && w.workspace == ws
            }) {
                // A joined window in hand keeps its place until let go.
                let r = if Some(w.id) == dragged && w.place == Place::Joined {
                    w.slot
                } else {
                    w.outer()
                };
                let fill = if focused == Some(w.id) {
                    theme.accent
                } else {
                    pale
                };
                let part = |at: i32, len: i32, size: i32, span: f64, edge: f64| {
                    let f = f64::from(at) / f64::from(len.max(1));
                    ((f * span + edge) * f64::from(size)).round() as i32
                };
                let small = Rectangle::new(
                    (
                        map.loc.x + part(r.loc.x - work.loc.x, work.size.w, map.size.w, 0.92, 0.04),
                        map.loc.y + part(r.loc.y - work.loc.y, work.size.h, map.size.h, 0.88, 0.06),
                    )
                        .into(),
                    (
                        part(r.size.w, work.size.w, map.size.w, 0.92, 0.0).max(3),
                        part(r.size.h, work.size.h, map.size.h, 0.88, 0.0).max(3),
                    )
                        .into(),
                );
                if let Some(small) = small.intersection(map) {
                    shapes.push((small, theme.rail, 1.0, 3.0, 1.0));
                    shapes.push((small, fill, 1.0, 3.0, 1e5));
                }
            }
        }
        if i >= count {
            label = Some(map);
        }
        if strip.hover == Some(i) {
            shapes.push((map, theme.accent, 1.0, 8.0, 1e5));
        } else {
            shapes.push((map, theme.rail_ink, 0.14, 8.0, 1e5));
        }
    }
    shapes.push((moved(outer), theme.rail, 1.0, 16.0, 1e5));

    if let Some(map) = label {
        let ink = if strip.hover == Some(count) {
            theme.on_accent
        } else {
            theme.rail_ink
        };
        let scale = pass.s.ceil() as i32;
        let key = (map.size.w, map.size.h, scale, [ink.r, ink.g, ink.b, ink.a]);
        if strip.label.as_ref().is_none_or(|(old, _)| *old != key) {
            let painter = state.gfx.painter.get_or_insert_with(Painter::new);
            strip.label = painter
                .centred("New", 13.0, ink, map.size.w, map.size.h, scale)
                .map(|buffer| (key, buffer));
        }
        if let Some((_, buffer)) = &strip.label
            && let Some(e) = memory(renderer, pass, buffer, map.loc, 1.0)
        {
            out.push(e);
        }
    }
    strip.slots.resize_with(shapes.len(), || None);
    for (slot, (r, color, opacity, radius, width)) in strip.slots.iter_mut().zip(shapes) {
        if let Some(e) = outline(slot, pass, r, color, opacity, radius, width, 1.0) {
            out.push(Element::Flat(Part::Shader(e)));
        }
    }
}

fn snap_hint_elements(state: &mut Nexus, pass: &Pass, si: usize, out: &mut Vec<Element>) {
    let Some(hint) = state.snap_hint else { return };
    let r = hint.value(pass.now).to_i32_round::<i32>();
    if state.screen_at(state.pointer_location()) != si || r.size.w < 4 || r.size.h < 4 {
        return;
    }
    let mut border = None;
    let mut fill = None;
    let t = state.config.theme;
    if let Some(e) = outline(&mut border, pass, r, t.accent, 1.0, 14.0, 3.0, 1.0) {
        out.push(Element::Flat(Part::Shader(e)));
    }
    if let Some(e) = outline(&mut fill, pass, r, t.surface, 0.35, 14.0, 1e5, 1.0) {
        out.push(Element::Flat(Part::Shader(e)));
    }
}

fn memory(
    renderer: &mut GlesRenderer,
    pass: &Pass,
    buffer: &MemoryRenderBuffer,
    at: Point<i32, Logical>,
    alpha: f32,
) -> Option<Element> {
    MemoryRenderBufferRenderElement::from_buffer(
        renderer,
        pass.phys(at).to_f64(),
        buffer,
        Some(alpha),
        None,
        None,
        Kind::Unspecified,
    )
    .ok()
    .map(|e| Element::Flat(Part::Memory(e)))
}

/// A window drawn small inside `slot`, keeping its shape.
#[allow(clippy::too_many_arguments)]
fn thumbnail(
    renderer: &mut GlesRenderer,
    pass: &Pass,
    painter: &mut Painter,
    w: &mut Window,
    slot: Rectangle<f64, Logical>,
    clip: Option<Rectangle<f64, Logical>>,
    theme: Theme,
    out: &mut Vec<Element>,
) {
    let from = w.outer();
    let k = (slot.size.w / f64::from(from.size.w.max(1)))
        .min(slot.size.h / f64::from(from.size.h.max(1)))
        .min(1.0);
    let size = (f64::from(from.size.w) * k, f64::from(from.size.h) * k);
    let to = Rectangle::new(
        (
            slot.loc.x + (slot.size.w - size.0) / 2.0,
            slot.loc.y + (slot.size.h - size.1) / 2.0,
        )
            .into(),
        size.into(),
    );
    let place = Placement {
        from,
        to,
        alpha: 1.0,
    };
    // Thumbnails have no shadow or ring: those are sized for the real window.
    let deco_shadow = w.deco.shadow.take();
    let start = out.len();
    window_parts(renderer, pass, painter, w, place, false, theme, out);
    // The shadow is drawn last by `window_parts`; drop it.
    if pass.shaders.is_some() && !w.fullscreen && w.place != Place::Maximized && out.len() > start {
        out.pop();
    }
    if let Some(clip) = clip {
        crop_since(pass, out, start, clip);
    }
    w.deco.shadow = deco_shadow;
}

fn strip_elements(
    state: &mut Nexus,
    renderer: &mut GlesRenderer,
    pass: &Pass,
    si: usize,
    alpha: f32,
    out: &mut Vec<Element>,
) {
    let screen = &state.screens[si];
    let name = screen.name();
    let slots = overview::strip_rects(screen);
    let area = screen.work_area();
    let active = screen.workspaces.active();
    let count = screen.workspaces.len();
    let ids: Vec<u64> = (0..count).filter_map(|i| screen.workspaces.id(i)).collect();

    // Live windows of each workspace, in front of the boxes.
    if alpha > 0.5 {
        for (slot, ws) in slots.iter().zip(&ids) {
            let k = f64::from(slot.size.w) / f64::from(area.size.w.max(1));
            for i in (0..state.windows.len()).rev() {
                let w = &state.windows[i];
                if !w.mapped || w.minimized || w.screen != name || w.workspace != *ws {
                    continue;
                }
                let r = w.outer();
                // Cut at the thumbnail's edge: a window hanging over the
                // screen is not drawn onto the next workspace or the
                // "new workspace" button.
                if crate::layout::strip_window(*slot, area, r).is_none() {
                    continue;
                }
                let small = Rectangle::new(
                    (
                        f64::from(slot.loc.x) + f64::from(r.loc.x - area.loc.x) * k,
                        f64::from(slot.loc.y) + f64::from(r.loc.y - area.loc.y) * k,
                    )
                        .into(),
                    (f64::from(r.size.w) * k, f64::from(r.size.h) * k).into(),
                );
                let painter = state.gfx.painter.get_or_insert_with(Painter::new);
                let theme = state.config.theme;
                thumbnail(
                    renderer,
                    pass,
                    painter,
                    &mut state.windows[i],
                    small,
                    Some(slot.to_f64()),
                    theme,
                    out,
                );
            }
        }
    }

    // The workspace a held window would go to.
    let hot = match state.grab {
        Some(crate::pointer::Grab::Overview { moved: true, .. }) => {
            let at = state.pointer_location();
            slots.iter().position(|slot| slot.to_f64().contains(at))
        }
        _ => None,
    };
    let Some(first) = slots.first().copied() else {
        return;
    };
    let width = slots.last().map_or(0, |l| l.loc.x + l.size.w) - first.loc.x;
    let k = pass.s.ceil() as i32;
    let look = state.config.theme;
    let key = format!(
        "{count}/{active}/{hot:?}/{width}x{}/{k}/{}",
        first.size.h,
        look.accent.hex()
    );
    if state
        .gfx
        .strips
        .get(&name)
        .is_none_or(|(old, _)| *old != key)
    {
        let Some(mut pm) = Pixmap::new(((width + 8) * k) as u32, ((first.size.h + 8) * k) as u32)
        else {
            return;
        };
        let t = SkTransform::from_scale(k as f32, k as f32);
        for (i, slot) in slots.iter().enumerate() {
            let x = (slot.loc.x - first.loc.x) as f32;
            let (w, h) = (slot.size.w as f32, slot.size.h as f32);
            if i == active || hot == Some(i) {
                let ring = if hot == Some(i) {
                    Theme::LIGHT.surface
                } else {
                    look.accent
                };
                decor::fill_round(&mut pm, [x, 0.0, w + 8.0, h + 8.0], [11.0; 4], ring, t);
            }
            let fill = if i == count {
                Color::rgba(0xFBFCFA, 90)
            } else {
                Color::rgb(0x2F5C4E).with_hue_of(look.rail)
            };
            decor::fill_round(&mut pm, [x + 4.0, 4.0, w, h], [8.0; 4], fill, t);
            if i == count {
                let (cx, cy) = (x + 4.0 + w / 2.0, 4.0 + h / 2.0);
                let white = Theme::LIGHT.surface;
                decor::fill_round(
                    &mut pm,
                    [cx - 10.0, cy - 1.5, 20.0, 3.0],
                    [1.5; 4],
                    white,
                    t,
                );
                decor::fill_round(
                    &mut pm,
                    [cx - 1.5, cy - 10.0, 3.0, 20.0],
                    [1.5; 4],
                    white,
                    t,
                );
            }
        }
        state
            .gfx
            .strips
            .insert(name.clone(), (key, decor::upload(&pm, k)));
    }
    if let Some((_, buffer)) = state.gfx.strips.get(&name) {
        out.extend(memory(
            renderer,
            pass,
            buffer,
            first.loc - Point::from((4, 4)),
            alpha,
        ));
    }
}

fn switcher_elements(
    state: &mut Nexus,
    renderer: &mut GlesRenderer,
    pass: &Pass,
    screens: &[usize],
    out: &mut Vec<Element>,
) {
    use switcher::{NAME_H, PICTURE_H};
    let Some(sw) = state.switcher.clone() else {
        return;
    };
    let si = state.current_screen();
    if !screens.contains(&si) {
        return;
    }
    let Some(places) = switcher::places(state, &state.screens[si]) else {
        return;
    };
    let theme = state.config.theme;
    let mut names = Vec::new();
    for (id, cell) in sw.ids[places.first..].iter().zip(&places.cells) {
        let slot = Rectangle::new(
            (cell.loc + Point::from((6, 6))).to_f64(),
            (f64::from(cell.size.w - 12), f64::from(PICTURE_H - 12)).into(),
        );
        let Some(index) = state.windows.iter().position(|w| w.id == *id) else {
            names.push(Default::default());
            continue;
        };
        let painter = state.gfx.painter.get_or_insert_with(Painter::new);
        let w = &mut state.windows[index];
        thumbnail(renderer, pass, painter, w, slot, None, theme, out);
        names.push((w.app_id.clone(), w.title.clone()));
    }

    let k = pass.s.ceil() as i32;
    let panel = places.panel;
    let key = format!(
        "{places:?}/{}/{:?}/{names:?}/{k}/{}{}",
        sw.selected,
        sw.hover,
        theme.surface.hex(),
        theme.accent.hex()
    );
    if state
        .gfx
        .switcher
        .as_ref()
        .is_none_or(|(old, _)| *old != key)
    {
        let size = panel.size;
        let Some(mut pm) = Pixmap::new((size.w * k) as u32, (size.h * k) as u32) else {
            return;
        };
        let t = SkTransform::from_scale(k as f32, k as f32);
        let whole = [0.0, 0.0, size.w as f32, size.h as f32];
        decor::fill_round(&mut pm, whole, [16.0; 4], theme.surface, t);
        for (i, (cell, (app_id, title))) in places.cells.iter().zip(&names).enumerate() {
            let at = cell.loc - panel.loc;
            let edge = if places.first + i == sw.selected {
                Some(theme.accent)
            } else if sw.hover == Some(places.first + i) {
                Some(theme.line)
            } else {
                None
            };
            for (inset, color) in edge.into_iter().flat_map(|c| [(0, c), (3, theme.panel)]) {
                let room = [
                    (at.x + inset) as f32,
                    (at.y + inset) as f32,
                    (cell.size.w - 2 * inset) as f32,
                    (cell.size.h - 2 * inset) as f32,
                ];
                decor::fill_round(&mut pm, room, [(12 - inset) as f32; 4], color, t);
            }
            let room = [
                (at.x + 10) * k,
                (at.y + PICTURE_H - 3) * k,
                (cell.size.w - 20) * k,
                NAME_H * k,
            ];
            state.gfx.painter().label(
                &mut pm,
                (app_id, title),
                room.map(|v| v as f32),
                13.0 * k as f32,
                theme.ink,
                theme.is_dark(),
            );
        }
        state.gfx.switcher = Some((key, decor::upload(&pm, k)));
    }
    if let Some((_, buffer)) = &state.gfx.switcher {
        out.extend(memory(renderer, pass, buffer, panel.loc, 1.0));
    }
}

/// The password window, and every screen dimmed behind it.
fn prompt_elements(
    state: &mut Nexus,
    renderer: &mut GlesRenderer,
    pass: &Pass,
    si: usize,
    out: &mut Vec<Element>,
) {
    let screen = &state.screens[si];
    let rect = screen.rect();
    let name = screen.name();
    {
        let map = layer_map_for_output(&screen.output);
        if let Some(layer) = map
            .layers()
            .find(|l| state.guard.secure.as_ref() == Some(l.wl_surface()))
            && let Some(geo) = map.layer_geometry(layer)
        {
            let at = pass.phys(rect.loc + geo.loc);
            for e in surface_tree(renderer, layer.wl_surface(), at, pass.s, 1.0) {
                out.push(Element::Flat(Part::Surface(e)));
            }
        }
    }
    out.push(shade(state, pass, format!("dim-{name}"), rect, 0.6));
}

/// A screen darkened by `alpha`.
/// The screen's number, large in its middle, as Settings counts them: by name.
/// Seven bars, so that nothing needs a font.
fn identify_elements(state: &mut Nexus, pass: &Pass, si: usize, out: &mut Vec<Element>) {
    if state.identify.is_none_or(|until| until <= pass.now) {
        return;
    }
    let rect = state.screens[si].rect();
    let name = state.screens[si].name();
    let lower = name.to_lowercase();
    let before = |s: &&crate::state::Screen| s.name().to_lowercase() < lower;
    let number = 1 + state.screens.iter().filter(before).count();
    // Top, upper right, lower right, bottom, lower left, upper left, middle.
    const DIGITS: [u8; 10] = [
        0x3f, 0x06, 0x5b, 0x4f, 0x66, 0x6d, 0x7d, 0x07, 0x7f, 0x6f,
    ];
    const BARS: [(i32, i32, i32, i32); 7] = [
        (0, 0, 6, 1),
        (5, 0, 1, 6),
        (5, 5, 1, 6),
        (0, 10, 6, 1),
        (0, 5, 1, 6),
        (0, 0, 1, 6),
        (0, 5, 6, 1),
    ];
    let unit = (rect.size.h / 36).max(4);
    // A one is only the right hand bars: moved over to stand in the middle.
    let left = if number % 10 == 1 { 11 * unit / 2 } else { 3 * unit };
    let corner = rect.loc + Point::from((rect.size.w / 2 - left, rect.size.h / 2 - 11 * unit / 2));
    let mut part = |state: &mut Nexus, key: String, x, y, w, h, colour: [f32; 4]| {
        let at: Point<i32, Logical> = corner + Point::from((x, y));
        let phys = Rectangle::new(
            pass.phys(at),
            smithay::utils::Size::<i32, Logical>::from((w, h))
                .to_f64()
                .to_physical(pass.s)
                .to_i32_round(),
        );
        out.push(Element::Flat(state.gfx.solid(key, phys, colour)));
    };
    let lit = DIGITS[number % 10];
    for (i, (x, y, w, h)) in BARS.into_iter().enumerate() {
        if lit & (1 << i) != 0 {
            part(
                state,
                format!("number-{name}-{i}"),
                x * unit,
                y * unit,
                w * unit,
                h * unit,
                [1.0, 1.0, 1.0, 1.0],
            );
        }
    }
    part(
        state,
        format!("number-{name}-back"),
        left - 6 * unit,
        -3 * unit,
        12 * unit,
        17 * unit,
        [0.0, 0.0, 0.0, 0.8],
    );
}

fn shade(
    state: &mut Nexus,
    pass: &Pass,
    key: String,
    rect: Rectangle<i32, Logical>,
    alpha: f32,
) -> Element {
    let phys = Rectangle::new(
        pass.phys(rect.loc),
        rect.size.to_f64().to_physical(pass.s).to_i32_round(),
    );
    let key = format!("{key}-{}x{}", phys.size.w, phys.size.h);
    Element::Flat(state.gfx.solid(key, phys, [0.0, 0.0, 0.0, alpha]))
}

fn lock_elements(
    state: &mut Nexus,
    renderer: &mut GlesRenderer,
    pass: &Pass,
    si: usize,
    out: &mut Vec<Element>,
) {
    let screen = &state.screens[si];
    let rect = screen.rect();
    let name = screen.name();
    if let Some(lock) = screen.lock_surface.clone() {
        for e in surface_tree(
            renderer,
            lock.wl_surface(),
            pass.phys(rect.loc),
            pass.s,
            1.0,
        ) {
            out.push(Element::Flat(Part::Surface(e)));
        }
    }
    // A plain screen behind it, and in its place if the lock client dies.
    let phys = Rectangle::new(
        pass.phys(rect.loc),
        rect.size.to_f64().to_physical(pass.s).to_i32_round(),
    );
    let part = state.gfx.solid(
        format!("lock-{name}-{}x{}", phys.size.w, phys.size.h),
        phys,
        state.config.theme.rail.to_f32(),
    );
    out.push(Element::Flat(part));
}

fn cursor_elements(
    state: &mut Nexus,
    renderer: &mut GlesRenderer,
    pass: &Pass,
    out: &mut Vec<Element>,
) {
    let pos = state.pointer_location();
    if let Some(icon) = state
        .dnd_icon
        .clone()
        .filter(smithay::utils::IsAlive::alive)
    {
        let at: Point<i32, Logical> = pos.to_i32_round();
        for e in surface_tree(renderer, &icon, pass.phys(at), pass.s, 1.0) {
            out.insert(0, Element::Flat(Part::Surface(e)));
        }
    }
    match state.cursor.current() {
        CursorImageStatus::Hidden => {}
        CursorImageStatus::Surface(surface) if smithay::utils::IsAlive::alive(&surface) => {
            let hotspot = with_states(&surface, |states| {
                states
                    .data_map
                    .get::<smithay::input::pointer::CursorImageSurfaceData>()
                    .and_then(|d| d.lock().ok().map(|a| a.hotspot))
                    .unwrap_or_default()
            });
            let at: Point<i32, Logical> = pos.to_i32_round::<i32>() - hotspot;
            for e in render_elements_from_surface_tree(
                renderer,
                &surface,
                pass.phys(at),
                pass.s,
                1.0,
                Kind::Cursor,
            ) {
                out.push(Element::Flat(Part::Surface(e)));
            }
        }
        status => {
            let icon = match status {
                CursorImageStatus::Named(icon) => icon,
                _ => Default::default(),
            };
            if let Some(image) = state.cursor.image(icon, pass.s, pass.now) {
                let at = pass.phys(pos.to_i32_round()) - image.hotspot;
                match MemoryRenderBufferRenderElement::from_buffer(
                    renderer,
                    at.to_f64(),
                    &image.buffer,
                    None,
                    Some(Rectangle::from_size(image.src)),
                    Some(image.size),
                    Kind::Cursor,
                ) {
                    Ok(e) => out.push(Element::Flat(Part::Memory(e))),
                    Err(err) => tracing::warn!("pointer upload failed: {err}"),
                }
                if let Some(wait) = image.next {
                    state.turn_cursor(wait);
                }
            }
        }
    }
}

/// Whether another frame is needed to carry an animation on.
pub fn animating(state: &Nexus) -> bool {
    let now = state.now();
    !state.closing.is_empty()
        || state.intro.as_ref().is_some_and(intro::Intro::playing)
        || state.overview.moving(now)
        || state.overview_slides.values().any(|a| !a.is_done(now))
        || state
            .screens
            .iter()
            .any(|s| s.workspaces.position.moving(now))
        || state.snap_hint.is_some_and(|h| !h.is_done(now))
        || state.strip.as_ref().is_some_and(|s| !s.anim.is_done(now))
        || state
            .spotlight
            .is_some_and(|since| now.saturating_sub(since) < spotlight::LENGTH)
        || state.windows.iter().any(|w| {
            w.anim.is_some() || w.geometry_anim.is_some() || (w.mapped && w.hidden.moving(now))
        })
}
