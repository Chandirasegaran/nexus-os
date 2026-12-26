//! Pretend receivers for `tools/dev/smoke/casting.sh`. They speak the same
//! protocol code as `nexus-castd` and write what arrives into a folder.
//!
//! pretend serve IP PEER FOLDER | avahi IP | chromecast IP FOLDER CERT KEY | dlna IP FOLDER | miracast IP FOLDER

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

/// The headers, in small letters, and the body of `http://…`.
fn ask(method: &str, url: &str, headers: &str) -> Result<(String, Vec<u8>), String> {
    let rest = url.strip_prefix("http://").ok_or("not http")?;
    let (host, path) = rest.split_once('/').ok_or("no path")?;
    let mut s = TcpStream::connect(host).map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    write!(
        s,
        "{method} /{path} HTTP/1.1\r\nHost: {host}\r\n{headers}\r\n"
    )
    .map_err(|e| e.to_string())?;
    let mut all = Vec::new();
    s.read_to_end(&mut all).map_err(|e| e.to_string())?;
    let end = all
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("no headers")?;
    let head = String::from_utf8_lossy(&all[..end]).to_ascii_lowercase() + "\r\n";
    if !head.starts_with("http/1.1 20") {
        return Err(head);
    }
    Ok((head, all.split_off(end + 4)))
}

fn get(url: &str) -> Result<Vec<u8>, String> {
    ask("GET", url, "").map(|(_, body)| body)
}

fn must(right: bool, why: &str) -> Result<(), String> {
    right.then_some(()).ok_or_else(|| why.to_string())
}

/// What Cast's player, a web page, asks of each answer.
fn web(url: &str, kind: &str) -> Result<Vec<u8>, String> {
    let (head, _) = ask(
        "OPTIONS",
        url,
        "Origin: https://cast\r\nAccess-Control-Request-Headers: range\r\n",
    )?;
    let allow = head.lines().any(|l| {
        l.starts_with("access-control-allow-headers:")
            && ["content-type", "accept-encoding", "range"]
                .iter()
                .all(|h| l.contains(h))
    });
    must(allow, "the preflight does not allow Range")?;
    let (head, body) = ask("GET", url, "Origin: https://cast\r\n")?;
    must(head.contains("access-control-allow-origin: *"), "no CORS")?;
    must(
        head.contains("access-control-expose-headers: content-length"),
        "headers not exposed",
    )?;
    must(
        head.contains(&format!("content-type: {kind}\r\n")),
        "wrong content type",
    )?;
    Ok(body)
}

/// The payloads of each stream of an MPEG-TS piece, by the type the PMT gives.
#[allow(clippy::type_complexity)]
fn demux(piece: &[u8]) -> Result<Vec<(u8, Vec<Vec<u8>>)>, String> {
    must(
        !piece.is_empty() && piece.len().is_multiple_of(188),
        "not whole TS packets",
    )?;
    let mut table = None;
    let mut streams: Vec<(u16, u8, Vec<Vec<u8>>)> = Vec::new();
    for packet in piece.chunks(188) {
        must(packet[0] == 0x47, "no TS sync byte")?;
        let pid = u16::from_be_bytes([packet[1], packet[2]]) & 0x1fff;
        let start = packet[1] & 0x40 != 0;
        let mut at = 4;
        if packet[3] & 0x20 != 0 {
            at += 1 + usize::from(packet[4]);
        }
        if packet[3] & 0x10 == 0 || at >= 188 {
            continue;
        }
        let data = &packet[at..];
        let section = |data: &[u8]| {
            let s = &data[1 + usize::from(data[0])..];
            let length = usize::from(u16::from_be_bytes([s[1], s[2]]) & 0x0fff);
            s[..3 + length - 4].to_vec()
        };
        if pid == 0 && start {
            let s = section(data);
            must(s.len() == 12, "not one programme")?;
            table = Some(u16::from_be_bytes([s[10], s[11]]) & 0x1fff);
        } else if Some(pid) == table && start && streams.is_empty() {
            let s = section(data);
            let mut at = 12 + usize::from(u16::from_be_bytes([s[10], s[11]]) & 0x0fff);
            while at + 5 <= s.len() {
                let id = u16::from_be_bytes([s[at + 1], s[at + 2]]) & 0x1fff;
                streams.push((id, s[at], Vec::new()));
                at += 5 + usize::from(u16::from_be_bytes([s[at + 3], s[at + 4]]) & 0x0fff);
            }
        } else if let Some(stream) = streams.iter_mut().find(|s| s.0 == pid) {
            if start {
                must(data.starts_with(&[0, 0, 1]), "no PES header")?;
                let skip = 9 + usize::from(data[8]);
                stream.2.push(data[skip..].to_vec());
            } else {
                let last = stream.2.last_mut().ok_or("a piece begins mid-frame")?;
                last.extend_from_slice(data);
            }
        }
    }
    Ok(streams.into_iter().map(|s| (s.1, s.2)).collect())
}

/// One piece as the player wants it: it can start here, a television can
/// decode it, and it holds the sound and pictures of all its time.
fn piece_is_good(piece: &[u8], seconds: f64) -> Result<bool, String> {
    let streams = demux(piece)?;
    let sound = streams.iter().find(|s| s.0 == 0x0f).ok_or("no AAC sound")?;
    let mut frames = 0;
    for pes in &sound.1 {
        let mut at = 0;
        while at + 7 <= pes.len() {
            let h = &pes[at..];
            must(h[0] == 0xff && h[1] & 0xf0 == 0xf0, "sound not ADTS")?;
            must(h[2] >> 6 == 1, "sound not AAC-LC")?;
            let length = (usize::from(h[3] & 3) << 11)
                | (usize::from(h[4]) << 3)
                | usize::from(h[5] >> 5);
            must(length >= 7, "bad ADTS frame")?;
            at += length;
            frames += 1;
        }
    }
    must(
        f64::from(frames) * 1024.0 / 48000.0 > seconds * 0.8,
        "the sound has gaps",
    )?;
    let Some(picture) = streams.iter().find(|s| s.0 == 0x1b) else {
        return Ok(false);
    };
    let first = picture.1.first().ok_or("no picture in a piece")?;
    let units: Vec<&[u8]> = (0..first.len().saturating_sub(3))
        .filter(|&i| first[i..i + 3] == [0, 0, 1])
        .map(|i| &first[i + 3..])
        .collect();
    let kind = |u: &&[u8]| u[0] & 0x1f;
    must(
        units.first().map(kind) == Some(9),
        "no access unit delimiter",
    )?;
    let sps = units
        .iter()
        .find(|u| kind(u) == 7)
        .ok_or("no SPS at the start")?;
    must(units.iter().any(|u| kind(u) == 5), "no keyframe at the start")?;
    must([66, 77, 100].contains(&sps[1]), "an H.264 profile TVs lack")?;
    must(sps[3] <= 41, "an H.264 level above 4.1")?;
    must(
        picture.1.len() as f64 > seconds * 15.0,
        "too few pictures a second",
    )?;
    Ok(true)
}

/// Whether Cast's own player would take this live stream.
fn live_is_good(media: &serde_json::Value, folder: &Path) -> Result<(), String> {
    let url = media["contentId"].as_str().ok_or("no address")?;
    for (field, want) in [
        ("contentType", "application/vnd.apple.mpegurl"),
        ("streamType", "LIVE"),
        ("hlsSegmentFormat", "ts"),
        ("hlsVideoSegmentFormat", "mpeg2_ts"),
    ] {
        must(media[field] == want, &format!("LOAD lacks {field} {want}"))?;
    }
    let base = url.rsplit_once('/').ok_or("no folder")?.0;
    // With a picture there is a list in front that says what is in it.
    let front = url.ends_with(http::HEAD);
    let url = &if front {
        let list = String::from_utf8_lossy(&web(url, "application/vnd.apple.mpegurl")?).into_owned();
        for part in ["CODECS=\"avc1.", ",mp4a.40.2\"", "RESOLUTION=1"] {
            must(list.contains(part), &format!("the list lacks {part}"))?;
        }
        format!("{base}/{}", list.lines().last().unwrap_or_default())
    } else {
        url.to_string()
    };
    std::fs::write(folder.join("url"), url).map_err(|e| e.to_string())?;
    let list = String::from_utf8_lossy(&web(url, "application/vnd.apple.mpegurl")?).into_owned();
    must(list.starts_with("#EXTM3U"), "not a playlist")?;
    must(
        !list.contains("#EXT-X-ENDLIST") && !list.contains("#EXT-X-PLAYLIST-TYPE"),
        "not a live playlist",
    )?;
    let number = |v: &str| v.trim_end_matches(',').parse::<f64>().ok();
    let target = list
        .lines()
        .find_map(|l| l.strip_prefix("#EXT-X-TARGETDURATION:"))
        .and_then(number)
        .ok_or("no target duration")?;
    let lengths: Vec<f64> = list
        .lines()
        .filter_map(|l| number(l.strip_prefix("#EXTINF:")?))
        .collect();
    must(lengths.len() >= 3, "fewer than three pieces")?;
    must(
        lengths.iter().all(|l| *l <= target),
        "a piece longer than the target",
    )?;
    let names = list
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty());
    let mut stream = Vec::new();
    let mut shows = Vec::new();
    for (name, seconds) in names.zip(lengths) {
        let name = name.rsplit('/').next().unwrap_or(name);
        let piece = web(&format!("{base}/{name}"), "video/mp2t")?;
        shows.push(piece_is_good(&piece, seconds).map_err(|e| format!("{name}: {e}"))?);
        stream.extend(piece);
    }
    let pictures = shows.iter().filter(|s| **s).count();
    must(
        pictures == 0 || pictures == shows.len(),
        "a piece without the picture",
    )?;
    must(front == (pictures > 0), "the list in front is for a picture")?;
    note(folder, if pictures > 0 { "picture and sound" } else { "sound" });
    std::fs::write(folder.join("live.ts"), stream).map_err(|e| e.to_string())
}

/// Whether the player would take the endless file: a head, then pictures at once.
fn stream_is_good(media: &serde_json::Value, folder: &Path) -> Result<(), String> {
    let url = media["contentId"].as_str().ok_or("no address")?;
    let sound = url.ends_with(http::SOUND);
    let kind = if sound { "audio/aac" } else { "video/x-matroska" };
    must(media["contentType"] == kind, "wrong contentType")?;
    must(media["streamType"] == "LIVE", "not LIVE")?;
    // A browser looks at the beginning, leaves, and comes back.
    for seconds in [1, 5] {
        let rest = url.strip_prefix("http://").ok_or("not http")?;
        let (host, path) = rest.split_once('/').ok_or("no path")?;
        let mut s = TcpStream::connect(host).map_err(|e| e.to_string())?;
        s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        write!(s, "GET /{path} HTTP/1.1\r\nHost: {host}\r\nRange: bytes=0-\r\n\r\n")
            .map_err(|e| e.to_string())?;
        let end = std::time::Instant::now() + Duration::from_secs(seconds);
        let (mut all, mut buffer) = (Vec::new(), [0; 65536]);
        while std::time::Instant::now() < end {
            match s.read(&mut buffer) {
                Ok(n) if n > 0 => all.extend_from_slice(&buffer[..n]),
                other => return Err(format!("the stream stopped: {other:?}")),
            }
        }
        let at = all.windows(4).position(|w| w == b"\r\n\r\n").ok_or("no headers")?;
        let head = String::from_utf8_lossy(&all[..at]).to_ascii_lowercase() + "\r\n";
        must(head.starts_with("http/1.1 200"), &head)?;
        must(!head.contains("\r\ncontent-length:"), "an endless file has no length")?;
        must(head.contains("access-control-allow-origin: *"), "no CORS")?;
        must(head.contains(&format!("content-type: {kind}\r\n")), "wrong content type")?;
        let body = &all[at + 4..];
        let begins: &[u8] = if sound { &[0xff, 0xf1] } else { &[0x1a, 0x45, 0xdf, 0xa3] };
        must(body.starts_with(begins), "it does not begin with its head")?;
        let name = if sound { "stream.aac" } else { "stream.mkv" };
        std::fs::write(folder.join(name), body).map_err(|e| e.to_string())?;
    }
    note(folder, "stream");
    Ok(())
}

/// A file as it is.
fn play(url: &str, folder: &Path) {
    let result = get(url).and_then(|data| {
        std::fs::write(folder.join("file"), data).map_err(|e| e.to_string())
    });
    match result {
        Ok(()) => note(folder, "fetched"),
        Err(e) => note(folder, &format!("fetch failed: {e}")),
    }
}

/// What the player says of itself.
fn status(number: u32, state: &str, idle: Option<&str>) -> serde_json::Value {
    let mut one = json!({"mediaSessionId": number, "playerState": state});
    if let Some(why) = idle {
        one["idleReason"] = why.into();
    }
    json!({"type": "MEDIA_STATUS", "status": [one]})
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
        let mut state = ("IDLE", None);
        let mut later = None;
        let mut loads = 0;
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
                        let media = &body["media"];
                        let url = media["contentId"].as_str().unwrap().to_string();
                        note(&folder, &format!("load {}", media["contentType"]));
                        std::fs::write(folder.join("url"), &url).unwrap();
                        // The test may ask for a television that fails.
                        let mode = std::fs::read_to_string(folder.join("mode"));
                        let mode = mode.unwrap_or_default();
                        let live = url.ends_with(".m3u8");
                        let stream = url.ends_with(http::STREAM) || url.ends_with(http::SOUND);
                        loads += 1;
                        if !live && !stream {
                            let folder = folder.clone();
                            std::thread::spawn(move || play(&url, &folder));
                        }
                        // "any": it plays whatever it is given, for trying by hand.
                        let checked = if mode.trim() == "any" {
                            Ok(())
                        } else if live {
                            live_is_good(media, &folder)
                        } else if stream && mode.trim() == "pieces" {
                            Err("this television wants pieces".into())
                        } else if stream {
                            stream_is_good(media, &folder)
                        } else {
                            Ok(())
                        };
                        if let Err(why) = &checked {
                            note(&folder, &format!("refused: {why}"));
                        } else if live || stream {
                            note(&folder, "fetched");
                        }
                        (state, later) = match mode.trim() {
                            _ if checked.is_err() => (("IDLE", Some("ERROR")), None),
                            "error" => (("IDLE", Some("ERROR")), None),
                            "stuck" => (("BUFFERING", None), None),
                            "slow" => (("BUFFERING", None), Some(("PLAYING", None))),
                            _ => (("PLAYING", None), None),
                        };
                        Some(status(loads, state.0, state.1))
                    }
                    "GET_STATUS" => {
                        state = later.take().unwrap_or(state);
                        Some(status(loads, state.0, state.1))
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

/// The live stream of a cast, for `peer` to open in a browser by hand: Cast's
/// player is one. Prints both addresses.
fn serve(ip: &str, peer: &str, folder: PathBuf) {
    use nexus_castd::media::{Out, Picture, Running, Sound};
    let out = Out::Live(&folder);
    let running = Running::start(&Picture::Test, Sound::Test, 1080, &out, |e| panic!("{e}")).unwrap();
    let feed = running.feed().unwrap();
    while !feed.ready() || running.head().is_none() {
        std::thread::sleep(Duration::from_millis(100));
    }
    let source = http::Source::Live {
        folder: folder.clone(),
        head: running.head().unwrap(),
        feed,
    };
    let server = http::Server::start(ip.parse().unwrap(), peer.parse().unwrap(), source).unwrap();
    println!("{}\n{}", server.url(http::STREAM), server.url(http::HEAD));
    loop {
        std::thread::park();
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[1..] {
        ["chromecast", ip, folder, cert, key] => chromecast(ip, folder.into(), cert, key),
        ["dlna", ip, folder] => dlna(ip, folder.into()),
        ["miracast", ip, folder] => miracast(ip, folder.into()),
        ["serve", ip, peer, folder] => serve(ip, peer, folder.into()),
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
