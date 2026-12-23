//! A badly behaved Wayland client for the smoke tests.
//! `chaos fuzz SEED` does odd things in odd orders; `chaos cycles N` opens and
//! closes N windows; `chaos sandbox` lists the globals a sandboxed client sees.

use std::{
    fs::File,
    os::{
        fd::AsFd,
        unix::net::{UnixListener, UnixStream},
    },
};
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer, wl_compositor, wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_subcompositor,
        wl_subsurface, wl_surface,
    },
};
use wayland_protocols::wp::security_context::v1::client::{
    wp_security_context_manager_v1::WpSecurityContextManagerV1,
    wp_security_context_v1::WpSecurityContextV1,
};
use wayland_protocols::xdg::{
    decoration::zv1::client::{
        zxdg_decoration_manager_v1::ZxdgDecorationManagerV1,
        zxdg_toplevel_decoration_v1::{self, ZxdgToplevelDecorationV1},
    },
    shell::client::{xdg_popup, xdg_positioner, xdg_surface, xdg_toplevel, xdg_wm_base},
};

struct State;

struct Window {
    surface: wl_surface::WlSurface,
    xdg: xdg_surface::XdgSurface,
    top: xdg_toplevel::XdgToplevel,
    decoration: Option<ZxdgToplevelDecorationV1>,
    popup: Option<(
        wl_surface::WlSurface,
        xdg_surface::XdgSurface,
        xdg_popup::XdgPopup,
    )>,
    child: Option<(wl_surface::WlSurface, wl_subsurface::WlSubsurface)>,
}

struct App {
    queue: EventQueue<State>,
    compositor: wl_compositor::WlCompositor,
    subcompositor: wl_subcompositor::WlSubcompositor,
    shm: wl_shm::WlShm,
    wm: xdg_wm_base::XdgWmBase,
    seat: wl_seat::WlSeat,
    decorations: ZxdgDecorationManagerV1,
    seed: u64,
    buffers: u32,
}

impl App {
    fn random(&mut self, n: u64) -> u64 {
        // xorshift
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        self.seed % n
    }

    fn pick(&mut self, from: &[i32]) -> i32 {
        from[self.random(from.len() as u64) as usize]
    }

    fn sync(&mut self) {
        if self.queue.roundtrip(&mut State).is_err() {
            // A protocol error we earned; the compositor must survive it.
            std::process::exit(3);
        }
    }

    fn buffer(&mut self, w: i32, h: i32) -> wl_buffer::WlBuffer {
        self.buffers += 1;
        let dir = std::env::var("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR");
        let path = format!("{dir}/chaos-{}-{}", std::process::id(), self.buffers);
        let file = File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .expect("buffer file");
        let _ = std::fs::remove_file(&path);
        let len = w * h * 4;
        file.set_len(len as u64).expect("buffer size");
        let qh = self.queue.handle();
        let pool = self.shm.create_pool(file.as_fd(), len, &qh, ());
        let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Argb8888, &qh, ());
        pool.destroy();
        buffer
    }

    fn paint(&mut self, surface: &wl_surface::WlSurface, w: i32, h: i32) {
        let buffer = self.buffer(w, h);
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, w, h);
        surface.commit();
    }

    fn open(&mut self, w: i32, h: i32) -> Window {
        let qh = self.queue.handle();
        let surface = self.compositor.create_surface(&qh, ());
        let xdg = self.wm.get_xdg_surface(&surface, &qh, ());
        let top = xdg.get_toplevel(&qh, ());
        let decoration = (self.random(2) == 0).then(|| {
            let d = self.decorations.get_toplevel_decoration(&top, &qh, ());
            d.set_mode(zxdg_toplevel_decoration_v1::Mode::ServerSide);
            d
        });
        surface.commit();
        self.sync();
        self.paint(&surface, w, h);
        self.sync();
        Window {
            surface,
            xdg,
            top,
            decoration,
            popup: None,
            child: None,
        }
    }

    fn close(&mut self, mut window: Window) {
        if let Some((surface, xdg, popup)) = window.popup.take() {
            popup.destroy();
            xdg.destroy();
            surface.destroy();
        }
        if let Some((surface, sub)) = window.child.take() {
            sub.destroy();
            surface.destroy();
        }
        if let Some(d) = window.decoration.take() {
            d.destroy();
        }
        window.top.destroy();
        window.xdg.destroy();
        window.surface.destroy();
        let _ = self.queue.flush();
    }

    fn fuzz(&mut self) {
        const SIZES: [i32; 7] = [1, 2, 39, 41, 300, 1279, 2600];
        let mut windows: Vec<Window> = Vec::new();
        for step in 0..250 {
            let qh = self.queue.handle();
            if windows.len() < 2 || (self.random(5) == 0 && windows.len() < 6) {
                let (w, h) = (self.pick(&SIZES), self.pick(&SIZES));
                windows.push(self.open(w, h));
                continue;
            }
            let i = self.random(windows.len() as u64) as usize;
            match self.random(14) {
                0 => {
                    let w = windows.remove(i);
                    self.close(w);
                }
                1 => windows[i].top.set_maximized(),
                2 => windows[i].top.unset_maximized(),
                3 => windows[i].top.set_fullscreen(None),
                4 => windows[i].top.unset_fullscreen(),
                5 => windows[i].top.set_minimized(),
                6 => {
                    let (w, h) = (self.pick(&SIZES), self.pick(&SIZES));
                    windows[i].top.set_min_size(0, 0);
                    windows[i].top.set_max_size(w.max(1), h.max(1));
                    windows[i].surface.commit();
                }
                7 => {
                    let titles = ["", "\u{202e}rtl", "x\n\ty", "👩‍👩‍👧‍👦", &"long ".repeat(700)];
                    let t = titles[self.random(titles.len() as u64) as usize];
                    windows[i].top.set_title(t.to_string());
                    windows[i].top.set_app_id(t.to_string());
                }
                8 => {
                    let serial = self.random(5000) as u32;
                    windows[i].top._move(&self.seat, serial);
                    windows[i]
                        .top
                        .resize(&self.seat, serial, xdg_toplevel::ResizeEdge::TopLeft);
                    windows[i].top.show_window_menu(&self.seat, serial, -5, 9);
                }
                9 => {
                    // Unmap, then map again.
                    let surface = windows[i].surface.clone();
                    surface.attach(None, 0, 0);
                    surface.commit();
                    self.sync();
                    surface.commit();
                    self.sync();
                    let (w, h) = (self.pick(&SIZES), self.pick(&SIZES));
                    self.paint(&surface, w, h);
                }
                10 if windows[i].popup.is_none() => {
                    let positioner = self.wm.create_positioner(&qh, ());
                    positioner.set_size(self.pick(&SIZES), self.pick(&SIZES));
                    let at = self.pick(&[-4000, -1, 0, 50, 4000]);
                    positioner.set_anchor_rect(at, at, 1, 1);
                    let surface = self.compositor.create_surface(&qh, ());
                    let xdg = self.wm.get_xdg_surface(&surface, &qh, ());
                    let popup = xdg.get_popup(Some(&windows[i].xdg), &positioner, &qh, ());
                    if self.random(2) == 0 {
                        let serial = self.random(5000) as u32;
                        popup.grab(&self.seat, serial);
                    }
                    positioner.destroy();
                    surface.commit();
                    self.sync();
                    self.paint(&surface, 40, 40);
                    windows[i].popup = Some((surface, xdg, popup));
                }
                11 if windows[i].child.is_none() => {
                    let surface = self.compositor.create_surface(&qh, ());
                    let sub =
                        self.subcompositor
                            .get_subsurface(&surface, &windows[i].surface, &qh, ());
                    sub.set_position(-30, -30);
                    self.paint(&surface, 100, 100);
                    windows[i].surface.commit();
                    windows[i].child = Some((surface, sub));
                }
                12 => {
                    let (w, h) = (self.pick(&SIZES), self.pick(&SIZES));
                    let surface = windows[i].surface.clone();
                    self.paint(&surface, w, h);
                }
                _ => {
                    // Destroy the toplevel but keep the surface alive.
                    let mut w = windows.remove(i);
                    if let Some((surface, xdg, popup)) = w.popup.take() {
                        popup.destroy();
                        xdg.destroy();
                        surface.destroy();
                    }
                    if let Some(d) = w.decoration.take() {
                        d.destroy();
                    }
                    w.top.destroy();
                    w.xdg.destroy();
                    w.surface.attach(None, 0, 0);
                    w.surface.commit();
                }
            }
            if step % 3 == 0 {
                self.sync();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        // Leave without saying goodbye.
        self.sync();
    }

    fn cycles(&mut self, n: u32) {
        for _ in 0..n {
            let window = self.open(320, 200);
            std::thread::sleep(std::time::Duration::from_millis(30));
            self.sync();
            self.close(window);
            self.sync();
        }
        println!("done {n}");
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

impl Dispatch<xdg_surface::XdgSurface, ()> for State {
    fn event(
        _: &mut Self,
        xdg: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            xdg.ack_configure(serial);
        }
    }
}

delegate_noop!(State: wl_compositor::WlCompositor);
delegate_noop!(State: wl_subcompositor::WlSubcompositor);
delegate_noop!(State: wl_subsurface::WlSubsurface);
delegate_noop!(State: ignore wl_surface::WlSurface);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore wl_buffer::WlBuffer);
delegate_noop!(State: ignore wl_seat::WlSeat);
delegate_noop!(State: ignore xdg_toplevel::XdgToplevel);
delegate_noop!(State: ignore xdg_popup::XdgPopup);
delegate_noop!(State: xdg_positioner::XdgPositioner);
delegate_noop!(State: ZxdgDecorationManagerV1);
delegate_noop!(State: WpSecurityContextManagerV1);
delegate_noop!(State: WpSecurityContextV1);
delegate_noop!(State: ignore ZxdgToplevelDecorationV1);

/// Make a security context, connect through it and print what is offered there.
fn sandbox() -> Result<(), Box<dyn std::error::Error>> {
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
    let qh = queue.handle();
    let manager: WpSecurityContextManagerV1 = globals.bind(&qh, 1..=1, ())?;
    let path = format!("{}/sandbox", std::env::var("XDG_RUNTIME_DIR")?);
    let listener = UnixListener::bind(&path)?;
    let (close, _keep) = UnixStream::pair()?;
    let context = manager.create_listener(listener.as_fd(), close.as_fd(), &qh, ());
    context.set_sandbox_engine("test".into());
    context.set_app_id("test.chaos".into());
    context.commit();
    queue.roundtrip(&mut State)?;
    let inside = Connection::from_socket(UnixStream::connect(&path)?)?;
    let (globals, _) = registry_queue_init::<State>(&inside)?;
    for global in globals.contents().clone_list() {
        println!("{}", global.interface);
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let mode = args.next().unwrap_or_default();
    let number: u64 = args.next().and_then(|v| v.parse().ok()).unwrap_or(1);
    if mode == "sandbox" {
        return sandbox();
    }
    let connection = Connection::connect_to_env()?;
    let (globals, queue) = registry_queue_init::<State>(&connection)?;
    let qh = queue.handle();
    let mut app = App {
        compositor: globals.bind(&qh, 4..=5, ())?,
        subcompositor: globals.bind(&qh, 1..=1, ())?,
        shm: globals.bind(&qh, 1..=1, ())?,
        wm: globals.bind(&qh, 1..=5, ())?,
        seat: globals.bind(&qh, 1..=7, ())?,
        decorations: globals.bind(&qh, 1..=1, ())?,
        queue,
        seed: number.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1,
        buffers: 0,
    };
    match mode.as_str() {
        "fuzz" => app.fuzz(),
        "cycles" => app.cycles(number.min(10_000) as u32),
        _ => eprintln!("usage: chaos fuzz SEED | chaos cycles N"),
    }
    Ok(())
}
