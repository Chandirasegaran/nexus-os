//! A tiny web server on this computer for the tests, with everything a real one
//! can do wrong. It listens on 127.0.0.1; the "lines" of a test are other
//! addresses of the loopback, so the server can tell them apart.

use std::{
    io::{BufRead, BufReader, Write},
    net::{IpAddr, Ipv4Addr, TcpListener, TcpStream},
    sync::{Arc, Mutex},
    time::Duration,
};

pub const A: Ipv4Addr = Ipv4Addr::new(127, 0, 0, 2);
pub const B: Ipv4Addr = Ipv4Addr::new(127, 0, 0, 3);

#[derive(Debug, Clone)]
pub struct Asked {
    pub path: String,
    pub range: Option<(u64, u64)>,
    pub if_range: Option<String>,
    pub cookie: Option<String>,
    pub authorization: Option<String>,
    pub from: IpAddr,
}

impl Asked {
    /// The first request, for one byte.
    pub fn is_probe(&self) -> bool {
        self.range == Some((0, 0))
    }
}

/// What goes wrong with one request.
#[derive(Debug, Clone, PartialEq)]
pub enum Fault {
    None,
    /// Answer with this status.
    Status(u16),
    /// Close after this much of the body.
    Cut(usize),
    /// Send this much of the body, then nothing, with the connection open.
    Stall(usize),
    /// No answer at all.
    Silent,
    /// Close at once.
    Hangup,
    /// The whole file, as if no range had been asked for.
    Whole,
    /// A part from another place than asked for.
    Shifted,
    /// Say that the body is packed.
    Encoded,
    Redirect(String),
}

type Faults = Box<dyn FnMut(&Asked) -> Fault + Send>;

pub struct Site {
    pub data: Arc<Vec<u8>>,
    pub etag: String,
    pub ranges: bool,
    pub disposition: Option<String>,
    /// Say the file is this large.
    pub claim: Option<u64>,
    /// How long 16 kB take, for each address asking.
    pub pace: Box<dyn Fn(&Asked) -> Duration + Send>,
    pub fault: Faults,
    pub log: Vec<Asked>,
}

#[derive(Clone)]
pub struct Server {
    pub site: Arc<Mutex<Site>>,
    pub port: u16,
}

/// Bytes that do not repeat, so that a part in the wrong place shows.
pub fn bytes(n: usize, seed: u32) -> Vec<u8> {
    let mut x = seed | 1;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        })
        .collect()
}

impl Server {
    pub fn new(size: usize) -> Self {
        let site = Arc::new(Mutex::new(Site {
            data: Arc::new(bytes(size, 7)),
            etag: "\"one\"".into(),
            ranges: true,
            disposition: None,
            claim: None,
            pace: Box::new(|_| Duration::from_millis(2)),
            fault: Box::new(|_| Fault::None),
            log: Vec::new(),
        }));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let shared = site.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let site = shared.clone();
                std::thread::spawn(move || answer(stream, &site));
            }
        });
        Self { site, port }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    pub fn set(&self, change: impl FnOnce(&mut Site)) {
        change(&mut self.site.lock().unwrap());
    }

    pub fn fault(&self, fault: impl FnMut(&Asked) -> Fault + Send + 'static) {
        self.set(|s| s.fault = Box::new(fault));
    }

    pub fn log(&self) -> Vec<Asked> {
        self.site.lock().unwrap().log.clone()
    }
}

fn answer(mut stream: TcpStream, site: &Mutex<Site>) {
    let from = stream.peer_addr().unwrap().ip();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let mut asked = Asked {
        path: line.split_whitespace().nth(1).unwrap_or("/").to_owned(),
        range: None,
        if_range: None,
        cookie: None,
        authorization: None,
        from,
    };
    loop {
        line.clear();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
        let Some((name, value)) = line.trim_end().split_once(": ") else {
            continue;
        };
        match name.to_ascii_lowercase().as_str() {
            "range" => {
                asked.range = value
                    .strip_prefix("bytes=")
                    .and_then(|r| r.split_once('-'))
                    .and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)));
            }
            "if-range" => asked.if_range = Some(value.into()),
            "cookie" => asked.cookie = Some(value.into()),
            "authorization" => asked.authorization = Some(value.into()),
            _ => {}
        }
    }
    let (fault, data, etag, range, disposition, claim, pause) = {
        let mut site = site.lock().unwrap();
        site.log.push(asked.clone());
        let fault = (site.fault)(&asked);
        let current = asked.if_range.as_ref().is_none_or(|v| *v == site.etag);
        let range = asked.range.filter(|_| site.ranges && current);
        (
            fault,
            site.data.clone(),
            site.etag.clone(),
            range,
            site.disposition.clone(),
            site.claim,
            (site.pace)(&asked),
        )
    };
    let total = claim.unwrap_or(data.len() as u64);
    let head = |stream: &mut TcpStream, status: &str, extra: &str| {
        write!(
            stream,
            "HTTP/1.1 {status}\r\nConnection: close\r\n{extra}\r\n"
        )
    };
    let empty = "Content-Length: 0\r\n";
    match &fault {
        Fault::Silent => {
            std::thread::sleep(Duration::from_secs(60));
            return;
        }
        Fault::Hangup => return,
        Fault::Status(code) => {
            let _ = head(&mut stream, &format!("{code} No"), empty);
            return;
        }
        Fault::Redirect(to) => {
            let _ = head(
                &mut stream,
                "302 Found",
                &format!("Location: {to}\r\n{empty}"),
            );
            return;
        }
        _ => {}
    }
    let mut extra = format!("ETag: {etag}\r\n");
    if let Some(d) = disposition {
        extra += &format!("Content-Disposition: {d}\r\n");
    }
    if fault == Fault::Encoded {
        extra += "Content-Encoding: gzip\r\n";
    }
    let range = range.filter(|_| fault != Fault::Whole);
    let (status, first, last) = match range {
        Some((first, _)) if first >= total => {
            let _ = head(&mut stream, "416 No", empty);
            return;
        }
        Some((first, last)) => {
            let last = last.min(total - 1);
            let shift = u64::from(fault == Fault::Shifted && !asked.is_probe());
            extra += &format!(
                "Content-Range: bytes {}-{}/{total}\r\n",
                first + shift,
                last + shift
            );
            ("206 Partial Content", first + shift, last + shift + 1)
        }
        None => ("200 OK", 0, total),
    };
    let length = last - first;
    extra += &format!("Content-Length: {length}\r\n");
    if head(&mut stream, status, &extra).is_err() {
        return;
    }
    let end = (last as usize).min(data.len());
    let body = &data[(first as usize).min(end)..end];
    let (most, stall) = match fault {
        Fault::Cut(n) => (n.min(body.len()), false),
        Fault::Stall(n) => (n.min(body.len()), true),
        _ => (body.len(), false),
    };
    for chunk in body[..most].chunks(16 * 1024) {
        std::thread::sleep(pause);
        if stream.write_all(chunk).is_err() {
            return;
        }
    }
    if stall {
        std::thread::sleep(Duration::from_secs(60));
    }
}
