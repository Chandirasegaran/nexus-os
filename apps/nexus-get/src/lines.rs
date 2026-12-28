//! The lines a download can be split over: those Boost shares right now.

use std::{net::Ipv4Addr, sync::Arc, time::Duration};

use nexus_system::{boost, dbus};

/// One line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// The name people know it by.
    pub title: String,
    /// Boost's rule sends what comes from this address over the line.
    pub address: Ipv4Addr,
}

/// Asked again while a download runs, as lines come and go.
pub type Lines = Arc<dyn Fn() -> Vec<Line> + Send + Sync>;

/// What the root helper marks as shared, which leaves out lines that are
/// switched off, metered and not allowed, or silent; with each one's address
/// from NetworkManager. Empty when Boost shares fewer than two.
pub fn current() -> Vec<Line> {
    let Ok(mark) = std::fs::read_to_string(boost::MARK) else {
        return Vec::new();
    };
    let shared: Vec<&str> = mark.lines().collect();
    if shared.len() < 2 {
        return Vec::new();
    }
    let lines: Vec<Line> = network()
        .into_iter()
        .filter(|l| shared.contains(&l.uuid.as_str()))
        .filter_map(|l| {
            Some(Line {
                address: l.route?.address,
                title: l.title,
            })
        })
        .collect();
    if lines.len() < 2 { Vec::new() } else { lines }
}

fn network() -> Vec<boost::Line> {
    use futures_lite::FutureExt;
    async_io::block_on(
        async {
            let conn = zbus::Connection::system().await.ok()?;
            let objects =
                dbus::managed_objects(&conn, "org.freedesktop.NetworkManager", "/org/freedesktop")
                    .await?;
            Some(boost::read(&objects).lines)
        }
        .or(async {
            async_io::Timer::after(Duration::from_secs(3)).await;
            None
        }),
    )
    .unwrap_or_default()
}

/// The lines of this computer.
pub fn system() -> Lines {
    Arc::new(current)
}
