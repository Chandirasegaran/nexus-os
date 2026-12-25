//! `nexus-castd`: started by D-Bus when somebody opens the list of screens or
//! casts a file, gone 60 s after the last of both (docs/casting.md).

mod direct;
mod screen;
mod service;
mod session;

use std::process::ExitCode;

/// The tests' switch: only inside a container, where there is no screen to
/// show and no desktop to protect.
pub fn testing() -> bool {
    std::env::var_os("NEXUS_CAST_TEST").is_some() && std::path::Path::new("/.dockerenv").exists()
}

fn main() -> ExitCode {
    match service::serve() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("nexus-castd: {e}");
            ExitCode::FAILURE
        }
    }
}
