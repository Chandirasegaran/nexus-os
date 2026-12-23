//! `org.freedesktop.impl.portal.Access`: a yes or no, asked in our window.

use crate::frontend::{self, CANCELLED, FAILED, OK, Options, Results};
use nexus_portal::{Answer, Question, asker};
use zbus::{ObjectServer, message::Header, zvariant::ObjectPath};

pub struct Access;

#[zbus::interface(name = "org.freedesktop.impl.portal.Access")]
impl Access {
    #[allow(clippy::too_many_arguments)]
    async fn access_dialog(
        &self,
        handle: ObjectPath<'_>,
        app_id: &str,
        _parent_window: &str,
        title: &str,
        subtitle: &str,
        body: &str,
        options: Options<'_>,
        #[zbus(object_server)] server: &ObjectServer,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> (u32, Results) {
        if !frontend::from_portal(bus, &header).await {
            return (FAILED, Results::new());
        }
        let who = asker::identify(bus, app_id, handle.as_str()).await;
        let question = Question::Permission {
            name: who.name,
            title: title.into(),
            subtitle: subtitle.into(),
            body: body.into(),
            grant: frontend::option_str(&options, "grant_label").unwrap_or_else(|| "Allow".into()),
            deny: frontend::option_str(&options, "deny_label")
                .unwrap_or_else(|| "Don't allow".into()),
        };
        let answer = frontend::with_request(server, &handle, async |asking| {
            frontend::ask(&asking, &question).await
        })
        .await;
        let code = if answer == Some(Answer::Yes) {
            OK
        } else {
            CANCELLED
        };
        (code, Results::new())
    }
}
