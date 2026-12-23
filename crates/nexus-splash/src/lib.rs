//! NexusOS boot and shutdown screen.
//!
//! The library part (colours, the ring, the control socket) is what the
//! compositor and Settings share with the screen program.

pub mod colours;
pub mod grub;
pub mod image;
pub mod ipc;
pub mod mark;
pub mod progress;

#[cfg(feature = "daemon")]
pub mod daemon;

/// The service-written colours of the installed system.
pub const CONF: &str = "/var/lib/nexus/splash.conf";
/// The times of the last start.
pub const TIMES: &str = "/var/lib/nexus/splash-times";
/// The tiny cpio that GRUB loads in front of the initramfs.
pub const BOOT_IMAGE: &str = "/boot/nexus-splash.img";
/// In `$XDG_RUNTIME_DIR`: how far the desktop drained the ring before it ended.
/// Made once the shutdown screen is up, so the session is ended only after it.
pub const SHUTDOWN_UP: &str = "/run/nexus-splash/shutdown-up";
pub const HANDOVER_FILE: &str = "nexus-shutdown";
