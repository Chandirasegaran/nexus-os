//! Where frames go and events come from. Phase 1 adds a DRM/udev variant.

pub mod winit;

use smithay::backend::{allocator::dmabuf::Dmabuf, renderer::ImportDma};

pub enum Backend {
    Winit(Box<winit::Winit>),
}

impl Backend {
    pub fn request_redraw(&self) {
        match self {
            Backend::Winit(w) => w.graphics.window().request_redraw(),
        }
    }

    pub fn import_dmabuf(&mut self, dmabuf: &Dmabuf) -> bool {
        match self {
            Backend::Winit(w) => w.graphics.renderer().import_dmabuf(dmabuf, None).is_ok(),
        }
    }
}
