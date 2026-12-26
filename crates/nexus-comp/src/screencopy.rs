//! `wlr-screencopy`, shm only: a whole output or a region of it. Frames are
//! drawn offscreen so the capture never depends on what the backend still has
//! in its buffers.

use crate::{
    capture,
    hdr::{self, render::Look},
    render,
    state::Nexus,
};
use shell_core::theme::WALLPAPER;
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Bind, ExportMem, Offscreen,
            damage::OutputDamageTracker,
            gles::{GlesRenderer, GlesTexture},
        },
    },
    reexports::{
        wayland_protocols_wlr::screencopy::v1::server::{
            zwlr_screencopy_frame_v1::{self, Flags, ZwlrScreencopyFrameV1},
            zwlr_screencopy_manager_v1::{self, ZwlrScreencopyManagerV1},
        },
        wayland_server::{
            Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
            protocol::{wl_buffer::WlBuffer, wl_shm},
        },
    },
    utils::{Physical, Rectangle, Size},
    wayland::shm::with_buffer_contents,
};
use std::sync::atomic::{AtomicBool, Ordering};

/// What one frame object is for.
pub struct FrameData {
    screen: String,
    region: Rectangle<i32, Physical>,
    cursor: bool,
    used: AtomicBool,
}

/// A copy waiting for the next draw.
pub struct Pending {
    frame: ZwlrScreencopyFrameV1,
    buffer: WlBuffer,
    with_damage: bool,
}

pub fn create_global(dh: &DisplayHandle) {
    dh.create_global::<Nexus, ZwlrScreencopyManagerV1, _>(3, ());
}

impl GlobalDispatch<ZwlrScreencopyManagerV1, ()> for Nexus {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ZwlrScreencopyManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, _: &()) -> bool {
        capture::may_capture(&client)
    }
}

impl Dispatch<ZwlrScreencopyManagerV1, ()> for Nexus {
    fn request(
        state: &mut Self,
        _: &Client,
        manager: &ZwlrScreencopyManagerV1,
        request: zwlr_screencopy_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        use zwlr_screencopy_manager_v1::Request;
        let (frame, output, cursor, region) = match request {
            Request::CaptureOutput {
                frame,
                overlay_cursor,
                output,
            } => (frame, output, overlay_cursor, None),
            Request::CaptureOutputRegion {
                frame,
                overlay_cursor,
                output,
                x,
                y,
                width,
                height,
            } => (frame, output, overlay_cursor, Some((x, y, width, height))),
            _ => return,
        };
        let screen = smithay::output::Output::from_resource(&output)
            .and_then(|o| state.screens.iter().find(|s| s.output == o));
        let (name, full, scale, transform) = match screen {
            Some(s) => (
                s.name(),
                s.output.current_mode().map(|m| m.size).unwrap_or_default(),
                s.output.current_scale().fractional_scale(),
                s.output.current_transform(),
            ),
            None => Default::default(),
        };
        let full_rect = Rectangle::<i32, Physical>::from_size(full);
        let logical_phys = transform.transform_size(full);
        // Regions are in logical coordinates of the output.
        let region = match region {
            None => Some(full_rect),
            Some((x, y, w, h)) => {
                let px = |v: i32| (f64::from(v) * scale).round() as i32;
                (w > 0 && h > 0)
                    .then(|| {
                        Rectangle::<i32, Physical>::new(
                            (px(x), px(y)).into(),
                            (px(w), px(h)).into(),
                        )
                        .intersection(Rectangle::from_size(logical_phys))
                        .map(|r| transform.invert().transform_rect_in(r, &logical_phys))
                    })
                    .flatten()
            }
        };
        let region = region.filter(|r| r.size.w > 0 && r.size.h > 0);
        let frame = data_init.init(
            frame,
            FrameData {
                screen: name,
                region: region.unwrap_or_default(),
                cursor: cursor != 0,
                used: AtomicBool::new(false),
            },
        );
        let Some(region) = region.filter(|_| !state.guarded()) else {
            frame.failed();
            return;
        };
        let (w, h) = (region.size.w as u32, region.size.h as u32);
        frame.buffer(wl_shm::Format::Xrgb8888, w, h, w * 4);
        if manager.version() >= 3 {
            frame.buffer_done();
        }
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, FrameData> for Nexus {
    fn request(
        state: &mut Self,
        _: &Client,
        frame: &ZwlrScreencopyFrameV1,
        request: zwlr_screencopy_frame_v1::Request,
        data: &FrameData,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        use zwlr_screencopy_frame_v1::Request;
        let (buffer, with_damage) = match request {
            Request::Copy { buffer } => (buffer, false),
            Request::CopyWithDamage { buffer } => (buffer, true),
            _ => return,
        };
        if data.used.swap(true, Ordering::SeqCst) {
            frame.post_error(
                zwlr_screencopy_frame_v1::Error::AlreadyUsed,
                "frame already used",
            );
            return;
        }
        let size = data.region.size;
        let fits = with_buffer_contents(&buffer, |_, _, b| {
            b.format == wl_shm::Format::Xrgb8888
                && b.width == size.w
                && b.height == size.h
                && b.stride == size.w * 4
        })
        .unwrap_or(false);
        if !fits {
            frame.post_error(
                zwlr_screencopy_frame_v1::Error::InvalidBuffer,
                "buffer does not match",
            );
            return;
        }
        if state.screencopies.len() >= 32 {
            frame.failed();
            return;
        }
        state.screencopies.push(Pending {
            frame: frame.clone(),
            buffer,
            with_damage,
        });
        state.schedule_redraw();
    }
}

/// Serve every waiting copy. Called by the backend while drawing.
pub fn run(state: &mut Nexus, renderer: &mut GlesRenderer) {
    // Nothing is captured while the screen is locked.
    if state.guarded() {
        for pending in std::mem::take(&mut state.screencopies) {
            if pending.frame.is_alive() {
                pending.frame.failed();
            }
        }
        return;
    }
    for pending in std::mem::take(&mut state.screencopies) {
        if !pending.frame.is_alive() {
            continue;
        }
        if state.guarded() {
            pending.frame.failed();
            continue;
        }
        match copy(state, renderer, &pending) {
            Ok(()) => {
                pending.frame.flags(Flags::empty());
                let t: std::time::Duration = state.clock.now().into();
                if pending.with_damage && pending.frame.version() >= 2 {
                    let size = pending
                        .frame
                        .data::<FrameData>()
                        .map(|d| d.region.size)
                        .unwrap_or_default();
                    pending.frame.damage(0, 0, size.w as u32, size.h as u32);
                }
                let secs = t.as_secs();
                pending
                    .frame
                    .ready((secs >> 32) as u32, secs as u32, t.subsec_nanos());
            }
            Err(err) => {
                tracing::warn!("screen capture failed: {err}");
                pending.frame.failed();
            }
        }
    }
}

fn copy(
    state: &mut Nexus,
    renderer: &mut GlesRenderer,
    pending: &Pending,
) -> Result<(), Box<dyn std::error::Error>> {
    let data = pending.frame.data::<FrameData>().ok_or("no frame data")?;
    let index = state
        .screens
        .iter()
        .position(|s| s.name() == data.screen)
        .ok_or("output went away")?;
    let output = &state.screens[index].output;
    let size: Size<i32, Physical> = output.current_mode().ok_or("no mode")?.size;
    let scale = output.current_scale().fractional_scale();
    let transform = output.current_transform();

    let now = state.now();
    let cursor = data.cursor;
    let build = |state: &mut Nexus, renderer: &mut GlesRenderer| {
        render::without_marks(state, |state| {
            render::elements(state, renderer, now, Some(index), cursor)
        })
    };
    // An HDR screen is turned into sRGB, turned the right way on the way.
    let linear = state.hdr.sdr(&data.screen).or_else(|| {
        hdr::needs_linear(state, &data.screen).then_some(hdr::color::SDR_NITS.2)
    });
    let (elements, transform) = match linear {
        Some(sdr) => {
            let look = Look {
                size,
                scale,
                transform,
                sdr: sdr as f32,
                clear: WALLPAPER.to_f32().into(),
                grey: None,
            };
            let shot = hdr::for_screenshot(state, renderer, &mut None, look, build)?;
            (vec![shot], smithay::utils::Transform::Normal)
        }
        None => (build(state, renderer), transform),
    };
    let mut texture: GlesTexture =
        renderer.create_buffer(Fourcc::Abgr8888, (size.w, size.h).into())?;
    let mut target = renderer.bind(&mut texture)?;
    let mut damage = OutputDamageTracker::new(size, scale, transform);
    damage.render_output(renderer, &mut target, 0, &elements, WALLPAPER.to_f32())?;
    let region = data.region;
    let mapping = renderer.copy_framebuffer(
        &target,
        Rectangle::new(
            (region.loc.x, region.loc.y).into(),
            (region.size.w, region.size.h).into(),
        ),
        Fourcc::Abgr8888,
    )?;
    let pixels = renderer.map_texture(&mapping)?;
    capture::into_shm(&pending.buffer, pixels, region.size)?;
    Ok(())
}
