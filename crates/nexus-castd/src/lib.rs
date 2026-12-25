//! Casting (docs/casting.md). The protocol parts are here so that the pretend
//! receivers of the tests speak the same code.

pub mod cast2;
pub mod discover;
pub mod http;
pub mod media;
pub mod net;
pub mod upnp;
pub mod wfd;

pub type Result<T> = std::result::Result<T, String>;

/// An error as a short text.
pub fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}
