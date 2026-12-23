//! Kernel device events, so that brightness and battery changes need no timer.

use std::os::fd::OwnedFd;

use async_executor::LocalExecutor;
use async_io::Async;

use crate::netlink;

/// The `SUBSYSTEM` of a kernel uevent datagram.
pub fn subsystem(data: &[u8]) -> Option<&str> {
    data.split(|b| *b == 0)
        .find_map(|field| field.strip_prefix(b"SUBSYSTEM="))
        .and_then(|s| std::str::from_utf8(s).ok())
}

/// Call `on` for every event of one of `subsystems`.
pub fn watch(
    executor: &LocalExecutor<'_>,
    subsystems: &'static [&'static str],
    on: impl Fn() + 'static,
) {
    let socket = netlink::socket(netlink::NETLINK_UEVENT, 1, true).and_then(Async::new);
    let socket: Async<OwnedFd> = match socket {
        Ok(s) => s,
        Err(e) => {
            eprintln!("nexus-system: no kernel events: {e}");
            return;
        }
    };
    executor
        .spawn(async move {
            let mut buffer = vec![0; 8192];
            loop {
                match socket
                    .read_with(|fd| netlink::receive(fd, &mut buffer))
                    .await
                {
                    Ok(n) => {
                        if subsystem(&buffer[..n]).is_some_and(|s| subsystems.contains(&s)) {
                            on();
                        }
                    }
                    // Too many at once: something changed.
                    Err(e) if e.raw_os_error() == Some(libc::ENOBUFS) => on(),
                    Err(_) => break,
                }
            }
        })
        .detach();
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_the_subsystem() {
        let data = b"change@/devices/x\0ACTION=change\0SUBSYSTEM=backlight\0";
        assert_eq!(super::subsystem(data), Some("backlight"));
    }
}
