//! The little of HTTP that IPP needs: one POST with a time limit, over the
//! CUPS socket or TCP.

use std::{
    io::{self, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    os::unix::net::UnixStream,
    path::PathBuf,
    time::{Duration, Instant},
};

use crate::ipp::MAX_MESSAGE;

const MAX_HEAD: usize = 16 << 10;

#[derive(Debug, Clone, PartialEq)]
pub enum Addr {
    Unix(PathBuf),
    Tcp(String, u16),
}

trait Stream: Read + Write {
    fn limit(&self, left: Duration) -> io::Result<()>;
}

impl Stream for UnixStream {
    fn limit(&self, left: Duration) -> io::Result<()> {
        self.set_read_timeout(Some(left))?;
        self.set_write_timeout(Some(left))
    }
}

impl Stream for TcpStream {
    fn limit(&self, left: Duration) -> io::Result<()> {
        self.set_read_timeout(Some(left))?;
        self.set_write_timeout(Some(left))
    }
}

fn late() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "no answer in time")
}

fn bad() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "not an answer")
}

struct Timed {
    stream: Box<dyn Stream>,
    until: Instant,
}

impl Timed {
    fn left(&self) -> io::Result<()> {
        let left = self
            .until
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(late)?;
        self.stream.limit(left)
    }

    /// Some more bytes onto `buf`; `false` at the end.
    fn more(&mut self, buf: &mut Vec<u8>) -> io::Result<bool> {
        self.left()?;
        let mut chunk = [0; 8192];
        let n = self.stream.read(&mut chunk).map_err(|e| {
            if e.kind() == io::ErrorKind::WouldBlock {
                late()
            } else {
                e
            }
        })?;
        buf.extend_from_slice(&chunk[..n]);
        Ok(n > 0)
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Send `head` and then `len` bytes of `file`; the answer's status and body.
pub fn post(
    addr: &Addr,
    path: &str,
    head: &[u8],
    file: Option<(&mut dyn Read, u64)>,
    user: &str,
    timeout: Duration,
) -> io::Result<(u16, Vec<u8>)> {
    let until = Instant::now() + timeout;
    let (stream, host): (Box<dyn Stream>, String) = match addr {
        Addr::Unix(path) => (Box::new(UnixStream::connect(path)?), "localhost".into()),
        Addr::Tcp(host, port) => {
            let at = (host.as_str(), *port)
                .to_socket_addrs()?
                .next()
                .ok_or_else(bad)?;
            let s = TcpStream::connect_timeout(&at, timeout.min(Duration::from_secs(10)))?;
            (Box::new(s), format!("{host}:{port}"))
        }
    };
    let mut io_ = Timed { stream, until };
    let length = head.len() as u64 + file.as_ref().map_or(0, |f| f.1);
    let mut request = format!(
        "POST {path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/ipp\r\n\
         Content-Length: {length}\r\nConnection: close\r\n"
    );
    // CUPS checks the name against the socket's owner.
    if matches!(addr, Addr::Unix(_)) {
        request.push_str(&format!("Authorization: PeerCred {user}\r\n"));
    }
    request.push_str("\r\n");
    let sent = || -> io::Result<()> {
        io_.left()?;
        io_.stream.write_all(request.as_bytes())?;
        io_.stream.write_all(head)?;
        if let Some((file, len)) = file {
            let mut left = len;
            let mut chunk = vec![0; 64 << 10];
            while left > 0 {
                let want = left.min(chunk.len() as u64) as usize;
                let n = file.read(&mut chunk[..want])?;
                if n == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "the document got shorter",
                    ));
                }
                io_.left()?;
                io_.stream.write_all(&chunk[..n])?;
                left -= n as u64;
            }
        }
        Ok(())
    };
    // A refusal can come before everything is sent; read it then.
    let sent = sent();
    let answer = read_answer(&mut io_);
    match (sent, answer) {
        (_, Ok(answer)) => Ok(answer),
        (Err(e), _) | (Ok(()), Err(e)) => Err(e),
    }
}

fn read_answer(io_: &mut Timed) -> io::Result<(u16, Vec<u8>)> {
    let mut buf = Vec::new();
    let (status, headers) = loop {
        let end = loop {
            if let Some(end) = find(&buf, b"\r\n\r\n") {
                break end;
            }
            if buf.len() > MAX_HEAD || !io_.more(&mut buf)? {
                return Err(bad());
            }
        };
        let head = String::from_utf8_lossy(&buf[..end]).to_ascii_lowercase();
        buf.drain(..end + 4);
        let status: u16 = head
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .ok_or_else(bad)?;
        if status != 100 {
            break (status, head);
        }
    };
    let header = |name: &str| {
        headers
            .lines()
            .find_map(|l| l.strip_prefix(name)?.strip_prefix(':'))
            .map(str::trim)
    };
    if header("transfer-encoding").is_some_and(|v| v.contains("chunked")) {
        let mut body = Vec::new();
        loop {
            let end = loop {
                if let Some(end) = find(&buf, b"\r\n") {
                    break end;
                }
                if buf.len() > MAX_HEAD || !io_.more(&mut buf)? {
                    return Err(bad());
                }
            };
            let line = std::str::from_utf8(&buf[..end]).map_err(|_| bad())?;
            let size = line.split(';').next().unwrap_or("").trim();
            let size = usize::from_str_radix(size, 16).map_err(|_| bad())?;
            buf.drain(..end + 2);
            if size == 0 {
                return Ok((status, body));
            }
            if size > MAX_MESSAGE || body.len() + size > MAX_MESSAGE {
                return Err(bad());
            }
            while buf.len() < size + 2 {
                if !io_.more(&mut buf)? {
                    return Err(bad());
                }
            }
            body.extend_from_slice(&buf[..size]);
            buf.drain(..size + 2);
        }
    }
    let length: Option<usize> = header("content-length").and_then(|v| v.parse().ok());
    if length.is_some_and(|n| n > MAX_MESSAGE) {
        return Err(bad());
    }
    while length.is_none_or(|n| buf.len() < n) {
        if buf.len() > MAX_MESSAGE {
            return Err(bad());
        }
        if !io_.more(&mut buf)? {
            if length.is_some() {
                return Err(bad());
            }
            break;
        }
    }
    if let Some(n) = length {
        buf.truncate(n);
    }
    Ok((status, buf))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    fn served(answer: &'static [u8], hold: bool) -> io::Result<(u16, Vec<u8>)> {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("nx-http-{}-{n}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path)?;
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut got = [0; 4096];
            let _ = s.read(&mut got);
            let _ = s.write_all(answer);
            if hold {
                std::thread::sleep(Duration::from_millis(600));
            }
        });
        let out = post(
            &Addr::Unix(path.clone()),
            "/",
            b"x",
            None,
            "me",
            Duration::from_millis(300),
        );
        server.join().unwrap();
        let _ = std::fs::remove_file(path);
        out
    }

    #[test]
    fn answers_are_read_within_limits() {
        let ok = served(
            b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nab\r\n1\r\nc\r\n0\r\n\r\n",
            false,
        );
        assert_eq!(ok.unwrap(), (200, b"abc".to_vec()));
        let ok = served(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nabZZZ", false);
        assert_eq!(ok.unwrap(), (200, b"ab".to_vec()));
        assert!(
            served(
                b"HTTP/1.1 200 OK\r\nContent-Length: 99999999999\r\n\r\n",
                false
            )
            .is_err()
        );
        assert!(
            served(
                b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nffffffffff\r\n",
                false
            )
            .is_err()
        );
        let slow = served(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\n", true);
        assert_eq!(slow.unwrap_err().kind(), io::ErrorKind::TimedOut);
    }
}
