//! The connection to the compositor.

use crate::ext::{self, Ext};
use nexus_ipc::{Client, Event, Reply, Request};
use std::{io, thread};

/// Send one request. Failures are reported and otherwise ignored.
pub fn send(request: &Request) {
    match Client::connect().and_then(|mut c| c.request(request)) {
        Ok(Reply::Error { message }) => eprintln!("nexus-shell: compositor: {message}"),
        Ok(_) => {}
        Err(err) => eprintln!("nexus-shell: cannot reach the compositor: {err}"),
    }
}

/// Send one request and hear whether it was done.
pub fn request(request: &Request) -> Result<(), String> {
    match Client::connect().and_then(|mut c| c.request(request)) {
        Ok(Reply::Error { message }) => Err(message),
        Ok(_) => Ok(()),
        Err(err) => Err(err.to_string()),
    }
}

/// Whether Shift is held: a bar does not have the keyboard to know itself.
pub fn shift_held() -> bool {
    matches!(
        Client::connect().and_then(|mut c| c.request(&Request::Stats)),
        Ok(Reply::Stats { stats }) if stats.shift
    )
}

/// A pass that lets another program's window come to the front once.
pub fn pass() -> Option<String> {
    match Client::connect().and_then(|mut c| c.request(&Request::Pass)) {
        Ok(Reply::Pass { token }) => Some(token),
        _ => None,
    }
}

/// What is on the screens now.
pub fn outputs() -> Vec<nexus_ipc::OutputInfo> {
    match Client::connect().and_then(|mut c| c.request(&Request::Outputs)) {
        Ok(Reply::Outputs { outputs }) => outputs,
        _ => Vec::new(),
    }
}

fn listen() -> io::Result<()> {
    let mut client = Client::connect()?;
    client.send(&Request::Subscribe)?;
    // The state now; changes follow as events.
    let mut snapshot = Client::connect()?;
    if let Reply::Outputs { outputs } = snapshot.request(&Request::Outputs)? {
        ext::send(Ext::Compositor(Event::Outputs { outputs }));
    }
    if let Reply::Windows { windows } = snapshot.request(&Request::Windows)? {
        ext::send(Ext::Compositor(Event::Windows { windows }));
    }
    if let Reply::Remote { from } = snapshot.request(&Request::Remote)? {
        ext::send(Ext::Compositor(Event::Remote { from }));
    }
    if let Reply::Stats { stats } = snapshot.request(&Request::Stats)? {
        ext::send(Ext::Layout(stats.layout));
    }
    while let Some(line) = client.line()? {
        // The first line is the reply to `Subscribe`, not an event.
        if let Ok(event) = serde_json::from_str::<Event>(&line) {
            ext::send(Ext::Compositor(event));
        }
    }
    Ok(())
}

/// Windows and outputs as they change. Nothing polls.
pub fn start() {
    thread::spawn(|| {
        if let Err(err) = listen() {
            eprintln!("nexus-shell: no window list: {err}");
        }
    });
}
