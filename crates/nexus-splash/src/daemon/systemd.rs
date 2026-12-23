//! The few D-Bus calls the shutdown screen makes on systemd's private socket,
//! which works when the system bus is already gone. systemd names itself as
//! the sender there, which zbus rejects, so the messages are read here.

use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

const SOCKET: &str = "/run/systemd/private";
const LIMIT: usize = 4 << 20;

fn pad(out: &mut Vec<u8>, to: usize) {
    out.resize(out.len().next_multiple_of(to), 0);
}

fn put_u32(out: &mut Vec<u8>, v: u32) {
    pad(out, 4);
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_string(out: &mut Vec<u8>, s: &str) {
    put_u32(out, s.len() as u32);
    out.extend_from_slice(s.as_bytes());
    out.push(0);
}

fn put_signature(out: &mut Vec<u8>, s: &str) {
    out.push(s.len() as u8);
    out.extend_from_slice(s.as_bytes());
    out.push(0);
}

/// A method call whose arguments are all strings.
fn call(serial: u32, path: &str, interface: &str, member: &str, args: &[&str]) -> Vec<u8> {
    let mut body = Vec::new();
    for a in args {
        put_string(&mut body, a);
    }
    let mut fields = Vec::new();
    // The array starts at offset 16, a multiple of 8, so offsets agree.
    for (code, kind, value) in [(1, "o", path), (2, "s", interface), (3, "s", member)] {
        pad(&mut fields, 8);
        fields.push(code);
        put_signature(&mut fields, kind);
        put_string(&mut fields, value);
    }
    if !args.is_empty() {
        pad(&mut fields, 8);
        fields.push(8);
        put_signature(&mut fields, "g");
        put_signature(&mut fields, &"s".repeat(args.len()));
    }
    let mut out = vec![b'l', 1, 0, 1];
    put_u32(&mut out, body.len() as u32);
    put_u32(&mut out, serial);
    put_u32(&mut out, fields.len() as u32);
    out.extend_from_slice(&fields);
    pad(&mut out, 8);
    out.extend_from_slice(&body);
    out
}

/// Reads values out of a message body or header.
pub struct Cursor<'a> {
    data: &'a [u8],
    at: usize,
}

fn broken() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "a message that cannot be read")
}

impl<'a> Cursor<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    fn align(&mut self, to: usize) {
        self.at = self.at.next_multiple_of(to);
    }

    fn take(&mut self, n: usize) -> io::Result<&'a [u8]> {
        let end = self.at.checked_add(n).ok_or_else(broken)?;
        let out = self.data.get(self.at..end).ok_or_else(broken)?;
        self.at = end;
        Ok(out)
    }

    pub fn u8(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }

    pub fn u32(&mut self) -> io::Result<u32> {
        self.align(4);
        Ok(u32::from_le_bytes(
            self.take(4)?.try_into().map_err(|_| broken())?,
        ))
    }

    pub fn u64(&mut self) -> io::Result<u64> {
        self.align(8);
        Ok(u64::from_le_bytes(
            self.take(8)?.try_into().map_err(|_| broken())?,
        ))
    }

    pub fn string(&mut self) -> io::Result<String> {
        let n = self.u32()? as usize;
        let s = String::from_utf8_lossy(self.take(n)?).into_owned();
        self.take(1)?;
        Ok(s)
    }

    pub fn signature(&mut self) -> io::Result<String> {
        let n = usize::from(self.u8()?);
        let s = String::from_utf8_lossy(self.take(n)?).into_owned();
        self.take(1)?;
        Ok(s)
    }
}

#[derive(Debug)]
pub struct Unit {
    pub name: String,
    pub kind: String,
    pub state: String,
    pub path: String,
}

/// The answer of `ListJobs`: `a(usssoo)`.
fn jobs(body: &[u8]) -> io::Result<Vec<Unit>> {
    let mut c = Cursor::new(body);
    let length = c.u32()? as usize;
    c.align(8);
    let end = c.at + length;
    let mut out = Vec::new();
    while c.at < end {
        c.align(8);
        c.u32()?;
        let (name, kind, state) = (c.string()?, c.string()?, c.string()?);
        c.string()?;
        let path = c.string()?;
        out.push(Unit {
            name,
            kind,
            state,
            path,
        });
    }
    Ok(out)
}

pub enum Value {
    Text(String),
    Number(u64),
}

pub struct Systemd {
    stream: UnixStream,
    serial: u32,
}

impl Systemd {
    pub fn connect() -> io::Result<Self> {
        let mut stream = UnixStream::connect(SOCKET)?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        stream.set_write_timeout(Some(Duration::from_secs(2)))?;
        // SAFETY: getuid cannot fail.
        let uid = unsafe { libc::getuid() }.to_string();
        let hex: String = uid.bytes().map(|b| format!("{b:02x}")).collect();
        stream.write_all(format!("\0AUTH EXTERNAL {hex}\r\n").as_bytes())?;
        let mut reply = Vec::new();
        while !reply.ends_with(b"\r\n") && reply.len() < 512 {
            let mut byte = [0];
            stream.read_exact(&mut byte)?;
            reply.push(byte[0]);
        }
        if !reply.starts_with(b"OK ") {
            return Err(broken());
        }
        stream.write_all(b"BEGIN\r\n")?;
        // systemd leaves a call unanswered that reaches it in one read with
        // the end of the handshake, so let it take that in first.
        std::thread::sleep(Duration::from_millis(100));
        Ok(Self { stream, serial: 0 })
    }

    /// Returns the body of the answer.
    fn ask(
        &mut self,
        path: &str,
        interface: &str,
        member: &str,
        args: &[&str],
    ) -> io::Result<Vec<u8>> {
        self.serial += 1;
        self.stream
            .write_all(&call(self.serial, path, interface, member, args))?;
        // Signals come in between.
        let until = std::time::Instant::now() + Duration::from_secs(2);
        while std::time::Instant::now() < until {
            let mut head = [0u8; 16];
            self.stream.read_exact(&mut head)?;
            if head[0] != b'l' {
                return Err(broken());
            }
            let mut c = Cursor::new(&head[4..]);
            let body_length = c.u32()? as usize;
            c.u32()?;
            let fields_length = c.u32()? as usize;
            if body_length > LIMIT || fields_length > LIMIT {
                return Err(broken());
            }
            let mut rest = vec![0; fields_length.next_multiple_of(8) + body_length];
            self.stream.read_exact(&mut rest)?;
            if reply_serial(&rest[..fields_length])? != Some(self.serial) {
                continue;
            }
            // 2 is an answer, 3 an error.
            if head[1] != 2 {
                return Err(io::Error::other("systemd refused the call"));
            }
            return Ok(rest.split_off(fields_length.next_multiple_of(8)));
        }
        Err(io::ErrorKind::TimedOut.into())
    }

    pub fn list_jobs(&mut self) -> io::Result<Vec<Unit>> {
        let body = self.ask(
            "/org/freedesktop/systemd1",
            "org.freedesktop.systemd1.Manager",
            "ListJobs",
            &[],
        )?;
        jobs(&body)
    }

    /// A string or `t` property of a unit or job object.
    pub fn property(&mut self, path: &str, interface: &str, name: &str) -> Option<Value> {
        let interface = format!("org.freedesktop.systemd1.{interface}");
        let body = self
            .ask(
                path,
                "org.freedesktop.DBus.Properties",
                "Get",
                &[&interface, name],
            )
            .ok()?;
        let mut c = Cursor::new(&body);
        match c.signature().ok()?.as_str() {
            "s" => c.string().ok().map(Value::Text),
            "t" => c.u64().ok().map(Value::Number),
            _ => None,
        }
    }
}

fn reply_serial(fields: &[u8]) -> io::Result<Option<u32>> {
    let mut c = Cursor::new(fields);
    while c.at < fields.len() {
        c.align(8);
        if c.at >= fields.len() {
            break;
        }
        let code = c.u8()?;
        match c.signature()?.as_str() {
            "u" => {
                let v = c.u32()?;
                if code == 5 {
                    return Ok(Some(v));
                }
            }
            "s" | "o" => {
                c.string()?;
            }
            "g" => {
                c.signature()?;
            }
            _ => return Err(broken()),
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_are_laid_out_as_dbus_wants() {
        let m = call(7, "/a", "b.c", "D", &["x"]);
        assert_eq!(&m[..4], b"l\x01\0\x01");
        // Body: one string "x".
        assert_eq!(&m[4..8], 6u32.to_le_bytes());
        assert_eq!(&m[8..12], 7u32.to_le_bytes());
        assert_eq!(&m[m.len() - 6..], b"\x01\0\0\0x\0");
        assert_eq!((m.len() - 6) % 8, 0);
        let fields = u32::from_le_bytes(m[12..16].try_into().unwrap()) as usize;
        assert_eq!(reply_serial(&m[16..16 + fields]).unwrap(), None);
    }

    #[test]
    fn job_lists_are_read() {
        let mut body = Vec::new();
        let mut entry = Vec::new();
        put_u32(&mut entry, 1);
        for s in ["a.service", "stop", "running", "/job/1", "/unit/a"] {
            put_string(&mut entry, s);
        }
        put_u32(&mut body, entry.len() as u32);
        pad(&mut body, 8);
        body.extend_from_slice(&entry);
        let list = jobs(&body).unwrap();
        assert_eq!(
            (
                list[0].name.as_str(),
                list[0].kind.as_str(),
                list[0].path.as_str()
            ),
            ("a.service", "stop", "/unit/a")
        );
    }

    #[test]
    fn nonsense_is_an_error() {
        assert!(jobs(&[255, 255, 255, 255, 0]).is_err());
        assert!(Cursor::new(&[9, 0, 0, 0, 1]).string().is_err());
    }
}
