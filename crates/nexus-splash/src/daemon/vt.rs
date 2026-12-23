//! The text console under the splash: graphics mode, keyboard, colours. All of
//! it is put back on any way out, a panic included.

use crate::colours::Rgb;
use std::fs::File;
use std::io::Read;
use std::os::fd::{AsRawFd, IntoRawFd, RawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI32, Ordering};

const VT_OPENQRY: libc::Ioctl = 0x5600;
const VT_ACTIVATE: libc::Ioctl = 0x5606;
const KDSETMODE: libc::Ioctl = 0x4B3A;
const KD_TEXT: libc::c_int = 0;
const KD_GRAPHICS: libc::c_int = 1;
const KDGKBLED: libc::Ioctl = 0x4B64;
const LED_CAP: u8 = 4;
const GIO_CMAP: libc::Ioctl = 0x4B70;
const PIO_CMAP: libc::Ioctl = 0x4B71;

static FD: AtomicI32 = AtomicI32::new(-1);
static SAVED: Mutex<Option<libc::termios>> = Mutex::new(None);

pub struct Vt {
    fd: RawFd,
}

fn active_path() -> String {
    let name = std::fs::read_to_string("/sys/class/tty/tty0/active").unwrap_or_default();
    let name = name.trim();
    if name.is_empty() {
        "/dev/tty1".into()
    } else {
        format!("/dev/{name}")
    }
}

impl Vt {
    pub fn open() -> Option<Self> {
        let file: File = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK)
            .open(active_path())
            .ok()?;
        let fd = file.into_raw_fd();
        FD.store(fd, Ordering::SeqCst);
        Some(Self { fd })
    }

    /// Moves the screen to an unused console in graphics mode. The session's
    /// compositor is told to let go of the graphics card at once, with its
    /// last picture still up, so nothing blank shows while it ends.
    pub fn open_free() -> Option<Self> {
        let control = std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NOCTTY)
            .open("/dev/tty0")
            .ok()?;
        let mut free: libc::c_int = -1;
        // SAFETY: VT_OPENQRY writes one int.
        if unsafe { libc::ioctl(control.as_raw_fd(), VT_OPENQRY, &mut free) } != 0 || free < 1 {
            return None;
        }
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK)
            .open(format!("/dev/tty{free}"))
            .ok()?;
        let fd = file.into_raw_fd();
        // SAFETY: an open terminal. Graphics mode first, so the console never
        // draws on it. The switch is not waited for.
        unsafe {
            libc::ioctl(fd, KDSETMODE, KD_GRAPHICS);
            libc::ioctl(control.as_raw_fd(), VT_ACTIVATE, free);
        }
        FD.store(fd, Ordering::SeqCst);
        Some(Self { fd })
    }

    pub fn fd(&self) -> RawFd {
        self.fd
    }

    /// Graphics mode, and keys arrive one by one without an echo.
    pub fn take(&self) {
        // SAFETY: fd is an open terminal; termios is a plain structure.
        unsafe {
            libc::ioctl(self.fd, KDSETMODE, KD_GRAPHICS);
            let mut t: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(self.fd, &mut t) == 0 {
                let mut saved = SAVED
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                saved.get_or_insert(t);
                t.c_lflag &= !(libc::ICANON | libc::ECHO | libc::ISIG | libc::IEXTEN);
                t.c_iflag &= !(libc::IXON | libc::ICRNL);
                t.c_cc[libc::VMIN] = 0;
                t.c_cc[libc::VTIME] = 0;
                libc::tcsetattr(self.fd, libc::TCSANOW, &t);
            }
        }
    }

    /// Gives the keyboard back; `text` also shows the console again.
    pub fn give_back(&self, text: bool) {
        restore(text);
    }

    /// Reads the keys typed since the last call into `buffer`.
    pub fn read(&self, buffer: &mut [u8]) -> usize {
        // SAFETY: the descriptor stays open; ManuallyDrop keeps it so.
        let file = std::mem::ManuallyDrop::new(unsafe {
            <File as std::os::fd::FromRawFd>::from_raw_fd(self.fd)
        });
        (&*file).read(buffer).unwrap_or(0)
    }

    pub fn caps_lock(&self) -> bool {
        let mut flags: u8 = 0;
        // SAFETY: KDGKBLED writes one byte.
        let r = unsafe { libc::ioctl(self.fd, KDGKBLED, &mut flags) };
        r == 0 && flags & LED_CAP != 0
    }

    /// The console's black becomes the splash's background, so that any
    /// moment the console shows through looks the same.
    pub fn set_background(&self, c: Rgb) {
        let mut map = [0u8; 48];
        // SAFETY: both calls use a map of 16 colours of 3 bytes.
        unsafe {
            if libc::ioctl(self.fd, GIO_CMAP, map.as_mut_ptr()) == 0 {
                map[..3].copy_from_slice(&[c.0, c.1, c.2]);
                libc::ioctl(self.fd, PIO_CMAP, map.as_ptr());
            }
        }
    }
}

/// Also called from the panic hook and the signal handler.
pub fn restore(text: bool) {
    let fd = FD.load(Ordering::SeqCst);
    if fd < 0 {
        return;
    }
    let saved = SAVED.try_lock().ok().and_then(|s| *s);
    // SAFETY: fd stays open for the life of the process.
    unsafe {
        if let Some(t) = saved {
            libc::tcsetattr(fd, libc::TCSANOW, &t);
        }
        if text {
            // Through graphics, also when the login service has set text mode
            // already: only the change to text draws the console again, and
            // without it the screen can stay black.
            libc::ioctl(fd, KDSETMODE, KD_GRAPHICS);
            libc::ioctl(fd, KDSETMODE, KD_TEXT);
        }
    }
}

/// For a client that must show the text console again when the program that
/// drew the picture is gone.
pub fn force_text() {
    if let Ok(file) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOCTTY)
        .open(active_path())
    {
        // SAFETY: an open terminal.
        unsafe { libc::ioctl(file.as_raw_fd(), KDSETMODE, KD_TEXT) };
    }
}
