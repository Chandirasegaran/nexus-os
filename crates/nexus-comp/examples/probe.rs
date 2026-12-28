//! A client with plain colours and clear reactions, for the smoke tests.
//!
//! `probe window` - a window that draws its own frame (no server decorations).
//! It sets a magenta pointer of its own. Pressing its top strip moves it, its
//! bottom right corner resizes it, its bottom left corner starts a drag with a
//! cyan icon. It follows the size it is given.
//!
//! `probe shadow` - the same window with a clear shadow around it, as browsers
//! have. A right click opens a green menu there, printed as `menu x y w h`.
//! `probe fixed` - that window, of one size only.
//!
//! `probe activate` - two windows. A click in the first asks for the second to
//! be activated, with a token made from that click. Without a click, sending
//! the process SIGUSR1 is not needed: `probe activate-unasked` asks without one.
//!
//! `probe idle MS` - prints `idled` and `resumed`.
//!
//! `probe shape` - a window that names pointer shapes through
//! wp_cursor_shape_v1: each line of its input is a shape's number, or `hide`.

use std::{
    fs::File,
    io::{Seek, SeekFrom, Write},
    os::fd::AsFd,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
};
use wayland_client::{
    Connection, Dispatch, QueueHandle, WEnum, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer, wl_compositor, wl_data_device, wl_data_device_manager, wl_data_offer,
        wl_data_source, wl_pointer, wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface,
        wl_touch,
    },
};
use wayland_protocols::{
    wp::cursor_shape::v1::client::{
        wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1},
        wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
    },
    ext::idle_notify::v1::client::{
        ext_idle_notification_v1::{self, ExtIdleNotificationV1},
        ext_idle_notifier_v1::ExtIdleNotifierV1,
    },
    xdg::{
        activation::v1::client::{
            xdg_activation_token_v1::{self, XdgActivationTokenV1},
            xdg_activation_v1::XdgActivationV1,
        },
        shell::client::{xdg_popup, xdg_positioner, xdg_surface, xdg_toplevel, xdg_wm_base},
    },
};

const BODY: u32 = 0xff20_60c0;
const STRIP: u32 = 0xff10_3060;
const POINTER: u32 = 0xffff_00ff;
const ICON: u32 = 0xff00_ffff;
const MENU: u32 = 0xff00_c000;
/// The clear border of the `shadow` and `fixed` windows.
const SHADOW: i32 = 20;
const MENU_SIZE: (i32, i32) = (160, 300);
/// The menu's place among the `xdg_surface`s.
const MENU_SLOT: usize = usize::MAX;

struct Win {
    surface: wl_surface::WlSurface,
    xdg: xdg_surface::XdgSurface,
    top: xdg_toplevel::XdgToplevel,
    size: (i32, i32),
    wanted: (i32, i32),
}

struct State {
    shm: wl_shm::WlShm,
    compositor: wl_compositor::WlCompositor,
    seat: wl_seat::WlSeat,
    windows: Vec<Win>,
    pointer_surface: wl_surface::WlSurface,
    icon_surface: wl_surface::WlSurface,
    source: Option<wl_data_source::WlDataSource>,
    device: Option<wl_data_device::WlDataDevice>,
    manager: wl_data_device_manager::WlDataDeviceManager,
    activation: XdgActivationV1,
    /// Which window the pointer is in, and where.
    at: (usize, f64, f64),
    activate: bool,
    buffers: u32,
    /// In `shape` mode, the serial of the last time the pointer came in.
    entered: Option<Arc<AtomicU32>>,
    wm: xdg_wm_base::XdgWmBase,
    /// How far the shadow reaches around the first window.
    shadow: i32,
    menu: Option<(
        wl_surface::WlSurface,
        xdg_surface::XdgSurface,
        xdg_popup::XdgPopup,
    )>,
    menu_size: (i32, i32),
}

impl State {
    fn buffer(
        &mut self,
        qh: &QueueHandle<Self>,
        w: i32,
        h: i32,
        colour: u32,
        clear: i32,
    ) -> wl_buffer::WlBuffer {
        self.buffers += 1;
        let dir = std::env::var("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR");
        let path = format!("{dir}/probe-{}-{}", std::process::id(), self.buffers);
        let mut file = File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .expect("buffer file");
        let _ = std::fs::remove_file(&path);
        let mut pixels = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            // A darker strip on top of the big window, where a title bar is.
            let c = if colour == BODY && y < clear + 30 {
                STRIP
            } else {
                colour
            };
            for x in 0..w {
                let outside = x < clear || y < clear || x >= w - clear || y >= h - clear;
                let c = if outside { 0 } else { c };
                pixels.extend_from_slice(&c.to_le_bytes());
            }
        }
        file.seek(SeekFrom::Start(0)).expect("seek");
        file.write_all(&pixels).expect("pixels");
        let pool = self.shm.create_pool(file.as_fd(), w * h * 4, qh, ());
        let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Argb8888, qh, ());
        pool.destroy();
        buffer
    }

    fn paint(
        &mut self,
        qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        (w, h): (i32, i32),
        colour: u32,
    ) {
        let buffer = self.buffer(qh, w, h, colour, 0);
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, w, h);
        surface.commit();
    }

    /// A window at its size, with its shadow around it.
    fn paint_window(&mut self, qh: &QueueHandle<Self>, index: usize) {
        let Some(win) = self.windows.get(index) else {
            return;
        };
        let (surface, xdg, (w, h)) = (win.surface.clone(), win.xdg.clone(), win.size);
        let s = self.shadow;
        if s > 0 {
            xdg.set_window_geometry(s, s, w, h);
        }
        let buffer = self.buffer(qh, w + 2 * s, h + 2 * s, BODY, s);
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, w + 2 * s, h + 2 * s);
        surface.commit();
    }

    /// A menu hanging from `(x, y)` of the first window.
    fn open_menu(&mut self, qh: &QueueHandle<Self>, (x, y): (i32, i32), serial: u32) {
        let Some(parent) = self.windows.first().map(|w| w.xdg.clone()) else {
            return;
        };
        let positioner = self.wm.create_positioner(qh, ());
        positioner.set_size(MENU_SIZE.0, MENU_SIZE.1);
        positioner.set_anchor_rect(x, y, 1, 1);
        positioner.set_anchor(xdg_positioner::Anchor::BottomLeft);
        positioner.set_gravity(xdg_positioner::Gravity::BottomRight);
        positioner.set_constraint_adjustment(
            xdg_positioner::ConstraintAdjustment::FlipY
                | xdg_positioner::ConstraintAdjustment::SlideY
                | xdg_positioner::ConstraintAdjustment::ResizeY,
        );
        let surface = self.compositor.create_surface(qh, ());
        let xdg = self.wm.get_xdg_surface(&surface, qh, MENU_SLOT);
        let popup = xdg.get_popup(Some(&parent), &positioner, qh, ());
        popup.grab(&self.seat, serial);
        positioner.destroy();
        surface.commit();
        self.menu = Some((surface, xdg, popup));
    }
}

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

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for State {
    fn event(
        _: &mut Self,
        wm: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm.pong(serial);
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, usize> for State {
    fn event(
        state: &mut Self,
        xdg: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        index: &usize,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            xdg.ack_configure(serial);
            if *index == MENU_SLOT {
                if let Some((surface, ..)) = &state.menu {
                    let surface = surface.clone();
                    state.paint(qh, &surface, state.menu_size, MENU);
                }
                return;
            }
            let Some(win) = state.windows.get_mut(*index) else {
                return;
            };
            if win.size != win.wanted {
                win.size = win.wanted;
                let size = win.size;
                state.paint_window(qh, *index);
                println!("size {} {} {}", index, size.0, size.1);
            } else {
                win.surface.commit();
            }
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, usize> for State {
    fn event(
        state: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            xdg_toplevel::Event::Configure { width, height, .. } if width > 0 && height > 0 => {
                if let Some(win) = state.windows.get_mut(*index) {
                    win.wanted = (width, height);
                }
            }
            xdg_toplevel::Event::Close => std::process::exit(0),
            _ => {}
        }
    }
}

impl Dispatch<xdg_popup::XdgPopup, ()> for State {
    fn event(
        state: &mut Self,
        _: &xdg_popup::XdgPopup,
        event: xdg_popup::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            xdg_popup::Event::Configure {
                x,
                y,
                width,
                height,
            } => {
                state.menu_size = (width, height);
                println!("menu {x} {y} {width} {height}");
            }
            xdg_popup::Event::PopupDone => {
                if let Some((surface, xdg, popup)) = state.menu.take() {
                    popup.destroy();
                    xdg.destroy();
                    surface.destroy();
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(
        state: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(c),
        } = event
        {
            // In `shape` mode the pointer is made with its shape device.
            if c.contains(wl_seat::Capability::Pointer) && state.entered.is_none() {
                seat.get_pointer(qh, ());
            }
            if c.contains(wl_seat::Capability::Touch) {
                seat.get_touch(qh, ());
            }
        }
    }
}

impl Dispatch<wl_touch::WlTouch, ()> for State {
    fn event(
        _: &mut Self,
        _: &wl_touch::WlTouch,
        event: wl_touch::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_touch::Event::Down { id, x, y, .. } => println!("touch down {id} {x:.0} {y:.0}"),
            wl_touch::Event::Motion { id, x, y, .. } => println!("touch motion {id} {x:.0} {y:.0}"),
            wl_touch::Event::Up { id, .. } => println!("touch up {id}"),
            wl_touch::Event::Cancel => println!("touch cancel"),
            wl_touch::Event::Frame => println!("touch frame"),
            _ => {}
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for State {
    fn event(
        state: &mut Self,
        pointer: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Enter {
                serial,
                surface,
                surface_x,
                surface_y,
            } => {
                if let Some(i) = state.windows.iter().position(|w| w.surface == surface) {
                    let s = f64::from(state.shadow);
                    state.at = (i, surface_x - s, surface_y - s);
                    if let Some(entered) = &state.entered {
                        entered.store(serial, Ordering::SeqCst);
                    } else {
                        let cursor = state.pointer_surface.clone();
                        pointer.set_cursor(serial, Some(&cursor), 0, 0);
                        state.paint(qh, &cursor, (16, 16), POINTER);
                    }
                    println!("enter {i}");
                }
            }
            wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                let s = f64::from(state.shadow);
                (state.at.1, state.at.2) = (surface_x - s, surface_y - s);
            }
            wl_pointer::Event::Button {
                serial,
                button,
                state: WEnum::Value(wl_pointer::ButtonState::Pressed),
                ..
            } => {
                let (i, x, y) = state.at;
                let Some(win) = state.windows.get(i) else {
                    return;
                };
                let (w, h) = (f64::from(win.size.0), f64::from(win.size.1));
                println!("press {i} {x:.0} {y:.0}");
                if state.activate {
                    let token = state.activation.get_activation_token(qh, ());
                    token.set_serial(serial, &state.seat);
                    token.set_surface(&win.surface);
                    token.commit();
                } else if button == 0x111 && state.shadow > 0 {
                    state.open_menu(qh, (x as i32, y as i32), serial);
                } else if y < 30.0 {
                    win.top._move(&state.seat, serial);
                } else if x > w - 30.0 && y > h - 30.0 {
                    win.top
                        .resize(&state.seat, serial, xdg_toplevel::ResizeEdge::BottomRight);
                } else if x < 30.0 && y > h - 30.0 {
                    let source = state.manager.create_data_source(qh, ());
                    source.offer("text/plain".into());
                    let icon = state.icon_surface.clone();
                    let origin = win.surface.clone();
                    if let Some(device) = &state.device {
                        device.start_drag(Some(&source), &origin, Some(&icon), serial);
                        state.paint(qh, &icon, (32, 32), ICON);
                        println!("drag");
                    }
                    state.source = Some(source);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<XdgActivationTokenV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &XdgActivationTokenV1,
        event: xdg_activation_token_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_activation_token_v1::Event::Done { token } = event
            && let Some(other) = state.windows.get(1)
        {
            state.activation.activate(token, &other.surface);
            println!("activation asked");
        }
    }
}

impl Dispatch<ExtIdleNotificationV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_idle_notification_v1::Event::Idled => println!("idled"),
            ext_idle_notification_v1::Event::Resumed => println!("resumed"),
            _ => {}
        }
    }
}

impl Dispatch<wl_data_device::WlDataDevice, ()> for State {
    fn event(
        _: &mut Self,
        _: &wl_data_device::WlDataDevice,
        _: wl_data_device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }

    wayland_client::event_created_child!(State, wl_data_device::WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (wl_data_offer::WlDataOffer, ()),
    ]);
}

delegate_noop!(State: ignore xdg_positioner::XdgPositioner);
delegate_noop!(State: ignore wl_compositor::WlCompositor);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore wl_buffer::WlBuffer);
delegate_noop!(State: ignore wl_surface::WlSurface);
delegate_noop!(State: ignore wl_data_device_manager::WlDataDeviceManager);
delegate_noop!(State: ignore wl_data_source::WlDataSource);
delegate_noop!(State: ignore wl_data_offer::WlDataOffer);
delegate_noop!(State: ignore XdgActivationV1);
delegate_noop!(State: ignore ExtIdleNotifierV1);
delegate_noop!(State: ignore WpCursorShapeManagerV1);
delegate_noop!(State: ignore WpCursorShapeDeviceV1);

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = args.first().map(String::as_str).unwrap_or("window");
    let conn = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<State>(&conn)?;
    let qh = queue.handle();
    let compositor: wl_compositor::WlCompositor = globals.bind(&qh, 4..=5, ())?;
    let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=5, ())?;
    let manager: wl_data_device_manager::WlDataDeviceManager = globals.bind(&qh, 3..=3, ())?;
    let wm: xdg_wm_base::XdgWmBase = globals.bind(&qh, 1..=3, ())?;
    let mut state = State {
        shm: globals.bind(&qh, 1..=1, ())?,
        pointer_surface: compositor.create_surface(&qh, ()),
        icon_surface: compositor.create_surface(&qh, ()),
        device: Some(manager.get_data_device(&seat, &qh, ())),
        activation: globals.bind(&qh, 1..=1, ())?,
        compositor,
        seat,
        manager,
        windows: Vec::new(),
        source: None,
        at: (0, 0.0, 0.0),
        activate: mode.starts_with("activate"),
        buffers: 0,
        entered: None,
        wm: wm.clone(),
        shadow: if mode == "shadow" || mode == "fixed" {
            SHADOW
        } else {
            0
        },
        menu: None,
        menu_size: MENU_SIZE,
    };
    if mode == "shape" {
        let manager: WpCursorShapeManagerV1 = globals.bind(&qh, 1..=1, ())?;
        let pointer = state.seat.get_pointer(&qh, ());
        let device = manager.get_pointer(&pointer, &qh, ());
        let serial = Arc::new(AtomicU32::new(0));
        state.entered = Some(serial.clone());
        let conn = conn.clone();
        std::thread::spawn(move || {
            for line in std::io::stdin().lines().map_while(Result::ok) {
                let serial = serial.load(Ordering::SeqCst);
                match line.parse::<u32>().map(Shape::try_from) {
                    Ok(Ok(shape)) => device.set_shape(serial, shape),
                    _ => pointer.set_cursor(serial, None, 0, 0),
                }
                let _ = conn.flush();
            }
        });
    }

    if mode == "idle" {
        let ms = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(1000);
        let notifier: ExtIdleNotifierV1 = globals.bind(&qh, 1..=1, ())?;
        notifier.get_idle_notification(ms, &state.seat, &qh, ());
    } else {
        // In `activate` mode the window to be activated is made first, so that
        // the one to click is on top and focused.
        let count = if state.activate { 2 } else { 1 };
        for slot in (0..count).rev() {
            let surface = state.compositor.create_surface(&qh, ());
            let xdg = wm.get_xdg_surface(&surface, &qh, slot);
            let top = xdg.get_toplevel(&qh, slot);
            top.set_app_id(format!("probe{slot}"));
            top.set_title(format!("probe {slot}"));
            if mode == "fixed" {
                top.set_min_size(300, 200);
                top.set_max_size(300, 200);
            }
            surface.commit();
            while state.windows.len() <= slot {
                state.windows.push(Win {
                    surface: surface.clone(),
                    xdg: xdg.clone(),
                    top: top.clone(),
                    size: (0, 0),
                    wanted: (300, 200),
                });
            }
            state.windows[slot] = Win {
                surface,
                xdg,
                top,
                size: (0, 0),
                wanted: (300, 200),
            };
            queue.roundtrip(&mut state)?;
            queue.roundtrip(&mut state)?;
        }
        if mode == "activate-unasked" {
            // A token made without any input must not move the focus.
            let token = state.activation.get_activation_token(&qh, ());
            token.commit();
        }
    }
    println!("ready");
    loop {
        queue.blocking_dispatch(&mut state)?;
    }
}
