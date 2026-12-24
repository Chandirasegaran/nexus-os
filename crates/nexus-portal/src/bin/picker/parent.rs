//! Attaches the picker window to its Wayland parent window via `xdg_foreign` v2
//! when the compositor supports it.

use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use std::sync::Mutex;
use wayland_backend::client::{Backend, ObjectId};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry, wl_surface};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::xdg::foreign::zv2::client::{
    zxdg_imported_v2::ZxdgImportedV2,
    zxdg_importer_v2::ZxdgImporterV2,
};

struct State;

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(State: ignore ZxdgImporterV2);
delegate_noop!(State: ignore ZxdgImportedV2);

struct ParentGuard {
    conn: Connection,
    imported: ZxdgImportedV2,
}

impl Drop for ParentGuard {
    fn drop(&mut self) {
        self.imported.destroy();
        // Best-effort flush on teardown; window is closing anyway.
        let _ = self.conn.flush();
    }
}

static GUARD: Mutex<Option<ParentGuard>> = Mutex::new(None);

/// Bind `zxdg_importer_v2` on the window's Wayland display and set `handle` as parent.
pub fn attach(window: &dyn iced::window::Window, handle: &str) {
    let Some(guard) = try_attach(window, handle) else {
        return;
    };
    *GUARD.lock().unwrap_or_else(|e| e.into_inner()) = Some(guard);
}

fn try_attach(window: &dyn iced::window::Window, handle: &str) -> Option<ParentGuard> {
    let RawDisplayHandle::Wayland(display) = window.display_handle().ok()?.as_raw() else {
        return None;
    };
    let RawWindowHandle::Wayland(win) = window.window_handle().ok()?.as_raw() else {
        return None;
    };
    // SAFETY: `display.display` is the live `wl_display` owned by winit for this process.
    let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
    let conn = Connection::from_backend(backend);
    let (globals, mut queue) = registry_queue_init::<State>(&conn).ok()?;
    let qh = queue.handle();
    let importer: ZxdgImporterV2 = globals.bind(&qh, 1..=1, ()).ok()?;
    // SAFETY: `win.surface` is the live `wl_surface` of this window on `conn`.
    let surface_id = unsafe {
        ObjectId::from_ptr(wl_surface::WlSurface::interface(), win.surface.as_ptr().cast())
    }
    .ok()?;
    let surface = wl_surface::WlSurface::from_id(&conn, surface_id).ok()?;
    let imported = importer.import_toplevel(handle.to_owned(), &qh, ());
    imported.set_parent_of(&surface);
    let _ = queue.roundtrip(&mut State);
    Some(ParentGuard { conn, imported })
}
