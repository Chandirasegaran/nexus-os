//! The smallest web server that will do: one file, or the pieces of one live
//! stream, under a random path, to one address. Also the small client that
//! talks to a television.

use crate::{Result, media::Feed, net, text};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
    net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const LINE: u64 = 4096;
const HEADERS: usize = 64;
const AT_ONCE: usize = 8;
const WAIT: Duration = Duration::from_secs(10);
/// A file or a piece that takes longer to go out than this without moving.
const STALL: Duration = Duration::from_secs(60);

/// Reads that all together end by a set time: a device that sends a byte now
/// and then cannot hold a thread.
struct Timed {
    stream: TcpStream,
    end: Instant,
}

impl Read for Timed {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let left = self.end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        self.stream.set_read_timeout(Some(left))?;
        self.stream.read(buffer)
    }
}

pub enum Source {
    /// One file; the only name is `media` with the file's ending.
    File { path: PathBuf, name: String },
    /// A live stream: a folder with the playlist and its numbered pieces, the
    /// list in front of it (empty: none), and the same as one endless file.
    Live {
        folder: PathBuf,
        head: String,
        feed: Feed,
    },
}

/// The endless file of a live stream, with and without a picture.
pub const STREAM: &str = "live.mkv";
pub const SOUND: &str = "live.aac";
/// The list in front of the playlist.
pub const HEAD: &str = "main.m3u8";

type Open = Arc<Mutex<BTreeMap<u64, TcpStream>>>;

/// How often the device asked for what, and how it was answered. No names: the
/// path is a secret.
type Asked = Arc<Mutex<BTreeMap<(&'static str, &'static str), u32>>>;

/// Serves until dropped.
pub struct Server {
    address: SocketAddr,
    token: String,
    listener: TcpListener,
    stop: Arc<AtomicBool>,
    /// The connections being answered, to end them with the server.
    open: Open,
    asked: Asked,
}

impl Server {
    /// Listen on `local` for `peer` only.
    pub fn start(local: IpAddr, peer: IpAddr, source: Source) -> Result<Self> {
        let listener = TcpListener::bind((local, 0)).map_err(text)?;
        let address = listener.local_addr().map_err(text)?;
        let token = net::token()?;
        let stop = Arc::new(AtomicBool::new(false));
        let open = Open::default();
        let asked = Asked::default();
        let counts = asked.clone();
        let server = Self {
            address,
            token: token.clone(),
            listener: listener.try_clone().map_err(text)?,
            stop: stop.clone(),
            open: open.clone(),
            asked,
        };
        let source = Arc::new(source);
        std::thread::Builder::new()
            .name("cast-http".into())
            .spawn(move || {
                for (number, stream) in (0u64..).zip(listener.incoming()) {
                    if stop.load(Ordering::SeqCst) {
                        return;
                    }
                    let Ok(stream) = stream else { continue };
                    let from = stream.peer_addr().map(|a| a.ip().to_canonical());
                    if from.ok() != Some(peer.to_canonical()) {
                        continue;
                    }
                    let Ok(copy) = stream.try_clone() else {
                        continue;
                    };
                    {
                        let mut all = lock(&open);
                        if all.len() >= AT_ONCE {
                            continue;
                        }
                        all.insert(number, copy);
                    }
                    let (source, token, open) = (source.clone(), token.clone(), open.clone());
                    let asked = counts.clone();
                    std::thread::spawn(move || {
                        let _ = answer(stream, &token, &source, &asked);
                        // The copy would keep the connection open.
                        if let Some(copy) = lock(&open).remove(&number) {
                            let _ = copy.shutdown(Shutdown::Both);
                        }
                    });
                }
            })
            .map_err(text)?;
        Ok(server)
    }

    /// Whether the device has asked for anything at all.
    pub fn asked(&self) -> bool {
        !lock(&self.asked).is_empty()
    }

    pub fn port(&self) -> u16 {
        self.address.port()
    }

    pub fn url(&self, name: &str) -> String {
        format!("http://{}/{}/{name}", self.address, self.token)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Ends a waiting `accept`, with no need to reach the address.
        let _ = rustix::net::shutdown(&self.listener, rustix::net::Shutdown::Both);
        for stream in lock(&self.open).values() {
            let _ = stream.shutdown(Shutdown::Both);
        }
        let all: Vec<String> = lock(&self.asked)
            .iter()
            .map(|((what, code), n)| format!("{what} {n}x {code}"))
            .collect();
        let all = if all.is_empty() {
            "nothing".into()
        } else {
            all.join(", ")
        };
        eprintln!("nexus-castd: the device fetched: {all}");
    }
}

fn lock<T>(shared: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    shared
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The type a television is told.
pub fn content_type(name: &str) -> &'static str {
    let ending = name
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ending.as_str() {
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "mov" => "video/quicktime",
        "avi" => "video/x-msvideo",
        "ts" => "video/mp2t",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "flac" => "audio/flac",
        "wav" => "audio/wav",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "m3u8" => "application/vnd.apple.mpegurl",
        _ => "application/octet-stream",
    }
}

/// `None`: no `Range`; `Some(None)`: one that cannot be met.
pub fn range(header: Option<&str>, length: u64) -> Option<Option<(u64, u64)>> {
    let spec = header?.strip_prefix("bytes=")?;
    // Several ranges are answered with the whole file.
    if spec.contains(',') {
        return None;
    }
    let (first, last) = spec.split_once('-')?;
    let end = length.checked_sub(1);
    let span = if first.is_empty() {
        let n: u64 = last.parse().ok()?;
        end.filter(|_| n > 0).map(|e| (length.saturating_sub(n), e))
    } else {
        let a: u64 = first.parse().ok()?;
        let b: u64 = if last.is_empty() {
            u64::MAX
        } else {
            last.parse().ok()?
        };
        end.filter(|e| a <= *e && a <= b).map(|e| (a, b.min(e)))
    };
    Some(span)
}

fn line(reader: &mut impl BufRead) -> Result<String> {
    let mut out = String::new();
    reader.take(LINE).read_line(&mut out).map_err(text)?;
    if !out.ends_with('\n') {
        return Err("line too long or cut off".into());
    }
    out.truncate(out.trim_end().len());
    Ok(out)
}

/// The piece of a live stream `name` may be.
fn live_name(name: &str) -> bool {
    name == "live.m3u8"
        || name
            .strip_prefix("seg")
            .and_then(|n| n.strip_suffix(".ts"))
            .is_some_and(|n| n.len() == 5 && n.bytes().all(|b| b.is_ascii_digit()))
}

fn tally(asked: &Asked, name: Option<&str>, code: &'static str) {
    let what = match name {
        Some(name) if name.ends_with(".m3u8") => "playlist",
        Some(STREAM | SOUND) => "stream",
        Some(name) if name.ends_with(".ts") => "piece",
        Some(_) => "file",
        None => "something else",
    };
    let mut all = lock(asked);
    let n = all.entry((what, code)).or_default();
    if *n == 0 {
        eprintln!("nexus-castd: the device asked for the {what}: {code}");
    }
    *n += 1;
}

fn answer(mut stream: TcpStream, token: &str, source: &Source, asked: &Asked) -> Result<()> {
    stream.set_write_timeout(Some(STALL)).map_err(text)?;
    let mut reader = BufReader::new(Timed {
        stream: stream.try_clone().map_err(text)?,
        end: Instant::now() + WAIT,
    });
    let request = line(&mut reader)?;
    let mut wanted = None;
    for n in 0.. {
        let header = line(&mut reader)?;
        if header.is_empty() {
            break;
        }
        if n >= HEADERS {
            return Err("too many headers".into());
        }
        if let Some((key, value)) = header.split_once(':')
            && key.eq_ignore_ascii_case("range")
        {
            wanted = Some(value.trim().to_string());
        }
    }
    let mut words = request.split(' ');
    let method = words.next().unwrap_or_default();
    let path = words.next().unwrap_or_default();
    let name = path
        .strip_prefix('/')
        .and_then(|p| p.strip_prefix(token))
        .and_then(|p| p.strip_prefix('/'));
    let file = name.and_then(|name| match source {
        Source::File { path, name: only } => (name == only).then(|| (path.clone(), name)),
        Source::Live { folder, head, .. } => (live_name(name)
            || matches!(name, STREAM | SOUND)
            || (name == HEAD && !head.is_empty()))
        .then(|| (folder.join(name), name)),
    });
    // Cast's player is a web page: without these it may not read what it fetched.
    let cors = "Access-Control-Allow-Origin: *\r\n\
        Access-Control-Allow-Methods: GET, HEAD, OPTIONS\r\n\
        Access-Control-Allow-Headers: Content-Type, Accept-Encoding, Range\r\n\
        Access-Control-Expose-Headers: Content-Length, Content-Range, Accept-Ranges\r\n";
    let known = file.as_ref().map(|(_, name)| *name);
    let refuse = |stream: &mut TcpStream, code: &'static str| {
        tally(asked, known, code);
        write!(
            stream,
            "HTTP/1.1 {code}\r\n{cors}Content-Length: 0\r\nConnection: close\r\n\r\n"
        )
        .map_err(text)
    };
    if method == "OPTIONS" && file.is_some() {
        return refuse(&mut stream, "204 No Content");
    }
    if method != "GET" && method != "HEAD" {
        return refuse(&mut stream, "405 Method Not Allowed");
    }
    let Some((path, name)) = file else {
        return refuse(&mut stream, "404 Not Found");
    };
    if let Source::Live { head, feed, .. } = source {
        let start = |stream: &mut TcpStream, length: &str| {
            tally(asked, known, "200 OK");
            write!(
                stream,
                "HTTP/1.1 200 OK\r\n{cors}Content-Type: {}\r\n{length}\
                 Cache-Control: no-store\r\nConnection: close\r\n\r\n",
                content_type(name)
            )
            .map_err(text)
        };
        if name == HEAD {
            start(&mut stream, &format!("Content-Length: {}\r\n", head.len()))?;
            return match method {
                "GET" => stream.write_all(head.as_bytes()).map_err(text),
                _ => Ok(()),
            };
        }
        if matches!(name, STREAM | SOUND) {
            // No length: it goes on until somebody stops it.
            start(&mut stream, "")?;
            return match method {
                "GET" => feed.give(&mut stream),
                _ => Ok(()),
            };
        }
    }
    let Ok(mut file) = File::open(path) else {
        return refuse(&mut stream, "404 Not Found");
    };
    let meta = file.metadata().map_err(text)?;
    if !meta.is_file() {
        return refuse(&mut stream, "404 Not Found");
    }
    let length = meta.len();
    let (status, from, count, extra) = match range(wanted.as_deref(), length) {
        None => ("200 OK", 0, length, String::new()),
        Some(Some((a, b))) => (
            "206 Partial Content",
            a,
            b - a + 1,
            format!("Content-Range: bytes {a}-{b}/{length}\r\n"),
        ),
        Some(None) => return refuse(&mut stream, "416 Range Not Satisfiable"),
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\n{cors}Content-Type: {}\r\nContent-Length: {count}\r\n{extra}\
         Accept-Ranges: bytes\r\nCache-Control: no-store\r\ntransferMode.dlna.org: Streaming\r\n\
         contentFeatures.dlna.org: DLNA.ORG_OP=01\r\nConnection: close\r\n\r\n",
        content_type(name)
    )
    .map_err(text)?;
    tally(asked, known, status);
    if method == "GET" {
        file.seek(SeekFrom::Start(from)).map_err(text)?;
        std::io::copy(&mut file.take(count), &mut stream).map_err(text)?;
    }
    Ok(())
}

/// One request to a television. The address is one of the local network; no
/// redirect is followed and the answer is at most 256 KiB.
pub fn fetch(
    to: SocketAddr,
    method: &str,
    path: &str,
    headers: &str,
    body: &str,
) -> Result<String> {
    const MOST: u64 = 256 * 1024;
    let mut stream = TcpStream::connect_timeout(&to, Duration::from_secs(5)).map_err(text)?;
    stream.set_write_timeout(Some(WAIT)).map_err(text)?;
    write!(
        stream,
        "{method} {path} HTTP/1.0\r\nHost: {to}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .map_err(text)?;
    let timed = Timed {
        stream,
        end: Instant::now() + WAIT,
    };
    let mut reader = BufReader::new(timed.take(MOST));
    let status = line(&mut reader)?;
    let code = status.split(' ').nth(1).unwrap_or_default();
    let mut length = None;
    for _ in 0..HEADERS {
        let header = line(&mut reader)?;
        if header.is_empty() {
            break;
        }
        if let Some((key, value)) = header.split_once(':')
            && key.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse::<u64>().ok();
        }
    }
    if code != "200" {
        return Err(format!("the device answered {code}"));
    }
    let mut out = Vec::new();
    reader
        .take(length.unwrap_or(MOST).min(MOST))
        .read_to_end(&mut out)
        .map_err(text)?;
    Ok(String::from_utf8_lossy(&out).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        assert_eq!(range(None, 100), None);
        assert_eq!(range(Some("bytes=0-"), 100), Some(Some((0, 99))));
        assert_eq!(range(Some("bytes=10-19"), 100), Some(Some((10, 19))));
        assert_eq!(range(Some("bytes=90-500"), 100), Some(Some((90, 99))));
        assert_eq!(range(Some("bytes=-10"), 100), Some(Some((90, 99))));
        assert_eq!(range(Some("bytes=100-"), 100), Some(None));
        assert_eq!(range(Some("bytes=5-2"), 100), Some(None));
        assert_eq!(range(Some("bytes=0-"), 0), Some(None));
        assert_eq!(range(Some("bytes=0-1,5-6"), 100), None);
    }

    #[test]
    fn one_file_one_path_one_address() {
        let folder = std::env::temp_dir().join(format!("cast-http-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("secret name.mp4");
        std::fs::write(&path, b"0123456789").unwrap();
        let here: IpAddr = "127.0.0.1".parse().unwrap();
        let source = Source::File {
            path,
            name: "media.mp4".into(),
        };
        let server = Server::start(here, here, source).unwrap();
        let get = |path: &str, extra: &str| {
            let mut s = TcpStream::connect(server.address).unwrap();
            s.set_read_timeout(Some(WAIT)).unwrap();
            write!(s, "GET {path} HTTP/1.1\r\n{extra}\r\n").unwrap();
            let mut out = String::new();
            s.read_to_string(&mut out).unwrap();
            out
        };
        let good = format!("/{}/media.mp4", server.token);
        assert!(get(&good, "").ends_with("\r\n\r\n0123456789"));
        let part = get(&good, "Range: bytes=2-4\r\n");
        assert!(part.starts_with("HTTP/1.1 206") && part.ends_with("234"));
        for bad in [
            "/",
            "/media.mp4",
            &format!("/{}/", server.token),
            &format!("/{}/../secret%20name.mp4", server.token),
        ] {
            assert!(get(bad, "").starts_with("HTTP/1.1 404"), "{bad}");
        }
        drop(server);
        // Another address is not answered at all.
        let other: IpAddr = "192.0.2.1".parse().unwrap();
        let path = folder.join("secret name.mp4");
        let source = Source::File {
            path,
            name: "media.mp4".into(),
        };
        let server = Server::start(here, other, source).unwrap();
        let mut s = TcpStream::connect(server.address).unwrap();
        s.set_read_timeout(Some(WAIT)).unwrap();
        let _ = write!(s, "GET /{}/media.mp4 HTTP/1.1\r\n\r\n", server.token);
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        assert!(out.is_empty());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_silent_device_cannot_keep_the_server() {
        let here: IpAddr = "127.0.0.1".parse().unwrap();
        let source = Source::File {
            path: "/nonexistent".into(),
            name: "x".into(),
        };
        let server = Server::start(here, here, source).unwrap();
        let address = server.address;
        // Connects and says nothing.
        let mut silent = TcpStream::connect(address).unwrap();
        silent.set_read_timeout(Some(WAIT)).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let begun = Instant::now();
        drop(server);
        let mut out = Vec::new();
        let _ = silent.read_to_end(&mut out);
        assert!(out.is_empty() && begun.elapsed() < Duration::from_secs(5));
        // Nothing listens any more.
        std::thread::sleep(Duration::from_millis(100));
        assert!(TcpStream::connect(address).is_err());
    }

    #[test]
    fn only_the_streams_own_pieces() {
        assert!(live_name("live.m3u8") && live_name("seg00012.ts"));
        for bad in ["seg1.ts", "seg000012.ts", "../x", "seg0000a.ts", ""] {
            assert!(!live_name(bad), "{bad}");
        }
    }
}
