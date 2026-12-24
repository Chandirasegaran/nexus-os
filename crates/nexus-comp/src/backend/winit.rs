//! Runs the compositor inside a window on another desktop.

use super::Backend;
use crate::{capture, render, screencopy, state::Nexus};
use shell_core::theme::WALLPAPER;
use smithay::{
    backend::{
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
    pub fn monitors(&self) -> Vec<crate::monitors::Info> {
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
    if let Some(Backend::Winit(w)) = &mut state.backend {
        w.damage = OutputDamageTracker::new(size, state.config.scale, FLIP);
    }
    layout_outputs(state, size);
    state.sync_work_area();
    state.schedule_redraw();
}

/// GL draws upside down relative to the window.
const FLIP: Transform = Transform::Flipped180;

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

    let formats = graphics.renderer().dmabuf_formats();
    state.dmabuf_global = Some(
        state
            .dmabuf_state
            .create_global::<Nexus>(&state.display, formats),
    );

    let damage = OutputDamageTracker::new(size, state.config.scale, FLIP);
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
                if let Some(Backend::Winit(w)) = &mut state.backend {
                    w.damage = OutputDamageTracker::new(size, state.config.scale, FLIP);
                }
                layout_outputs(state, size);
                state.sync_work_area();
                state.schedule_redraw();
            }
            WinitEvent::Input(event) => state.input(event),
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

/// Share the window between the outputs, side by side.
fn layout_outputs(state: &mut Nexus, size: Size<i32, Physical>) {
    let n = state.screens.len().max(1) as i32;
    let scale = state.config.scale;
    let each = size.w / n;
    for (i, screen) in state.screens.iter().enumerate() {
        let mode = Mode {
            size: (each, size.h).into(),
            refresh: 60_000,
        };
        let x = (f64::from(i as i32 * each) / scale).round() as i32;
        screen.output.change_current_state(
            Some(mode),
            Some(Transform::Normal),
            Some(Scale::Fractional(scale)),
            Some((x, 0).into()),
        );
        screen.output.set_preferred(mode);
        layer_map_for_output(&screen.output).arrange();
    }
}

fn redraw(state: &mut Nexus) {
    let Some(Backend::Winit(mut winit)) = state.backend.take() else {
        return;
    };
    let now = state.now();
    state.frame_done(now);
    let drawn = draw(state, &mut winit, now);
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
        let mut elements = render::elements(state, renderer, now, None, true);
        render::share_frames(state, &mut elements, None);
        render::warm(state, &mut elements, size);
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
