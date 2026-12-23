//! The connection to the compositor.

use iced::futures::{SinkExt, Stream, StreamExt, channel::mpsc};
use nexus_ipc::{Client, Event, Request};
use std::{io, thread};

/// Send one request. Failures are reported and otherwise ignored.
pub fn send(request: &Request) {
    if let Err(err) = Client::connect().and_then(|mut c| c.request(request)) {
        eprintln!("nexus-shell: cannot reach the compositor: {err}");
    }
}

fn listen(out: &mpsc::UnboundedSender<Event>) -> io::Result<()> {
    let mut client = Client::connect()?;
    client.send(&Request::Subscribe)?;
    // The state now; changes follow as events.
    let mut snapshot = Client::connect()?;
    if let nexus_ipc::Reply::Outputs { outputs } = snapshot.request(&Request::Outputs)? {
        let _ = out.unbounded_send(Event::Outputs { outputs });
    }
    if let nexus_ipc::Reply::Windows { windows } = snapshot.request(&Request::Windows)? {
        let _ = out.unbounded_send(Event::Windows { windows });
    }
    while let Some(line) = client.line()? {
        // The first line is the reply to `Subscribe`, not an event.
        if let Ok(event) = serde_json::from_str::<Event>(&line)
            && out.unbounded_send(event).is_err()
        {
            break;
        }
    }
    Ok(())
}

/// Windows and outputs as they change. Nothing polls.
pub fn events() -> impl Stream<Item = Event> {
    iced::stream::channel(16, async |mut out| {
        let (tx, mut rx) = mpsc::unbounded();
        thread::spawn(move || {
            if let Err(err) = listen(&tx) {
                eprintln!("nexus-shell: no window list: {err}");
            }
        });
        while let Some(event) = rx.next().await {
            if out.send(event).await.is_err() {
                break;
            }
        }
    })
}
