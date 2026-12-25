//! Keeps the list of the programs with a tray icon for the whole session. A
//! process of its own, so that neither the shell nor the session can take the
//! list with it.

use std::{os::unix::net::UnixDatagram, process::ExitCode};

fn main() -> ExitCode {
    let connection =
        match nexus_tray::watcher::serve(|| nexus_config::load().settings.tray.show) {
            Ok(connection) => connection,
            Err(err) => {
                eprintln!("nexus-tray-watcher: {err}");
                return ExitCode::FAILURE;
            }
        };
    // The session starts the person's programs once the list is there.
    if let Some(path) = std::env::var_os("NEXUS_NOTIFY_SOCKET")
        && let Ok(socket) = UnixDatagram::unbound()
    {
        let _ = socket.send_to(b"TRAY=1\n", path);
    }
    // Until the bus goes away; the session ends this process.
    let _connection = connection;
    loop {
        std::thread::park();
    }
}
