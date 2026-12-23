//! Virtual keyboards and input methods do not pass through the compositor's own
//! key handling, so they are stopped here while the screen is locked.

use crate::state::Nexus;
use smithay::{
    reexports::{
        wayland_protocols_misc::{
            zwp_input_method_v2::server::{
                zwp_input_method_keyboard_grab_v2::ZwpInputMethodKeyboardGrabV2,
                zwp_input_method_manager_v2::ZwpInputMethodManagerV2,
                zwp_input_method_v2::{self, ZwpInputMethodV2},
                zwp_input_popup_surface_v2::ZwpInputPopupSurfaceV2,
            },
            zwp_virtual_keyboard_v1::server::{
                zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
                zwp_virtual_keyboard_v1::{self, ZwpVirtualKeyboardV1},
            },
        },
        wayland_server::{Client, DataInit, Dispatch, DisplayHandle},
    },
    wayland::{
        input_method::{
            InputMethodKeyboardUserData, InputMethodManagerGlobalData, InputMethodManagerState,
            InputMethodPopupSurfaceUserData, InputMethodUserData,
        },
        virtual_keyboard::{
            VirtualKeyboardManagerGlobalData, VirtualKeyboardManagerState, VirtualKeyboardUserData,
        },
    },
};

smithay::reexports::wayland_server::delegate_global_dispatch!(Nexus: [
    ZwpVirtualKeyboardManagerV1: VirtualKeyboardManagerGlobalData
] => VirtualKeyboardManagerState);
smithay::reexports::wayland_server::delegate_dispatch!(Nexus: [
    ZwpVirtualKeyboardManagerV1: ()
] => VirtualKeyboardManagerState);

smithay::reexports::wayland_server::delegate_global_dispatch!(Nexus: [
    ZwpInputMethodManagerV2: InputMethodManagerGlobalData
] => InputMethodManagerState);
smithay::reexports::wayland_server::delegate_dispatch!(Nexus: [
    ZwpInputMethodManagerV2: ()
] => InputMethodManagerState);
smithay::reexports::wayland_server::delegate_dispatch!(Nexus: [
    ZwpInputMethodKeyboardGrabV2: InputMethodKeyboardUserData<Nexus>
] => InputMethodManagerState);
smithay::reexports::wayland_server::delegate_dispatch!(Nexus: [
    ZwpInputPopupSurfaceV2: InputMethodPopupSurfaceUserData
] => InputMethodManagerState);

impl Dispatch<ZwpVirtualKeyboardV1, VirtualKeyboardUserData<Nexus>> for Nexus {
    fn request(
        state: &mut Self,
        client: &Client,
        resource: &ZwpVirtualKeyboardV1,
        request: zwp_virtual_keyboard_v1::Request,
        data: &VirtualKeyboardUserData<Nexus>,
        dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        use zwp_virtual_keyboard_v1::Request;
        // Keymaps are kept; keys typed into the lock are not.
        if state.guarded() && matches!(request, Request::Key { .. } | Request::Modifiers { .. }) {
            return;
        }
        <VirtualKeyboardManagerState as Dispatch<_, _, Nexus>>::request(
            state, client, resource, request, data, dh, data_init,
        );
    }
}

impl Dispatch<ZwpInputMethodV2, InputMethodUserData<Nexus>> for Nexus {
    fn request(
        state: &mut Self,
        client: &Client,
        resource: &ZwpInputMethodV2,
        request: zwp_input_method_v2::Request,
        data: &InputMethodUserData<Nexus>,
        dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let grab = matches!(request, zwp_input_method_v2::Request::GrabKeyboard { .. });
        <InputMethodManagerState as Dispatch<_, _, Nexus>>::request(
            state, client, resource, request, data, dh, data_init,
        );
        // The object has to be made, but it gets no keys while locked.
        if grab && state.guarded()
            && let Some(keyboard) = state.seat.get_keyboard()
        {
            keyboard.unset_grab(state);
        }
    }
}
