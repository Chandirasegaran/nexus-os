//! A Wayland connection of our own, for the two things iced has no part in:
//! wallpapers on the background layer and watching and setting the clipboard.
//! It sleeps until the compositor or the shell has something to say.

use crate::{
    clipboard::{self, Content, Entry},
    ext::{self, Ext},
};
use nexus_config::Wallpaper;
use nexus_ui::wall;
use rustix::{
    event::{PollFd, PollFlags, poll},
    fs::{MemfdFlags, memfd_create},
    pipe::{PipeFlags, pipe_with},
};
use std::{
    fs::File,
    io::{Read, Write},
    os::fd::{AsFd, OwnedFd},
    sync::{Arc, mpsc},
    time::Instant,
};
use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer, wl_compositor, wl_keyboard, wl_output, wl_region, wl_registry, wl_seat, wl_shm,
        wl_shm_pool, wl_surface,
    },
};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1, zwp_virtual_keyboard_v1,
};
use wayland_protocols_wlr::{
    data_control::v1::client::{
        zwlr_data_control_device_v1 as device, zwlr_data_control_manager_v1,
        zwlr_data_control_offer_v1 as offer, zwlr_data_control_source_v1 as source,
    },
    layer_shell::v1::client::{zwlr_layer_shell_v1, zwlr_layer_surface_v1},
};

/// Marks our own selections, so that they are not recorded again.
const OWN: &str = "application/x-nexus-own";
const TEXT: [&str; 3] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];

pub enum Command {
    Wallpaper(Wallpaper),
    SetClipboard(Content),
    Watch(bool),
    OskShow {
        keymap: String,
    },
    OskHide,
    OskKey {
        evdev: u32,
        pressed: bool,
        mods: u32,
        group: u32,
    },
    OskMods {
        mods: u32,
        group: u32,
    },
    OskUnicode {
        codepoint: u32,
        mods: u32,
        restore_group: u32,
    },
}

#[derive(Clone)]
pub struct Handle {
    tx: mpsc::Sender<Command>,
    wake: Arc<OwnedFd>,
}

impl Handle {
    pub fn send(&self, command: Command) {
        if self.tx.send(command).is_ok() {
            let _ = rustix::io::write(&*self.wake, &[1]);
        }
    }
}

struct Screen {
    global: u32,
    output: wl_output::WlOutput,
    name: String,
    /// The mode in physical pixels.
    mode: (i32, i32),
    rotated: bool,
    wall: Option<Paper>,
}

struct Paper {
    surface: wl_surface::WlSurface,
    layer: zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
    viewport: wp_viewport::WpViewport,
    /// Logical size the compositor gave us.
    size: (u32, u32),
    drawn: Option<(String, u32, u32, nexus_config::Fit)>,
    buffer: Option<wl_buffer::WlBuffer>,
}

struct State {
    compositor: wl_compositor::WlCompositor,
    shm: wl_shm::WlShm,
    shell: zwlr_layer_shell_v1::ZwlrLayerShellV1,
    viewporter: wp_viewporter::WpViewporter,
    seat: wl_seat::WlSeat,
    manager: Option<zwlr_data_control_manager_v1::ZwlrDataControlManagerV1>,
    device: Option<device::ZwlrDataControlDeviceV1>,
    vk_manager: Option<zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1>,
    vk: Option<zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1>,
    vk_keymap: Option<String>,
    born: Instant,
    screens: Vec<Screen>,
    choice: Wallpaper,
    watching: bool,
    /// The types the newest offer announced.
    offered: Vec<(offer::ZwlrDataControlOfferV1, Vec<String>)>,
    /// What our source serves.
    serving: Option<Content>,
}

pub fn start(wallpaper: Wallpaper, watching: bool) -> std::io::Result<Handle> {
    let (tx, rx) = mpsc::channel();
    let (read, write) = pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK)?;
    std::thread::Builder::new()
        .name("wayland".into())
        .spawn(move || {
            if let Err(err) = run(rx, read, wallpaper, watching) {
                eprintln!("nexus-shell: no wallpaper or clipboard: {err}");
            }
        })?;
    Ok(Handle {
        tx,
        wake: Arc::new(write),
    })
}

fn run(
    rx: mpsc::Receiver<Command>,
    wake: OwnedFd,
    choice: Wallpaper,
    watching: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
    let qh = queue.handle();
    let manager = globals.bind(&qh, 1..=2, ()).ok();
    // Optional protocol; without it the on-screen keyboard shows without typing.
    let vk_manager = globals.bind(&qh, 1..=1, ()).ok();
    let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=7, ())?;
    let mut state = State {
        compositor: globals.bind(&qh, 4..=5, ())?,
        shm: globals.bind(&qh, 1..=1, ())?,
        shell: globals.bind(&qh, 1..=4, ())?,
        viewporter: globals.bind(&qh, 1..=1, ())?,
        device: None,
        manager,
        vk_manager,
        vk: None,
        vk_keymap: None,
        born: Instant::now(),
        seat,
        screens: Vec::new(),
        choice,
        watching,
        offered: Vec::new(),
        serving: None,
    };
    state.device = state
        .manager
        .as_ref()
        .map(|m| m.get_data_device(&state.seat, &qh, ()));
    for g in globals.contents().clone_list() {
        if g.interface == "wl_output" {
            state.add_output(globals.registry(), g.name, g.version, &qh);
        }
    }
    queue.roundtrip(&mut state)?;
    state.papers(&qh);

    loop {
        queue.dispatch_pending(&mut state)?;
        queue.flush()?;
        let Some(guard) = queue.prepare_read() else {
            continue;
        };
        let (from_compositor, from_shell) = {
            let fd = guard.connection_fd();
            let mut fds = [
                PollFd::new(&fd, PollFlags::IN),
                PollFd::new(&wake, PollFlags::IN),
            ];
            match poll(&mut fds, None) {
                Ok(_) => {}
                Err(rustix::io::Errno::INTR) => continue,
                Err(err) => return Err(err.into()),
            }
            (!fds[0].revents().is_empty(), !fds[1].revents().is_empty())
        };
        if from_compositor {
            guard.read()?;
        } else {
            drop(guard);
        }
        if from_shell {
            let mut sink = [0u8; 64];
            while matches!(rustix::io::read(&wake, &mut sink), Ok(n) if n > 0) {}
            while let Ok(command) = rx.try_recv() {
                state.command(command, &qh);
            }
        }
    }
}

impl State {
    fn add_output(
        &mut self,
        registry: &wl_registry::WlRegistry,
        global: u32,
        version: u32,
        qh: &QueueHandle<Self>,
    ) {
        let output = registry.bind(global, version.min(4), qh, global);
        self.screens.push(Screen {
            global,
            output,
            name: String::new(),
            mode: (0, 0),
            rotated: false,
            wall: None,
        });
    }

    /// Give every screen a surface on the background layer.
    fn papers(&mut self, qh: &QueueHandle<Self>) {
        for screen in self.screens.iter_mut().filter(|s| s.wall.is_none()) {
            let surface = self.compositor.create_surface(qh, ());
            let layer = self.shell.get_layer_surface(
                &surface,
                Some(&screen.output),
                zwlr_layer_shell_v1::Layer::Background,
                "nexus-wallpaper".into(),
                qh,
                screen.global,
            );
            use zwlr_layer_surface_v1::Anchor;
            layer.set_anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right);
            layer.set_exclusive_zone(-1);
            let viewport = self.viewporter.get_viewport(&surface, qh, ());
            // Clicks go to the compositor's desktop.
            let nothing = self.compositor.create_region(qh, ());
            surface.set_input_region(Some(&nothing));
            nothing.destroy();
            surface.commit();
            screen.wall = Some(Paper {
                surface,
                layer,
                viewport,
                size: (0, 0),
                drawn: None,
                buffer: None,
            });
        }
    }

    /// Draw the wallpapers whose picture or size changed.
    fn draw(&mut self, qh: &QueueHandle<Self>) {
        for (n, screen) in self.screens.iter_mut().enumerate() {
            let Some(paper) = &mut screen.wall else {
                continue;
            };
            let (lw, lh) = paper.size;
            if lw == 0 || lh == 0 {
                continue;
            }
            // Draw at the screen's own pixels, so scaled screens stay sharp.
            let (mut pw, mut ph) = screen.mode;
            if screen.rotated {
                std::mem::swap(&mut pw, &mut ph);
            }
            // A nested compositor splits one mode into several screens.
            let (w, h) = if pw > 0 && ph > 0 && pw as u32 >= lw {
                (pw as u32, ph as u32)
            } else {
                (lw, lh)
            };
            let choice = self.choice.for_output(&screen.name).to_owned();
            let key = (choice, w, h, self.choice.fit);
            if paper.drawn.as_ref() == Some(&key) {
                paper.viewport.set_destination(lw as i32, lh as i32);
                paper.surface.commit();
                continue;
            }
            let (pixels, problem) = wall::render(&key.0, w, h, key.3);
            if let Some(body) = problem {
                ext::send(Ext::Say {
                    title: "Wallpaper".into(),
                    body,
                });
            }
            let Some(pixels) = pixels else { continue };
            // The first screen's picture may give the accent.
            if n == 0 {
                ext::send(Ext::Tone(shell_core::theme::accent_of(pixels.data())));
            }
            match buffer(&self.shm, pixels.data(), w, h, qh) {
                Ok(buffer) => {
                    paper.viewport.set_destination(lw as i32, lh as i32);
                    paper.surface.attach(Some(&buffer), 0, 0);
                    paper.surface.damage_buffer(0, 0, w as i32, h as i32);
                    paper.surface.commit();
                    if let Some(old) = paper.buffer.replace(buffer) {
                        old.destroy();
                    }
                    paper.drawn = Some(key);
                }
                Err(err) => eprintln!("nexus-shell: wallpaper: {err}"),
            }
        }
    }

    fn command(&mut self, command: Command, qh: &QueueHandle<Self>) {
        match command {
            Command::Wallpaper(choice) => {
                self.choice = choice;
                self.draw(qh);
            }
            Command::Watch(on) => self.watching = on,
            Command::SetClipboard(content) => {
                let (Some(manager), Some(device)) = (&self.manager, &self.device) else {
                    return;
                };
                let source = manager.create_data_source(qh, ());
                match &content {
                    Content::Text(_) => {
                        for mime in TEXT {
                            source.offer(mime.into());
                        }
                        source.offer("STRING".into());
                        source.offer("TEXT".into());
                    }
                    Content::Image(_) => source.offer("image/png".into()),
                }
                source.offer(OWN.into());
                device.set_selection(Some(&source));
                self.serving = Some(content);
            }
            Command::OskShow { keymap } => self.osk_show(keymap, qh),
            Command::OskHide => self.osk_hide(),
            Command::OskKey {
                evdev,
                pressed,
                mods,
                group,
            } => self.osk_key(evdev, pressed, mods, group),
            Command::OskMods { mods, group } => {
                if let Some(vk) = &self.vk {
                    vk.modifiers(mods, 0, 0, group);
                }
            }
            Command::OskUnicode {
                codepoint,
                mods,
                restore_group,
            } => self.osk_unicode(codepoint, mods, restore_group),
        }
    }

    fn time_ms(&self) -> u32 {
        self.born.elapsed().as_millis() as u32
    }

    fn osk_show(&mut self, keymap: String, qh: &QueueHandle<Self>) {
        if self.vk.is_none()
            && let Some(manager) = &self.vk_manager
        {
            self.vk = Some(manager.create_virtual_keyboard(&self.seat, qh, ()));
        }
        let Some(vk) = &self.vk else { return };
        if self.vk_keymap.as_deref() != Some(keymap.as_str()) {
            match upload_keymap(vk, &keymap) {
                Ok(()) => self.vk_keymap = Some(keymap),
                Err(err) => eprintln!("nexus-shell: virtual keyboard keymap: {err}"),
            }
        }
    }

    fn osk_hide(&mut self) {
        if let Some(vk) = self.vk.take() {
            vk.modifiers(0, 0, 0, 0);
            vk.destroy();
        }
        self.vk_keymap = None;
    }

    fn osk_key(&self, evdev: u32, pressed: bool, mods: u32, group: u32) {
        let Some(vk) = &self.vk else { return };
        let time = self.time_ms();
        if pressed {
            vk.modifiers(mods, 0, 0, group);
            vk.key(time, evdev, 1);
        } else {
            vk.key(time, evdev, 0);
            vk.modifiers(mods, 0, 0, group);
        }
    }

    fn osk_unicode(&self, codepoint: u32, mods: u32, restore_group: u32) {
        let Some(vk) = &self.vk else { return };
        let temp = format!(
            "xkb_keymap {{\n\
             xkb_keycodes {{ minimum = 8; maximum = 9; <K> = 9; }};\n\
             xkb_types {{ include \"complete\" }};\n\
             xkb_compatibility {{ include \"complete\" }};\n\
             xkb_symbols {{ key <K> {{ [ U{codepoint:04X} ] }}; }};\n\
             }};\n"
        );
        if upload_keymap(vk, &temp).is_err() {
            return;
        }
        let time = self.time_ms();
        vk.modifiers(mods, 0, 0, 0);
        vk.key(time, 1, 1);
        vk.key(time, 1, 0);
        if let Some(main) = &self.vk_keymap {
            if let Err(err) = upload_keymap(vk, main) {
                eprintln!("nexus-shell: virtual keyboard keymap: {err}");
            }
            vk.modifiers(0, 0, 0, restore_group);
        }
    }

    /// A new selection: read it, unless it is ours or secret.
    fn take(&mut self, chosen: &offer::ZwlrDataControlOfferV1) {
        let Some((_, mimes)) = self.offered.iter().find(|(o, _)| o == chosen) else {
            return;
        };
        if !self.watching || clipboard::secret(mimes) || mimes.iter().any(|m| m == OWN) {
            return;
        }
        let text = TEXT.iter().find(|t| mimes.iter().any(|m| m == *t));
        let (mime, image) = match text {
            Some(t) => (*t, false),
            None if mimes.iter().any(|m| m == "image/png") => ("image/png", true),
            None => return,
        };
        let Ok((read, write)) = pipe_with(PipeFlags::CLOEXEC) else {
            return;
        };
        chosen.receive(mime.into(), write.as_fd());
        // The other program writes when it likes; do not wait here.
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let limit = clipboard::ENTRY as u64 + 1;
            if File::from(read)
                .take(limit)
                .read_to_end(&mut bytes)
                .is_err()
            {
                return;
            }
            let content = if image {
                Content::Image(bytes.into())
            } else {
                match String::from_utf8(bytes) {
                    Ok(t) => Content::Text(t.into()),
                    Err(_) => return,
                }
            };
            ext::send(Ext::Copied(Entry {
                id: 0,
                content,
                pinned: false,
            }));
        });
    }
}

fn upload_keymap(
    vk: &zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
    text: &str,
) -> std::io::Result<()> {
    let mut file = File::from(memfd_create("nexus-osk-keymap", MemfdFlags::CLOEXEC)?);
    file.write_all(text.as_bytes())?;
    let size = u32::try_from(text.len()).map_err(|_| std::io::Error::other("keymap too large"))?;
    vk.keymap(wl_keyboard::KeymapFormat::XkbV1 as u32, file.as_fd(), size);
    Ok(())
}

fn buffer(
    shm: &wl_shm::WlShm,
    rgba: &[u8],
    w: u32,
    h: u32,
    qh: &QueueHandle<State>,
) -> std::io::Result<wl_buffer::WlBuffer> {
    let mut file = File::from(memfd_create("nexus-wallpaper", MemfdFlags::CLOEXEC)?);
    // Written, never mapped: the pages are the compositor's, not ours.
    let mut row = vec![0u8; w as usize * 4];
    for line in rgba.chunks_exact(w as usize * 4) {
        let pixels = row.as_chunks_mut::<4>().0.iter_mut();
        for (to, from) in pixels.zip(line.as_chunks::<4>().0) {
            *to = [from[2], from[1], from[0], 255];
        }
        file.write_all(&row)?;
    }
    let size = (w * h * 4) as i32;
    let pool = shm.create_pool(file.as_fd(), size, qh, ());
    let buffer = pool.create_buffer(
        0,
        w as i32,
        h as i32,
        w as i32 * 4,
        wl_shm::Format::Xrgb8888,
        qh,
        (),
    );
    pool.destroy();
    Ok(buffer)
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } if interface == "wl_output" => {
                state.add_output(registry, name, version, qh);
                state.papers(qh);
            }
            wl_registry::Event::GlobalRemove { name } => {
                state.screens.retain_mut(|s| {
                    if s.global != name {
                        return true;
                    }
                    if let Some(p) = s.wall.take() {
                        p.viewport.destroy();
                        p.layer.destroy();
                        p.surface.destroy();
                        if let Some(b) = p.buffer {
                            b.destroy();
                        }
                    }
                    false
                });
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_output::WlOutput, u32> for State {
    fn event(
        state: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        global: &u32,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let Some(screen) = state.screens.iter_mut().find(|s| s.global == *global) else {
            return;
        };
        match event {
            wl_output::Event::Name { name } => screen.name = name,
            wl_output::Event::Mode { width, height, .. } => screen.mode = (width, height),
            wl_output::Event::Geometry { transform, .. } => {
                screen.rotated = matches!(
                    transform.into_result(),
                    Ok(wl_output::Transform::_90
                        | wl_output::Transform::_270
                        | wl_output::Transform::Flipped90
                        | wl_output::Transform::Flipped270)
                );
            }
            wl_output::Event::Done => state.draw(qh),
            _ => {}
        }
    }
}

impl Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, u32> for State {
    fn event(
        state: &mut Self,
        layer: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        global: &u32,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let zwlr_layer_surface_v1::Event::Configure {
            serial,
            width,
            height,
        } = event
        {
            layer.ack_configure(serial);
            if let Some(paper) = state
                .screens
                .iter_mut()
                .find(|s| s.global == *global)
                .and_then(|s| s.wall.as_mut())
            {
                paper.size = (width, height);
            }
            state.draw(qh);
        }
    }
}

impl Dispatch<device::ZwlrDataControlDeviceV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &device::ZwlrDataControlDeviceV1,
        event: device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            device::Event::DataOffer { id } => state.offered.push((id, Vec::new())),
            device::Event::Selection { id } => {
                if let Some(offer) = &id {
                    state.take(offer);
                }
                state.offered.retain(|(o, _)| {
                    let keep = Some(o) == id.as_ref();
                    if !keep {
                        o.destroy();
                    }
                    keep
                });
            }
            device::Event::PrimarySelection { id: Some(id) } => {
                state.offered.retain(|(o, _)| *o != id);
                id.destroy();
            }
            _ => {}
        }
    }

    wayland_client::event_created_child!(State, device::ZwlrDataControlDeviceV1, [
        device::EVT_DATA_OFFER_OPCODE => (offer::ZwlrDataControlOfferV1, ()),
    ]);
}

impl Dispatch<offer::ZwlrDataControlOfferV1, ()> for State {
    fn event(
        state: &mut Self,
        offer: &offer::ZwlrDataControlOfferV1,
        event: offer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let offer::Event::Offer { mime_type } = event
            && let Some((_, mimes)) = state.offered.iter_mut().find(|(o, _)| o == offer)
        {
            mimes.push(mime_type);
        }
    }
}

impl Dispatch<source::ZwlrDataControlSourceV1, ()> for State {
    fn event(
        state: &mut Self,
        source: &source::ZwlrDataControlSourceV1,
        event: source::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            source::Event::Send { fd, .. } => {
                if let Some(content) = state.serving.clone() {
                    std::thread::spawn(move || {
                        let mut out = File::from(fd);
                        let _ = match &content {
                            Content::Text(t) => out.write_all(t.as_bytes()),
                            Content::Image(b) => out.write_all(b),
                        };
                    });
                }
            }
            source::Event::Cancelled => source.destroy(),
            _ => {}
        }
    }
}

delegate_noop!(State: wl_compositor::WlCompositor);
delegate_noop!(State: ignore wl_surface::WlSurface);
delegate_noop!(State: wl_region::WlRegion);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore wl_buffer::WlBuffer);
delegate_noop!(State: ignore wl_seat::WlSeat);
delegate_noop!(State: wp_viewporter::WpViewporter);
delegate_noop!(State: wp_viewport::WpViewport);
delegate_noop!(State: zwlr_layer_shell_v1::ZwlrLayerShellV1);
delegate_noop!(State: zwlr_data_control_manager_v1::ZwlrDataControlManagerV1);
delegate_noop!(State: zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1);
delegate_noop!(State: zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1);
