//! NexusOS window manager.
//!
//! The protocol and window logic (`state`, `shell`, `input`, `window`,
//! `render`) is separate from where pixels and events come from (`backend`), so
//! a DRM/udev backend can sit beside the winit one.
//!
//! Parts follow Smithay's example compositors; see `THIRD_PARTY.md`.

mod backend;
mod config;
mod cursor;
mod focus;
mod gestures;
mod handlers;
mod input;
mod ipc;
mod layout;
mod pointer;
mod render;
mod screencopy;
mod shell;
mod shortcuts;
mod state;
mod window;
mod wm;
mod workspaces;

use smithay::reexports::{
    calloop::{EventLoop, signals},
    wayland_server::Display,
};
use state::Nexus;

pub fn run(command: Vec<String>) -> Result<(), Box<dyn std::error::Error>> {
    let mut event_loop: EventLoop<Nexus> = EventLoop::try_new()?;
    let display: Display<Nexus> = Display::new()?;
    let mut state = Nexus::new(&event_loop, display, config::Config::load())?;

    backend::winit::init(&event_loop, &mut state)?;

    let stop = state.loop_signal.clone();
    event_loop.handle().insert_source(
        calloop::signals::Signals::new(&[signals::Signal::SIGINT, signals::Signal::SIGTERM])?,
        move |_, _, _| stop.stop(),
    )?;

    state.log_frames()?;
    tracing::info!(socket = %state.socket_name.to_string_lossy(), "ready");
    if state.config.xwayland {
        // The command starts once X11 is ready, so it gets `DISPLAY`.
        state.startup = command;
        if let Err(err) = state.start_xwayland() {
            tracing::warn!("no X11 support: {err}");
            let command = std::mem::take(&mut state.startup);
            state.spawn(&command);
        }
    } else {
        state.spawn(&command);
    }

    event_loop.run(None, &mut state, |state| state.after_dispatch())?;
    tracing::info!("exiting");
    Ok(())
}
