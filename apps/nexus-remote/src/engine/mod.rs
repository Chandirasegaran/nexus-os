//! The connection to the other computer: a thread of its own with a small
//! runtime, events to the window, commands from it. Nothing runs and nothing
//! is kept while there is no connection.

mod clip;
mod keys;
#[cfg(test)]
mod live_test;
mod session;
mod sound;
mod tls;

pub use keys::scancode;

use iced::futures::channel::mpsc;
use ironrdp::input::Operation;
use std::sync::{Arc, Mutex};

/// The smallest and largest picture that is asked for or accepted.
pub const MIN_SIDE: u16 = 200;
pub const MAX_SIDE: u16 = 8192;
/// Clipboard text longer than this is not passed on, either way.
pub const CLIP_LIMIT: usize = 4 << 20;
/// More changed places than this are sent as one around them all.
const MAX_DIRTY: usize = 48;

/// Where to go and as whom. No `Debug`: it holds the password.
#[derive(Clone)]
pub struct Target {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub domain: Option<String>,
    pub password: String,
    pub width: u16,
    pub height: u16,
    /// Of the other side's text and controls, in percent.
    pub scale: u32,
    pub sound: bool,
    pub clipboard: bool,
    /// The certificate the user accepted for this computer before.
    pub trust: Option<Trust>,
}

/// What is remembered of a computer's identity.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Trust {
    /// SHA-256 of the certificate, as `AB:CD:…`.
    pub fingerprint: String,
    /// Network Level Authentication was in use; leaving it out is a change.
    pub nla: bool,
}

/// Why there is no connection (any more).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    /// Nothing is stored for this computer, or it is not what was stored.
    /// Nothing secret has been sent.
    Certificate { seen: Trust, changed: bool },
    /// The name or password was refused.
    Refused,
    /// It could not be reached.
    Unreachable(String),
    /// The other side or the network ended it.
    Closed(String),
    /// The user asked.
    Left,
}

#[derive(Debug, Clone)]
pub enum Event {
    Connected,
    /// The picture changed; take the changes from [`Screen`].
    Picture,
    /// Text the other side copied.
    Clipboard(String),
    Ended(End),
}

#[derive(Debug)]
pub enum Command {
    Input(Vec<Operation>),
    /// Every key and button up, for when the window loses the keyboard.
    Release,
    Resize {
        width: u16,
        height: u16,
        scale: u32,
    },
    /// Text copied here.
    Clipboard(String),
    Leave,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}

impl Area {
    fn around(self, other: Self) -> Self {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Self {
            x,
            y,
            width: (self.x + self.width).max(other.x + other.width) - x,
            height: (self.y + self.height).max(other.y + other.height) - y,
        }
    }
}

/// The other side's screen, RGBA.
#[derive(Default)]
pub struct Screen {
    pub width: u16,
    pub height: u16,
    pub rgba: Vec<u8>,
    dirty: Vec<Area>,
    told: bool,
}

impl Screen {
    /// Take over `area` from a picture of `width` by `height`. True when the
    /// window has to be told.
    pub fn take(&mut self, data: &[u8], width: u16, height: u16, area: Area) -> bool {
        let size = usize::from(width) * usize::from(height) * 4;
        if data.len() < size {
            return false;
        }
        let area = if (width, height) != (self.width, self.height) {
            (self.width, self.height) = (width, height);
            self.rgba = data[..size].to_vec();
            self.dirty.clear();
            Area {
                x: 0,
                y: 0,
                width,
                height,
            }
        } else {
            let x = area.x.min(width);
            let y = area.y.min(height);
            let area = Area {
                x,
                y,
                width: area.width.min(width - x),
                height: area.height.min(height - y),
            };
            let stride = usize::from(width) * 4;
            let run = usize::from(area.width) * 4;
            for row in 0..usize::from(area.height) {
                let at = (usize::from(area.y) + row) * stride + usize::from(area.x) * 4;
                self.rgba[at..at + run].copy_from_slice(&data[at..at + run]);
            }
            area
        };
        if self.dirty.len() >= MAX_DIRTY {
            let all = self.dirty.drain(..).fold(area, Area::around);
            self.dirty.push(all);
        } else {
            self.dirty.push(area);
        }
        !std::mem::replace(&mut self.told, true)
    }

    /// The places changed since the last call.
    pub fn changes(&mut self) -> Vec<Area> {
        self.told = false;
        std::mem::take(&mut self.dirty)
    }
}

/// A running connection. Dropping it ends it.
pub struct Link {
    commands: tokio::sync::mpsc::UnboundedSender<Command>,
    pub screen: Arc<Mutex<Screen>>,
}

impl Link {
    pub fn send(&self, command: Command) {
        // The thread is gone once it has said why.
        let _ = self.commands.send(command);
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.send(Command::Leave);
    }
}

/// Connect. The receiver closes after [`Event::Ended`], or without it if the
/// thread failed.
pub fn connect(target: Target) -> (Link, mpsc::UnboundedReceiver<Event>) {
    let (commands, inbox) = tokio::sync::mpsc::unbounded_channel();
    let (events, out) = mpsc::unbounded();
    let screen = Arc::new(Mutex::new(Screen::default()));
    let shared = screen.clone();
    std::thread::spawn(move || session::run(target, shared, events, inbox));
    (Link { commands, screen }, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_copies_only_the_area_and_tells_once() {
        let mut screen = Screen::default();
        let area = |x, y, width, height| Area {
            x,
            y,
            width,
            height,
        };
        assert!(screen.take(&[1; 4 * 4 * 4], 4, 4, area(0, 0, 1, 1)));
        assert_eq!(screen.changes(), [area(0, 0, 4, 4)]);
        assert!(screen.take(&[2; 4 * 4 * 4], 4, 4, area(1, 1, 2, 1)));
        // A rectangle past the edge is cut to the picture.
        assert!(!screen.take(&[3; 4 * 4 * 4], 4, 4, area(3, 3, 9, 9)));
        assert_eq!(screen.rgba[(4 + 1) * 4], 2);
        assert_eq!(screen.rgba[0], 1);
        assert_eq!(screen.rgba[15 * 4], 3);
        assert_eq!(screen.changes(), [area(1, 1, 2, 1), area(3, 3, 1, 1)]);
        // Too little data is refused.
        assert!(!screen.take(&[0; 8], 4, 4, area(0, 0, 1, 1)));
        for _ in 0..200 {
            screen.take(&[0; 64], 4, 4, area(0, 0, 1, 1));
        }
        assert!(screen.changes().len() <= MAX_DIRTY);
    }
}
