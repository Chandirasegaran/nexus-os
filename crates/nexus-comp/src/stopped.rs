//! A program that was stopped, by the memory watcher of the shell or by the
//! "Pause" button of the Task manager, reads nothing. What is sent to it piles
//! up, and after a few hundred events the connection is closed: the program goes
//! on, but can never be used again. So it is sent no input.

use smithay::reexports::wayland_server::{
    DisplayHandle, Resource, protocol::wl_surface::WlSurface,
};
use smithay::utils::SERIAL_COUNTER;

use crate::state::Nexus;

/// Whether the line of `/proc/<pid>/stat` is that of a stopped process. The
/// name before the state may hold spaces and brackets.
fn says_stopped(stat: &str) -> bool {
    stat.rsplit_once(") ")
        .is_some_and(|(_, rest)| rest.starts_with(['T', 't']))
}

/// Whether the program that owns `surface` is stopped. X11 windows belong to
/// Xwayland here, which goes on; the X server keeps what a program cannot take.
pub fn surface_stopped(dh: &DisplayHandle, surface: &WlSurface) -> bool {
    let Some(pid) = surface
        .client()
        .and_then(|c| c.get_credentials(dh).ok())
        .map(|c| c.pid)
    else {
        return false;
    };
    std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| says_stopped(&s))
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
    use super::says_stopped;

    #[test]
    fn only_a_stopped_process_is_one() {
        assert!(says_stopped("12 (foot) T 1 12"));
        assert!(says_stopped("12 (a) S) (b) t 1 12"));
        assert!(!says_stopped("12 (foot) S 1 12"));
        assert!(!says_stopped("12 (x) T) R 1 12"));
        assert!(!says_stopped(""));
    }
}
