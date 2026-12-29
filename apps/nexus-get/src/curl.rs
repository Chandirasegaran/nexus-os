//! One request, made by `/usr/bin/curl`.
//!
//! The address, the headers (with any cookie), the range and the line all go to
//! curl on its standard input, never in its arguments, which other users of
//! this computer can read. Nothing here is ever printed or logged.

use std::{
    ffi::OsString,
    fmt,
    io::{self, Read, Write},
    net::Ipv4Addr,
    process::{Child, ChildStderr, ChildStdout, Command, Stdio},
    time::Duration,
};

/// Debian's curl, which gets Debian's security fixes.
pub const CURL: &str = "/usr/bin/curl";
/// The longest address and header we take.
const LONGEST_URL: usize = 16 * 1024;
const LONGEST_HEADER: usize = 32 * 1024;
/// A server's headers, all together.
const LONGEST_HEAD: usize = 64 * 1024;
/// What curl needs of our environment: a proxy and where certificates are.
const KEPT: [&str; 10] = [
    "http_proxy",
    "https_proxy",
    "HTTPS_PROXY",
    "all_proxy",
    "ALL_PROXY",
    "no_proxy",
    "NO_PROXY",
    "CURL_CA_BUNDLE",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
];
/// Marks curl's note of where a redirect leads, on its standard error.
const TO: &str = "NEXUS-TO:";

/// What the server is told besides the address. Kept in memory only.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Headers {
    pub cookie: Option<String>,
    pub authorization: Option<String>,
    pub referer: Option<String>,
    pub user_agent: Option<String>,
    pub accept_language: Option<String>,
}

impl fmt::Debug for Headers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Headers(***)")
    }
}

impl Headers {
    fn all(&self) -> [(&'static str, &Option<String>); 5] {
        [
            ("Cookie", &self.cookie),
            ("Authorization", &self.authorization),
            ("Referer", &self.referer),
            ("User-Agent", &self.user_agent),
            ("Accept-Language", &self.accept_language),
        ]
    }

    /// Without what proves who the person is, or says where they were: for
    /// another server.
    pub fn for_strangers(&self) -> Self {
        Self {
            cookie: None,
            authorization: None,
            referer: None,
            ..self.clone()
        }
    }
}

/// Why a request could not be made or understood.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Bad {
    /// Not an `http` or `https` address, or one we do not take.
    Address,
    /// A value with a line break or a NUL, or one that is far too long.
    Value,
}

/// Whether `url` is one we fetch. Anything curl and we could read differently
/// is refused.
pub fn check_url(url: &str) -> Result<(), Bad> {
    let lower = url.to_ascii_lowercase();
    let http = lower.starts_with("http://") || lower.starts_with("https://");
    let odd = url.bytes().any(|b| b <= b' ' || b == 0x7f || b == b'\\');
    if !http || odd || url.len() > LONGEST_URL || origin(url).is_none() {
        return Err(Bad::Address);
    }
    Ok(())
}

/// Scheme, host and port: what decides whether a cookie may go there.
pub fn origin(url: &str) -> Option<(String, String, u16)> {
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit('@').next()?;
    let (host, port) = match host_port.strip_prefix('[') {
        Some(six) => {
            let (host, after) = six.split_once(']')?;
            (host, after.strip_prefix(':'))
        }
        None => match host_port.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (host_port, None),
        },
    };
    if host.is_empty() {
        return None;
    }
    let port = match port {
        None | Some("") => match scheme.as_str() {
            "https" => 443,
            "http" => 80,
            _ => return None,
        },
        Some(port) => port.parse().ok()?,
    };
    Some((scheme, host.to_ascii_lowercase(), port))
}

/// `text` as a quoted word of curl's config, where only `\` and `"` need
/// escaping and a line break would start another option.
pub fn quote(text: &str) -> Result<String, Bad> {
    if text.len() > LONGEST_HEADER || text.contains(['\r', '\n', '\0']) {
        return Err(Bad::Value);
    }
    Ok(format!(
        "\"{}\"",
        text.replace('\\', "\\\\").replace('"', "\\\"")
    ))
}

/// One `GET`.
#[derive(Clone)]
pub struct Fetch<'a> {
    pub url: &'a str,
    pub headers: &'a Headers,
    /// First and last byte.
    pub range: Option<(u64, u64)>,
    /// The `ETag` or date the parts must still have.
    pub if_range: Option<&'a str>,
    /// The line's address, which Boost's rule sends over that line.
    pub from: Option<Ipv4Addr>,
    /// Longest wait for a connection, and for the next byte.
    pub patience: Duration,
}

impl Fetch<'_> {
    /// What curl reads on its standard input.
    pub fn config(&self) -> Result<String, Bad> {
        check_url(self.url)?;
        let seconds = self.patience.as_secs().max(1);
        let mut out = format!(
            "silent\ninclude\nsuppress-connect-headers\nno-buffer\ngloboff\n\
             proto = \"=http,https\"\nproto-redir = \"=http,https\"\n\
             connect-timeout = {seconds}\nspeed-limit = 1\nspeed-time = {}\n\
             header = \"Accept: */*\"\nheader = \"Accept-Encoding: identity\"\n",
            // Ours notices a stall first; this is for a curl left behind.
            seconds * 4
        );
        for (name, value) in self.headers.all() {
            if let Some(value) = value.as_deref().filter(|v| !v.is_empty()) {
                out += &format!("header = {}\n", quote(&format!("{name}: {value}"))?);
            }
        }
        if let Some((first, last)) = self.range {
            out += &format!("range = \"{first}-{last}\"\n");
        }
        if let Some(validator) = self.if_range {
            out += &format!("header = {}\n", quote(&format!("If-Range: {validator}"))?);
        }
        if let Some(from) = self.from {
            out += &format!("ipv4\ninterface = \"host!{from}\"\n");
        }
        out += &format!("write-out = \"%{{stderr}}{TO}%{{redirect_url}}\\n\"\n");
        out += &format!("url = {}\n", quote(self.url)?);
        Ok(out)
    }

    /// Start curl. [`Running::head`] waits for the server's answer.
    pub fn start(&self, curl: &std::path::Path) -> io::Result<Running> {
        let config = self
            .config()
            .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        let kept: Vec<(&str, OsString)> = KEPT
            .iter()
            .filter_map(|n| Some((*n, std::env::var_os(n)?)))
            .collect();
        let mut child = Command::new(curl)
            // `-q` first: no .curlrc is read.
            .args(["-q", "-K", "-"])
            .env_clear()
            .envs(kept)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let written = child
            .stdin
            .take()
            .map_or(Ok(()), |mut stdin| stdin.write_all(config.as_bytes()));
        let stdout = child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?;
        let stderr = child.stderr.take().ok_or(io::ErrorKind::BrokenPipe)?;
        let mut running = Running {
            child,
            stdout,
            stderr,
            early: Vec::new(),
        };
        if let Err(e) = written {
            running.stop();
            return Err(e);
        }
        Ok(running)
    }
}

/// The server's answer, before its body.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Head {
    pub status: u16,
    pub length: Option<u64>,
    /// `Content-Range: bytes first-last/total`.
    pub range: Option<(u64, u64, u64)>,
    pub etag: Option<String>,
    pub modified: Option<String>,
    pub disposition: Option<String>,
    /// The body is packed, whatever we asked for.
    pub encoded: bool,
}

impl Head {
    /// What tells one version of the file from another: a strong `ETag`, or
    /// else the date it changed.
    pub fn validator(&self) -> Option<&str> {
        self.etag
            .as_deref()
            .filter(|e| !e.starts_with("W/"))
            .or(self.modified.as_deref())
    }

    /// The first block of `text`, which ends with an empty line.
    pub fn parse(text: &str) -> Option<Head> {
        let mut lines = text.split("\r\n");
        let status = lines.next()?;
        if !status.starts_with("HTTP/") {
            return None;
        }
        let mut head = Head {
            status: status.split_whitespace().nth(1)?.parse().ok()?,
            ..Head::default()
        };
        for line in lines {
            let Some((name, value)) = line.split_once(':') else {
                continue;
            };
            let value = value.trim();
            match name.to_ascii_lowercase().as_str() {
                "content-length" => head.length = value.parse().ok(),
                "content-range" => head.range = content_range(value),
                "etag" => head.etag = Some(value.to_owned()),
                "last-modified" => head.modified = Some(value.to_owned()),
                "content-disposition" => head.disposition = Some(value.to_owned()),
                "content-encoding" => head.encoded |= !value.eq_ignore_ascii_case("identity"),
                _ => {}
            }
        }
        Some(head)
    }
}

fn content_range(value: &str) -> Option<(u64, u64, u64)> {
    let (range, total) = value.strip_prefix("bytes ")?.split_once('/')?;
    let (first, last) = range.split_once('-')?;
    let found = (
        first.trim().parse().ok()?,
        last.trim().parse().ok()?,
        total.trim().parse().ok()?,
    );
    (found.0 <= found.1 && found.1 < found.2).then_some(found)
}

/// A curl that runs.
pub struct Running {
    child: Child,
    stdout: ChildStdout,
    stderr: ChildStderr,
    /// Body that came with the headers.
    early: Vec<u8>,
}

/// How a request ended.
#[derive(Debug, Default)]
pub struct Ended {
    /// curl's exit code; 0 is well.
    pub code: Option<i32>,
    /// Where a redirect leads.
    pub to: Option<String>,
}

impl Running {
    pub fn id(&self) -> i32 {
        self.child.id() as i32
    }

    /// Wait for the headers. `None` when curl gave none we understand.
    pub fn head(&mut self) -> Option<Head> {
        let mut got = Vec::new();
        let mut buffer = [0; 4096];
        loop {
            while let Some(end) = got.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = Head::parse(&String::from_utf8_lossy(&got[..end]))?;
                got.drain(..end + 4);
                // "100 Continue" and the like come before the answer.
                if head.status >= 200 {
                    self.early = got;
                    return Some(head);
                }
            }
            if got.len() > LONGEST_HEAD {
                return None;
            }
            match self.stdout.read(&mut buffer) {
                Ok(0) | Err(_) => return None,
                Ok(n) => got.extend_from_slice(&buffer[..n]),
            }
        }
    }

    /// The next piece of the body; 0 at its end.
    pub fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.early.is_empty() {
            return self.stdout.read(buffer);
        }
        let n = self.early.len().min(buffer.len());
        buffer[..n].copy_from_slice(&self.early[..n]);
        self.early.drain(..n);
        Ok(n)
    }

    pub fn stop(&mut self) {
        let _ = self.child.kill();
    }

    /// Wait for curl to end, after the body or after [`Running::stop`].
    pub fn end(mut self) -> Ended {
        // Whatever is left would keep it waiting for a reader.
        drop(self.stdout);
        let mut said = Vec::new();
        let _ = (&mut self.stderr).take(1 << 16).read_to_end(&mut said);
        let code = self.child.wait().ok().and_then(|s| s.code());
        let to = String::from_utf8_lossy(&said)
            .lines()
            .find_map(|l| l.strip_prefix(TO))
            .filter(|u| !u.is_empty())
            .map(str::to_owned);
        Ended { code, to }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_cannot_become_another_option() {
        assert_eq!(quote(r#"a "b" \c"#).unwrap(), r#""a \"b\" \\c""#);
        assert_eq!(quote("tab\there").unwrap(), "\"tab\there\"");
        for bad in ["a\nurl = http://x", "a\rb", "a\0b"] {
            assert_eq!(quote(bad), Err(Bad::Value), "{bad:?}");
        }
        assert_eq!(quote(&"x".repeat(LONGEST_HEADER + 1)), Err(Bad::Value));
        let headers = Headers {
            cookie: Some("a=1\r\nHost: elsewhere".into()),
            ..Headers::default()
        };
        let fetch = Fetch {
            url: "http://example.com/",
            headers: &headers,
            range: None,
            if_range: None,
            from: None,
            patience: Duration::from_secs(5),
        };
        assert_eq!(fetch.config(), Err(Bad::Value));
    }

    #[test]
    fn only_plain_web_addresses() {
        for good in [
            "http://a.example/x",
            "HTTPS://u:p@a.example:8443/x?y=1",
            "http://[::1]:80/",
        ] {
            assert_eq!(check_url(good), Ok(()), "{good}");
        }
        for bad in [
            "file:///etc/passwd",
            "ftp://a/x",
            "data:text/plain,hi",
            "blob:https://a/1",
            "http://",
            "http://a b/",
            "http://a\n/",
            "http://a\\@b/",
            "@/etc/passwd",
            "http://a:port/",
        ] {
            assert_eq!(check_url(bad), Err(Bad::Address), "{bad:?}");
        }
    }

    #[test]
    fn the_same_server_has_the_same_origin() {
        let at = |u| origin(u).unwrap();
        assert_eq!(at("http://A.example/x"), at("http://a.example:80/y?z"));
        assert_ne!(at("http://a.example/"), at("https://a.example/"));
        assert_ne!(at("http://a.example/"), at("http://a.example:81/"));
        assert_ne!(at("http://a.example/"), at("http://b.a.example/"));
        assert_eq!(at("http://evil.example#@good.example/").1, "evil.example");
        assert_eq!(at("http://good.example@evil.example/").1, "evil.example");
    }

    #[test]
    fn answers_are_read() {
        let head = Head::parse(
            "HTTP/2 206 \r\ncontent-range: bytes 5-9/100\r\nContent-Length: 5\r\n\
             ETag: \"v1\"\r\nLast-Modified: then",
        )
        .unwrap();
        assert_eq!(
            (head.status, head.length, head.range),
            (206, Some(5), Some((5, 9, 100)))
        );
        assert_eq!(head.validator(), Some("\"v1\""));
        assert!(!head.encoded);
        let weak =
            Head::parse("HTTP/1.1 200 OK\r\nETag: W/\"v\"\r\nContent-Encoding: gzip").unwrap();
        assert_eq!(weak.validator(), None);
        assert!(weak.encoded);
        for bad in [
            "bytes */100",
            "bytes 9-5/100",
            "bytes 5-100/100",
            "bytes 0-1/*",
            "5-9/100",
        ] {
            assert_eq!(content_range(bad), None, "{bad}");
        }
        assert_eq!(format!("{:?}", Headers::default()), "Headers(***)");
    }
}
