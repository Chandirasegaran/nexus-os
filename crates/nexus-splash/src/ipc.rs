//! The control socket of the screen program: an abstract Unix socket, so that
//! it works the same in the initramfs and after the switch to the real root.
//! Both ends accept only root.

use std::io::{self, BufRead, BufReader, Write};
use std::os::fd::AsRawFd;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};

pub const NAME: &[u8] = b"nexus-splash";
/// Exists while the splash owns the screen.
pub const PID_FILE: &str = "/run/nexus-splash/pid";

fn address() -> io::Result<SocketAddr> {
    SocketAddr::from_abstract_name(NAME)
}

pub fn listen() -> io::Result<UnixListener> {
    UnixListener::bind_addr(&address()?)
}

/// The user id of the other end.
pub fn peer_uid(stream: &UnixStream) -> Option<u32> {
    let mut cred = libc::ucred {
        pid: 0,
        uid: u32::MAX,
        gid: u32::MAX,
    };
    let mut len = size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: cred and len are valid for writes of the sizes given.
    let r = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            std::ptr::from_mut(&mut cred).cast(),
            &mut len,
        )
    };
    (r == 0).then_some(cred.uid)
}

pub fn connect() -> io::Result<UnixStream> {
    let stream = UnixStream::connect_addr(&address()?)?;
    if peer_uid(&stream) != Some(0) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the socket is not root's",
        ));
    }
    Ok(stream)
}

/// Sends one command line and returns the one line answer.
pub fn send(command: &str) -> io::Result<String> {
    let mut stream = connect()?;
    stream.write_all(format!("{command}\n").as_bytes())?;
    stream.set_read_timeout(Some(std::time::Duration::from_secs(5)))?;
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply)?;
    Ok(reply.trim_end().to_string())
}
