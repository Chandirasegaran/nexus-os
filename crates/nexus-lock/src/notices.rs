//! The notices that come in while the screen is locked. Their number and the
//! programs they come from are shown; what they say only if the user's setting
//! allows it, and then cut to one plain line.

use iced::{Subscription, futures::StreamExt, stream};
use nexus_auth::ui::plain;
use zbus::{Connection, MessageStream, zvariant::Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// The program, as it names itself or its icon.
    pub from: String,
    pub line: String,
}

/// A `Notify` call that is a new notice, not an update of one.
fn new(message: &zbus::Message) -> Option<Notice> {
    type Notify<'a> = (
        &'a str,
        u32,
        &'a str,
        &'a str,
        &'a str,
        Vec<&'a str>,
        std::collections::HashMap<&'a str, Value<'a>>,
        i32,
    );
    let body = message.body();
    let (app, replaces, icon, summary, words, ..) = body.deserialize::<Notify<'_>>().ok()?;
    if replaces != 0 {
        return None;
    }
    let from = if icon.is_empty() || icon.contains('/') { app } else { icon };
    let line = if words.is_empty() {
        summary.to_owned()
    } else {
        format!("{summary}: {words}")
    };
    Some(Notice {
        from: plain(from),
        line: plain(&line),
    })
}

async fn watch() -> zbus::Result<MessageStream> {
    let connection = Connection::session().await?;
    let rule = "type='method_call',interface='org.freedesktop.Notifications',member='Notify'";
    connection
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus.Monitoring"),
            "BecomeMonitor",
            &(vec![rule], 0u32),
        )
        .await?;
    Ok(MessageStream::from(connection))
}

/// One item for each new notice.
pub fn arrivals() -> Subscription<Notice> {
    Subscription::run(|| {
        stream::channel(8, async |mut out| {
            if let Ok(mut all) = watch().await {
                while let Some(Ok(message)) = all.next().await {
                    if let Some(notice) = new(&message) {
                        let _ = out.try_send(notice);
                    }
                }
            }
            std::future::pending::<()>().await
        })
    })
}
