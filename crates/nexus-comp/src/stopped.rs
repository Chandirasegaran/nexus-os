//! A program that was stopped, by the memory watcher of the shell or by the
//! "Pause" button of the Task manager, reads nothing. What is sent to it piles
//! up, and after a few hundred events the connection is closed: the program goes
//! on, but can never be used again. So it is sent no input.

use smithay::reexports::wayland_server::{
    DisplayHandle, Resource, protocol::wl_surface::WlSurface,
};
use smithay::utils::SERIAL_COUNTER;

use crate::state::Nexus;
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

/// How long an answer holds. A mouse moves up to 1000 times a second, and the
/// file is slow to read for a program with many threads. Far fewer events than
/// close a connection fit into this.
const HOLDS: Duration = Duration::from_millis(50);

thread_local! {
    /// The program last asked about, when, and whether it was stopped.
    static LAST: Cell<Option<(i32, Instant, bool)>> = const { Cell::new(None) };
}

/// `look` at most once in `HOLDS` for the same program.
fn remembered(pid: i32, now: Instant, look: impl FnOnce() -> bool) -> bool {
    if let Some((last, at, stopped)) = LAST.get()
        && last == pid
        && now.saturating_duration_since(at) < HOLDS
    {
        return stopped;
    }
    let stopped = look();
    LAST.set(Some((pid, now, stopped)));
    stopped
}

/// Whether the line of `/proc/<pid>/stat` is that of a stopped process. The
/// name before the state may hold spaces and brackets.
fn says_stopped(stat: &str) -> bool {
    stat.rsplit_once(") ")
        .is_some_and(|(_, rest)| rest.starts_with(['T', 't']))
}

/// Whether the program that owns `surface` is stopped. X11 windows belong to
/// Xwayland here, which goes on; the X server keeps what a program cannot take.
/// The shell is never one: nobody pauses it, and when it stands still for a
/// moment it must still get the click that was meant for it.
pub fn surface_stopped(dh: &DisplayHandle, surface: &WlSurface) -> bool {
    let Some(pid) = surface
        .client()
        .and_then(|c| c.get_credentials(dh).ok())
        .map(|c| c.pid)
    else {
        return false;
    };
    remembered(pid, Instant::now(), || {
        std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| says_stopped(&s))
            && !is_shell(pid)
    })
}

/// Whether `pid` runs the shell that is installed beside the window manager.
fn is_shell(pid: i32) -> bool {
    let shell = std::env::current_exe().map(|own| own.with_file_name("nexus-shell"));
    let runs = std::fs::read_link(format!("/proc/{pid}/exe"));
    matches!((shell, runs), (Ok(shell), Ok(runs)) if shell == runs)
}

impl Nexus {
    /// Called before any input: take the pointer off a program that has been
    /// stopped under it, also in the middle of a drag.
    pub(crate) fn leave_stopped(&mut self) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let Some(surface) = pointer.current_focus() else {
            return;
        };
        if !surface_stopped(&self.display, &surface) {
            return;
        }
        let serial = SERIAL_COUNTER.next_serial();
        pointer.unset_grab(self, serial, 0);
        let location = pointer.current_location();
        pointer.motion(
            self,
            None,
            &smithay::input::pointer::MotionEvent {
                location,
                serial,
                time: 0,
            },
        );
        pointer.frame(self);
    }
}

#[cfg(test)]
mod tests {
    use super::{HOLDS, remembered, says_stopped};
    use std::{cell::Cell, time::Instant};

    #[test]
    fn a_fast_mouse_does_not_read_the_file_each_time() {
        let looks = Cell::new(0);
        let ask = |pid, now, answer| {
            remembered(pid, now, || {
                looks.set(looks.get() + 1);
                answer
            })
        };
        let start = Instant::now();
        assert!(!ask(1, start, false));
        for ms in 1..50 {
            assert!(!ask(1, start + HOLDS / 50 * ms, true));
        }
        assert_eq!(looks.get(), 1);
        // Another program is asked about at once, and the same one again soon.
        assert!(ask(2, start, true));
        assert!(ask(1, start + HOLDS, true));
        assert_eq!(looks.get(), 3);
    }

    #[test]
    fn only_a_stopped_process_is_one() {
        assert!(says_stopped("12 (foot) T 1 12"));
        assert!(says_stopped("12 (a) S) (b) t 1 12"));
        assert!(!says_stopped("12 (foot) S 1 12"));
        assert!(!says_stopped("12 (x) T) R 1 12"));
        assert!(!says_stopped(""));
    }
}
