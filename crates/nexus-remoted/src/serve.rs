//! Listening: one connection at a time, TLS with Network Level Authentication
//! and nothing else, fifteen seconds for the handshake.

use crate::{
    guard::Guard,
    identity::Identity,
    picture::{Nowhere, Still},
};
use ironrdp_server::{Credentials, RdpServer};
use std::{net::SocketAddr, pin::pin, time::Duration, time::Instant};
use tokio::net::TcpListener;

const HANDSHAKE: Duration = Duration::from_secs(15);
/// The longest message a client may send in pieces.
const MESSAGE_LIMIT: usize = 8 << 20;

/// Who may come in. No `Debug`: it holds the key to it.
pub struct Account {
    pub user: String,
    /// Network Level Authentication needs this or the password itself.
    pub nt_hash: [u8; 16],
}

impl Account {
    /// The NT hash, in the form the authentication takes in place of a
    /// password.
    fn credentials(&self) -> Credentials {
        let hex: String = self.nt_hash.iter().map(|b| format!("{b:02x}")).collect();
        Credentials {
            username: self.user.clone(),
            password: format!("$NTLM$:{hex}"),
            domain: None,
        }
    }
}

/// MD4 of the password in UTF-16, which is what NTLM works with.
pub fn nt_hash(password: &str) -> [u8; 16] {
    use md4::{Digest as _, Md4};
    let wide: Vec<u8> = password.encode_utf16().flat_map(u16::to_le_bytes).collect();
    Md4::digest(wide).into()
}

/// A line for the log: what happened, from where, and nothing typed by anyone.
fn say(words: impl std::fmt::Display) {
    eprintln!("nexus-remoted: {words}");
}

pub async fn serve(
    listener: TcpListener,
    identity: Identity,
    account: Account,
) -> Result<(), String> {
    let address: SocketAddr = listener.local_addr().map_err(|e| e.to_string())?;
    let mut server = RdpServer::builder()
        .with_addr(address)
        .with_hybrid(identity.acceptor, identity.public_key)
        .with_input_handler(Nowhere)
        .with_display_handler(Still)
        .with_max_static_channel_message_size(MESSAGE_LIMIT)
        .with_max_dynamic_channel_message_size(MESSAGE_LIMIT)
        .with_negotiation_timeout(HANDSHAKE)
        .build();
    server.set_credentials(Some(account.credentials()));
    let mut guard = Guard::default();
    say(format_args!("listening on port {}", address.port()));
    loop {
        let (stream, peer) = listener.accept().await.map_err(|e| e.to_string())?;
        let from = peer.ip();
        if !guard.may_try(from, Instant::now()) {
            continue;
        }
        let pending =
            match tokio::time::timeout(HANDSHAKE, server.run_connection_handshake(stream)).await {
                Ok(Ok(pending)) => pending,
                Ok(Err(e)) => {
                    // Only a refused password counts; a client that leaves at the
                    // certificate question has tried nothing.
                    if e.to_string().contains("accept_credssp") {
                        if guard.failed(from, Instant::now()) {
                            say(format_args!("{from} is shut out for 15 minutes"));
                        } else {
                            say(format_args!("wrong name or password from {from}"));
                        }
                    }
                    continue;
                }
                Err(_) => continue,
            };
        guard.succeeded(from);
        say(format_args!("connected: {from}"));
        let mut session = pin!(server.run_connection_session(pending));
        loop {
            tokio::select! {
                end = &mut session => {
                    if let Err(e) = end {
                        say(format_args!("the connection broke: {e}"));
                    }
                    break;
                }
                // One at a time: anyone else is turned away at once.
                other = listener.accept() => drop(other),
            }
        }
        say(format_args!("disconnected: {from}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nt_hash_of_a_known_password() {
        // MS-NLMP 4.2.2.1.2.
        assert_eq!(
            nt_hash("Password"),
            [
                0xa4, 0xf4, 0x9c, 0x40, 0x65, 0x10, 0xbd, 0xca, 0xb6, 0x82, 0x4e, 0xe7, 0xc3, 0x0f,
                0xd8, 0x52
            ]
        );
    }
}
