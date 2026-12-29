//! NexusOS window manager.
//!
//! The protocol and window logic (`state`, `shell`, `input`, `window`,
//! `render`) is separate from where pixels and events come from (`backend`), so
//! a DRM/udev backend can sit beside the winit one.
//!
//! Parts follow Smithay's example compositors; see `THIRD_PARTY.md`.

mod backend;
mod capture;
mod config;
mod cursor;
mod focus;
mod gestures;
mod handlers;
mod hdr;
mod input;
mod input_touch;
mod ipc;
mod join;
mod layout;
mod lockdown;
mod monitors;
mod numlock;
mod pointer;
mod recorder;
mod remote;
mod render;
mod scale;
mod screencopy;
mod shell;
mod shortcuts;
mod state;
mod stopped;
mod strip;
mod touch;
mod wellbeing;
mod window;
mod wm;
mod workspaces;

use smithay::reexports::{
    calloop::{EventLoop, signals},
    wayland_server::Display,
};
use state::Nexus;

/// Path of a datagram socket to report readiness to, set by `nexus-session`.
const NOTIFY_ENV: &str = "NEXUS_NOTIFY_SOCKET";

pub fn run(command: Vec<String>) -> Result<(), Box<dyn std::error::Error>> {
    let mut event_loop: EventLoop<Nexus> = EventLoop::try_new()?;
    let display: Display<Nexus> = Display::new()?;
    let greeter = command.first().is_some_and(|c| c == "--greeter");
    let mut loaded = config::Config::load();
    if greeter {
        loaded.xwayland = false;
    }
    let mut state = Nexus::new(&event_loop, display, loaded)?;
    state.greeter = greeter;

    // Inside another desktop we get a window; on a bare console, the screens.
    let nested = match std::env::var("NEXUS_BACKEND").as_deref() {
        Ok("winit") => true,
        Ok("drm") => false,
        _ => ["WAYLAND_DISPLAY", "DISPLAY"]
            .iter()
            .any(|v| std::env::var_os(v).is_some()),
    };
    state.nested = nested;
    if !nested {
        // Passwords pass through here: no other program of the user may read
        // this one's memory or steer it.
        let _ = rustix::process::set_dumpable_behavior(
            rustix::process::DumpableBehavior::NotDumpable,
        );
    }
    // The boot picture hands over once per boot; a restart skips it. Set before
    // the screens are switched on, so that their first picture is the splash's.
    if render::intro::wanted(nested) {
        state.intro = Some(render::intro::Intro::new());
        render::intro::give_up_later(&mut state);
    }
    if nested {
        backend::winit::init(&event_loop, &mut state)?;
        state.start_num_lock();
        // The tests watch the screen dim and lock.
        if state.config.test_input {
            state.watch_idle(std::time::Duration::from_secs(1));
        }
    } else {
        // A real screen: the switches that open the desktop to tests stay off,
        // whatever the environment says.
        state.config.test_input = false;
        state.config.test_capture = false;
        state.config.test_hdr = None;
        backend::drm::init(&event_loop, &mut state)?;
        state.watch_idle(std::time::Duration::from_secs(5));
        // Once the keyboards are known.
        state.after(std::time::Duration::from_millis(500), |state| {
            state.start_num_lock();
        });
        if !greeter {
            lockdown::logind::watch(&mut state);
        }
    }

    state.wellbeing_reload();

    let stop = state.loop_signal.clone();
    event_loop.handle().insert_source(
        calloop::signals::Signals::new(&[signals::Signal::SIGINT, signals::Signal::SIGTERM])?,
        move |_, _, _| stop.stop(),
    )?;

    state.log_frames()?;
    tracing::info!(socket = %state.socket_name.to_string_lossy(), "ready");
    if greeter {
        lockdown::greeter::start(&mut state)?;
    } else if state.config.xwayland {
        // The command starts once X11 is ready, so it gets `DISPLAY`.
        state.startup = command;
        if let Err(err) = state.start_xwayland() {
            tracing::warn!("no X11 support: {err}");
            let command = std::mem::take(&mut state.startup);
            state.spawn(&command);
            state.notify_ready();
        }
    } else {
        state.spawn(&command);
        state.notify_ready();
    }

    if !greeter && (!nested || std::env::var_os("NEXUS_ASK").is_some()) {
        state.start_prompter(0);
    }
    if !greeter && (!nested || std::env::var_os("NEXUS_REMOTED").is_some()) {
        state.start_remote();
    }

    event_loop.run(None, &mut state, |state| state.after_dispatch())?;
    state.wellbeing_flush();
    backend::shutdown(&mut state);
    tracing::info!("exiting");
    if state.greeter_failed {
        return Err("the login screen failed".into());
    }
    Ok(())
}
