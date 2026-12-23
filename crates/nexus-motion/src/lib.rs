//! Animation for NexusOS.
//!
//! Nothing here reads a clock. Callers pass `now`, a monotonic timestamp
//! measured from any fixed starting point, so results are repeatable and do
//! not depend on frame rate.

mod ease;
mod policy;
mod spring;
mod table;

pub use ease::{CubicBezier, Tween, EASE};
pub use policy::{Motion, Policy};
pub use spring::Spring;
pub use table::{motion, Spec};

#[cfg(test)]
mod tests;
