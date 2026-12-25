//! The boot picture hands over to the desktop as one shot: the first frame is
//! the splash's last one, then the mark shrinks into the Start button, the
//! wallpaper opens from the middle and the task bar rises.

use super::{Element, Part, Pass, Placement, decor, outline, surface_tree};
use crate::state::Nexus;
use nexus_motion::Policy;
use shell_core::theme::{Color, WALLPAPER};
use smithay::{
    backend::renderer::{
        Color32F,
        element::{Kind, memory::MemoryRenderBuffer, memory::MemoryRenderBufferRenderElement},
        gles::{GlesRenderer, element::PixelShaderElement},
        utils::with_renderer_surface_state,
    },
    desktop::layer_map_for_output,
    reexports::calloop::timer::{TimeoutAction, Timer},
    utils::{Logical, Physical, Point, Rectangle, Size},
    wayland::shell::wlr_layer::Layer,
};
use std::time::Duration;
use tiny_skia::Pixmap;

/// What the task bar is called to the icon rectangles.
pub const START_ICON: &str = "nexus.start";
const LENGTH: Duration = Duration::from_millis(720);
/// How long the splash picture waits for the task bar and the wallpaper. A slow
/// disk or a busy computer needs longer than one would think, and opening onto
/// an empty desktop looks broken; only a shell that never comes gets this far.
const PATIENCE: Duration = Duration::from_secs(12);
/// The part of the mark that should end up this wide, in logical pixels: the
/// width of the ring in the task bar's 34 px Start icon (26.3 of 32 units).
const FINAL_WIDTH: f64 = 28.0;
/// Width of the drawing inside a splash mark 192 pixels wide.
const DRAWN_WIDTH: f64 = 158.0 / 192.0;

/// The splash's background on this computer.
fn background() -> Color {
    let c = nexus_splash::colours::Colours::system().background;
    Color::rgb(u32::from(c.0) << 16 | u32::from(c.1) << 8 | u32::from(c.2))
}

/// The splash's last frame, for a screen `height` pixels high.
fn draw_mark(height: i32) -> Option<Pixmap> {
    use nexus_splash::{colours::Colours, mark};
    let scale = mark::scale_for(height as u32);
    let size = (mark::SIZE as f32 * scale as f32).round() as u32;
    let mut pixmap = Pixmap::new(size, size)?;
    mark::draw(&mut pixmap, (0.0, 0.0), size as f32, 1.0, &Colours::system(), 1.0);
    Some(pixmap)
}

pub struct Intro {
    background: Color,
    /// When the motion began; `None` while the splash picture is held.
    playing: Option<Duration>,
    /// Frames of the motion drawn so far.
    frames: u32,
    waited: bool,
    /// Drawn for the first screen's height.
    mark: Option<MemoryRenderBuffer>,
    mark_height: i32,
    size: (u32, u32),
    circle: Option<(PixelShaderElement, [i32; 3])>,
}

/// Whether this compositor should start with the boot picture: the first one on
/// the real screens since boot.
pub fn wanted(nested: bool) -> bool {
    match std::env::var("NEXUS_INTRO").as_deref() {
        Ok("1") => return true,
        Ok("0") => return false,
        _ => {}
    }
    !nested
        && std::env::var_os("XDG_RUNTIME_DIR").is_some_and(|d| {
            !std::path::Path::new(&d)
                .join("nexus-display-ready")
                .exists()
        })
}

impl Intro {
    pub fn new() -> Self {
        Self {
            background: background(),
            playing: None,
            frames: 0,
            waited: false,
            mark: None,
            mark_height: 0,
            size: (0, 0),
            circle: None,
        }
    }

    /// The mark as the splash draws it on a screen of this height.
    fn size_for(&mut self, height: i32) {
        if self.mark_height != height
            && let Some(p) = draw_mark(height)
        {
            self.size = (p.width(), p.height());
            self.mark = Some(decor::upload(&p, 1));
            self.mark_height = height;
        }
    }

    /// The mark where the splash drew it, on a screen of `mode` pixels.
    fn home(&self, mode: Size<i32, Physical>, s: f64) -> Rectangle<f64, Logical> {
        let (w, h) = (f64::from(self.size.0), f64::from(self.size.1));
        Rectangle::new(
            (
                ((f64::from(mode.w) - w) / 2.0).floor() / s,
                ((f64::from(mode.h) - h) / 2.0).floor() / s,
            )
                .into(),
            (w / s, h / s).into(),
        )
    }

    pub fn playing(&self) -> bool {
        self.playing.is_some()
    }
}

/// What a screen shows from the moment it is switched on, before the first
/// frame of its own: the splash's last picture during the boot, else the
/// wallpaper colour. Never black.
pub fn first_picture(
    state: &mut Nexus,
    renderer: &mut GlesRenderer,
    mode: Size<i32, Physical>,
    s: f64,
) -> (Vec<Element>, Color32F) {
    let Some(intro) = &mut state.intro else {
        return (Vec::new(), WALLPAPER.to_f32().into());
    };
    intro.size_for(mode.h);
    let mark = intro.mark.as_ref().and_then(|mark| {
        let at = intro.home(mode, s).loc.to_physical(s);
        MemoryRenderBufferRenderElement::from_buffer(
            renderer,
            at,
            mark,
            None,
            None,
            None,
            Kind::Unspecified,
        )
        .ok()
    });
    let elements = mark
        .into_iter()
        .map(|e| Element::Flat(Part::Memory(e)))
        .collect();
    (elements, intro.background.to_f32().into())
}

/// Start the motion even if no task bar ever appears.
pub fn give_up_later(state: &mut Nexus) {
    let inserted =
        state
            .handle
            .insert_source(Timer::from_duration(PATIENCE), |_, _, state: &mut Nexus| {
                if let Some(intro) = &mut state.intro {
                    intro.waited = true;
                    state.schedule_redraw();
                }
                TimeoutAction::Drop
            });
    if let Err(err) = inserted {
        tracing::warn!("cannot set a timer: {err}");
        state.intro = None;
    }
}

/// The task bar and the wallpaper have both drawn their first picture.
fn bar_is_up(state: &Nexus) -> bool {
    let up = |layer: Layer| {
        state.screens.iter().any(|screen| {
            layer_map_for_output(&screen.output)
                .layers_on(layer)
                .any(|l| {
                    with_renderer_surface_state(l.wl_surface(), |s| s.buffer().is_some())
                        .unwrap_or(false)
                })
        })
    };
    up(Layer::Top) && up(Layer::Background)
}

fn greeter_is_up(state: &Nexus) -> bool {
    state.screens.iter().any(|screen| {
        layer_map_for_output(&screen.output)
            .layers_on(Layer::Overlay)
            .any(|l| {
                with_renderer_surface_state(l.wl_surface(), |s| s.buffer().is_some())
                    .unwrap_or(false)
            })
    })
}

/// Into the login screen: the mark moves up and fades as the clock and the
/// user appear.
fn greeter_elements(
    state: &mut Nexus,
    renderer: &mut GlesRenderer,
    pass: &Pass,
    si: usize,
    mode: Size<i32, Physical>,
    p: f32,
) -> Vec<Element> {
    let mut out = Vec::new();
    let Some(screen) = state.screens.get(si) else {
        return out;
    };
    let (rect, output) = (screen.rect(), screen.output.clone());
    let Some(intro) = state.intro.as_ref() else {
        return out;
    };
    if let Some(mark) = &intro.mark {
        let mut at = intro.home(mode, pass.s).loc;
        at.y -= f64::from(rect.size.h) * 0.2 * f64::from(p);
        if let Ok(e) = MemoryRenderBufferRenderElement::from_buffer(
            renderer,
            at.to_physical(pass.s),
            mark,
            Some(1.0 - p),
            None,
            None,
            Kind::Unspecified,
        ) {
            out.push(Element::Flat(Part::Memory(e)));
        }
    }
    let background = intro.background;
    if intro.playing() {
        let map = layer_map_for_output(&output);
        for layer in map.layers_on(Layer::Overlay) {
            let Some(geo) = map.layer_geometry(layer) else {
                continue;
            };
            let at = Rectangle::new(rect.loc + geo.loc, geo.size).to_f64();
            let place = Placement {
                from: at.to_i32_round(),
                to: at,
                alpha: p,
            };
            for e in surface_tree(renderer, layer.wl_surface(), pass.phys(at.loc.to_i32_round()), pass.s, 1.0) {
                out.push(pass.wrap(Part::Surface(e), &place));
            }
        }
    }
    out.push(Element::Flat(state.gfx.solid(
        format!("splash-{si}-{}x{}", mode.w, mode.h),
        Rectangle::new((0, 0).into(), mode),
        background.to_f32(),
    )));
    out
}

/// The frame of screen `si` while the intro runs, or `None` once it is over.
pub(super) fn elements(
    state: &mut Nexus,
    renderer: &mut GlesRenderer,
    now: Duration,
    si: usize,
) -> Option<Vec<Element>> {
    let up = if state.greeter {
        greeter_is_up(state)
    } else {
        bar_is_up(state)
    };
    let ready = state.intro.as_ref()?.waited || up;
    let policy = state.config.motion;
    let intro = state.intro.as_mut()?;
    if ready && intro.playing.is_none() {
        // Reduced motion goes straight to the desktop.
        if policy != Policy::Full {
            state.intro = None;
            return None;
        }
        intro.playing = Some(now);
        tracing::info!("boot animation");
    }
    let t = intro.playing.map_or(0.0, |from| {
        now.saturating_sub(from).as_secs_f64() / LENGTH.as_secs_f64()
    });
    if t >= 1.0 {
        tracing::info!(frames = intro.frames, "boot animation done");
        state.intro = None;
        return None;
    }
    if intro.playing.is_some() && si == 0 {
        intro.frames += 1;
    }
    // Ease in and out.
    let p = if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    };

    let screen = state.screens.get(si)?;
    let rect = screen.rect();
    let s = screen.output.current_scale().fractional_scale();
    let mode = screen
        .output
        .current_transform()
        .transform_size(screen.output.current_mode()?.size);
    let shaders = state.gfx.shaders(renderer);
    let pass = Pass {
        now,
        s,
        origin: rect.loc,
        shaders,
        linear: state.gfx.linear.then(|| state.hdr.decode()),
    };
    let mut out = Vec::new();

    state.intro.as_mut()?.size_for(mode.h);
    if state.greeter {
        return Some(greeter_elements(state, renderer, &pass, si, mode, p as f32));
    }
    let splash = state.intro.as_ref()?.background;

    // The mark: where the splash drew it, on its way to the Start button.
    let start = state.icon_rects.get(START_ICON).copied();
    let intro = state.intro.as_mut()?;
    if let Some(mark) = &intro.mark
        && (si == 0 || t < 0.5)
    {
        let (w, h) = (f64::from(intro.size.0), f64::from(intro.size.1));
        let from = intro.home(mode, s);
        let k = FINAL_WIDTH / (DRAWN_WIDTH * w);
        let end_size = (w * k, h * k);
        let centre = start.map_or_else(
            || (f64::from(rect.size.w) / 2.0, f64::from(rect.size.h) - 30.0),
            |r| {
                (
                    f64::from(r.loc.x - rect.loc.x) + f64::from(r.size.w) / 2.0,
                    f64::from(r.loc.y - rect.loc.y) + f64::from(r.size.h) / 2.0,
                )
            },
        );
        let to = Rectangle::<f64, Logical>::new(
            (centre.0 - end_size.0 / 2.0, centre.1 - end_size.1 / 2.0).into(),
            end_size.into(),
        );
        let lerp = |a: f64, b: f64| a + (b - a) * p;
        let at =
            Point::<f64, Logical>::from((lerp(from.loc.x, to.loc.x), lerp(from.loc.y, to.loc.y)));
        let size = Size::<i32, Logical>::from((
            lerp(from.size.w, to.size.w).round().max(1.0) as i32,
            lerp(from.size.h, to.size.h).round().max(1.0) as i32,
        ));
        let alpha = ((1.0 - p) * 4.0).min(1.0) as f32;
        if let Ok(e) = MemoryRenderBufferRenderElement::from_buffer(
            renderer,
            at.to_physical(s),
            mark,
            Some(alpha),
            // The whole picture; without this a smaller size would crop it.
            Some(Rectangle::from_size((w, h).into())),
            Some(size),
            Kind::Unspecified,
        ) {
            out.push(Element::Flat(Part::Memory(e)));
        }
    }

    if intro.playing.is_some() {
        // The task bar rises from below, the top bar comes down.
        let output = state.screens.get(si)?.output.clone();
        let map = layer_map_for_output(&output);
        for layer in map.layers_on(Layer::Top) {
            let Some(geo) = map.layer_geometry(layer) else {
                continue;
            };
            let from = Rectangle::new(rect.loc + geo.loc, geo.size);
            let mut to = from.to_f64();
            to.loc.y += if geo.loc.y < rect.size.h / 2 {
                -f64::from(geo.loc.y + geo.size.h) * (1.0 - p)
            } else {
                f64::from(rect.size.h - geo.loc.y) * (1.0 - p)
            };
            let place = Placement {
                from,
                to,
                alpha: 1.0,
            };
            for e in surface_tree(renderer, layer.wl_surface(), pass.phys(from.loc), s, 1.0) {
                out.push(pass.wrap(Part::Surface(e), &place));
            }
        }
        // The wallpaper opens as a growing disc: everything outside it is
        // still the splash, a ring from the disc's edge past the corners.
        let reach = f64::from(rect.size.w).hypot(f64::from(rect.size.h)) / 2.0 + 2.0;
        let r = reach * p;
        let around = Rectangle::new(
            rect.loc + Point::from((rect.size.w / 2, rect.size.h / 2))
                - Point::from((reach.ceil() as i32, reach.ceil() as i32)),
            (reach.ceil() as i32 * 2, reach.ceil() as i32 * 2).into(),
        );
        let intro = state.intro.as_mut()?;
        if let Some(e) = outline(
            &mut intro.circle,
            &pass,
            around,
            splash,
            1.0,
            reach.ceil(),
            (reach - r).max(1.0),
            1.0,
        ) {
            out.push(Element::Flat(Part::Shader(e)));
        }
        // And the wallpaper itself, under it.
        for layer in map.layers_on(Layer::Background) {
            let Some(geo) = map.layer_geometry(layer) else {
                continue;
            };
            let at = pass.phys(rect.loc + geo.loc);
            for e in surface_tree(renderer, layer.wl_surface(), at, s, 1.0) {
                out.push(Element::Flat(Part::Surface(e)));
            }
        }
        drop(map);
        let phys = Rectangle::new((0, 0).into(), mode);
        out.push(Element::Flat(state.gfx.solid(
            format!("under-{si}-{}x{}", mode.w, mode.h),
            phys,
            WALLPAPER.to_f32(),
        )));
        return Some(out);
    }

    let phys = Rectangle::new((0, 0).into(), mode);
    let part = state.gfx.solid(
        format!("splash-{si}-{}x{}", mode.w, mode.h),
        phys,
        splash.to_f32(),
    );
    out.push(Element::Flat(part));
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mark_fills_its_picture() {
        for (height, size) in [(800, 192), (2160, 384)] {
            let mark = draw_mark(height).unwrap();
            assert_eq!(mark.width(), size);
            let columns: Vec<u32> = (0..size)
                .filter(|&x| (0..size).any(|y| mark.pixel(x, y).unwrap().alpha() > 128))
                .collect();
            let drawn = f64::from(columns.last().unwrap() - columns[0] + 1);
            let want = f64::from(size) * DRAWN_WIDTH;
            assert!((drawn - want).abs() < 4.0, "{drawn} of {want} pixels wide");
        }
    }
}
