//! Talking to `nexus-authd`, which keeps and checks PINs. Used by the PAM
//! module and by the settings; see `crates/nexus-authd/API.md`.
//!
//! A request is its words, each ended by a NUL byte; the answer is one line.

use crate::secret::LIMIT;
use std::{
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    path::Path,
    time::Duration,
};

pub const SOCKET: &str = "/run/nexus-authd.sock";
/// Longest request: a verb, a user name, a password and a PIN.
pub const REQUEST_LIMIT: usize = 16 + 256 + LIMIT + LIMIT + 4;
/// Put before what is typed, it tells `pam_nexus_pin` that this is a PIN. A
/// field takes no control character, so no password begins with it.
pub const MARK: u8 = 1;
/// Shortest and longest PIN, in characters.
pub const PIN_LENGTH: std::ops::RangeInclusive<usize> = 4..=32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Ok,
    /// The PIN or the password is wrong.
    No,
    /// Five wrong PINs: the password has to be used first.
    Blocked,
    /// The PIN can be used, and has this many characters: it may be tried as
    /// soon as that many are typed. Only `offer` says this.
    Ready(usize),
    /// There is no PIN.
    None,
    /// The password has not been used since the computer started.
    PasswordFirst,
    /// Too many wrong passwords: seconds until another is looked at.
    Wait(u64),
    /// Not for this caller.
    Denied,
    /// The password was used since the computer started; the number changes at
    /// each use. Only `since` says this.
    Used(u64),
    /// A PIN of the wrong length.
    BadPin,
    /// A PIN exists; `at_start` allows it before the password was used.
    Set { at_start: bool },
    /// The PIN is there but switched off.
    Off { at_start: bool },
}

impl Reply {
    pub fn line(&self) -> String {
        match self {
            Self::Ok => "ok".into(),
            Self::No => "no".into(),
            Self::Blocked => "blocked".into(),
            Self::Ready(length) => format!("ready {length}"),
            Self::None => "none".into(),
            Self::PasswordFirst => "password-first".into(),
            Self::Wait(s) => format!("wait {s}"),
            Self::Denied => "denied".into(),
            Self::BadPin => "bad-pin".into(),
            Self::Used(stamp) => format!("used {stamp}"),
            Self::Set { at_start } => format!("set {}", u8::from(*at_start)),
            Self::Off { at_start } => format!("off {}", u8::from(*at_start)),
        }
    }

    pub fn parse(line: &str) -> Option<Self> {
        let line = line.strip_suffix('\n')?;
        Some(match line {
            "ok" => Self::Ok,
            "no" => Self::No,
            "blocked" => Self::Blocked,
            "none" => Self::None,
            "password-first" => Self::PasswordFirst,
            "denied" => Self::Denied,
            "bad-pin" => Self::BadPin,
            "set 0" => Self::Set { at_start: false },
            "set 1" => Self::Set { at_start: true },
            "off 0" => Self::Off { at_start: false },
            "off 1" => Self::Off { at_start: true },
            _ => match line.strip_prefix("ready ") {
                Some(length) => Self::Ready(length.parse().ok()?),
                None => match line.strip_prefix("used ") {
                    Some(stamp) => Self::Used(stamp.parse().ok()?),
                    None => Self::Wait(line.strip_prefix("wait ")?.parse().ok()?),
                },
            },
        })
    }
}

/// Whether `user` can sign in with a PIN now: `Ok` or `Ready`, or `PasswordFirst`, `Off`
/// or `None`. Anything else, and no answer at all, means the password only.
pub fn offer(user: &str) -> Option<Reply> {
    ask(Path::new(SOCKET), &[b"offer", user.as_bytes()]).ok()
}

/// Send one request. `words` are the verb, the user and what the verb takes.
pub fn ask(socket: &Path, words: &[&[u8]]) -> io::Result<Reply> {
    let mut stream = UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    // Reserved once, so that the passwords are never moved, and wiped after.
    let mut request = Vec::with_capacity(REQUEST_LIMIT);
    let size: usize = words.iter().map(|w| w.len() + 1).sum();
    if size > REQUEST_LIMIT || words.iter().any(|w| w.contains(&0)) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    for word in words {
        request.extend_from_slice(word);
        request.push(0);
    }
    let sent = stream
        .write_all(&request)
        .and_then(|()| stream.shutdown(std::net::Shutdown::Write));
    crate::secret::wipe(&mut request);
    sent?;
    let mut line = String::new();
    stream.take(64).read_to_string(&mut line)?;
    Reply::parse(&line).ok_or_else(|| io::ErrorKind::InvalidData.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reply_reads_back_and_nothing_else_does() {
        use Reply::*;
        for r in [Ok, No, Blocked, None, PasswordFirst, Wait(30), Denied, BadPin, Ready(4), Used(7),
            Set { at_start: true }, Off { at_start: false }]
        {
            assert_eq!(Reply::parse(&format!("{}\n", r.line())), Some(r));
        }
        for no in ["ok", "OK\n", "ok \n", "wait x\n", ""] {
            assert_eq!(Reply::parse(no), Option::None, "{no:?}");
        }
    }
}
