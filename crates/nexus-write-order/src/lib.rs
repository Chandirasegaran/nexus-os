//! Loaded into `ntfsresize`, and nothing else, with `LD_PRELOAD`.
//!
//! `ntfsresize` 2022.10.3 copies the clusters of a file to their new place with
//! `write`, then changes the record that says where the file is with `pwrite`,
//! and asks for nothing to be on the disk in between. The kernel may then store
//! the record first, and a power cut leaves a file that points at clusters
//! which were never filled. Here everything written so far is on the disk
//! before a `pwrite` begins. Its old clusters are never used again: they lie
//! beyond the new end.
//!
//! One `pwrite` that goes on where the last one ended belongs to it (emptying
//! the journal is thousands of them), and is not held up.

use libc::{c_int, c_void, off_t, size_t, ssize_t};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering::SeqCst};

/// The installer looks for this before it lets the resize begin.
const HERE: &[u8] = b"nexus-write-order: on\n";
/// Something was written that may not be on the disk.
static OPEN: AtomicBool = AtomicBool::new(false);
/// Where the last `pwrite` ended; -1 after anything else.
static END: AtomicI64 = AtomicI64::new(-1);

#[used]
#[unsafe(link_section = ".init_array")]
static START: extern "C" fn() = start;

extern "C" fn start() {
    // SAFETY: a valid buffer and its length.
    unsafe { libc::syscall(libc::SYS_write, 2, HERE.as_ptr(), HERE.len()) };
}

/// # Safety
/// As `write(2)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn write(fd: c_int, data: *const c_void, len: size_t) -> ssize_t {
    // Up to 2 are the messages.
    if fd > 2 {
        OPEN.store(true, SeqCst);
        END.store(-1, SeqCst);
    }
    // SAFETY: the caller's arguments, passed on.
    unsafe { libc::syscall(libc::SYS_write, fd, data, len) as ssize_t }
}

/// # Safety
/// As `pwrite(2)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pwrite(fd: c_int, data: *const c_void, len: size_t, at: off_t) -> ssize_t {
    if OPEN.load(SeqCst) && END.load(SeqCst) != at {
        // SAFETY: no memory is handed over. Its failure is this write's: the
        // program stops, and the record still names the old place.
        if unsafe { libc::fdatasync(fd) } != 0 {
            return -1;
        }
    }
    OPEN.store(true, SeqCst);
    // SAFETY: the caller's arguments, passed on.
    let done = unsafe { libc::syscall(libc::SYS_pwrite64, fd, data, len, at) as ssize_t };
    END.store(if done < 0 { -1 } else { at + done as off_t }, SeqCst);
    done
}

/// # Safety
/// As `pwrite(2)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pwrite64(fd: c_int, data: *const c_void, len: size_t, at: off_t) -> ssize_t {
    // SAFETY: the same call by another name.
    unsafe { pwrite(fd, data, len, at) }
}
