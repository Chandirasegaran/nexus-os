//! How many notices came in since the screen locked. Only their number is
//! shown: what they say stays unread.

use iced::{Subscription, futures::StreamExt, stream};
use zbus::{Connection, MessageStream, zvariant::Value};

/// The `replaces_id` of a `Notify` call that is a new notice, not an update.
fn is_new(message: &zbus::Message) -> bool {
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
    message
        .body()
        .deserialize::<Notify<'_>>()
        .is_ok_and(|n| n.1 == 0)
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

pub fn line(count: u32) -> String {
    match count {
        0 => String::new(),
        1 => "1 new message".into(),
        n => format!("{n} new messages"),
    }
}

/// One item for each new notice.
pub fn arrivals() -> Subscription<()> {
    Subscription::run(|| {
        stream::channel(8, async |mut out| {
            if let Ok(mut all) = watch().await {
                while let Some(Ok(message)) = all.next().await {
                    if is_new(&message) {
                        let _ = out.try_send(());
                    }
                }
            }
            std::future::pending::<()>().await
        })
    })
}
