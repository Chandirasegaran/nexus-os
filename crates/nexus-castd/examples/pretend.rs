//! Pretend receivers for `tools/dev/smoke/casting.sh`. They speak the same
//! protocol code as `nexus-castd` and write what arrives into a folder.
//!
//! pretend avahi IP | chromecast IP FOLDER CERT KEY | dlna IP FOLDER | miracast IP FOLDER

use nexus_castd::{cast2, discover, http, upnp, wfd};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
use serde_json::json;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use zbus::zvariant::OwnedObjectPath;

fn note(folder: &Path, line: &str) {
    println!("{line}");
    let mut log = std::fs::File::options()
        .append(true)
        .create(true)
        .open(folder.join("log"))
        .unwrap();
    writeln!(log, "{line}").unwrap();
}

/// The body of `http://…`, whole.
fn get(url: &str) -> Result<Vec<u8>, String> {
    let rest = url.strip_prefix("http://").ok_or("not http")?;
    let (host, path) = rest.split_once('/').ok_or("no path")?;
    let mut s = TcpStream::connect(host).map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    write!(s, "GET /{path} HTTP/1.1\r\nHost: {host}\r\n\r\n").map_err(|e| e.to_string())?;
    let mut all = Vec::new();
    s.read_to_end(&mut all).map_err(|e| e.to_string())?;
    let body = all
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("no headers")?;
    if !all.starts_with(b"HTTP/1.1 200") {
        return Err(String::from_utf8_lossy(&all[..body]).into_owned());
    }
    Ok(all.split_off(body + 4))
}

/// A file as it is, or the first pieces of a live stream one after another.
fn play(url: &str, folder: &Path) {
    let result = (|| -> Result<(), String> {
        if !url.ends_with(".m3u8") {
            let data = get(url)?;
            std::fs::write(folder.join("file"), &data).map_err(|e| e.to_string())?;
            return Ok(());
        }
        let base = url.rsplit_once('/').ok_or("no folder")?.0;
        let mut done = Vec::<String>::new();
        let mut stream = Vec::new();
        for _ in 0..40 {
            let list = String::from_utf8_lossy(&get(url)?).into_owned();
            for line in list
                .lines()
                .filter(|l| !l.starts_with('#') && !l.is_empty())
            {
                let name = line.rsplit('/').next().unwrap_or(line).to_string();
                if !done.contains(&name) {
                    stream.extend(get(&format!("{base}/{name}"))?);
                    done.push(name);
                }
            }
            if done.len() >= 3 {
                break;
            }
            std::thread::sleep(Duration::from_millis(400));
        }
        std::fs::write(folder.join("live.ts"), stream).map_err(|e| e.to_string())
    })();
    match result {
        Ok(()) => note(folder, "fetched"),
        Err(e) => note(folder, &format!("fetch failed: {e}")),
    }
}

fn chromecast(ip: &str, folder: PathBuf, cert: &str, key: &str) {
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let certs = vec![CertificateDer::from_pem_file(cert).unwrap()];
    let key = PrivateKeyDer::from_pem_file(key).unwrap();
    let config = Arc::new(
        rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(certs, key)
            .unwrap(),
    );
    let listener = TcpListener::bind((ip, 8009)).unwrap();
    for socket in listener.incoming().flatten() {
        let tls = rustls::ServerConnection::new(config.clone()).unwrap();
        let mut stream = rustls::StreamOwned::new(tls, socket);
        let mut frames = cast2::Frames::default();
        let mut buffer = [0; 4096];
        note(&folder, "connected");
        loop {
            let n = match stream.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            frames.add(&buffer[..n]);
            while let Ok(Some(message)) = frames.take() {
                let body = message.json();
                let kind = body["type"].as_str().unwrap_or_default().to_string();
                let answer = match kind.as_str() {
                    "PING" => Some(json!({"type": "PONG"})),
                    "LAUNCH" => Some(json!({"type": "RECEIVER_STATUS", "status": {"applications":
                        [{"appId": cast2::PLAYER, "transportId": "t1", "sessionId": "s1"}]}})),
                    "LOAD" => {
                        let url = body["media"]["contentId"].as_str().unwrap().to_string();
                        note(&folder, &format!("load {}", body["media"]["contentType"]));
                        std::fs::write(folder.join("url"), &url).unwrap();
                        let folder = folder.clone();
                        std::thread::spawn(move || play(&url, &folder));
                        Some(json!({"type": "MEDIA_STATUS",
                            "status": [{"mediaSessionId": 1, "playerState": "PLAYING"}]}))
                    }
                    "PAUSE" | "PLAY" | "STOP" => {
                        note(&folder, &kind);
                        None
                    }
                    _ => None,
                };
                if let Some(answer) = answer {
                    let reply = cast2::Message::new(
                        &message.destination,
                        &message.source,
                        &message.namespace,
                        &answer,
                    );
                    let _ = stream.write_all(&reply.encode());
                    let _ = stream.flush();
                }
            }
        }
        note(&folder, "disconnected");
    }
}

fn dlna(ip: &str, folder: PathBuf) {
    let web = TcpListener::bind((ip, 0)).unwrap();
    let at = web.local_addr().unwrap();
    let group: Ipv4Addr = "239.255.255.250".parse().unwrap();
    let udp = UdpSocket::bind((group, 1900)).unwrap();
    udp.join_multicast_v4(&group, &ip.parse().unwrap()).unwrap();
    std::thread::spawn(move || {
        let mut buffer = [0; 1024];
        while let Ok((n, from)) = udp.recv_from(&mut buffer) {
            if buffer[..n].starts_with(b"M-SEARCH") {
                let answer = format!(
                    "HTTP/1.1 200 OK\r\nST: {}\r\nLOCATION: http://{at}/d.xml\r\n\r\n",
                    upnp::RENDERER
                );
                let out = UdpSocket::bind((at.ip(), 0)).unwrap();
                out.send_to(answer.as_bytes(), from).unwrap();
            }
        }
    });
    let url = Mutex::new(String::new());
    for stream in web.incoming().flatten() {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut head = String::new();
        let mut length = 0;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                break;
            }
            if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                length = n.trim().parse().unwrap();
            }
            head.push_str(&line);
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let body = String::from_utf8_lossy(&body);
        let answer = if head.starts_with("GET /d.xml") {
            "<root xmlns=\"urn:schemas-upnp-org:device-1-0\"><device>\
             <friendlyName>Pretend TV</friendlyName><serviceList><service>\
             <serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType>\
             <controlURL>/control</controlURL></service></serviceList></device></root>"
                .to_string()
        } else if head.contains("#SetAVTransportURI") {
            let from = body.split("<CurrentURI>").nth(1).unwrap();
            *url.lock().unwrap() = from.split('<').next().unwrap().to_string();
            "<ok/>".into()
        } else if head.contains("#Play") {
            note(&folder, "play");
            let url = url.lock().unwrap().clone();
            std::fs::write(folder.join("url"), &url).unwrap();
            let folder = folder.clone();
            std::thread::spawn(move || play(&url, &folder));
            "<ok/>".into()
        } else if head.contains("#GetTransportInfo") {
            "<r><CurrentTransportState>PLAYING</CurrentTransportState></r>".into()
        } else {
            note(
                &folder,
                if head.contains("#Stop") {
                    "stop"
                } else {
                    "other"
                },
            );
            "<ok/>".into()
        };
        let mut stream = stream;
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
            answer.len()
        );
    }
}

/// The screen's side of M1 to M7, then RTP into `miracast.ts`.
fn miracast(ip: &str, folder: PathBuf) {
    let udp = UdpSocket::bind((ip, 19000)).unwrap();
    let file = folder.join("miracast.ts");
    std::thread::spawn(move || {
        let mut out = std::fs::File::create(file).unwrap();
        let mut buffer = [0; 65536];
        while let Ok(n) = udp.recv(&mut buffer) {
            // The RTP header is 12 bytes; MPEG-TS follows.
            if n > 12 && buffer[12] == 0x47 {
                out.write_all(&buffer[12..n]).unwrap();
            }
        }
    });
    let at: SocketAddr = format!("{ip}:{}", wfd::PORT).parse().unwrap();
    loop {
        let Ok(mut socket) = TcpStream::connect(at) else {
            std::thread::sleep(Duration::from_millis(200));
            continue;
        };
        note(&folder, "connected");
        let mut inbox = Vec::new();
        let mut buffer = [0; 4096];
        let send = |socket: &mut TcpStream,
                    first: &str,
                    cseq: &str,
                    headers: &[(&str, &str)],
                    body: &str| {
            let mut all = vec![("CSeq", cseq)];
            all.extend_from_slice(headers);
            let message = wfd::Message::new(first, &all, body);
            let _ = socket.write_all(message.encode().as_bytes());
        };
        let ok = "RTSP/1.0 200 OK";
        let url = "rtsp://localhost/wfd1.0/streamid=0";
        'talk: loop {
            let n = match socket.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            inbox.extend_from_slice(&buffer[..n]);
            while let Ok(Some(m)) = wfd::take(&mut inbox) {
                let cseq = m.header("CSeq").unwrap_or("1").to_string();
                if m.first.starts_with("OPTIONS") {
                    send(&mut socket, ok, &cseq, &[("Public", "org.wfa.wfd1.0")], "");
                    send(
                        &mut socket,
                        "OPTIONS * RTSP/1.0",
                        "1",
                        &[("Require", "org.wfa.wfd1.0")],
                        "",
                    );
                } else if m.first.starts_with("GET_PARAMETER") {
                    let body = "wfd_video_formats: 00 00 01 10 000000A1 00000000 00000000 00 0000 0000 00 none none\r\n\
                                wfd_audio_codecs: AAC 00000001 00\r\n\
                                wfd_client_rtp_ports: RTP/AVP/UDP;unicast 19000 0 mode=play\r\n";
                    send(&mut socket, ok, &cseq, &[], body);
                } else if m.first.starts_with("SET_PARAMETER") {
                    send(&mut socket, ok, &cseq, &[], "");
                    if m.body.contains("wfd_trigger_method: SETUP") {
                        let transport = "RTP/AVP/UDP;unicast;client_port=19000";
                        send(
                            &mut socket,
                            &format!("SETUP {url} RTSP/1.0"),
                            "2",
                            &[("Transport", transport)],
                            "",
                        );
                    } else if m.body.contains("TEARDOWN") {
                        note(&folder, "teardown");
                        break 'talk;
                    }
                } else if let Some(session) = m.header("Session")
                    && m.header("Transport").is_some()
                {
                    let session = session.split(';').next().unwrap_or(session).to_string();
                    send(
                        &mut socket,
                        &format!("PLAY {url} RTSP/1.0"),
                        "3",
                        &[("Session", &session)],
                        "",
                    );
                    note(&folder, "playing");
                }
            }
        }
        note(&folder, "disconnected");
        break;
    }
    std::thread::sleep(Duration::from_secs(600));
}

/// Just enough of Avahi: one Chromecast.
mod avahi {
    use super::*;
    use zbus::{Connection, object_server::SignalEmitter};

    pub struct Server(pub String);
    pub struct Server2;
    pub struct Browser(String);

    #[zbus::interface(name = "org.freedesktop.Avahi.ServiceBrowser")]
    impl Browser {
        async fn start(
            &self,
            #[zbus(signal_emitter)] e: SignalEmitter<'_>,
        ) -> zbus::fdo::Result<()> {
            if self.0 == "_googlecast._tcp" {
                Self::item_new(&e, 2, 0, "Chromecast-1", &self.0, "local", 0).await?;
                Self::item_new(&e, 2, 0, "Speaker-1", &self.0, "local", 0).await?;
            }
            Ok(())
        }

        #[zbus(signal)]
        async fn item_new(
            e: &SignalEmitter<'_>,
            interface: i32,
            protocol: i32,
            name: &str,
            kind: &str,
            domain: &str,
            flags: u32,
        ) -> zbus::Result<()>;
    }

    #[zbus::interface(name = "org.freedesktop.Avahi.Server2")]
    impl Server2 {
        async fn service_browser_prepare(
            &self,
            _interface: i32,
            _protocol: i32,
            kind: String,
            _domain: String,
            _flags: u32,
            #[zbus(connection)] conn: &Connection,
        ) -> zbus::fdo::Result<OwnedObjectPath> {
            let path = format!("/browser/{}", kind.replace(['_', '.'], ""));
            let _ = conn
                .object_server()
                .at(path.as_str(), Browser(kind))
                .await?;
            Ok(OwnedObjectPath::try_from(path).unwrap())
        }
    }

    #[zbus::interface(name = "org.freedesktop.Avahi.Server")]
    impl Server {
        #[allow(clippy::type_complexity, clippy::too_many_arguments)]
        fn resolve_service(
            &self,
            interface: i32,
            protocol: i32,
            name: String,
            kind: String,
            domain: String,
            _aprotocol: i32,
            _flags: u32,
        ) -> (
            i32,
            i32,
            String,
            String,
            String,
            String,
            i32,
            String,
            u16,
            Vec<Vec<u8>>,
            u32,
        ) {
            let txt = if name.starts_with("Speaker") {
                vec![b"fn=Pretend speaker".to_vec(), b"ca=4".to_vec()]
            } else {
                vec![b"fn=Pretend Chromecast".to_vec(), b"ca=5".to_vec()]
            };
            let host = "pretend.local".to_string();
            (
                interface,
                protocol,
                name,
                kind,
                domain,
                host,
                0,
                self.0.clone(),
                8009,
                txt,
                0,
            )
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[1..] {
        ["chromecast", ip, folder, cert, key] => chromecast(ip, folder.into(), cert, key),
        ["dlna", ip, folder] => dlna(ip, folder.into()),
        ["miracast", ip, folder] => miracast(ip, folder.into()),
        ["avahi", ip] => {
            let _conn = zbus::blocking::connection::Builder::system()
                .unwrap()
                .serve_at("/", avahi::Server(ip.into()))
                .unwrap()
                .serve_at("/", avahi::Server2)
                .unwrap()
                .name("org.freedesktop.Avahi")
                .unwrap()
                .build()
                .unwrap();
            println!("ready");
            loop {
                std::thread::park();
            }
        }
        _ => {
            // Used by nothing; keeps the shared code honest.
            let _ = (discover::SSDP, http::content_type("a.mp4"));
            eprintln!("see the top of pretend.rs");
            std::process::exit(2);
        }
    }
}
