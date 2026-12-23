//! Prints the in-use list as one JSON line per change, for the tests.
//! With an argument, performs that action (as JSON) and ends.

use nexus_portal::inuse;
use std::io::Write;

fn main() {
    if let Some(json) = std::env::args().nth(1) {
        match serde_json::from_str(&json) {
            Ok(action) => inuse::perform(&action),
            Err(err) => eprintln!("{err}"),
        }
        return;
    }
    inuse::watch(|uses| {
        let mut out = std::io::stdout();
        if let Ok(line) = serde_json::to_string(&uses) {
            let _ = writeln!(out, "{line}");
            let _ = out.flush();
        }
    });
    loop {
        std::thread::park();
    }
}
