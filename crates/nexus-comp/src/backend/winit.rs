//! Runs the compositor inside a window on another desktop.

use super::Backend;
use crate::{render, screencopy, state::Nexus};
use shell_core::theme::WALLPAPER;
use smithay::{
    backend::{
        renderer::{ImportDma, damage::OutputDamageTracker, gles::GlesRenderer},
        winit::{self, WinitEvent, WinitGraphicsBackend},
    },
    desktop::{
        layer_map_for_output,
        utils::{OutputPresentationFeedback, send_frames_surface_tree},
    },
    input::pointer::CursorImageStatus,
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
        let _global = output.create_global::<Nexus>(&state.display);
        state.add_screen(output);
    }
    layout_outputs(state, size);

    let formats = graphics.renderer().dmabuf_formats();
    state.dmabuf_global = Some(
        state
            .dmabuf_state
            .create_global::<Nexus>(&state.display, formats),
    );

    let damage = OutputDamageTracker::new(size, state.config.scale, FLIP);
    state.backend = Some(Backend::Winit(Box::new(Winit { graphics, damage })));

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
    if let Some(locker) = state.locker.take() {
        locker.lock();
    }
    if changed {
        state.frames += 1;
        send_frames(state, true);
    } else {
        // Nothing changed: still answer frame callbacks, but a frame later, so
        // a client committing without damage cannot spin us.
        let later = Duration::from_millis(16);
        if let Err(err) = state
            .handle
            .insert_source(Timer::from_duration(later), |_, _, state| {
                send_frames(state, false);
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
        let elements = render::elements(state, renderer, now, None, true);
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
            true
        }
        None => false,
    };
    if !state.screencopies.is_empty() {
        // Offscreen, with the context of the window's renderer.
        let renderer = winit.graphics.renderer();
        screencopy::run(state, renderer);
    }
    Ok(drawn)
}

/// Tell visible clients they may draw their next frame.
fn send_frames(state: &mut Nexus, presented: bool) {
    let time = state.now();
    let clock = state.clock.now();
    let overview = state.overview_open() || state.switcher.is_some();
    for (si, screen) in state.screens.iter().enumerate() {
        let output = screen.output.clone();
        let each = |_: &_, _: &_| Some(output.clone());
        let mut feedback = OutputPresentationFeedback::new(&output);
        for w in state
            .windows
            .iter()
            .filter(|w| w.screen == screen.name() && (state.visible(w) || (w.mapped && overview)))
        {
            w.inner.send_frame(&output, time, None, each);
            w.inner.take_presentation_feedback(
                &mut feedback,
                |_, _| Some(output.clone()),
                |_, _| wp_presentation_feedback::Kind::empty(),
            );
        }
        for layer in layer_map_for_output(&output).layers() {
            layer.send_frame(&output, time, None, each);
        }
        if let Some(lock) = &screen.lock_surface {
            send_frames_surface_tree(lock.wl_surface(), &output, time, None, each);
        }
        if si == 0 {
            if let CursorImageStatus::Surface(surface) = &state.cursor.status {
                send_frames_surface_tree(surface, &output, time, None, each);
            }
            if let Some(icon) = &state.dnd_icon {
                send_frames_surface_tree(icon, &output, time, None, each);
            }
            for x in &state.x_popups {
                if let Some(surface) = smithay::wayland::seat::WaylandFocus::wl_surface(x) {
                    send_frames_surface_tree(&surface, &output, time, None, each);
                }
            }
        }
        if presented {
            feedback.presented(
                clock,
                Refresh::Fixed(Duration::from_micros(16_667)),
                state.frames,
                wp_presentation_feedback::Kind::Vsync,
            );
        }
    }
    if let Err(err) = state.display.flush_clients() {
        tracing::warn!("flush failed: {err}");
    }
}
