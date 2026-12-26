//! Face unlock, without its camera and its model: both are behind small traits,
//! so that the tests can bring their own. The shipped program is `main.rs`.

pub mod engine;
pub mod frame;
pub mod lamp;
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

/// What a computer has of the recognition model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Installed {
    /// None, as in a build without the files: face unlock is not shown.
    No,
    /// Files that may not be used: face unlock is off and says so.
    Damaged,
    /// Ready, with the name kept in the face data.
    Yes(String),
}

/// Where the model comes from. It is loaded for a look and dropped after it.
pub trait Models: Send + Sync {
    fn installed(&self) -> Installed;
    /// The error is plain words for the journal.
    fn load(&self) -> Result<Box<dyn Model>, String>;
}

/// One camera of this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lens {
    pub name: String,
    /// Which piece of hardware it is; face data is only good with the same one.
    /// Empty when it cannot be used.
    pub id: String,
    /// Infrared, so that a photo does not fool it. The others are only named.
    pub infrared: bool,
}

/// The cameras of this computer.
pub trait Cameras: Send + Sync {
    /// Looked at afresh at each question, always in the same order.
    fn list(&self) -> Vec<Lens>;
    /// The infrared camera `id`.
    fn open(&self, id: &str) -> io::Result<Box<dyn Stream>>;

    fn kind(&self) -> face::Camera {
        match &self.list()[..] {
            [] => face::Camera::None,
            all if all.iter().any(|l| l.infrared) => face::Camera::Infrared,
            _ => face::Camera::Ordinary,
        }
    }

    fn has(&self, id: &str) -> bool {
        self.list().iter().any(|l| l.infrared && l.id == id)
    }
}

/// Pictures as they come, light on and off in turns.
pub trait Stream {
    fn next_frame(&mut self) -> io::Result<Frame>;
}

/// The model of this computer: the files of the package, root's alone.
pub fn installed_models() -> Box<dyn Models> {
    Box::new(model::Folder::new(
        model::FOLDER.into(),
        0,
        [model::DETECTOR, model::RECOGNISER],
        Box::new(model::Tract),
    ))
}
