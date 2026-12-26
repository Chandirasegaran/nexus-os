//! The computer woke from sleep: logind says so.

use iced::{Subscription, futures::Stream, futures::StreamExt};
use zbus::{Connection, MatchRule, MessageStream, message::Type};

async fn signals() -> zbus::Result<MessageStream> {
    let connection = Connection::system().await?;
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender("org.freedesktop.login1")?
        .interface("org.freedesktop.login1.Manager")?
        .member("PrepareForSleep")?
        .build();
    MessageStream::for_match_rule(rule, &connection, None).await
}

fn stream() -> impl Stream<Item = ()> {
    iced::futures::stream::once(signals())
        .filter_map(async |s| s.ok())
        .flatten()
        // `false` is after sleep, `true` before it.
        .filter_map(async |m| {
            (!m.ok()?.body().deserialize::<bool>().ok()?).then_some(())
        })
}

pub fn woke() -> Subscription<()> {
    Subscription::run(stream)
}
