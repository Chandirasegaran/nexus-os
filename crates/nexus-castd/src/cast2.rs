//! Google Cast's protocol: a TLS connection carrying length-prefixed protobuf
//! messages with JSON inside. Only the one message type and what is needed to
//! play one address.

use crate::{Result, text};
use rustls::{
    ClientConfig, ClientConnection, StreamOwned,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature},
    pki_types::{CertificateDer, ServerName, UnixTime},
};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    sync::Arc,
    time::Duration,
};

pub const CONNECTION: &str = "urn:x-cast:com.google.cast.tp.connection";
pub const HEARTBEAT: &str = "urn:x-cast:com.google.cast.tp.heartbeat";
pub const RECEIVER: &str = "urn:x-cast:com.google.cast.receiver";
pub const MEDIA: &str = "urn:x-cast:com.google.cast.media";
/// Google's own player, on every Cast device.
pub const PLAYER: &str = "CC1AD845";
const MOST: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Message {
    pub source: String,
    pub destination: String,
    pub namespace: String,
    pub payload: String,
}

impl Message {
    pub fn new(source: &str, destination: &str, namespace: &str, payload: &Value) -> Self {
        Self {
            source: source.into(),
            destination: destination.into(),
            namespace: namespace.into(),
            payload: payload.to_string(),
        }
    }

    /// `CastMessage`, with its four-byte length in front.
    pub fn encode(&self) -> Vec<u8> {
        fn number(out: &mut Vec<u8>, mut n: u64) {
            while n >= 128 {
                out.push(n as u8 | 128);
                n >>= 7;
            }
            out.push(n as u8);
        }
        fn string(out: &mut Vec<u8>, field: u8, value: &str) {
            out.push(field << 3 | 2);
            number(out, value.len() as u64);
            out.extend_from_slice(value.as_bytes());
        }
        // Field 1: protocol version 0.
        let mut body = vec![0x08, 0];
        string(&mut body, 2, &self.source);
        string(&mut body, 3, &self.destination);
        string(&mut body, 4, &self.namespace);
        // Field 5: the payload is text.
        body.extend_from_slice(&[0x28, 0]);
        string(&mut body, 6, &self.payload);
        let mut out = (body.len() as u32).to_be_bytes().to_vec();
        out.append(&mut body);
        out
    }

    /// The message without its length.
    pub fn decode(mut body: &[u8]) -> Option<Self> {
        fn number(data: &mut &[u8]) -> Option<u64> {
            let mut n = 0;
            for shift in (0..64).step_by(7) {
                let (&byte, rest) = data.split_first()?;
                *data = rest;
                n |= u64::from(byte & 127) << shift;
                if byte < 128 {
                    return Some(n);
                }
            }
            None
        }
        let mut message = Self::default();
        while !body.is_empty() {
            let key = number(&mut body)?;
            match key & 7 {
                0 => {
                    number(&mut body)?;
                }
                2 => {
                    let length = usize::try_from(number(&mut body)?).ok()?;
                    let value = body.get(..length)?;
                    body = &body[length..];
                    let value = || String::from_utf8(value.to_vec()).ok();
                    match key >> 3 {
                        2 => message.source = value()?,
                        3 => message.destination = value()?,
                        4 => message.namespace = value()?,
                        6 => message.payload = value()?,
                        _ => {}
                    }
                }
                _ => return None,
            }
        }
        Some(message)
    }

    pub fn json(&self) -> Value {
        serde_json::from_str(&self.payload).unwrap_or(Value::Null)
    }
}

/// Collects bytes into messages.
#[derive(Default)]
pub struct Frames(Vec<u8>);

impl Frames {
    pub fn add(&mut self, data: &[u8]) {
        self.0.extend_from_slice(data);
    }

    fn whole(&self) -> bool {
        self.0
            .first_chunk::<4>()
            .is_some_and(|h| self.0.len() - 4 >= u32::from_be_bytes(*h) as usize)
    }

    pub fn take(&mut self) -> Result<Option<Message>> {
        let Some(head) = self.0.first_chunk::<4>() else {
            return Ok(None);
        };
        let length = u32::from_be_bytes(*head) as usize;
        if length > MOST {
            return Err("the device sent too long a message".into());
        }
        let Some(body) = self.0.get(4..4 + length) else {
            return Ok(None);
        };
        let message = Message::decode(body).ok_or("the device sent nonsense")?;
        self.0.drain(..4 + length);
        Ok(Some(message))
    }
}

/// A Cast device's certificate is made by itself and proves nothing without
/// Google's own check, which only Google's programs do. So it is accepted;
/// the signatures of the handshake are still checked. What is sent over this
/// connection is one address with a random path, good for that device only.
#[derive(Debug)]
struct AnyCertificate(Arc<CryptoProvider>);

impl ServerCertVerifier for AnyCertificate {
    fn verify_server_cert(
        &self,
        _: &CertificateDer,
        _: &[CertificateDer],
        _: &ServerName,
        _: &[u8],
        _: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer,
        signed: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(
            message,
            cert,
            signed,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer,
        signed: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(
            message,
            cert,
            signed,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

pub struct Connection {
    stream: StreamOwned<ClientConnection, TcpStream>,
    frames: Frames,
}

impl Connection {
    pub fn open(to: SocketAddr) -> Result<Self> {
        // Deprecated for having no post-quantum key exchange; the devices have none.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = ClientConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .map_err(text)?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AnyCertificate(provider)))
            .with_no_client_auth();
        let name = ServerName::IpAddress(to.ip().into());
        let tls = ClientConnection::new(Arc::new(config), name).map_err(text)?;
        let socket = TcpStream::connect_timeout(&to, Duration::from_secs(5)).map_err(text)?;
        socket
            .set_read_timeout(Some(Duration::from_secs(10)))
            .map_err(text)?;
        socket
            .set_write_timeout(Some(Duration::from_secs(10)))
            .map_err(text)?;
        Ok(Self {
            stream: StreamOwned::new(tls, socket),
            frames: Frames::default(),
        })
    }

    pub fn socket(&self) -> &TcpStream {
        &self.stream.sock
    }

    pub fn send(&mut self, message: &Message) -> Result<()> {
        self.stream.write_all(&message.encode()).map_err(text)?;
        self.stream.flush().map_err(text)
    }

    /// The next message already here or arriving now. Waits for at least one
    /// read; `None` if it was not a whole message.
    pub fn receive(&mut self) -> Result<Option<Message>> {
        if let Some(message) = self.frames.take()? {
            return Ok(Some(message));
        }
        let mut buffer = [0; 4096];
        match self.stream.read(&mut buffer) {
            Ok(0) => Err("the device closed the connection".into()),
            Ok(n) => {
                self.frames.add(&buffer[..n]);
                self.frames.take()
            }
            Err(e) => Err(text(e)),
        }
    }

    /// Whether something can be taken without waiting on the socket.
    pub fn buffered(&mut self) -> bool {
        self.frames.whole()
            || self
                .stream
                .conn
                .process_new_packets()
                .is_ok_and(|s| s.plaintext_bytes_to_read() > 0)
    }
}

/// What the player must be told to play `url`.
pub fn load(request: u32, url: &str, mime: &str, live: bool, title: &str) -> Value {
    let mut media = json!({
        "contentId": url,
        "contentType": mime,
        "streamType": if live { "LIVE" } else { "BUFFERED" },
        "metadata": { "metadataType": 0, "title": title },
    });
    if live && mime == "application/vnd.apple.mpegurl" {
        media["hlsSegmentFormat"] = "ts".into();
        media["hlsVideoSegmentFormat"] = "mpeg2_ts".into();
    }
    json!({ "type": "LOAD", "requestId": request, "autoplay": true, "media": media })
}

/// What a message of the player says, for the journal. Only words it chose
/// from a fixed set and numbers: never the address it was given.
pub fn said(message: &Value) -> Option<String> {
    let kind = message["type"].as_str()?;
    let status = &message["status"][0];
    let word = |v: &Value| {
        let w = v.as_str()?;
        let plain = w.len() <= 40 && w.bytes().all(|b| b.is_ascii_uppercase() || b == b'_');
        plain.then(|| w.to_string())
    };
    let mut out = match kind {
        "MEDIA_STATUS" => word(&status["playerState"])?,
        "LOAD_FAILED" | "LOAD_CANCELLED" | "INVALID_REQUEST" | "ERROR" => kind.to_string(),
        _ => return None,
    };
    for value in [&status["idleReason"], &message["reason"]] {
        if let Some(w) = word(value) {
            out = format!("{out} {w}");
        }
    }
    if let Some(code) = message["detailedErrorCode"].as_i64() {
        out = format!("{out} code {code}");
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_survives_the_wire() {
        let message = Message::new("sender-0", "receiver-0", HEARTBEAT, &json!({"type":"PING"}));
        let bytes = message.encode();
        let mut frames = Frames::default();
        let (a, b) = bytes.split_at(7);
        frames.add(a);
        assert_eq!(frames.take(), Ok(None));
        frames.add(b);
        assert_eq!(frames.take(), Ok(Some(message)));
    }

    #[test]
    fn the_journal_never_gets_the_address() {
        let status = json!({"type": "MEDIA_STATUS", "status": [{"playerState": "IDLE",
            "idleReason": "ERROR", "media": {"contentId": "http://h/secret/live.m3u8"}}]});
        assert_eq!(said(&status).as_deref(), Some("IDLE ERROR"));
        let failed = json!({"type": "LOAD_FAILED", "detailedErrorCode": 905,
            "reason": "http://h/secret"});
        assert_eq!(said(&failed).as_deref(), Some("LOAD_FAILED code 905"));
        assert_eq!(said(&json!({"type": "PONG"})), None);
    }

    #[test]
    fn lengths_from_the_device_are_checked() {
        let mut frames = Frames::default();
        frames.add(&[0xff, 0xff, 0xff, 0xff]);
        assert!(frames.take().is_err());
        assert_eq!(Message::decode(&[0x12, 0xff, 0xff, 0xff, 0xff, 0x0f]), None);
        assert_eq!(Message::decode(&[0x0d]), None);
        assert_eq!(Message::decode(&[0x80; 20]), None);
    }
}
