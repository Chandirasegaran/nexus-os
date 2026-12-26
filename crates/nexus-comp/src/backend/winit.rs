//! Runs the compositor inside a window on another desktop.

use super::Backend;
use crate::{capture, hdr, remote, render, screencopy, state::Nexus};
use shell_core::theme::WALLPAPER;
use smithay::{
    backend::{
        input::InputEvent,
        renderer::{ImportDma, damage::OutputDamageTracker, gles::GlesRenderer},
        winit::{self, WinitEvent, WinitGraphicsBackend},
    },
    desktop::layer_map_for_output,
    output::{Mode, Output, PhysicalProperties, Scale, Subpixel},
    reexports::{
        calloop::{
            EventLoop,
            timer::{TimeoutAction, Timer},
        },
        wayland_protocols::wp::presentation_time::server::wp_presentation_feedback,
        winit::{dpi::LogicalSize, window::Window},
    },
    utils::{Physical, Size, Transform},
    wayland::presentation::Refresh,
};
use std::time::Duration;

pub struct Winit {
    pub graphics: WinitGraphicsBackend<GlesRenderer>,
    damage: OutputDamageTracker,
    /// The nested "monitors", lit or not.
    outputs: Vec<Output>,
    /// The age of the window's back buffer, asked after each swap: later the
    /// context may be elsewhere (a capture draws offscreen), and only the
    /// current surface can be asked.
    age: usize,
}

impl Winit {
    pub fn monitors(&self, hdr: bool) -> Vec<crate::monitors::Info> {
        self.outputs
            .iter()
            .map(|o| {
                let properties = o.physical_properties();
                let mode = o.current_mode().map(|m| nexus_ipc::Mode {
                    width: m.size.w,
                    height: m.size.h,
                    refresh: m.refresh,
                });
                crate::monitors::Info {
                    name: o.name(),
                    make: properties.make,
                    model: properties.model,
                    serial: String::new(),
                    modes: mode.into_iter().collect(),
                    mode,
                    colour: crate::hdr::edid::Colour {
                        pq: hdr,
                        ..Default::default()
                    },
                    hdr_refusal: (!hdr).then_some("This monitor does not report HDR."),
                }
            })
            .collect()
    }
}

/// Turn nested screens off and on as asked. A copy is simply not drawn.
pub fn apply(state: &mut Nexus) {
    let Some(Backend::Winit(winit)) = &state.backend else {
        return;
    };
    let outputs = winit.outputs.clone();
    let size = winit.graphics.window_size();
    let names: Vec<String> = outputs.iter().map(Output::name).collect();
    let roles = crate::monitors::roles(&names, &state.wanted);
    let shown = |state: &Nexus, name: &str| state.screens.iter().any(|s| s.name() == name);
    // Light first, so that windows always have somewhere to go.
    for (output, role) in outputs.iter().zip(&roles) {
        if *role == crate::monitors::Role::Desktop && !shown(state, &output.name()) {
            let global = output.create_global::<Nexus>(&state.display);
            state.attach_screen(output.clone(), global);
        }
    }
    for (name, role) in names.iter().zip(&roles) {
        if *role != crate::monitors::Role::Desktop && shown(state, name) {
            state.detach_screen(name);
        }
    }
    layout_outputs(state, size);
    let damage = damage_tracker(state, size);
    if let Some(Backend::Winit(w)) = &mut state.backend {
        w.damage = damage;
    }
    light_hdr(state, &names);
    state.arrange_screens();
    state.schedule_redraw();
}

/// The nested monitors have no link to set up: HDR is only the drawing.
fn light_hdr(state: &mut Nexus, names: &[String]) {
    if state.config.test_hdr.is_none() {
        return;
    }
    for name in names {
        match state.hdr_wanted(name) {
            Some(nits) => state.hdr.on.insert(name.clone(), nits),
            None => state.hdr.on.remove(name),
        };
    }
    hdr::protocol::changed(state);
}

/// GL draws upside down relative to the window.
const FLIP: Transform = Transform::Flipped180;

fn damage_tracker(state: &Nexus, size: Size<i32, Physical>) -> OutputDamageTracker {
    if state.screens.len() == 1 {
        let transform = state.screens[0].output.current_transform();
        OutputDamageTracker::new(size, state.config.scale, transform.invert() + FLIP)
    } else {
        OutputDamageTracker::new(size, state.config.scale, FLIP)
    }
}

pub fn init(
    event_loop: &EventLoop<'static, Nexus>,
    state: &mut Nexus,
) -> Result<(), Box<dyn std::error::Error>> {
    let attributes = Window::default_attributes()
        .with_inner_size(LogicalSize::new(1280.0, 800.0))
        .with_title("NexusOS");
    let (mut graphics, events) = winit::init_from_attributes::<GlesRenderer>(attributes)?;
    // We draw the pointer ourselves.
    graphics.window().set_cursor_visible(false);
    if state.config.test_input {
        state.seat.add_touch();
    }

    let size = graphics.window_size();
    let mut outputs = Vec::new();
    for i in 0..state.config.outputs {
        let name = if i == 0 {
            "winit".to_owned()
        } else {
            format!("winit-{}", i + 1)
        };
        let output = Output::new(
            name,
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: "NexusOS".into(),
                model: "Nested".into(),
            },
        );
        let global = output.create_global::<Nexus>(&state.display);
        state.add_screen(output.clone());
        if let Some(screen) = state.screens.last_mut() {
            screen.global = Some(global);
        }
        outputs.push(output);
    }
    layout_outputs(state, size);
    let names: Vec<String> = outputs.iter().map(Output::name).collect();
    light_hdr(state, &names);

    let formats = graphics.renderer().dmabuf_formats();
    state.dmabuf_global = Some(
        state
            .dmabuf_state
            .create_global::<Nexus>(&state.display, formats),
    );

    let damage = damage_tracker(state, size);
    state.backend = Some(Backend::Winit(Box::new(Winit {
        graphics,
        damage,
        outputs,
        age: 0,
    })));

    event_loop
        .handle()
        .insert_source(events, |event, _, state: &mut Nexus| match event {
            WinitEvent::Resized { size, .. } => {
                layout_outputs(state, size);
                let damage = damage_tracker(state, size);
                if let Some(Backend::Winit(w)) = &mut state.backend {
                    w.damage = damage;
                }
                state.arrange_screens();
                state.schedule_redraw();
            }
            WinitEvent::Input(event) => {
                let is_touch = matches!(
                    event,
                    InputEvent::TouchDown { .. }
                        | InputEvent::TouchMotion { .. }
                        | InputEvent::TouchUp { .. }
                );
                if is_touch && state.seat.get_touch().is_none() {
                    state.seat.add_touch();
                }
                state.input(event);
                if is_touch {
                    state.touch_frame();
                }
            }
            WinitEvent::Redraw => redraw(state),
            WinitEvent::CloseRequested => state.loop_signal.stop(),
            WinitEvent::Focus(focused) => {
                if !focused {
                    // Releases that happen elsewhere never reach us.
                    state.win_tap.cancel();
                    state.held_keys.clear();
                    state.switcher = None;
                }
            }
        })?;

    state.schedule_redraw();
    Ok(())
}

/// Take over a changed size of the interface.
pub fn reload(state: &mut Nexus) {
    let Some(Backend::Winit(w)) = &state.backend else {
        return;
    };
    let size = w.graphics.window_size();
    layout_outputs(state, size);
    let damage = damage_tracker(state, size);
    if let Some(Backend::Winit(w)) = &mut state.backend {
        w.damage = damage;
    }
    state.arrange_screens();
    state.schedule_redraw();
}

/// Share the window between the outputs, side by side.
fn layout_outputs(state: &mut Nexus, size: Size<i32, Physical>) {
    let n = state.screens.len().max(1) as i32;
    let each = size.w / n;
    let mut x = 0;
    for screen in &state.screens {
        let name = screen.name();
        let transform = state.transform_of(&name);
        let mode = Mode {
            size: (each, size.h).into(),
            refresh: 60_000,
        };
        screen.output.change_current_state(
            Some(mode),
            Some(transform),
            Some(Scale::Fractional(state.config.scale)),
            Some((x, 0).into()),
        );
        screen.output.set_preferred(mode);
        x += screen.rect().size.w;
        layer_map_for_output(&screen.output).arrange();
    }
}

fn redraw(state: &mut Nexus) {
    let Some(Backend::Winit(mut winit)) = state.backend.take() else {
        return;
    };
    let now = state.now();
    state.frame_done(now);
    let started = std::time::Instant::now();
    let drawn = draw(state, &mut winit, now);
    if state.config.debug_frames {
        tracing::debug!(us = started.elapsed().as_micros(), "frame drawn");
    }
    state.backend = Some(Backend::Winit(winit));

    let changed = match drawn {
        Ok(changed) => changed,
        Err(err) => {
            tracing::error!("render failed: {err}");
            false
        }
    };
    // Nothing of any client is on screen any more.
    let shown = (0..state.screens.len())
        .map(|si| state.lock_frame(si).cover)
        .min()
        .unwrap_or_default();
    state.lock_shown(shown);
    if changed {
        state.frames += 1;
        present(state);
    } else {
        // Nothing changed: still answer frame callbacks, but a frame later, so
        // a client committing without damage cannot spin us.
        let later = Duration::from_millis(16);
        if let Err(err) = state
            .handle
            .insert_source(Timer::from_duration(later), |_, _, state| {
                for si in 0..state.screens.len() {
                    super::send_frames(state, si);
                }
                TimeoutAction::Drop
            })
        {
            tracing::error!("cannot schedule frame callbacks: {err}");
        }
    }
    if render::animating(state) {
        state.schedule_redraw();
    }
}

/// Returns whether anything on screen changed.
fn draw(
    state: &mut Nexus,
    winit: &mut Winit,
    now: Duration,
) -> Result<bool, Box<dyn std::error::Error>> {
    let age = winit.age;
    let size = winit.graphics.window_size();
    let damage = {
        let (renderer, mut framebuffer) = winit.graphics.bind()?;
        let warm_size = if state.screens.len() == 1 {
            state.screens[0]
                .output
                .current_transform()
                .transform_size(size)
        } else {
            size
        };
        let build = |state: &mut Nexus, renderer: &mut GlesRenderer| {
            let mut elements = render::elements(state, renderer, now, None, true);
            render::share_frames(state, &mut elements, None);
            render::warm(state, &mut elements, warm_size);
            elements
        };
        // The one window shows all screens: it is HDR when the first is.
        let name = state.screens.first().map(|s| s.name()).unwrap_or_default();
        let elements = match state.hdr.sdr(&name) {
            Some(sdr) => vec![hdr::for_monitor(
                state,
                renderer,
                &name,
                warm_size,
                state.config.scale,
                sdr,
                WALLPAPER.to_f32().into(),
                build,
            )?],
            None if hdr::needs_linear(state, &name) => {
                state.hdr.drop_canvas(&name);
                let look = hdr::render::Look {
                    size: warm_size,
                    scale: state.config.scale,
                    transform: Transform::Normal,
                    sdr: hdr::color::SDR_NITS.2 as f32,
                    clear: WALLPAPER.to_f32().into(),
                    grey: render::grey_white(state),
                };
                vec![hdr::for_screenshot(
                    state, renderer, &mut None, look, build,
                )?]
            }
            None if state.grey => {
                state.hdr.drop_canvas(&name);
                let elements = build(state, renderer);
                let scale = state.config.scale;
                vec![render::grey_frame(
                    state, renderer, &name, warm_size, scale, &elements,
                )?]
            }
            None => {
                state.hdr.drop_canvas(&name);
                build(state, renderer)
            }
        };
        let result = winit.damage.render_output(
            renderer,
            &mut framebuffer,
            age,
            &elements,
            WALLPAPER.to_f32(),
        )?;
        let damage = result.damage.cloned();
        render::snapshot::take(state, renderer);
        damage
    };
    let drawn = match damage {
        Some(damage) => {
            winit.graphics.submit(Some(&damage))?;
            winit.age = winit.graphics.buffer_age().unwrap_or(0);
            true
        }
        None => false,
    };
    remote::run(state, winit.graphics.renderer());
    if !state.screencopies.is_empty() {
        // Offscreen, with the context of the window's renderer.
        let renderer = winit.graphics.renderer();
        screencopy::run(state, renderer);
    }
    if !state.captures.is_empty() {
        capture::run(state, winit.graphics.renderer());
    }
    Ok(drawn)
}

/// Frame callbacks and presentation feedback; the window system has no vblank
/// to wait for.
fn present(state: &mut Nexus) {
    let clock = state.clock.now();
    for si in 0..state.screens.len() {
        super::take_feedback(state, si).presented(
            clock,
            Refresh::Fixed(Duration::from_micros(16_667)),
            state.frames,
            wp_presentation_feedback::Kind::Vsync,
        );
        super::send_frames(state, si);
    }
}
