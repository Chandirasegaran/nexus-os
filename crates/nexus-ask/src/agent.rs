//! The session's polkit agent on the system bus. Only polkit may call it.

use iced::futures::channel::{mpsc, oneshot};
use std::collections::HashMap;
use zbus::{
    blocking::{Connection, Proxy, connection},
    fdo, interface,
    message::Header,
    names::BusName,
    zvariant::{OwnedValue, Value},
};

const PATH: &str = "/org/nexusos/AuthenticationAgent";
const AUTHORITY: &str = "org.freedesktop.PolicyKit1";

/// One thing that needs a password.
#[derive(Debug, Clone)]
pub struct Ask {
    pub action: String,
    /// polkit's own words for what will be done.
    pub message: String,
    pub details: HashMap<String, String>,
    pub cookie: String,
    pub uids: Vec<u32>,
}

/// What the agent tells the window.
#[derive(Debug, Clone)]
pub enum News {
    Begin(Ask, Reply),
    Cancel(String),
}

/// Answer once: whether the password was accepted.
pub type Reply = std::sync::Arc<std::sync::Mutex<Option<oneshot::Sender<bool>>>>;

pub fn reply(reply: &Reply, yes: bool) {
    if let Ok(mut sender) = reply.lock()
        && let Some(sender) = sender.take()
    {
        let _ = sender.send(yes);
    }
}

struct Agent {
    news: mpsc::UnboundedSender<News>,
}

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.PolicyKit1.Error")]
enum Error {
    #[zbus(error)]
    ZBus(zbus::Error),
    Cancelled(String),
    Failed(String),
}

/// Anyone on the system bus can reach us; only polkit is listened to.
async fn from_polkit(connection: &zbus::Connection, header: &Header<'_>) -> Result<(), Error> {
    let bus = fdo::DBusProxy::new(connection).await?;
    let name = BusName::try_from(AUTHORITY).map_err(zbus::Error::from)?;
    let owner = bus.get_name_owner(name).await.map_err(zbus::Error::from)?;
    if header.sender().map(|s| s.as_str()) == Some(owner.as_str()) {
        Ok(())
    } else {
        Err(Error::Failed("only polkit may ask".into()))
    }
}

#[interface(name = "org.freedesktop.PolicyKit1.AuthenticationAgent")]
impl Agent {
    #[allow(clippy::too_many_arguments)]
    async fn begin_authentication(
        &self,
        action_id: String,
        message: String,
        _icon_name: String,
        details: HashMap<String, String>,
        cookie: String,
        identities: Vec<(String, HashMap<String, OwnedValue>)>,
        #[zbus(connection)] connection: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(), Error> {
        from_polkit(connection, &header).await?;
        let uids = identities
            .iter()
            .filter(|(kind, _)| kind == "unix-user")
            .filter_map(|(_, v)| u32::try_from(v.get("uid")?.clone()).ok())
            .collect();
        let (send, receive) = oneshot::channel();
        let ask = Ask {
            action: action_id,
            message,
            details,
            cookie,
            uids,
        };
        let reply = std::sync::Arc::new(std::sync::Mutex::new(Some(send)));
        self.news
            .unbounded_send(News::Begin(ask, reply))
            .map_err(|_| Error::Failed("the window is gone".into()))?;
        match receive.await {
            Ok(true) => Ok(()),
            _ => Err(Error::Cancelled("not authenticated".into())),
        }
    }

    async fn cancel_authentication(
        &self,
        cookie: String,
        #[zbus(connection)] connection: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(), Error> {
        from_polkit(connection, &header).await?;
        let _ = self.news.unbounded_send(News::Cancel(cookie));
        Ok(())
    }
}

/// Register for this login session. polkit refuses a second agent.
pub fn register(news: mpsc::UnboundedSender<News>) -> zbus::Result<Connection> {
    let session = std::env::var("XDG_SESSION_ID")
        .map_err(|_| zbus::Error::Failure("XDG_SESSION_ID is not set".into()))?;
    let connection = connection::Builder::system()?
        .serve_at(PATH, Agent { news })?
        .build()?;
    let authority = Proxy::new(
        &connection,
        AUTHORITY,
        "/org/freedesktop/PolicyKit1/Authority",
        "org.freedesktop.PolicyKit1.Authority",
    )?;
    let subject = (
        "unix-session",
        HashMap::from([("session-id", Value::from(session.as_str()))]),
    );
    let locale = std::env::var("LANG").unwrap_or_else(|_| "C".into());
    authority.call_method(
        "RegisterAuthenticationAgent",
        &(subject, locale.as_str(), PATH),
    )?;
    Ok(connection)
}
