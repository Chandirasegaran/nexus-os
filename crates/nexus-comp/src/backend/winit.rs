//! Runs the compositor inside a window on another desktop.

use super::Backend;
use crate::{render, state::Nexus};
use shell_core::theme::WALLPAPER;
use smithay::{
    backend::{
        renderer::{ImportDma, damage::OutputDamageTracker, gles::GlesRenderer},
        winit::{self, WinitEvent, WinitGraphicsBackend},
    },
    desktop::layer_map_for_output,
    output::{Mode, Output, PhysicalProperties, Subpixel},
    reexports::{
        calloop::{
            EventLoop,
            timer::{TimeoutAction, Timer},
        },
        winit::{dpi::LogicalSize, window::Window},
    },
    utils::Transform,
};
use std::time::Duration;

pub struct Winit {
    pub graphics: WinitGraphicsBackend<GlesRenderer>,
    damage: OutputDamageTracker,
}

pub fn init(
    event_loop: &EventLoop<'static, Nexus>,
    state: &mut Nexus,
) -> Result<(), Box<dyn std::error::Error>> {
    let attributes = Window::default_attributes()
        .with_inner_size(LogicalSize::new(1280.0, 800.0))
        .with_title("NexusOS");
    let (mut graphics, events) = winit::init_from_attributes::<GlesRenderer>(attributes)?;

    let mode = Mode {
        size: graphics.window_size(),
        refresh: 60_000,
    };
    let output = Output::new(
        "winit".into(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: "NexusOS".into(),
            model: "Nested".into(),
        },
    );
    let _global = output.create_global::<Nexus>(&state.display);
    // GL draws upside down relative to the window.
    output.change_current_state(
        Some(mode),
        Some(Transform::Flipped180),
        None,
        Some((0, 0).into()),
    );
    output.set_preferred(mode);

    let formats = graphics.renderer().dmabuf_formats();
    state.dmabuf_global = Some(
        state
            .dmabuf_state
            .create_global::<Nexus>(&state.display, formats),
    );

    let damage = OutputDamageTracker::from_output(&output);
    state.output = Some(output);
    state.backend = Some(Backend::Winit(Box::new(Winit { graphics, damage })));

    event_loop
        .handle()
        .insert_source(events, |event, _, state: &mut Nexus| match event {
            WinitEvent::Resized { size, .. } => {
                if let Some(output) = state.output.clone() {
                    let mode = Mode {
                        size,
                        refresh: 60_000,
                    };
                    output.change_current_state(Some(mode), None, None, None);
                    output.set_preferred(mode);
                    layer_map_for_output(&output).arrange();
                    state.sync_work_area();
                    state.schedule_redraw();
                }
            }
            WinitEvent::Input(event) => state.input(event),
            WinitEvent::Redraw => redraw(state),
            WinitEvent::CloseRequested => state.loop_signal.stop(),
            WinitEvent::Focus(_) => {}
        })?;

    state.schedule_redraw();
    Ok(())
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
    if changed {
        state.frames += 1;
        send_frames(state);
    } else {
        // Nothing changed: still answer frame callbacks, but a frame later, so
        // a client committing without damage cannot spin us.
        let later = Duration::from_millis(16);
        if let Err(err) = state
            .handle
            .insert_source(Timer::from_duration(later), |_, _, state| {
                send_frames(state);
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
    // Before the first frame there is no current surface to ask.
    let age = if state.frames == 0 {
        0
    } else {
        winit.graphics.buffer_age().unwrap_or(0)
    };
    let damage = {
        let (renderer, mut framebuffer) = winit.graphics.bind()?;
        let elements = render::elements(state, renderer, now);
        let result = winit.damage.render_output(
            renderer,
            &mut framebuffer,
            age,
            &elements,
            WALLPAPER.to_f32(),
        )?;
        let damage = result.damage.cloned();
        render::take_snapshots(state, renderer);
        damage
    };
    match damage {
        Some(damage) => {
            winit.graphics.submit(Some(&damage))?;
            Ok(true)
        }
        None => Ok(false),
    }
}

/// Tell visible clients they may draw their next frame.
fn send_frames(state: &mut Nexus) {
    let Some(output) = state.output.clone() else {
        return;
    };
    let time = state.now();
    for w in state.windows.iter().filter(|w| w.mapped) {
        w.inner
            .send_frame(&output, time, None, |_, _| Some(output.clone()));
    }
    for layer in layer_map_for_output(&output).layers() {
        layer.send_frame(&output, time, None, |_, _| Some(output.clone()));
    }
    if let Err(err) = state.display.flush_clients() {
        tracing::warn!("flush failed: {err}");
    }
}
