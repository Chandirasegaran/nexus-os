//! Disk passwords. What is typed stays in one buffer that never moves, is
//! locked in memory and is wiped when dropped. It is never logged.

use std::os::unix::net::{UnixDatagram, UnixStream};
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

const CAPACITY: usize = 512;

pub struct Secret(Zeroizing<Vec<u8>>);

impl Default for Secret {
    fn default() -> Self {
        Self::new()
    }
}

impl Secret {
    pub fn new() -> Self {
        let bytes = Zeroizing::new(Vec::<u8>::with_capacity(CAPACITY));
        // SAFETY: the pointer and capacity are the vector's own allocation.
        unsafe { libc::mlock(bytes.as_ptr().cast(), bytes.capacity()) };
        Self(bytes)
    }

    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn characters(&self) -> usize {
        self.0.iter().filter(|&&b| b & 0xC0 != 0x80).count()
    }

    fn push(&mut self, byte: u8) {
        // One byte is kept free so that the vector never reallocates.
        if self.0.len() < CAPACITY - 1 {
            self.0.push(byte);
        }
    }

    fn backspace(&mut self) {
        while let Some(byte) = self.0.pop() {
            if byte & 0xC0 != 0x80 {
                break;
            }
        }
    }

    fn clear(&mut self) {
        for b in self.0.iter_mut() {
            *b = 0;
        }
        self.0.clear();
    }

    /// Takes keys as the console sends them. Returns true at Enter.
    pub fn keys(&mut self, input: &[u8]) -> bool {
        let mut i = 0;
        while i < input.len() {
            match input[i] {
                b'\r' | b'\n' => return true,
                0x7F | 0x08 => self.backspace(),
                0x15 => self.clear(),
                // Escape alone clears; an arrow or function key is skipped.
                0x1B => {
                    if i + 1 == input.len() {
                        self.clear();
                    } else {
                        i += 1;
                        while i + 1 < input.len()
                            && !(input[i + 1].is_ascii_alphabetic() || input[i + 1] == b'~')
                        {
                            i += 1;
                        }
                        i += 1;
                    }
                }
                b if b >= 0x20 => self.push(b),
                _ => {}
            }
            i += 1;
        }
        false
    }
}

/// Where the answer goes.
pub enum Reply {
    /// `nexus-splash ask-password`, run by cryptsetup.
    Client(UnixStream),
    /// A systemd password request.
    Agent { socket: PathBuf, file: PathBuf },
}

pub struct Request {
    pub message: String,
    pub echo: bool,
    pub reply: Reply,
}

impl Request {
    pub fn answer(self, secret: &Secret) {
        use std::io::Write;
        match self.reply {
            Reply::Client(mut stream) => {
                let _ = stream
                    .write_all(format!("ok {}\n", secret.bytes().len()).as_bytes())
                    .and_then(|()| stream.write_all(secret.bytes()));
            }
            Reply::Agent { socket, .. } => {
                let mut packet = Zeroizing::new(Vec::with_capacity(secret.bytes().len() + 1));
                packet.push(b'+');
                packet.extend_from_slice(secret.bytes());
                if let Ok(out) = UnixDatagram::unbound() {
                    let _ = out.send_to(&packet, socket);
                }
            }
        }
    }
}

/// A request file of systemd's password agent protocol.
fn parse(text: &str, path: &Path, now_us: u64) -> Option<Request> {
    let get = |key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(key).and_then(|l| l.strip_prefix('=')))
    };
    let socket = PathBuf::from(get("Socket")?);
    let until: u64 = get("NotAfter").and_then(|v| v.parse().ok()).unwrap_or(0);
    let pid: i32 = get("PID").and_then(|v| v.parse().ok()).unwrap_or(0);
    // SAFETY: signal 0 only asks whether the process exists.
    if (until != 0 && now_us > until) || (pid > 0 && unsafe { libc::kill(pid, 0) } != 0) {
        return None;
    }
    Some(Request {
        message: get("Message").unwrap_or("Password").to_string(),
        echo: get("Echo") == Some("1"),
        reply: Reply::Agent {
            socket,
            file: path.to_path_buf(),
        },
    })
}

pub const ASK_DIRECTORY: &str = "/run/systemd/ask-password";

/// The first waiting request that is not in `done`.
pub fn pending_agent_request(done: &[PathBuf]) -> Option<Request> {
    let now_us = u64::try_from(super::now().as_micros()).unwrap_or(u64::MAX);
    let mut files: Vec<PathBuf> = std::fs::read_dir(ASK_DIRECTORY)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("ask."))
                && !done.contains(p)
        })
        .collect();
    files.sort();
    files
        .iter()
        .find_map(|p| parse(&std::fs::read_to_string(p).ok()?, p, now_us))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing_keys() {
        let mut s = Secret::new();
        assert!(!s.keys("abé".as_bytes()));
        assert_eq!(s.characters(), 3);
        s.keys(&[0x7F]);
        assert_eq!(s.bytes(), b"ab");
        s.keys(b"\x1b[Ac");
        assert_eq!(s.bytes(), b"abc");
        s.keys(&[0x1B]);
        assert_eq!(s.bytes(), b"");
        assert!(s.keys(b"pw\r"));
        assert_eq!(s.bytes(), b"pw");
        let before = s.bytes().as_ptr();
        s.keys(&[b'a'; 2000]);
        assert_eq!(
            (s.bytes().len(), s.bytes().as_ptr()),
            (CAPACITY - 1, before)
        );
    }

    #[test]
    fn request_files() {
        let text = "[Ask]\nPID=0\nSocket=/run/x\nNotAfter=100\nMessage=Unlock it\nEcho=0\n";
        let r = parse(text, Path::new("ask.a"), 50).unwrap();
        assert_eq!(r.message, "Unlock it");
        assert!(parse(text, Path::new("ask.a"), 200).is_none());
    }
}
