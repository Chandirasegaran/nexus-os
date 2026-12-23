//! The little sheet that follows the pointer while files are dragged.

use crate::Worker;
use std::io::Write;
use std::os::fd::AsFd;
use wayland_client::QueueHandle;
use wayland_client::protocol::{wl_compositor, wl_shm, wl_surface};

const W: i32 = 40;
const H: i32 = 48;

/// Premultiplied ARGB: a sheet with a folded corner, a second behind it when
/// there is more than one.
fn draw(count: usize) -> Vec<u8> {
    let mut px = vec![0u8; (W * H * 4) as usize];
    let mut sheet = |x0: i32, y0: i32, fill: u32| {
        let (w, h) = (30, 38);
        for y in 0..h {
            for x in 0..w {
                // The cut corner.
                if x + (9 - y) >= w {
                    continue;
                }
                let edge = x == 0 || y == 0 || x == w - 1 || y == h - 1 || x + (9 - y) >= w - 1;
                let color: u32 = if edge { 0xff24574a } else { fill };
                let at = (((y0 + y) * W + x0 + x) * 4) as usize;
                px[at..at + 4].copy_from_slice(&color.to_le_bytes());
            }
        }
    };
    if count > 1 {
        sheet(8, 8, 0xff8ac5ae);
    }
    sheet(2, 2, 0xfff4f1ea);
    px
}

pub(crate) fn surface(
    compositor: &wl_compositor::WlCompositor,
    shm: &wl_shm::WlShm,
    qh: &QueueHandle<Worker>,
    count: usize,
) -> Option<wl_surface::WlSurface> {
    let fd = rustix::fs::memfd_create("drag", rustix::fs::MemfdFlags::CLOEXEC).ok()?;
    let mut file = std::fs::File::from(fd);
    file.write_all(&draw(count)).ok()?;
    let pool = shm.create_pool(file.as_fd(), W * H * 4, qh, ());
    let buffer = pool.create_buffer(0, W, H, W * 4, wl_shm::Format::Argb8888, qh, ());
    let surface = compositor.create_surface(qh, ());
    surface.attach(Some(&buffer), 0, 0);
    surface.damage(0, 0, W, H);
    pool.destroy();
    Some(surface)
}
