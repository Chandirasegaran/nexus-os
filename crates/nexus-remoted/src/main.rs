//! `nexus-remoted`: another computer at this session over RDP
//! (docs/remote-desktop.md). Started by the window manager, only while the root
//! helper says remote access is on.
//!
//! - TLS with Network Level Authentication only; anything else is refused
//!   while the protocol is being agreed.
//! - Only private addresses and this computer itself are listened to.
//! - One connection at a time.
//! - No logger is set up: IronRDP would write credentials at debug level.
//!
//! Exit codes: 0 when switched off; anything else asks to be started again.

mod cert;
mod clip;
mod guard;
mod keys;
mod link;
mod session;

use std::{
    collections::HashMap,
    error::Error,
    net::{Ipv6Addr, SocketAddr},
    path::PathBuf,
    process::ExitCode,
    sync::PoisonError,
    time::{Duration, SystemTime},
};

use futures_lite::StreamExt;
use ironrdp_pdu::rdp::server_error_info::{ErrorInfo, ProtocolIndependentCode};
use ironrdp_server::{
    ConnectionHandler, ConnectionPolicy, ConnectionSource, Credentials, IncomingConnection,
    PostConnectionAction, RdpServer, ServerError, ServerErrorKind, ServerEvent,
    TransportTls,
};
use nexus_ipc::remote::{Act, Show};
use nexus_system::{ports, remote};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::mpsc,
};
use zbus::zvariant::Value;
use zeroize::Zeroizing;

use crate::{
    guard::{Failure, Guard},
    link::Viewer,
    session::Peer,
};

/// What the server says about connections, to the rest of this program.
enum News {
    Left,
    Wrong(Failure),
}

struct Door {
    guard: Guard,
    peer: Peer,
    news: mpsc::UnboundedSender<News>,
    /// There once somebody has signed in.
    viewer: Viewer,
}

/// Whether `peer` can only be close by, or this computer itself.
fn close_by(peer: SocketAddr) -> bool {
    ports::private(peer.ip()) || peer.ip().to_canonical().is_loopback()
}

impl ConnectionHandler for Door {
    fn on_accept(&mut self, peer: SocketAddr) -> bool {
        let welcome = close_by(peer) && self.guard.open(SystemTime::now());
        if welcome {
            *self.peer.lock().unwrap_or_else(PoisonError::into_inner) =
                peer.ip().to_canonical().to_string();
        }
        welcome
    }

    fn on_authenticated(&mut self, success: bool, reason: Option<&str>) {
        let now = SystemTime::now();
        if success {
            return self.guard.right();
        }
        // IronRDP tells a refused password apart only in these words
        // (ironrdp-acceptor, "Credssp server error").
        let failure = if reason.is_some_and(|r| r.contains("Credssp")) {
            self.guard.wrong(now)
        } else if self.guard.broken_off(now) {
            Failure::Locked
        } else {
            return;
        };
        let _ = self.news.send(News::Wrong(failure));
    }

    fn on_disconnected(
        &mut self,
        _: SocketAddr,
        lasted: Duration,
        error: Option<&ServerError>,
    ) -> PostConnectionAction {
        let seen = self.viewer.lock().unwrap_or_else(PoisonError::into_inner).is_some();
        if let Some(why) = error.filter(|_| seen).and_then(why) {
            eprintln!("nexus-remoted: ended after {} s: {why}", lasted.as_secs());
        }
        let _ = self.news.send(News::Left);
        PostConnectionAction::Continue
    }
}

/// What broke a session, for the journal. Nothing of a sign-in that failed: only
/// there do names and passwords pass, and wrong ones are told elsewhere.
fn why(error: &ServerError) -> Option<String> {
    if matches!(error.kind(), ServerErrorKind::Connector(_)) {
        return None;
    }
    let text = error.report().to_string();
    Some(text.chars().filter(|c| !c.is_control()).take(400).collect())
}

/// The listening socket. A computer that vanished without a word is dropped
/// after half a minute, so that it can come back.
struct Door3389(TcpListener);

fn watch_for_silence(stream: &TcpStream) -> std::io::Result<()> {
    let socket = socket2::SockRef::from(stream);
    socket.set_tcp_keepalive(
        &socket2::TcpKeepalive::new()
            .with_time(Duration::from_secs(15))
            .with_interval(Duration::from_secs(5))
            .with_retries(3),
    )?;
    socket.set_tcp_user_timeout(Some(Duration::from_secs(30)))?;
    stream.set_nodelay(true)
}

#[async_trait::async_trait]
impl ConnectionSource for Door3389 {
    type Stream = TcpStream;

    async fn accept(&mut self) -> std::io::Result<Option<IncomingConnection<TcpStream>>> {
        let (stream, peer) = match self.0.accept().await {
            Ok(accepted) => accepted,
            Err(error) => {
                tokio::time::sleep(Duration::from_secs(1)).await;
                return Err(error);
            }
        };
        if let Err(e) = watch_for_silence(&stream) {
            eprintln!("nexus-remoted: socket options: {e}");
        }
        Ok(Some(IncomingConnection::new(
            stream,
            TransportTls::Managed,
            Some(peer),
        )))
    }
}

fn config_dir() -> Result<PathBuf, Box<dyn Error>> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")))
        .ok_or("HOME is not set")?;
    Ok(base.join("nexusos/remote"))
}

/// Whether the root helper still says on, when it cannot be asked.
fn marked_on() -> bool {
    // SAFETY: asks for our own number; cannot fail.
    nexus_ipc::remote::on_file(unsafe { libc::getuid() }).exists()
}

async fn notify(bus: &zbus::Connection, replaces: &mut u32, title: &str, body: &str) {
    let hints = HashMap::from([("urgency", Value::from(2u8))]);
    let reply = bus
        .call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "Notify",
            &(
                "Remote desktop",
                *replaces,
                "org.nexusos.Settings",
                title,
                body,
                Vec::<&str>::new(),
                hints,
                -1i32,
            ),
        )
        .await;
    if let Ok(id) = reply.and_then(|r| r.body().deserialize::<u32>()) {
        *replaces = id;
    }
}

async fn serve() -> Result<u8, Box<dyn Error>> {
    let link = link::start(link::inherited()?)?;
    let (name, hash) = match remote::account().await {
        Ok((name, hash)) => (name, Zeroizing::new(hash)),
        Err(e) if marked_on() => return Err(e.into()),
        Err(_) => return Ok(0),
    };
    let dir = config_dir()?;
    let identity = cert::load(&dir)?;

    let link::Link {
        acts,
        viewer,
        mut size,
        news: mut from_desktop,
    } = link;
    size.wait_for(|s| s.0 > 0).await?;

    // Watched before the port opens, so that switching off is not missed.
    let system = zbus::Connection::system().await?;
    let changes = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(nexus_system::helper::BUS_NAME)?
        .member("RemoteChanged")?
        .build();
    let mut changes = zbus::MessageStream::for_match_rule(changes, &system, None).await?;
    let owners = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .arg(0, nexus_system::helper::BUS_NAME)?
        .build();
    let mut owners = zbus::MessageStream::for_match_rule(owners, &system, None).await?;

    let listener = TcpListener::bind((Ipv6Addr::UNSPECIFIED, remote::PORT)).await?;
    let (told, mut heard) = mpsc::unbounded_channel();
    let peer = Peer::default();
    let guard = std::env::var_os("XDG_RUNTIME_DIR")
        .map(|d| Guard::load(PathBuf::from(d).join("nexus-remoted.guard")))
        .unwrap_or_default();
    let clipboard = clip::Clipboard::new(acts.clone());
    // `with_hybrid` offers Network Level Authentication and nothing else. The
    // address is not used: we listen ourselves.
    let mut server = RdpServer::builder()
        .with_addr((Ipv6Addr::UNSPECIFIED, remote::PORT))
        .with_hybrid(identity.acceptor, identity.public_key)
        .with_input_handler(session::Input(acts.clone()))
        .with_display_handler(session::Screen {
            size,
            viewer: viewer.clone(),
            acts: acts.clone(),
            peer: peer.clone(),
        })
        .with_cliprdr_factory(Some(Box::new(clipboard.clone())))
        .with_connection_handler(Some(Box::new(Door {
            guard,
            peer: peer.clone(),
            news: told,
            viewer: viewer.clone(),
        })))
        .with_connection_policy(ConnectionPolicy::Reject)
        .with_negotiation_timeout(Duration::from_secs(20))
        .build();
    // NTLM needs only the hash of the password; sspi takes it in this form.
    server.set_credentials(Some(Credentials {
        username: name.clone(),
        password: format!("$NTLM$:{}", hash.as_str()),
        domain: None,
    }));
    let control = server.event_sender().clone();

    remote::open(&system).await?;
    let session_bus = zbus::Connection::session().await.ok();
    let mut shown = 0;
    let goodbye = || {
        ServerEvent::Disconnect(ErrorInfo::ProtocolIndependentCode(
            ProtocolIndependentCode::RpcInitiatedDisconnect,
        ))
    };

    let mut source = Door3389(listener);
    let served = server.serve(&mut source);
    tokio::pin!(served);
    let code = loop {
        tokio::select! {
            result = &mut served => {
                result?;
                return Err("the server stopped".into());
            }
            show = from_desktop.recv() => match show {
                Some(Show::Clipboard { text }) => clipboard.copied(text),
                Some(Show::Disconnect) => drop(control.send(goodbye())),
                Some(_) => {}
                // The desktop has gone: signed out.
                None => break 0,
            },
            Some(news) = heard.recv() => match news {
                News::Left => {
                    viewer.lock().unwrap_or_else(PoisonError::into_inner).take();
                    clipboard.forget();
                    acts.send(Act::Disconnected);
                }
                News::Wrong(failure) => {
                    let from = peer.lock().unwrap_or_else(PoisonError::into_inner).clone();
                    let (title, body) = match failure {
                        Failure::Wrong(_) => (
                            "A remote sign-in failed",
                            format!("Wrong name or password from {from}."),
                        ),
                        Failure::Locked => (
                            "Remote sign-in is locked for 15 minutes",
                            format!("Too many failed sign-ins, the last from {from}."),
                        ),
                    };
                    if let Some(bus) = &session_bus {
                        notify(bus, &mut shown, title, &body).await;
                    }
                }
            },
            _ = changes.next() => match remote::account().await {
                Ok((now, new)) if now == name && new == *hash => {}
                // Another name or password: start again with it.
                Ok(_) => break 3,
                Err(_) => break u8::from(marked_on()),
            },
            // The helper went and took its firewall rules with it.
            Some(Ok(message)) = owners.next() => {
                let owner = message.body().deserialize::<(String, String, String)>();
                if owner.is_ok_and(|(_, old, _)| !old.is_empty()) {
                    break 1;
                }
            }
        }
    };
    // A word to the other side, so that it does not just try again.
    let _ = control.send(goodbye());
    let _ = tokio::time::timeout(Duration::from_millis(500), &mut served).await;
    Ok(code)
}

fn main() -> ExitCode {
    // No core dump and no tracing by other programs: passwords pass through.
    // SAFETY: only sets a flag of this process.
    unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0) };
    let done = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(Box::<dyn Error>::from)
        .and_then(|runtime| runtime.block_on(serve()));
    match done {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("nexus-remoted: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_journal_hears_why_a_session_broke_but_nothing_of_a_sign_in() {
        use ironrdp_server::ServerErrorExt as _;
        let broke = ServerError::reason("read a message", "it was\ntoo long");
        let said = why(&broke).unwrap();
        assert!(said.contains("read a message") && said.contains("it wastoo long"), "{said}");
        assert!(why(&ServerError::reason("x", "y".repeat(9000))).unwrap().len() <= 400);
    }

    #[test]
    fn only_close_by_addresses_are_listened_to() {
        for good in ["192.168.1.9:1", "[::ffff:10.0.0.3]:1", "127.0.0.1:1", "[fd00::2]:1"] {
            assert!(close_by(good.parse().unwrap()), "{good}");
        }
        for bad in ["8.8.8.8:1", "[2001:db8::1]:1", "[::ffff:100.64.0.1]:1"] {
            assert!(!close_by(bad.parse().unwrap()), "{bad}");
        }
    }
}
