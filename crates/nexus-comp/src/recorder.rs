//! Settings records new shortcut keys. The compositor would act on them
//! itself, so for a moment it hands the next combination to the Settings
//! window instead. Only to that window, only while it has the keyboard, never
//! on a locked screen or beside a password window, and for ten seconds.

use crate::{shortcuts::Mods, state::Nexus};
use nexus_ipc::Reply;
use smithay::{
    input::keyboard::Keysym,
    reexports::{
        calloop::{
            RegistrationToken,
            timer::{TimeoutAction, Timer},
        },
        wayland_server::{Resource, protocol::wl_surface::WlSurface},
    },
    wayland::seat::WaylandFocus,
};
use std::time::Duration;

pub const LIMIT: Duration = Duration::from_secs(10);
const SETTINGS: &str = "org.nexusos.Settings";

#[derive(Debug)]
pub struct Recording {
    /// The connection that waits for the answer.
    peer: u64,
    pid: i32,
    surface: WlSurface,
    timer: Option<RegistrationToken>,
}

/// What a key press means while recording.
#[derive(Debug, PartialEq, Eq)]
pub enum Key {
    /// Held, or the start of a combination: the program sees it.
    Modifier,
    /// Escape alone gives up.
    Cancel,
    Take,
}

pub fn read_key(sym: Keysym, mods: Mods) -> Key {
    let modifier = sym.is_modifier_key()
        || matches!(sym, Keysym::ISO_Level3_Shift | Keysym::ISO_Level5_Shift);
    if modifier {
        Key::Modifier
    } else if sym == Keysym::Escape && mods == Mods::default() {
        Key::Cancel
    } else {
        Key::Take
    }
}

impl Nexus {
    /// `Err` is the reply that says no; `Ok` means the answer comes later.
    pub fn start_recording(&mut self, peer: u64, pid: i32) -> Result<(), Reply> {
        let refuse = |why: &str| {
            Err(Reply::Error {
                message: why.into(),
            })
        };
        if self.guarded() || self.greeter {
            return refuse("the screen is locked");
        }
        let Some(surface) = self.settings_focused(pid) else {
            return refuse("only the Settings window in front may ask");
        };
        self.end_recording(None);
        let timer = self
            .handle
            .insert_source(Timer::from_duration(LIMIT), |_, _, state: &mut Nexus| {
                if let Some(recording) = state.recording.as_mut() {
                    // This timer ends by returning; it is not removed again.
                    recording.timer = None;
                }
                tracing::info!("recording keys timed out");
                state.end_recording(None);
                TimeoutAction::Drop
            });
        let Ok(timer) = timer else {
            return refuse("cannot time the wait");
        };
        tracing::info!("recording keys");
        self.recording = Some(Recording {
            peer,
            pid,
            surface,
            timer: Some(timer),
        });
        Ok(())
    }

    /// The keyboard's surface, when it is a Settings window of `pid`.
    fn settings_focused(&self, pid: i32) -> Option<WlSurface> {
        let surface = self.keyboard_focus()?.wl_surface()?.into_owned();
        let owner = surface.client()?.get_credentials(&self.display).ok()?.pid;
        let window = self.windows.iter().find(|w| Some(w.id) == self.focused)?;
        (owner == pid && window.pid(&self.display) == pid && window.app_id == SETTINGS)
            .then_some(surface)
    }

    /// Whether the keys still go to Settings. Ends the recording otherwise.
    pub fn recording_now(&mut self) -> bool {
        let Some(r) = self.recording.as_ref() else {
            return false;
        };
        let focus = self.keyboard_focus();
        let there = focus
            .as_ref()
            .and_then(|f| f.wl_surface())
            .is_some_and(|s| *s == r.surface);
        if there && !self.guarded() {
            return true;
        }
        self.end_recording(None);
        false
    }

    /// The keyboard moved to `to`, or the screen is about to lock.
    pub fn recording_focus(&mut self, to: Option<&WlSurface>) {
        if self
            .recording
            .as_ref()
            .is_some_and(|r| to != Some(&r.surface))
        {
            self.end_recording(None);
        }
    }

    /// Give the waiting program its answer and stop taking keys.
    pub fn end_recording(&mut self, combo: Option<String>) {
        let Some(r) = self.recording.take() else {
            return;
        };
        if let Some(timer) = r.timer {
            self.handle.remove(timer);
        }
        tracing::info!(taken = combo.is_some(), "recording keys ended");
        self.ipc.reply(r.peer, &Reply::Keys { combo });
    }

    /// The same program says it no longer wants the keys.
    pub fn stop_recording(&mut self, pid: i32) {
        if self.recording.as_ref().is_some_and(|r| r.pid == pid) {
            self.end_recording(None);
        }
    }

    /// The connection that asked is gone.
    pub fn recording_gone(&mut self, peer: u64) {
        if self.recording.as_ref().is_some_and(|r| r.peer == peer) {
            self.end_recording(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifiers_wait_escape_gives_up_the_rest_is_taken() {
        let win = Mods {
            logo: true,
            ..Mods::default()
        };
        for held in [Keysym::Super_L, Keysym::Shift_R, Keysym::Control_L, Keysym::Alt_R] {
            assert_eq!(read_key(held, win), Key::Modifier);
        }
        assert_eq!(read_key(Keysym::Escape, Mods::default()), Key::Cancel);
        assert_eq!(read_key(Keysym::Escape, win), Key::Take);
        assert_eq!(read_key(Keysym::g, win), Key::Take);
        assert_eq!(read_key(Keysym::Print, Mods::default()), Key::Take);
    }
}
