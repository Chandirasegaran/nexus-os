//! One large file over every network that Boost shares (docs/downloads.md).
//!
//! Every byte is fetched by `/usr/bin/curl`; this crate decides which part goes
//! over which line, and puts the parts into one file. Nothing here runs as root.
//!
//! For other programs of NexusOS:
//!
//! ```no_run
//! use nexus_get::{Download, Request, State};
//! let request = Request::new("https://example.com/big.iso", "/home/me/Downloads".into());
//! let download = Download::start(request, Default::default(), nexus_get::lines::system(), |_| {});
//! assert_eq!(download.wait().state, State::Done);
//! ```

pub mod curl;
pub mod engine;
pub mod host;
pub mod lines;
pub mod names;
pub mod service;

pub use curl::Headers;
pub use engine::{Download, Options, Request, State, Status, Trouble};
pub use lines::{Line, Lines};

/// Call `handler` for Ctrl+C and the end of the session, instead of dying, so
/// that a `.part` file can be removed.
pub fn on_interrupt(handler: extern "C" fn(libc::c_int)) {
    for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        // SAFETY: the handler only stores into an atomic.
        unsafe { libc::signal(signal, handler as libc::sighandler_t) };
    }
}
