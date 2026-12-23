//! What can hold the keyboard. X11 windows need their own variant so that the
//! X input focus follows.

use crate::state::Nexus;
use smithay::{
    backend::input::KeyState,
    desktop::PopupKind,
    input::{
        Seat,
        keyboard::{KeyboardTarget, KeysymHandle, ModifiersState},
    },
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{IsAlive, Serial},
    wayland::seat::WaylandFocus,
    xwayland::X11Surface,
};
use std::borrow::Cow;

#[derive(Debug, Clone, PartialEq)]
pub enum Focus {
    Wayland(WlSurface),
    X11(X11Surface),
}

impl From<PopupKind> for Focus {
    fn from(popup: PopupKind) -> Self {
        Focus::Wayland(popup.wl_surface().clone())
    }
}

impl From<Focus> for WlSurface {
    fn from(focus: Focus) -> Self {
        match focus {
            Focus::Wayland(s) => s,
            // Only popup grabs convert, and their roots are Wayland surfaces.
            Focus::X11(x) => match x.wl_surface() {
                Some(s) => s,
                None => unreachable!("popup grab rooted on an unmapped X11 window"),
            },
        }
    }
}

impl IsAlive for Focus {
    fn alive(&self) -> bool {
        match self {
            Focus::Wayland(s) => s.alive(),
            Focus::X11(x) => x.alive(),
        }
    }
}

impl WaylandFocus for Focus {
    fn wl_surface(&self) -> Option<Cow<'_, WlSurface>> {
        match self {
            Focus::Wayland(s) => Some(Cow::Borrowed(s)),
            Focus::X11(x) => x.wl_surface().map(Cow::Owned),
        }
    }
}

macro_rules! each {
    ($self:ident, $method:ident($($arg:expr),*)) => {
        match $self {
            Focus::Wayland(s) => KeyboardTarget::<Nexus>::$method(s, $($arg),*),
            Focus::X11(x) => KeyboardTarget::<Nexus>::$method(x, $($arg),*),
        }
    };
}

impl KeyboardTarget<Nexus> for Focus {
    fn enter(
        &self,
        seat: &Seat<Nexus>,
        data: &mut Nexus,
        keys: Vec<KeysymHandle<'_>>,
        serial: Serial,
    ) {
        each!(self, enter(seat, data, keys, serial))
    }

    fn leave(&self, seat: &Seat<Nexus>, data: &mut Nexus, serial: Serial) {
        each!(self, leave(seat, data, serial))
    }

    fn key(
        &self,
        seat: &Seat<Nexus>,
        data: &mut Nexus,
        key: KeysymHandle<'_>,
        state: KeyState,
        serial: Serial,
        time: u32,
    ) {
        each!(self, key(seat, data, key, state, serial, time))
    }

    fn modifiers(
        &self,
        seat: &Seat<Nexus>,
        data: &mut Nexus,
        modifiers: ModifiersState,
        serial: Serial,
    ) {
        each!(self, modifiers(seat, data, modifiers, serial))
    }
}
