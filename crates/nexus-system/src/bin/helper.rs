//! `nexus-system-helper`: the only part of nexus-system that runs as root.
//!
//! Without arguments it is the D-Bus service. `clean` removes the hotspot's
//! firewall rules (systemd runs it however the service ended), `apply` takes
//! camera and microphone away again where their switches are off, `apply-charge`
//! sets the chosen battery charge limit again.

use std::process::ExitCode;

use nexus_system::daemon;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        [] => daemon::serve(),
        ["clean"] => daemon::clean(),
        ["apply"] => daemon::privacy::apply(),
        ["apply-charge"] => daemon::restore_charge(),
        _ => Err("usage: nexus-system-helper [clean|apply|apply-charge]".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("nexus-system-helper: {e}");
            ExitCode::FAILURE
        }
    }
}
