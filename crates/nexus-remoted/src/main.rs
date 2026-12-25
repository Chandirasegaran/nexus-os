//! The remote desktop server. It runs only while the switch is on.
//!
//! For now it can show a test picture only: the real screen and the keeping of
//! the password wait for their design to be agreed, so there is nothing here
//! that could give this computer away.
//!
//!   nexus-remoted --test-picture ADDRESS:PORT FOLDER
//!
//! with the user name and the password on two lines of standard input.
#![forbid(unsafe_code)]

mod guard;
mod identity;
mod picture;
mod serve;

use std::{io::BufRead as _, net::SocketAddr, path::PathBuf, process::ExitCode};

/// Shorter passwords are refused.
const SHORTEST: usize = 10;

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let (Some("--test-picture"), Some(address), Some(folder), None) = (
        args.next().as_deref(),
        args.next(),
        args.next().map(PathBuf::from),
        args.next(),
    ) else {
        return Err("Remote desktop is not set up on this computer.".into());
    };
    let address: SocketAddr = address.parse().map_err(|_| "not an address")?;
    let mut lines = std::io::stdin().lock().lines();
    let mut line = || {
        lines
            .next()
            .and_then(Result::ok)
            .ok_or("name and password are read from standard input")
    };
    let user = line()?;
    let password = line()?;
    if user.is_empty() || password.chars().count() < SHORTEST {
        return Err("The password needs at least 10 characters.".into());
    }
    let account = serve::Account {
        user,
        nt_hash: serve::nt_hash(&password),
    };
    drop(password);
    let identity = identity::load(&folder, "nexusos")?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    runtime.block_on(async {
        let listener = tokio::net::TcpListener::bind(address)
            .await
            .map_err(|e| e.to_string())?;
        serve::serve(listener, identity, account).await
    })
}

fn main() -> ExitCode {
    // First of all: no other program of this user may read the password's hash
    // out of this one's memory, and no core file may hold it.
    if rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable)
        .is_err()
    {
        eprintln!("nexus-remoted: cannot protect its memory");
        return ExitCode::FAILURE;
    }
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("nexus-remoted: {e}");
            ExitCode::FAILURE
        }
    }
}
