//! `nexus-comp --greeter`: the login screen is the only program. When it ends,
//! so do we: with success only if it did, which greetd takes as "start the
//! session". A greeter that never appears is a failure too, so that the start
//! script can offer the text login instead of a black screen.

use super::Role;
use crate::state::Nexus;
use std::{
    sync::atomic::{AtomicU8, Ordering},
    time::Duration,
};

/// How long the login screen has to be on a monitor.
const PATIENCE: Duration = Duration::from_secs(25);
static SHOWN: AtomicU8 = AtomicU8::new(0);
/// The greeter has drawn, and a monitor has shown a frame.
pub const DRAWN: u8 = 1;
pub const ON_SCREEN: u8 = 2;

pub fn scale_for(height: u16) -> f64 {
    match height {
        1600.. => 2.0,
        1300.. => 1.5,
        _ => 1.0,
    }
}

pub fn reached(what: u8) {
    SHOWN.fetch_or(what, Ordering::Relaxed);
}

pub fn start(state: &mut Nexus) -> std::io::Result<()> {
    let program = super::own_program(state.nested, "NEXUS_GREETER", "nexus-greeter");
    state.spawn_private(&program, Role::Greeter, |state, _, success| {
        if !success {
            tracing::error!("the login screen failed");
            state.greeter_failed = true;
        }
        state.loop_signal.stop();
    })?;
    // A thread, so that a hung compositor ends too.
    std::thread::spawn(|| {
        std::thread::sleep(PATIENCE);
        if SHOWN.load(Ordering::Relaxed) != DRAWN | ON_SCREEN {
            tracing::error!("no login screen appeared");
            std::process::exit(1);
        }
    });
    Ok(())
}
