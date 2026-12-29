//! Talking to `nexus-faced`, which looks through the infrared camera. Used by
//! the PAM module, the lock and login screen, the password window and Settings.
//! No answer, or any answer but the exact one, means no.
//!
//! A request is its words, each ended by a NUL byte, and then a line end. The
//! connection stays open: closing it stops the camera. See `docs/face-unlock.md`.

use std::{
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
    path::Path,
    time::Duration,
};

pub const SOCKET: &str = "/run/nexus-faced.sock";
/// Longest request: three short words.
pub const REQUEST_LIMIT: usize = 512;
/// The one byte that tells `pam_nexus_face` to look. A field takes no control
/// character, so no password is ever this.
pub const MARK: u8 = 2;
/// Largest picture the service sends, in pixels of one side.
pub const PICTURE_LIMIT: u32 = 480;

/// What camera this computer has, as far as face unlock is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Camera {
    /// None, or no recognition model: nothing is shown.
    #[default]
    None,
    /// Only an ordinary camera, which a photo could fool.
    Ordinary,
    Infrared,
    /// The recognition files are not the published ones: off, and said so.
    Damaged,
}

/// A camera that can be chosen, or one that is only named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lens {
    /// What [`go`] and [`test`] call it.
    pub number: usize,
    pub name: String,
    pub infrared: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Status {
    pub camera: Camera,
    pub enrolled: bool,
    /// Allowed for administrator actions.
    pub admin: bool,
}

/// The answer to one attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Yes,
    /// Somebody was seen and not accepted. Three of these switch it off.
    No,
    Nobody,
    Dark,
    /// A face, too small to judge.
    Far,
    /// The password has to be used once after start-up.
    PasswordFirst,
    /// Three failures: the password only.
    Locked,
    /// Not set up, or not allowed for this.
    Off,
    /// The camera cannot be used now.
    Camera,
    Busy,
}

const VERDICTS: [(Verdict, &str); 10] = [
    (Verdict::Yes, "yes"),
    (Verdict::No, "no"),
    (Verdict::Nobody, "nobody"),
    (Verdict::Dark, "dark"),
    (Verdict::Far, "far"),
    (Verdict::PasswordFirst, "password-first"),
    (Verdict::Locked, "locked"),
    (Verdict::Off, "off"),
    (Verdict::Camera, "camera"),
    (Verdict::Busy, "busy"),
];

impl Verdict {
    pub fn word(self) -> &'static str {
        VERDICTS.iter().find(|v| v.0 == self).map_or("no", |v| v.1)
    }

    pub fn parse(line: &str) -> Option<Self> {
        let word = line.strip_suffix('\n')?;
        VERDICTS.iter().find(|v| v.1 == word).map(|v| v.0)
    }
}

/// What to tell the person while the camera learns their face.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hint {
    Straight,
    Closer,
    Back,
    Left,
    Right,
    Dark,
    OnePerson,
    NotLive,
    Changed,
    /// While a camera is tried: it sees a face well.
    Ready,
    /// While a camera is tried: its infrared light never goes on.
    NoLamp,
    /// The last looks of a set-up are taken from further away.
    LeanBack,
    /// Set-up ends without them.
    NearOnly,
}

const HINTS: [(Hint, &str, &str); 13] = [
    (Hint::Straight, "straight", "Look straight at the screen"),
    (Hint::Closer, "closer", "Come closer"),
    (Hint::Back, "back", "Move back"),
    (Hint::Left, "left", "Turn your head a little to the left"),
    (Hint::Right, "right", "Turn your head a little to the right"),
    (Hint::Dark, "dark", "Too dark"),
    (Hint::OnePerson, "one", "Only one person, please"),
    (Hint::NotLive, "not-live", "Hold still and look at the camera"),
    (Hint::Changed, "changed", "That looks like somebody else"),
    (Hint::Ready, "ready", "This camera sees you well"),
    (Hint::NoLamp, "no-lamp", "The infrared light of this camera stays off"),
    (Hint::LeanBack, "lean-back", "Lean back a little"),
    (Hint::NearOnly, "near-only", "Learned from close by only"),
];

impl Hint {
    pub fn word(self) -> &'static str {
        HINTS.iter().find(|h| h.0 == self).map_or("straight", |h| h.1)
    }

    pub fn text(self) -> &'static str {
        HINTS.iter().find(|h| h.0 == self).map_or("", |h| h.2)
    }

    pub fn parse(word: &str) -> Option<Self> {
        HINTS.iter().find(|h| h.1 == word).map(|h| h.0)
    }
}

/// What comes while the face is learned. A picture is only ever held here and
/// in the set-up window.
#[derive(Clone, PartialEq, Eq)]
pub enum Event {
    /// The password was right: the camera waits for [`go`].
    Allowed,
    Hint(Hint),
    /// Percent.
    Progress(u8),
    /// Grey, one byte a pixel.
    Picture { width: u32, height: u32, pixels: Vec<u8> },
    Done,
    /// Why it ended without anything kept.
    Failed(String),
}

impl std::fmt::Debug for Event {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Allowed => f.write_str("Allowed"),
            Self::Hint(h) => write!(f, "Hint({h:?})"),
            Self::Progress(p) => write!(f, "Progress({p})"),
            // Never the picture itself, not even in a debug line.
            Self::Picture { width, height, .. } => write!(f, "Picture({width}x{height})"),
            Self::Done => f.write_str("Done"),
            Self::Failed(why) => write!(f, "Failed({why})"),
        }
    }
}

/// Send one request and hand back the open connection.
pub fn send(socket: &Path, words: &[&str]) -> io::Result<UnixStream> {
    let size: usize = words.iter().map(|w| w.len() + 1).sum();
    if size + 1 > REQUEST_LIMIT || words.iter().any(|w| w.contains(['\0', '\n'])) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut request = Vec::with_capacity(size + 1);
    for word in words {
        request.extend_from_slice(word.as_bytes());
        request.push(0);
    }
    request.push(b'\n');
    let mut stream = UnixStream::connect(socket)?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    stream.write_all(&request)?;
    Ok(stream)
}

fn line(socket: &Path, words: &[&str], limit: Duration) -> io::Result<String> {
    let stream = send(socket, words)?;
    stream.set_read_timeout(Some(limit))?;
    let mut said = String::new();
    stream.take(64).read_to_string(&mut said)?;
    Ok(said)
}

const QUICK: Duration = Duration::from_secs(5);
/// Longer than the service takes for one attempt.
pub const ATTEMPT: Duration = Duration::from_secs(20);

fn parse_status(said: &str) -> Option<Status> {
    let mut w = said.strip_suffix('\n')?.split(' ');
    (w.next()? == "status").then_some(())?;
    let camera = match w.next()? {
        "none" => Camera::None,
        "ordinary" => Camera::Ordinary,
        "infrared" => Camera::Infrared,
        "damaged" => Camera::Damaged,
        _ => return None,
    };
    let enrolled = w.next()? == "1";
    let admin = w.next()? == "1";
    Some(Status { camera, enrolled, admin })
}

/// What Settings shows. Without the service: no camera, so nothing.
pub fn status(socket: &Path, user: &str) -> Status {
    line(socket, &["status", user], QUICK)
        .ok()
        .and_then(|s| parse_status(&s))
        .unwrap_or_default()
}

fn parse_cameras(said: &str) -> Vec<Lens> {
    said.lines()
        .filter_map(|l| {
            let mut w = l.splitn(4, ' ');
            (w.next()? == "camera").then_some(())?;
            Some(Lens {
                number: w.next()?.parse().ok()?,
                infrared: w.next()? == "infrared",
                name: w.next()?.to_owned(),
            })
        })
        .collect()
}

/// The cameras of this computer, for the person to choose from.
pub fn cameras(socket: &Path, user: &str) -> Vec<Lens> {
    let ask = || -> io::Result<String> {
        let stream = send(socket, &["cameras", user])?;
        stream.set_read_timeout(Some(QUICK))?;
        let mut said = String::new();
        stream.take(4096).read_to_string(&mut said)?;
        Ok(said)
    };
    ask().map(|s| parse_cameras(&s)).unwrap_or_default()
}

/// Whether the sign-in screens should look for `user` now.
pub fn offer(socket: &Path, user: &str) -> bool {
    line(socket, &["offer", user], QUICK).is_ok_and(|s| s == "yes\n")
}

/// One attempt. `admin` is for an administrator action.
pub fn verify(socket: &Path, user: &str, admin: bool) -> io::Result<Verdict> {
    let purpose = if admin { "admin" } else { "unlock" };
    let said = line(socket, &["verify", user, purpose], ATTEMPT)?;
    Verdict::parse(&said).ok_or_else(|| io::ErrorKind::InvalidData.into())
}

/// How the last look for `user` ended, for the lock screen to say why.
pub fn last(socket: &Path, user: &str) -> Option<Verdict> {
    Verdict::parse(&line(socket, &["last", user], QUICK).ok()?)
}

/// "Try it now", shortly after setting up.
pub fn try_it(socket: &Path, user: &str) -> Option<Verdict> {
    Verdict::parse(&line(socket, &["try", user], ATTEMPT).ok()?)
}

/// Delete everything kept about `user`'s face.
pub fn remove(socket: &Path, user: &str) -> bool {
    line(socket, &["remove", user], QUICK).is_ok_and(|s| s == "ok\n")
}

/// Allow or forbid it for administrator actions. Allowing asks for the
/// password in the password window, so it may take as long as a person does.
pub fn set_admin(socket: &Path, user: &str, on: bool) -> bool {
    let on = if on { "1" } else { "0" };
    line(socket, &["admin", user, on], Duration::from_secs(300)).is_ok_and(|s| s == "ok\n")
}

/// Read the events of learning a face from `stream`.
pub struct Events(BufReader<UnixStream>);

impl Events {
    pub fn new(stream: UnixStream) -> Self {
        Self(BufReader::new(stream))
    }

    /// The next event; `None` when the service has gone or said rubbish.
    pub fn next_event(&mut self) -> Option<Event> {
        let mut said = String::new();
        (&mut self.0).take(128).read_line(&mut said).ok()?;
        let mut w = said.strip_suffix('\n')?.split(' ');
        Some(match (w.next()?, w.next()) {
            ("hint", Some(h)) => Event::Hint(Hint::parse(h)?),
            ("progress", Some(p)) => Event::Progress(p.parse().ok()?),
            ("frame", Some(width)) => {
                let width: u32 = width.parse().ok()?;
                let height: u32 = w.next()?.parse().ok()?;
                if width == 0 || height == 0 || width > PICTURE_LIMIT || height > PICTURE_LIMIT {
                    return None;
                }
                let mut pixels = vec![0; (width * height) as usize];
                self.0.read_exact(&mut pixels).ok()?;
                Event::Picture { width, height, pixels }
            }
            ("allowed", None) => Event::Allowed,
            ("done", None) => Event::Done,
            ("failed", Some(why)) => Event::Failed(why.to_owned()),
            _ => return None,
        })
    }
}

/// Start learning a face; `add` keeps what is there ("Improve recognition").
/// The service shows the password window, says [`Event::Allowed`] and waits for
/// [`go`]. Shut the stream down to give up: then nothing is kept.
pub fn enrol(socket: &Path, user: &str, add: bool) -> io::Result<UnixStream> {
    send(socket, &["enrol", user, if add { "add" } else { "new" }])
}

/// The person is ready: learn with camera `number`. Only this connection was
/// allowed.
pub fn go(mut stream: &UnixStream, number: usize) -> io::Result<()> {
    stream.write_all(format!("go {number}\n").as_bytes())
}

/// Show what camera `number` sees, before [`go`], as often as wanted.
pub fn test(mut stream: &UnixStream, number: usize) -> io::Result<()> {
    stream.write_all(format!("test {number}\n").as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_exact_lines_are_answers() {
        for (v, word) in VERDICTS {
            assert_eq!(Verdict::parse(&format!("{word}\n")), Some(v));
        }
        for no in ["yes", "YES\n", "yes \n", "yes\nyes\n", "", "\n"] {
            assert_ne!(Verdict::parse(no), Some(Verdict::Yes), "{no:?}");
        }
        let two = parse_cameras("camera 0 ordinary My camera\ncamera 1 infrared My camera\nrubbish\n");
        assert_eq!(two.len(), 2);
        assert_eq!((two[1].number, two[1].infrared, &two[1].name[..]), (1, true, "My camera"));
        assert_eq!(parse_status("status infrared 1 0"), None);
        assert_eq!(parse_status("status infrared 1 0\n").map(|s| s.enrolled), Some(true));
    }

    #[test]
    fn a_missing_service_is_a_no() {
        let gone = Path::new("/nonexistent/nexus-faced.sock");
        assert!(verify(gone, "asha", false).is_err());
        assert!(!offer(gone, "asha"));
        assert_eq!(status(gone, "asha"), Status::default());
        assert!(!remove(gone, "asha"));
    }
}
