//! Where frames go and events come from: a window on another desktop, or the
//! real screens.

pub mod drm;
pub mod winit;

use crate::state::Nexus;
use smithay::{
    backend::{allocator::dmabuf::Dmabuf, renderer::ImportDma},
    desktop::{
        layer_map_for_output,
        utils::{OutputPresentationFeedback, send_frames_surface_tree},
    },
    input::pointer::CursorImageStatus,
    reexports::wayland_protocols::wp::presentation_time::server::wp_presentation_feedback,
};

pub enum Backend {
    Winit(Box<winit::Winit>),
    Drm(Box<drm::Drm>),
}

impl Backend {
    pub fn import_dmabuf(&mut self, dmabuf: &Dmabuf) -> bool {
        match self {
            Backend::Winit(w) => w.graphics.renderer().import_dmabuf(dmabuf, None).is_ok(),
            Backend::Drm(d) => d.renderer.import_dmabuf(dmabuf, None).is_ok(),
        }
    }
}

/// Whether this session is the one on the screen, not another console or user.
pub fn in_front(state: &Nexus) -> bool {
    match &state.backend {
        Some(Backend::Drm(d)) => d.active,
        _ => true,
    }
}

/// Every connected monitor, lit or not.
pub fn monitors(state: &Nexus) -> Vec<crate::monitors::Info> {
    match &state.backend {
        Some(Backend::Winit(w)) => w.monitors(state.config.test_hdr.is_some()),
        Some(Backend::Drm(d)) => d.monitors.clone(),
        None => Vec::new(),
    }
}

/// Make the screens match `state.wanted`.
/// The compositor is ending: the screens are left as others expect them.
pub fn shutdown(state: &mut Nexus) {
    if matches!(state.backend, Some(Backend::Drm(_))) {
        drm::shutdown(state);
    }
}

pub fn apply_monitors(state: &mut Nexus) -> Result<(), String> {
    match &state.backend {
        Some(Backend::Winit(_)) => {
            winit::apply(state);
            Ok(())
        }
        Some(Backend::Drm(_)) => drm::apply(state),
        None => Err("no screens to set".into()),
    }
}

/// Draw whatever changed.
pub fn redraw(state: &mut Nexus) {
    state.follow_seam();
    match &state.backend {
        Some(Backend::Winit(w)) => w.graphics.window().request_redraw(),
        Some(Backend::Drm(_)) => drm::redraw(state),
        None => {}
    }
}

/// Tell what is visible on screen `si` that it may draw its next frame.
pub fn send_frames(state: &mut Nexus, si: usize) {
    let time = state.now();
    let overview = state.overview_open() || state.switcher.is_some();
    let Some(screen) = state.screens.get(si) else {
        return;
    };
    let output = screen.output.clone();
    let each = |_: &_, _: &_| Some(output.clone());
    for w in state
        .windows
        .iter()
        .filter(|w| w.screen == screen.name() && (state.visible(w) || (w.mapped && overview)))
    {
        w.inner.send_frame(&output, time, None, each);
    }
    for layer in layer_map_for_output(&output).layers() {
        layer.send_frame(&output, time, None, each);
    }
    if let Some(lock) = &screen.lock_surface {
        send_frames_surface_tree(lock.wl_surface(), &output, time, None, each);
    }
    // Things that are not tied to one screen go with the first.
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
    if let Err(err) = state.display.flush_clients() {
        tracing::warn!("flush failed: {err}");
    }
}

/// The presentation feedback the frame just drawn on screen `si` will answer.
pub fn take_feedback(state: &mut Nexus, si: usize) -> OutputPresentationFeedback {
    let output = state.screens[si].output.clone();
    let overview = state.overview_open() || state.switcher.is_some();
    let mut feedback = OutputPresentationFeedback::new(&output);
    let name = output.name();
    for w in state
        .windows
        .iter()
        .filter(|w| w.screen == name && (state.visible(w) || (w.mapped && overview)))
    {
        w.inner.take_presentation_feedback(
            &mut feedback,
            |_, _| Some(output.clone()),
            |_, _| wp_presentation_feedback::Kind::empty(),
        );
    }
    feedback
}
