//! Printing through CUPS. Names, states and messages come from printers on
//! the network, so all of it is treated as untrusted: see [`ipp`].

#![forbid(unsafe_code)]

pub mod http;
pub mod ipp;
pub mod words;

use http::Addr;
use ipp::{Group, Message, Value};
use std::{fs::File, io::Read, path::PathBuf, time::Duration};

/// The largest document that is printed.
pub const MAX_DOCUMENT: u64 = 256 << 20;
/// The most printers, jobs and found devices that are listed.
const MAX_LIST: usize = 128;
const QUICK: Duration = Duration::from_secs(10);
/// Adding a printer asks the printer about itself.
const SLOW: Duration = Duration::from_secs(60);

#[derive(Debug)]
pub enum Error {
    /// CUPS or the printer could not be reached.
    Io(std::io::Error),
    /// It said no: the status code and its words.
    Refused(u16, String),
    Bad(&'static str),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io(e) => write!(f, "The print service does not answer: {e}"),
            Error::Refused(0x0401..=0x0403, _) => f.write_str("Not allowed"),
            Error::Refused(code, words) if words.is_empty() => {
                write!(f, "Refused (error {code:#06x})")
            }
            Error::Refused(_, words) => f.write_str(words),
            Error::Bad(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Marker {
    pub name: String,
    /// Per cent, when the printer says.
    pub level: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Printer {
    pub name: String,
    pub info: String,
    /// 3 idle, 4 printing, 5 stopped.
    pub state: i32,
    pub reasons: Vec<String>,
    pub default: bool,
    pub markers: Vec<Marker>,
    pub media: Vec<String>,
    pub media_default: String,
    pub sides: Vec<String>,
    pub sides_default: String,
    pub color: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    pub id: i32,
    pub name: String,
    pub state: i32,
}

/// A printer found but not yet added.
#[derive(Debug, Clone, PartialEq)]
pub struct Device {
    pub uri: String,
    pub name: String,
    /// What the device says it is, to pick a driver.
    pub id: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Options {
    pub copies: u32,
    /// Empty is every page. From 1.
    pub pages: Vec<(u32, u32)>,
    pub media: Option<String>,
    pub sides: Option<String>,
    pub color: Option<bool>,
}

/// A queue name CUPS takes, from a device's own name.
pub fn queue_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let clean = clean.trim_matches('_');
    if clean.is_empty() {
        "Printer".into()
    } else {
        clean.chars().take(120).collect()
    }
}

fn valid_name(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && name.len() <= 127
        && !name
            .chars()
            .any(|c| c.is_control() || matches!(c, ' ' | '/' | '#' | '?' | '\\'));
    ok.then_some(()).ok_or(Error::Bad("Not a printer's name"))
}

fn encoded(name: &str) -> String {
    name.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// Kinds of address a printer can be added by.
const SCHEMES: [&str; 6] = ["ipp", "ipps", "dnssd", "usb", "socket", "lpd"];

fn valid_uri(uri: &str) -> bool {
    uri.len() <= 1000
        && !uri.chars().any(|c| c.is_control() || c == ' ')
        && uri
            .split_once("://")
            .is_some_and(|(s, rest)| SCHEMES.contains(&s) && !rest.is_empty())
}

/// What a person typed as the printer's address: a full one, or a host name or
/// number, which is taken to speak IPP.
pub fn address_uri(typed: &str) -> Option<String> {
    let typed = typed.trim();
    let uri = if typed.contains("://") {
        typed.to_owned()
    } else if typed.contains('/') || typed.is_empty() {
        return None;
    } else if typed.matches(':').count() > 1 && !typed.starts_with('[') {
        format!("ipp://[{typed}]/ipp/print")
    } else {
        format!("ipp://{typed}/ipp/print")
    };
    valid_uri(&uri).then_some(uri)
}

fn user() -> String {
    let uid = rustix::process::getuid().as_raw().to_string();
    std::fs::read_to_string("/etc/passwd")
        .unwrap_or_default()
        .lines()
        .find_map(|l| {
            let mut f = l.split(':');
            let name = f.next()?;
            (f.nth(1)? == uid).then(|| name.to_owned())
        })
        .unwrap_or_else(|| "anonymous".into())
}

/// The CUPS of this computer. Nothing is connected until something is asked,
/// and the socket starts the service.
#[derive(Debug, Clone)]
pub struct Cups {
    addr: Addr,
    user: String,
}

impl Default for Cups {
    fn default() -> Self {
        Self::new()
    }
}

fn str(v: impl Into<String>) -> Value {
    Value::Str(v.into())
}

impl Cups {
    pub fn new() -> Self {
        let socket = std::env::var_os("NEXUS_CUPS_SOCKET")
            .map_or_else(|| "/run/cups/cups.sock".into(), PathBuf::from);
        Self::at(Addr::Unix(socket))
    }

    pub fn at(addr: Addr) -> Self {
        Self { addr, user: user() }
    }

    pub fn send(
        &self,
        mut request: Message,
        path: &str,
        file: Option<(&mut dyn Read, u64)>,
        timeout: Duration,
    ) -> Result<Message> {
        let at = request.groups[0].attrs.len();
        debug_assert!(at >= 2);
        request.groups[0].attrs.push(ipp::Attr {
            name: "requesting-user-name".into(),
            tag: ipp::NAME,
            values: vec![str(&self.user)],
        });
        let (status, body) = http::post(
            &self.addr,
            path,
            &request.encode(),
            file,
            &self.user,
            timeout,
        )?;
        if status == 401 || status == 403 {
            return Err(Error::Refused(0x0403, String::new()));
        }
        if status != 200 {
            return Err(Error::Refused(status, format!("HTTP error {status}")));
        }
        let answer = Message::decode(&body).ok_or(Error::Bad("The answer cannot be read"))?;
        if answer.code >= 0x0100 {
            return Err(Error::Refused(answer.code, answer.status_words()));
        }
        Ok(answer)
    }

    /// A request about one queue.
    fn about(&self, operation: u16, name: &str) -> Result<Message> {
        valid_name(name)?;
        let mut m = Message::request(operation);
        m.add(
            ipp::OPERATION,
            "printer-uri",
            ipp::URI,
            str(format!("ipp://localhost/printers/{}", encoded(name))),
        );
        Ok(m)
    }

    pub fn default_name(&self) -> Result<Option<String>> {
        let mut m = Message::request(0x4001);
        m.add(
            ipp::OPERATION,
            "requested-attributes",
            ipp::KEYWORD,
            str("printer-name"),
        );
        match self.send(m, "/", None, QUICK) {
            Ok(a) => Ok(a
                .groups_of(ipp::PRINTER)
                .find_map(|g| g.str("printer-name"))
                .map(str::to_owned)),
            Err(Error::Refused(0x0406, _)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn printers(&self) -> Result<Vec<Printer>> {
        let mut m = Message::request(0x4002);
        for a in [
            "printer-name",
            "printer-info",
            "printer-state",
            "printer-state-reasons",
            "marker-names",
            "marker-levels",
            "media-supported",
            "media-default",
            "sides-supported",
            "sides-default",
            "print-color-mode-supported",
        ] {
            m.add(ipp::OPERATION, "requested-attributes", ipp::KEYWORD, str(a));
        }
        let answer = match self.send(m, "/", None, QUICK) {
            Ok(a) => a,
            // Not one printer yet.
            Err(Error::Refused(0x0406, _)) => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let default = self.default_name()?;
        Ok(answer
            .groups_of(ipp::PRINTER)
            .filter_map(printer)
            .take(MAX_LIST)
            .map(|mut p| {
                p.default = default.as_deref() == Some(&p.name);
                p
            })
            .collect())
    }

    /// Printers on the network and on USB that could be added. Takes a while.
    pub fn devices(&self) -> Result<Vec<Device>> {
        let mut m = Message::request(0x400b);
        for s in ["dnssd", "ipp", "ipps", "usb"] {
            m.add(ipp::OPERATION, "include-schemes", ipp::NAME, str(s));
        }
        m.add(ipp::OPERATION, "timeout", ipp::INTEGER, Value::Int(6));
        let answer = self.send(m, "/", None, SLOW)?;
        let mut out: Vec<Device> = Vec::new();
        for g in answer.groups_of(ipp::PRINTER) {
            let Some(uri) = g.str("device-uri").filter(|u| valid_uri(u)) else {
                continue;
            };
            let name = [g.str("device-info"), g.str("device-make-and-model")]
                .into_iter()
                .flatten()
                .find(|n| !n.is_empty() && *n != "Unknown")
                .unwrap_or(uri);
            if out.iter().all(|d| d.uri != uri) && out.len() < MAX_LIST {
                out.push(Device {
                    uri: uri.into(),
                    name: name.into(),
                    id: g.str("device-id").unwrap_or("").into(),
                });
            }
        }
        Ok(out)
    }

    /// The driver for a printer that does not describe itself.
    fn driver(&self, id: &str) -> Result<String> {
        let none = Error::Bad("No driver for this printer was found");
        if id.is_empty() {
            return Err(none);
        }
        let mut m = Message::request(0x400c);
        m.add(ipp::OPERATION, "ppd-device-id", ipp::TEXT, str(id));
        m.add(ipp::OPERATION, "limit", ipp::INTEGER, Value::Int(1));
        let answer = self.send(m, "/", None, SLOW)?;
        answer
            .groups_of(ipp::PRINTER)
            .find_map(|g| g.str("ppd-name"))
            .map(str::to_owned)
            .ok_or(none)
    }

    /// Add a queue, not shared. `name` is what [`queue_name`] gives.
    pub fn add(&self, name: &str, uri: &str, info: &str, device_id: &str) -> Result<()> {
        if !valid_uri(uri) {
            return Err(Error::Bad("Not a printer's address"));
        }
        let driverless = ["ipp:", "ipps:", "dnssd:"]
            .iter()
            .any(|s| uri.starts_with(s));
        let ppd = if driverless {
            "everywhere".to_owned()
        } else {
            self.driver(device_id)?
        };
        let mut m = self.about(0x4003, name)?;
        m.add(ipp::PRINTER, "device-uri", ipp::URI, str(uri));
        m.add(ipp::PRINTER, "ppd-name", ipp::NAME, str(ppd));
        m.add(ipp::PRINTER, "printer-info", ipp::TEXT, str(info));
        m.add(
            ipp::PRINTER,
            "printer-is-accepting-jobs",
            ipp::BOOLEAN,
            Value::Bool(true),
        );
        m.add(ipp::PRINTER, "printer-state", ipp::ENUM, Value::Int(3));
        m.add(
            ipp::PRINTER,
            "printer-is-shared",
            ipp::BOOLEAN,
            Value::Bool(false),
        );
        self.send(m, "/admin/", None, SLOW).map(drop)
    }

    fn admin(&self, operation: u16, name: &str) -> Result<()> {
        let m = self.about(operation, name)?;
        self.send(m, "/admin/", None, QUICK).map(drop)
    }

    pub fn remove(&self, name: &str) -> Result<()> {
        self.admin(0x4004, name)
    }

    pub fn set_default(&self, name: &str) -> Result<()> {
        self.admin(0x400a, name)
    }

    pub fn pause(&self, name: &str) -> Result<()> {
        self.admin(0x0010, name)
    }

    pub fn resume(&self, name: &str) -> Result<()> {
        self.admin(0x0011, name)
    }

    /// Set `media` or `sides` as the queue's own default.
    pub fn set_option(&self, name: &str, option: &str, value: &str) -> Result<()> {
        let mut m = self.about(0x4003, name)?;
        m.add(
            ipp::PRINTER,
            &format!("{option}-default"),
            ipp::KEYWORD,
            str(value),
        );
        self.send(m, "/admin/", None, QUICK).map(drop)
    }

    /// What is waiting or being printed.
    pub fn jobs(&self, name: &str) -> Result<Vec<Job>> {
        let mut m = self.about(0x000a, name)?;
        for a in ["job-id", "job-name", "job-state"] {
            m.add(ipp::OPERATION, "requested-attributes", ipp::KEYWORD, str(a));
        }
        m.add(
            ipp::OPERATION,
            "which-jobs",
            ipp::KEYWORD,
            str("not-completed"),
        );
        let answer = self.send(m, "/", None, QUICK)?;
        Ok(answer
            .groups_of(ipp::JOB)
            .filter_map(|g| {
                Some(Job {
                    id: g.int("job-id")?,
                    name: g.str("job-name").unwrap_or("").into(),
                    state: g.int("job-state").unwrap_or(0),
                })
            })
            .take(MAX_LIST)
            .collect())
    }

    pub fn cancel(&self, name: &str, job: i32) -> Result<()> {
        let mut m = self.about(0x0008, name)?;
        m.add(ipp::OPERATION, "job-id", ipp::INTEGER, Value::Int(job));
        self.send(m, "/jobs/", None, QUICK).map(drop)
    }

    /// Print a document; its job number.
    pub fn print(
        &self,
        name: &str,
        document: &mut dyn Read,
        length: u64,
        format: &str,
        title: &str,
        options: &Options,
    ) -> Result<i32> {
        if length == 0 {
            return Err(Error::Bad("There is nothing to print"));
        }
        if length > MAX_DOCUMENT {
            return Err(Error::Bad("The document is too large to print"));
        }
        let mut m = self.about(0x0002, name)?;
        let title = ipp::clean(title.as_bytes());
        let title: String = title.chars().take(100).collect();
        m.add(ipp::OPERATION, "job-name", ipp::NAME, str(title));
        m.add(ipp::OPERATION, "document-format", ipp::MIME, str(format));
        if options.copies > 1 {
            let n = options.copies.min(999) as i32;
            m.add(ipp::JOB, "copies", ipp::INTEGER, Value::Int(n));
            let collated = str("separate-documents-collated-copies");
            m.add(
                ipp::JOB,
                "multiple-document-handling",
                ipp::KEYWORD,
                collated,
            );
        }
        for (a, b) in &options.pages {
            m.add(
                ipp::JOB,
                "page-ranges",
                ipp::RANGE,
                Value::Range(*a as i32, *b as i32),
            );
        }
        if let Some(media) = &options.media {
            m.add(ipp::JOB, "media", ipp::KEYWORD, str(media));
        }
        if let Some(sides) = &options.sides {
            m.add(ipp::JOB, "sides", ipp::KEYWORD, str(sides));
        }
        if let Some(color) = options.color {
            let mode = if color { "color" } else { "monochrome" };
            m.add(ipp::JOB, "print-color-mode", ipp::KEYWORD, str(mode));
        }
        let path = format!("/printers/{}", encoded(name));
        let answer = self.send(m, &path, Some((document, length)), SLOW)?;
        answer
            .groups_of(ipp::JOB)
            .find_map(|g| g.int("job-id"))
            .ok_or(Error::Bad("The printer gave no job number"))
    }

    pub fn test_page(&self, name: &str) -> Result<i32> {
        let path = std::env::var_os("NEXUS_TEST_PAGE")
            .map_or_else(|| "/usr/share/cups/data/testprint".into(), PathBuf::from);
        let mut file = File::open(path)?;
        let length = file.metadata()?.len();
        self.print(
            name,
            &mut file,
            length,
            "application/octet-stream",
            "Test page",
            &Options::default(),
        )
    }
}

fn printer(g: &Group) -> Option<Printer> {
    let name = g.str("printer-name")?.to_owned();
    valid_name(&name).ok()?;
    let names = g.strs("marker-names");
    let markers = g
        .ints("marker-levels")
        .into_iter()
        .take(32)
        .enumerate()
        .map(|(i, level)| Marker {
            name: names.get(i).cloned().unwrap_or_default(),
            level: u8::try_from(level).ok().filter(|l| *l <= 100),
        })
        .collect();
    let few = |name: &str| {
        let mut v = g.strs(name);
        v.truncate(64);
        v
    };
    Some(Printer {
        name,
        info: g.str("printer-info").unwrap_or("").into(),
        state: g.int("printer-state").unwrap_or(0),
        reasons: few("printer-state-reasons"),
        default: false,
        markers,
        media: few("media-supported")
            .into_iter()
            .filter(|m| words::paper_size(m).is_some() && !m.starts_with("custom_"))
            .collect(),
        media_default: g.str("media-default").unwrap_or("").into(),
        sides: few("sides-supported"),
        sides_default: g.str("sides-default").unwrap_or("").into(),
        color: g
            .strs("print-color-mode-supported")
            .iter()
            .any(|m| m == "color"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_and_names() {
        assert_eq!(
            address_uri(" 192.168.1.9 ").as_deref(),
            Some("ipp://192.168.1.9/ipp/print")
        );
        assert_eq!(
            address_uri("fe80::1").as_deref(),
            Some("ipp://[fe80::1]/ipp/print")
        );
        assert_eq!(
            address_uri("socket://x:9100").as_deref(),
            Some("socket://x:9100")
        );
        assert_eq!(address_uri("file:///etc/shadow"), None);
        assert_eq!(address_uri("a b"), None);
        assert_eq!(address_uri("../x"), None);
        assert_eq!(queue_name("HP Office Jet (2)!"), "HP_Office_Jet__2");
        assert_eq!(queue_name("///"), "Printer");
        assert!(valid_name("a/b").is_err());
        assert!(valid_name("Desk_HP").is_ok());
    }

    #[test]
    fn a_printers_answer_is_taken_with_care() {
        let mut m = Message::request(0);
        m.add(ipp::PRINTER, "printer-name", ipp::NAME, str("a b"));
        assert_eq!(printer(&m.groups[1]), None);
        let mut m = Message::request(0);
        m.add(ipp::PRINTER, "printer-name", ipp::NAME, str("ok"));
        m.add(ipp::PRINTER, "marker-levels", ipp::INTEGER, Value::Int(-3));
        m.add(
            ipp::PRINTER,
            "marker-levels",
            ipp::INTEGER,
            Value::Int(1000),
        );
        m.add(ipp::PRINTER, "marker-levels", ipp::INTEGER, Value::Int(40));
        let p = printer(&m.groups[1]).unwrap();
        let levels: Vec<_> = p.markers.iter().map(|m| m.level).collect();
        assert_eq!(levels, [None, None, Some(40)]);
    }
}
