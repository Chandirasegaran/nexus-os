//! A window of one colour that says what its pixels mean, for the HDR smoke
//! test (`wp_color_management_v1`).
//!
//! `colour R G B [srgb|pq|scrgb|browser]` - `browser` is a page in that colour
//! which says nothing, with a PQ BT.2020 video of 160 120 90 in a subsurface,
//! as a web browser plays HDR. R, G and B are the values put into the
//! buffer, 0 to 255; `pq` means PQ with BT.2020 primaries. It prints what the
//! screen would like (`preferred tf=.. primaries=.. reference=.. max=..`), and
//! `shown` once the window is filled.

use std::{
    fs::File,
    io::{Seek, SeekFrom, Write},
    os::fd::AsFd,
};
use wayland_client::{
    Connection, Dispatch, QueueHandle, WEnum, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer, wl_compositor, wl_registry, wl_shm, wl_shm_pool, wl_subcompositor,
        wl_subsurface, wl_surface,
    },
};
use wayland_protocols::{
    wp::color_management::v1::client::{
        wp_color_management_surface_feedback_v1::{self, WpColorManagementSurfaceFeedbackV1},
        wp_color_management_surface_v1::WpColorManagementSurfaceV1,
        wp_color_manager_v1::{self, WpColorManagerV1},
        wp_image_description_creator_params_v1::WpImageDescriptionCreatorParamsV1,
        wp_image_description_info_v1::{self, WpImageDescriptionInfoV1},
        wp_image_description_v1::{self, WpImageDescriptionV1},
    },
    xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base},
};

struct State {
    shm: wl_shm::WlShm,
    surface: wl_surface::WlSurface,
    /// The subsurface a browser's video is in.
    video: Option<wl_surface::WlSurface>,
    colour: u32,
    size: (i32, i32),
    /// Waited for before the window shows anything.
    own: bool,
    described: bool,
    buffers: u32,
    words: String,
}

impl State {
    fn draw(&mut self, qh: &QueueHandle<Self>) {
        let (w, h) = self.size;
        if w <= 0 || h <= 0 || (self.own && !self.described) {
            return;
        }
        if let Some(video) = self.video.clone() {
            self.fill(&video, (400, 300), 0xffa0_785a, qh);
        }
        self.fill(&self.surface.clone(), (w, h), self.colour, qh);
        println!("shown");
    }

    fn fill(
        &mut self,
        surface: &wl_surface::WlSurface,
        (w, h): (i32, i32),
        colour: u32,
        qh: &QueueHandle<Self>,
    ) {
        self.buffers += 1;
        let dir = std::env::var("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR");
        let path = format!("{dir}/colour-{}-{}", std::process::id(), self.buffers);
        let mut file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path)
            .expect("buffer file");
        let _ = std::fs::remove_file(&path);
        let row: Vec<u8> = colour.to_le_bytes().repeat(w as usize);
        for _ in 0..h {
            file.write_all(&row).expect("write");
        }
        file.seek(SeekFrom::Start(0)).expect("seek");
        let pool = self.shm.create_pool(file.as_fd(), w * h * 4, qh, ());
        let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Xrgb8888, qh, ());
        pool.destroy();
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, w, h);
        surface.commit();
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let byte = |i: usize| {
        args.get(i)
            .and_then(|a| a.parse::<u8>().ok())
            .expect("R G B")
    };
    let colour = u32::from_be_bytes([255, byte(0), byte(1), byte(2)]);
    let kind = args.get(3).cloned().unwrap_or_else(|| "srgb".into());

    let conn = Connection::connect_to_env().expect("a compositor");
    let (globals, mut queue) = registry_queue_init::<State>(&conn).expect("globals");
    let qh = queue.handle();
    let compositor: wl_compositor::WlCompositor = globals.bind(&qh, 4..=4, ()).expect("compositor");
    let shm: wl_shm::WlShm = globals.bind(&qh, 1..=1, ()).expect("shm");
    let shell: xdg_wm_base::XdgWmBase = globals.bind(&qh, 1..=1, ()).expect("shell");
    let manager: WpColorManagerV1 = globals.bind(&qh, 1..=1, ()).expect("colour management");

    let surface = compositor.create_surface(&qh, ());
    let shell_surface = shell.get_xdg_surface(&surface, &qh, ());
    let top = shell_surface.get_toplevel(&qh, ());
    top.set_title("colour".into());
    top.set_maximized();

    let feedback = manager.get_surface_feedback(&surface, &qh, ());
    let preferred = feedback.get_preferred(&qh, true);
    preferred.get_information(&qh, ());

    let browser = kind == "browser";
    let video = browser.then(|| {
        let subcompositor: wl_subcompositor::WlSubcompositor =
            globals.bind(&qh, 1..=1, ()).expect("subcompositor");
        let video = compositor.create_surface(&qh, ());
        let sub = subcompositor.get_subsurface(&video, &surface, &qh, ());
        sub.set_position(400, 150);
        sub.set_desync();
        video
    });
    let own = kind != "srgb";
    if own {
        let description = if kind == "scrgb" {
            manager.create_windows_scrgb(&qh, false)
        } else {
            let creator = manager.create_parametric_creator(&qh, ());
            creator.set_tf_named(wp_color_manager_v1::TransferFunction::St2084Pq);
            creator.set_primaries_named(wp_color_manager_v1::Primaries::Bt2020);
            creator.create(&qh, false)
        };
        let object = manager.get_surface(video.as_ref().unwrap_or(&surface), &qh, ());
        object.set_image_description(&description, wp_color_manager_v1::RenderIntent::Perceptual);
    }
    surface.commit();

    let mut state = State {
        shm,
        surface,
        video,
        colour,
        size: (0, 0),
        own,
        described: false,
        buffers: 0,
        words: String::new(),
    };
    while queue.blocking_dispatch(&mut state).is_ok() {}
}

impl Dispatch<WpImageDescriptionV1, bool> for State {
    fn event(
        state: &mut Self,
        _: &WpImageDescriptionV1,
        event: wp_image_description_v1::Event,
        preferred: &bool,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wp_image_description_v1::Event::Ready { .. } = event
            && !*preferred
        {
            state.described = true;
            state.draw(qh);
        }
    }
}

impl Dispatch<WpImageDescriptionInfoV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &WpImageDescriptionInfoV1,
        event: wp_image_description_info_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wp_image_description_info_v1::Event;
        match event {
            Event::TfNamed {
                tf: WEnum::Value(tf),
            } => state.words += &format!(" tf={tf:?}"),
            Event::PrimariesNamed {
                primaries: WEnum::Value(p),
            } => state.words += &format!(" primaries={p:?}"),
            Event::Luminances { reference_lum, .. } => {
                state.words += &format!(" reference={reference_lum}");
            }
            Event::TargetLuminance { max_lum, .. } => state.words += &format!(" max={max_lum}"),
            Event::Done => println!("preferred{}", std::mem::take(&mut state.words)),
            _ => {}
        }
    }
}

impl Dispatch<WpColorManagementSurfaceFeedbackV1, ()> for State {
    fn event(
        _: &mut Self,
        feedback: &WpColorManagementSurfaceFeedbackV1,
        event: wp_color_management_surface_feedback_v1::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wp_color_management_surface_feedback_v1::Event::PreferredChanged { .. } = event {
            feedback.get_preferred(qh, true).get_information(qh, ());
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for State {
    fn event(
        state: &mut Self,
        surface: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            surface.ack_configure(serial);
            state.draw(qh);
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, ()> for State {
    fn event(
        state: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            xdg_toplevel::Event::Configure { width, height, .. } => {
                state.size = if width > 0 && height > 0 {
                    (width, height)
                } else {
                    (400, 300)
                };
            }
            xdg_toplevel::Event::Close => std::process::exit(0),
            _ => {}
        }
    }
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for State {
    fn event(
        _: &mut Self,
        shell: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            shell.pong(serial);
        }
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

delegate_noop!(State: wl_compositor::WlCompositor);
delegate_noop!(State: wl_subcompositor::WlSubcompositor);
delegate_noop!(State: wl_subsurface::WlSubsurface);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore wl_buffer::WlBuffer);
delegate_noop!(State: ignore wl_surface::WlSurface);
delegate_noop!(State: ignore WpColorManagerV1);
delegate_noop!(State: WpColorManagementSurfaceV1);
delegate_noop!(State: WpImageDescriptionCreatorParamsV1);
