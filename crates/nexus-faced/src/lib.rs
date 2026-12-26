//! Face unlock, without its camera and its model: both are behind small traits,
//! so that the tests can bring their own. The shipped program is `main.rs`.

pub mod engine;
pub mod frame;
pub mod model;
pub mod server;
pub mod store;
pub mod system;
pub mod v4l2;

pub use frame::Frame;
pub use nexus_auth::face;

use std::io;

/// A face found in a picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Found {
    /// The box, in pixels of the picture.
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// Degrees the head is turned; positive is to the person's left.
    pub yaw: f32,
}

/// Finds faces and turns one into numbers that can be compared.
pub trait Model: Send + Sync {
    /// Kept with the face data: numbers of another model mean nothing.
    fn id(&self) -> String;
    fn detect(&self, picture: &Frame) -> Vec<Found>;
    /// Of length one, or `None` when the face cannot be read.
    fn embed(&self, picture: &Frame, face: &Found) -> Option<Vec<f32>>;
    /// The least likeness (cosine) that counts as the same person.
    fn threshold(&self) -> f32;
}

/// The camera of this computer.
pub trait Cameras: Send + Sync {
    fn kind(&self) -> face::Camera;
    /// Which infrared camera it is; face data is only good with the same one.
    fn id(&self) -> String;
    fn open(&self) -> io::Result<Box<dyn Stream>>;
}

/// Pictures as they come, light on and off in turns.
pub trait Stream {
    fn next_frame(&mut self) -> io::Result<Frame>;
}

/// The recognition model of this computer. There is none yet: the system ships
/// no model file and nothing that runs one, so face unlock stays hidden. See
/// `docs/face-unlock.md`.
pub fn installed_model() -> Option<Box<dyn Model>> {
    model::load(std::path::Path::new("/usr/share/nexus/face"), None)
}
