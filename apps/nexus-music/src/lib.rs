//! Everything of NexusOS Music that is not the window.
#![forbid(unsafe_code)]

pub mod cover;
pub mod error;
pub mod hub;
pub mod library;
pub mod lyrics;
pub mod model;
pub mod mpris;
pub mod notify;
pub mod outputs;
mod pipeline;
pub mod player;
pub mod playlist;
pub mod queue;
pub mod service;
pub mod state;
pub mod tags;
pub mod watch;

#[cfg(test)]
pub(crate) mod testing;
