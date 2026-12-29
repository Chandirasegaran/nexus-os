//! The private link between the window manager and `nexus-remoted`
//! (docs/remote-desktop.md). The window manager makes the socket and hands one
//! end to the program it starts: nothing else can reach it. Each message is one
//! JSON line; the line of a [`Show::Tile`] is followed by its pixels.

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::io::{self, BufRead, Read, Write};

/// The variable that names the inherited socket.
pub const FD_ENV: &str = "NEXUS_REMOTE_FD";
/// Where the root helper keeps who may sign in from another computer.
pub const STATE_DIR: &str = "/var/lib/nexus/remote";

/// Exists while remote access is on for the person with `uid`.
pub fn on_file(uid: u32) -> std::path::PathBuf {
    format!("{STATE_DIR}/{uid}.on").into()
}

/// The longest line, and so the most text the clipboard passes.
pub const LINE: usize = 1 << 20;
/// The widest and highest screen taken.
pub const SIDE: u32 = 8192;

/// From the window manager.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case")]
pub enum Show {
    /// The size of the picture, at the start and when it changes.
    Screen { w: u32, h: u32 },
    /// A changed part; `w * h * 4` bytes of RGBA follow.
    Tile { x: u32, y: u32, w: u32, h: u32 },
    /// The pointer's shape, sent apart from the picture; `w * h * 4` bytes of
    /// RGBA (premultiplied) follow. `x` and `y` are its hot spot. Without a
    /// size it is hidden.
    Pointer { w: u32, h: u32, x: u32, y: u32 },
    /// The parts of one picture are all there; answered with [`Act::Seen`].
    End,
    Clipboard { text: String },
    /// The person at this computer pressed Disconnect.
    Disconnect,
}

/// To the window manager.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case")]
pub enum Act {
    /// Somebody signed in from `from`: pictures and input start. `pointer` is
    /// the widest pointer shape their program takes; 0 for one that takes
    /// none, and then the pointer is drawn into the picture.
    Connected { from: String, pointer: u32 },
    /// Over: pictures stop and every held key is let go.
    Disconnected,
    /// The last picture was passed on; the next may come.
    Seen,
    /// A key by its place: the kernel's code (`KEY_A` is 30).
    Key { code: u32, down: bool },
    /// A character, from on-screen keyboards of phones.
    Char { ch: char, down: bool },
    /// Caps Lock and Num Lock as the other side has them.
    Locks { caps: bool, num: bool },
    /// The pointer, in pixels of the picture.
    Move { x: u32, y: u32 },
    Button { button: u32, down: bool },
    /// Wheel steps in 120ths of a notch, positive is down and right.
    Wheel { x: i32, y: i32 },
    Clipboard { text: String },
}

pub fn send<T: Serialize>(to: &mut impl Write, message: &T) -> io::Result<()> {
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    to.write_all(&line)
}

/// The next message, `None` when the other end has gone.
pub fn receive<T: DeserializeOwned>(from: &mut impl BufRead) -> io::Result<Option<T>> {
    let mut line = Vec::new();
    from.take(LINE as u64 + 1).read_until(b'\n', &mut line)?;
    match line.pop() {
        None => Ok(None),
        Some(b'\n') => Ok(Some(serde_json::from_slice(&line)?)),
        Some(_) => Err(io::ErrorKind::InvalidData.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_read_back_and_overlong_or_cut_lines_do_not() {
        let mut out = Vec::new();
        send(&mut out, &Act::Char { ch: '\n', down: true }).unwrap();
        send(&mut out, &Act::Disconnected).unwrap();
        let mut read = &out[..];
        assert_eq!(receive(&mut read).unwrap(), Some(Act::Char { ch: '\n', down: true }));
        assert_eq!(receive(&mut read).unwrap(), Some(Act::Disconnected));
        assert_eq!(receive::<Act>(&mut read).unwrap(), None);
        assert!(receive::<Act>(&mut &b"{\"t\":\"seen\"}"[..]).is_err());
        assert!(receive::<Act>(&mut &vec![b'x'; LINE + 10][..]).is_err());
    }
}
