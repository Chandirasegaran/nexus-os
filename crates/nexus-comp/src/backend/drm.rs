//! Runs the compositor on the real screens: a libseat session, the primary GPU
//! through GBM and GLES, one `DrmOutput` per connected monitor, frames paced by
//! vblank, and libinput for input.
//!
//! Only the primary GPU is driven. Monitors wired to a second card stay dark.
//!
//! The structure follows Smithay's `anvil` udev backend; see `THIRD_PARTY.md`.

use super::Backend;
use crate::{
    capture,
    config::Config,
    hdr,
    monitors::Role,
    render::{self, Element},
    remote,
    screencopy,
    state::Nexus,
};
use shell_core::theme::WALLPAPER;
use smithay::{
    backend::{
        allocator::{
            Fourcc,
            gbm::{GbmAllocator, GbmBufferFlags, GbmDevice},
        },
        drm::{
            DrmDevice, DrmDeviceFd, DrmEvent, DrmEventMetadata, DrmEventTime, DrmNode,
            compositor::{FrameFlags, PrimaryPlaneElement},
            exporter::gbm::GbmFramebufferExporter,
            output::{DrmOutput, DrmOutputManager, DrmOutputRenderElements},
        },
        egl::{EGLContext, EGLDevice, EGLDisplay, context::ContextPriority},
        input::InputEvent,
        libinput::{LibinputInputBackend, LibinputSessionInterface},
        renderer::{
            ImportDma, ImportMemWl,
            element::{
                RenderElement,
                utils::{Relocate, RelocateRenderElement, RescaleRenderElement},
            },
            gles::GlesRenderer,
        },
        session::{
            Event as SessionEvent, Session,
            libseat::{LibSeatSession, LibSeatSessionNotifier},
        },
        udev::{UdevBackend, UdevEvent, all_gpus, primary_gpu},
    },
    desktop::utils::OutputPresentationFeedback,
    input::keyboard::LedState,
    output::{Mode, Output, PhysicalProperties, Scale, Subpixel},
    reexports::{
        calloop::{
            EventLoop,
            timer::{TimeoutAction, Timer},
        },
        drm::{
            Device as _,
            control::{Device as _, ModeTypeFlags, connector, crtc},
        },
        input::{AccelProfile, Device as InputDevice, DeviceCapability, Led, Libinput},
        rustix::fs::OFlags,
        wayland_protocols::wp::presentation_time::server::wp_presentation_feedback,
    },
    utils::{DeviceFd, Physical, Point, Transform},
    wayland::{dmabuf::DmabufFeedbackBuilder, presentation::Refresh},
};
use std::{os::fd::OwnedFd, path::PathBuf, time::Duration};

type Manager = DrmOutputManager<
    GbmAllocator<DrmDeviceFd>,
    GbmFramebufferExporter<DrmDeviceFd>,
    OutputPresentationFeedback,
    DrmDeviceFd,
>;
type Surface = DrmOutput<
    GbmAllocator<DrmDeviceFd>,
    GbmFramebufferExporter<DrmDeviceFd>,
    OutputPresentationFeedback,
    DrmDeviceFd,
>;

/// Formats of the scanout buffers. Every driver offers one of them.
const FORMATS: [Fourcc; 2] = [Fourcc::Argb8888, Fourcc::Abgr8888];
/// Failed frames in a row before we stop retrying on our own.
const RETRIES: u32 = 5;

/// One lit monitor.
struct Head {
    name: String,
    connector: connector::Handle,
    crtc: crtc::Handle,
    surface: Surface,
    output: Output,
    mode: smithay::reexports::drm::control::Mode,
    /// A frame is queued and its vblank has not arrived.
    pending: bool,
    /// Something changed while a frame was pending.
    dirty: bool,
    failures: u32,
    /// The connector whose picture this monitor copies; such a monitor is not
    /// part of the desktop.
    mirror_of: Option<String>,
    /// What the queued frame and the one on screen hold of the lock.
    queued: crate::lockdown::Frame,
    on_screen: crate::lockdown::Frame,
    colour: hdr::Head,
}

pub struct Drm {
    session: LibSeatSession,
    libinput: Libinput,
    devices: Vec<InputDevice>,
    pub renderer: GlesRenderer,
    node: DrmNode,
    manager: Manager,
    heads: Vec<Head>,
    /// Every connected monitor, lit or not.
    pub monitors: Vec<crate::monitors::Info>,
    pub(super) active: bool,
    screens_off: bool,
    lid_closed: bool,
    /// The first picture is on a screen, and the boot splash may leave.
    shown: bool,
    /// The renderer can draw in linear light, which HDR needs.
    can_float: bool,
}

impl Drm {
    pub fn has_touch(&self) -> bool {
        self.devices
            .iter()
            .any(|d| d.has_capability(DeviceCapability::Touch))
    }
}

/// Ask the boot splash for the screen and wait until it has let go. It keeps the
/// display until now so that the text console cannot show in between.
fn take_over_from_splash() {
    use std::path::Path;
    const RELEASED: &str = "/run/nexus-splash-released";
    if !Path::new(nexus_splash::ipc::PID_FILE).exists() || Path::new(RELEASED).exists() {
        return;
    }
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else {
        return;
    };
    if let Err(err) = std::fs::write(Path::new(&dir).join("nexus-display-wanted"), "") {
        tracing::warn!("cannot ask the splash for the screen: {err}");
        return;
    }
    let from = std::time::Instant::now();
    while !Path::new(RELEASED).exists() {
        if from.elapsed() > std::time::Duration::from_secs(2) {
            tracing::warn!("the boot splash did not let go of the screen");
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// The seat and its graphics card. When another session has just ended, logind
/// gives the seat to us a moment after we start: wait for that.
fn open_seat()
-> Result<(LibSeatSession, LibSeatSessionNotifier, String, OwnedFd), Box<dyn std::error::Error>> {
    const PATIENCE: std::time::Duration = std::time::Duration::from_secs(10);
    let from = std::time::Instant::now();
    loop {
        let (mut session, events) = LibSeatSession::new()
            .map_err(|err| format!("no seat (is logind or seatd running?): {err}"))?;
        let seat = session.seat();
        let path = find_gpu(&seat)?;
        tracing::info!("using graphics card {}", path.display());
        take_over_from_splash();
        let flags = OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK;
        match session.open(&path, flags) {
            Ok(fd) => return Ok((session, events, seat, fd)),
            Err(err) if from.elapsed() > PATIENCE => return Err(err.into()),
            Err(err) => tracing::warn!("the seat is not ours yet: {err}"),
        }
        // Asked again from the start: the answer comes with a new connection.
        drop((session, events));
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

pub fn init(
    event_loop: &EventLoop<'static, Nexus>,
    state: &mut Nexus,
) -> Result<(), Box<dyn std::error::Error>> {
    let (session, session_events, seat, fd) = open_seat()?;
    let fd = DrmDeviceFd::new(DeviceFd::from(fd));
    // Leave the connectors as they are: the boot splash is still on them.
    let (device, drm_events) = DrmDevice::new(fd.clone(), false)?;
    let node = DrmNode::from_file(&fd)?;
    let gbm = GbmDevice::new(fd)?;

    // SAFETY: the GBM device outlives the display, both live in `Drm`.
    let display = unsafe { EGLDisplay::new(gbm.clone()) }?;
    let egl_device = EGLDevice::device_for_display(&display);
    let software = egl_device.as_ref().is_ok_and(EGLDevice::is_software);
    let render_node = egl_device
        .ok()
        .and_then(|d| d.try_get_render_node().ok().flatten());
    let context = EGLContext::new_with_priority(&display, ContextPriority::High)?;
    // SAFETY: the context was just made and is only used by this renderer.
    let mut renderer = unsafe { GlesRenderer::new(context) }?;
    tracing::info!(software, "renderer ready");
    let can_float = hdr::render::can_float(&mut renderer);

    let allocator = GbmAllocator::new(
        gbm.clone(),
        GbmBufferFlags::RENDERING | GbmBufferFlags::SCANOUT,
    );
    let exporter = GbmFramebufferExporter::new(gbm.clone(), render_node);
    let render_formats = renderer.egl_context().dmabuf_render_formats().clone();
    let manager = DrmOutputManager::new(
        device,
        allocator,
        exporter,
        Some(gbm),
        FORMATS,
        render_formats,
    );

    state.shm_state.update_formats(renderer.shm_formats());
    // With software rendering shared memory is the fast path for clients too.
    if !software {
        let formats = renderer.dmabuf_formats();
        let device = render_node.unwrap_or(node).dev_id();
        state.captures.dmabuf = Some((device, capture_formats(&renderer)));
        match DmabufFeedbackBuilder::new(device, formats).build() {
            Ok(feedback) => {
                state.dmabuf_global = Some(
                    state
                        .dmabuf_state
                        .create_global_with_default_feedback::<Nexus>(&state.display, &feedback),
                );
            }
            Err(err) => tracing::warn!("no dmabuf support: {err}"),
        }
    }

    let mut libinput =
        Libinput::new_with_udev::<LibinputSessionInterface<LibSeatSession>>(session.clone().into());
    libinput
        .udev_assign_seat(&seat)
        .map_err(|()| "libinput cannot use the seat")?;

    event_loop.handle().insert_source(
        LibinputInputBackend::new(libinput.clone()),
        |event, _, state: &mut Nexus| input(state, event),
    )?;
    event_loop
        .handle()
        .insert_source(session_events, |event, _, state: &mut Nexus| {
            session_event(state, event)
        })?;
    event_loop.handle().insert_source(
        drm_events,
        |event, metadata, state: &mut Nexus| match event {
            DrmEvent::VBlank(crtc) => vblank(state, crtc, metadata.take()),
            DrmEvent::Error(err) => tracing::error!("graphics card: {err}"),
        },
    )?;
    let udev = UdevBackend::new(&seat)?;
    event_loop
        .handle()
        .insert_source(udev, |event, _, state: &mut Nexus| match event {
            UdevEvent::Changed { device_id } => with(state, |state, drm| {
                if device_id == drm.node.dev_id() {
                    scan(state, drm, false);
                }
            }),
            UdevEvent::Removed { device_id } => with(state, |_, drm| {
                if device_id == drm.node.dev_id() {
                    tracing::error!("the graphics card went away");
                }
            }),
            UdevEvent::Added { path, .. } => {
                tracing::info!("another graphics card is not used: {}", path.display());
            }
        })?;

    let drm = Drm {
        session,
        libinput,
        devices: Vec::new(),
        renderer,
        node,
        manager,
        heads: Vec::new(),
        monitors: Vec::new(),
        active: true,
        screens_off: false,
        lid_closed: false,
        shown: false,
        can_float,
    };
    state.backend = Some(Backend::Drm(Box::new(drm)));
    with(state, |state, drm| {
        scan(state, drm, false);
    });
    if state.screens.is_empty() {
        // Windows need somewhere to be, even before the first monitor.
        tracing::warn!("no monitor is connected");
        let output = Output::new(
            "none".into(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: "NexusOS".into(),
                model: "None".into(),
            },
        );
        let mode = Mode {
            size: (1280, 800).into(),
            refresh: 60_000,
        };
        output.change_current_state(Some(mode), Some(Transform::Normal), None, None);
        state.add_screen(output);
        state.screens[0].connected = false;
    }
    // The pointer starts in the middle, not on the top left hot corner.
    let rect = state.screens[0].rect();
    let centre = rect.loc.to_f64() + rect.size.to_f64().downscale(2.0).to_point();
    if let Some(pointer) = state.seat.get_pointer() {
        pointer.set_location(centre);
    }
    state.schedule_redraw();
    Ok(())
}

/// The card that drives the boot screen. It can appear a moment after us.
fn find_gpu(seat: &str) -> Result<PathBuf, Box<dyn std::error::Error>> {
    if let Some(path) = std::env::var_os("NEXUS_DRM_DEVICE") {
        return Ok(path.into());
    }
    for _ in 0..50 {
        if let Some(path) = primary_gpu(seat)?.or_else(|| all_gpus(seat).ok()?.into_iter().next()) {
            return Ok(path);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("no graphics card".into())
}

/// Run `f` with the backend taken out, so it can borrow the compositor too.
fn with<R: Default>(state: &mut Nexus, f: impl FnOnce(&mut Nexus, &mut Drm) -> R) -> R {
    match state.backend.take() {
        Some(Backend::Drm(mut drm)) => {
            let result = f(state, &mut drm);
            state.backend = Some(Backend::Drm(drm));
            result
        }
        other => {
            state.backend = other;
            R::default()
        }
    }
}

fn session_event(state: &mut Nexus, event: SessionEvent) {
    match event {
        SessionEvent::PauseSession => {
            tracing::info!("session paused");
            with(state, |_, drm| {
                // Too late on some systems; `change_vt` has done it already.
                restore_colour(drm);
                drm.active = false;
                drm.libinput.suspend();
                drm.manager.pause();
                for head in &mut drm.heads {
                    head.pending = false;
                }
            });
            state.release_input();
        }
        SessionEvent::ActivateSession => {
            tracing::info!("session resumed");
            with(state, |state, drm| {
                if drm.libinput.resume().is_err() {
                    tracing::error!("cannot resume input devices");
                }
                if let Err(err) = drm.manager.activate(false) {
                    tracing::error!("cannot take the screens back: {err}");
                }
                drm.active = true;
                drm.screens_off = false;
                for head in &mut drm.heads {
                    head.pending = false;
                    head.failures = 0;
                    head.surface.reset_buffers();
                    // Someone else may have changed it.
                    head.colour.forget();
                }
                // Monitors may have changed while we were away.
                scan(state, drm, false);
            });
            state.schedule_redraw();
        }
    }
}

fn input(state: &mut Nexus, mut event: InputEvent<LibinputInputBackend>) {
    match &mut event {
        InputEvent::DeviceAdded { device } => {
            configure(device, &state.config);
            let leds = state.seat.get_keyboard().map(|k| k.led_state());
            if let Some(leds) = leds
                && device.has_capability(DeviceCapability::Keyboard)
            {
                device.led_update(led_bits(leds));
            }
            tracing::info!(name = device.name(), "input device");
            if device.has_capability(DeviceCapability::Touch) && state.seat.get_touch().is_none() {
                state.seat.add_touch();
            }
            let device = device.clone();
            with(state, |_, drm| drm.devices.push(device));
        }
        InputEvent::DeviceRemoved { device } => {
            let device = device.clone();
            with(state, |_, drm| drm.devices.retain(|d| *d != device));
        }
        _ => {}
    }
    state.input(event);
}

/// Pointer and touchpad settings. A device ignores what it cannot do.
fn configure(device: &mut InputDevice, config: &Config) {
    if !device.has_capability(DeviceCapability::Pointer) {
        return;
    }
    let touchpad = device.config_tap_finger_count() > 0;
    let (speed, flat, natural, left) = if touchpad {
        let t = &config.touchpad;
        (t.speed, false, t.natural_scroll, t.left_handed)
    } else {
        let p = &config.pointer;
        (p.speed, p.flat, p.natural_scroll, p.left_handed)
    };
    // Unsupported settings are reported as errors, which is expected.
    if touchpad {
        let _ = device.config_tap_set_enabled(config.touchpad.tap);
        let _ = device.config_tap_set_drag_enabled(config.touchpad.tap_drag);
        let _ = device.config_dwt_set_enabled(config.touchpad.disable_while_typing);
    }
    let _ = device.config_accel_set_speed(speed.clamp(-1.0, 1.0));
    if flat {
        let _ = device.config_accel_set_profile(AccelProfile::Flat);
    } else if let Some(normal) = device.config_accel_default_profile() {
        let _ = device.config_accel_set_profile(normal);
    }
    if device.config_scroll_has_natural_scroll() {
        let _ = device.config_scroll_set_natural_scroll_enabled(natural);
    }
    let _ = device.config_left_handed_set(left);
}

fn led_bits(leds: LedState) -> Led {
    let mut bits = Led::empty();
    if leds.num == Some(true) {
        bits |= Led::NUMLOCK;
    }
    if leds.caps == Some(true) {
        bits |= Led::CAPSLOCK;
    }
    if leds.scroll == Some(true) {
        bits |= Led::SCROLLLOCK;
    }
    bits
}

/// Make the lit monitors match the connected ones and what was asked of them.
/// Returns what the graphics card refused; with `strict`, screens that were to
/// be turned off are then left to the caller to bring back.
fn scan(state: &mut Nexus, drm: &mut Drm, strict: bool) -> Vec<String> {
    let mut refused = Vec::new();
    if !drm.active {
        return vec!["the screens are not ours at the moment".into()];
    }
    let resources = match drm.manager.device().resource_handles() {
        Ok(resources) => resources,
        Err(err) => {
            tracing::error!("cannot list the connectors: {err}");
            return vec![err.to_string()];
        }
    };
    let mut connected: Vec<connector::Info> = resources
        .connectors()
        .iter()
        .filter_map(|handle| drm.manager.device().get_connector(*handle, true).ok())
        .filter(|c| c.state() == connector::State::Connected && !c.modes().is_empty())
        .collect();
    // A closed laptop lid turns its panel off while there is another monitor.
    if drm.lid_closed && connected.iter().any(|c| !internal(c)) {
        connected.retain(|c| !internal(c));
    }
    let names: Vec<String> = connected.iter().map(connector_name).collect();
    let roles = crate::monitors::roles(&names, &state.wanted);
    let known = std::mem::take(&mut drm.monitors);
    drm.monitors = connected
        .iter()
        .zip(&names)
        .map(|(info, name)| crate::monitors::Info {
            modes: info.modes().iter().map(|m| ipc_mode(*m)).collect(),
            mode: Some(ipc_mode(choose_mode(state, name, info))),
            hdr_refusal: None,
            ..known
                .iter()
                .find(|k| k.name == *name)
                .cloned()
                .unwrap_or_else(|| identify(drm.manager.device(), info, name))
        })
        .collect();

    // Put out what is gone, turned off, or changes between desktop and copy.
    let mut gone = Vec::new();
    let mut i = 0;
    while i < drm.heads.len() {
        let head = &drm.heads[i];
        let role = connected
            .iter()
            .position(|c| c.handle() == head.connector)
            .map(|at| &roles[at]);
        let stays = match role {
            Some(Role::Desktop) => head.mirror_of.is_none(),
            Some(Role::Mirror(_)) => head.mirror_of.is_some(),
            Some(Role::Off) | None => false,
        };
        if stays {
            i += 1;
        } else {
            let mut head = drm.heads.remove(i);
            tracing::info!(name = head.name, "monitor put out");
            head.colour.restore(drm.manager.device(), head.connector);
            state.hdr.on.remove(&head.name);
            state.hdr.drop_canvas(&head.name);
            if head.mirror_of.is_none() {
                gone.push(head.name);
            }
            // Dropping the surface turns the CRTC off.
        }
    }

    // The desktop's monitors first: copies take their scale.
    let mut order: Vec<usize> = (0..connected.len()).collect();
    order.sort_by_key(|i| roles[*i] != Role::Desktop);
    for at in order {
        let (info, name) = (&connected[at], names[at].clone());
        let mirror_of = match &roles[at] {
            Role::Desktop => None,
            Role::Mirror(of) => Some(of.clone()),
            Role::Off => continue,
        };
        let mut mode = choose_mode(state, &name, info);
        let scale = match &mirror_of {
            // The login screen has no user's settings: dense panels are
            // read from their height.
            None if state.greeter => crate::lockdown::greeter::scale_for(mode.size().1),
            None => state.scale_of(&name),
            Some(of) => {
                // The source's size if this monitor has it, so nothing is resampled.
                if let Some(size) = drm
                    .heads
                    .iter()
                    .find(|h| h.name == *of)
                    .map(|h| h.mode.size())
                    && let Some(same) = info.modes().iter().find(|m| m.size() == size)
                {
                    mode = *same;
                }
                state.scale_of(of)
            }
        };
        let transform = match &mirror_of {
            Some(of) => state.transform_of(of),
            None => state.transform_of(&name),
        };
        if let Some(head) = drm.heads.iter_mut().find(|h| h.connector == info.handle()) {
            head.mirror_of = mirror_of;
            if head.mode != mode
                && let Err(err) = change_mode(state, &mut drm.renderer, head, mode)
            {
                refused.push(format!("{name}: {err}"));
            }
            head.output.change_current_state(
                None,
                Some(transform),
                Some(Scale::Fractional(scale)),
                None,
            );
            head.surface.reset_buffers();
            continue;
        }
        let used: Vec<crtc::Handle> = drm.heads.iter().map(|h| h.crtc).collect();
        let Some(crtc) = choose_crtc(drm.manager.device(), &resources, info, &used) else {
            tracing::warn!(name, "no free display controller for this monitor");
            refused.push(format!("{name}: no free display controller"));
            continue;
        };
        let wanted = Lit {
            crtc,
            mode,
            scale,
            transform,
            name: name.clone(),
            mirror_of,
        };
        match light(state, drm, info, wanted) {
            Ok(head) => {
                // Plugged back in between two looks: not gone after all.
                if head.mirror_of.is_none() {
                    gone.retain(|old| *old != name);
                }
                drm.heads.push(head);
            }
            Err(err) => {
                tracing::error!(name, "cannot use this monitor: {err}");
                refused.push(format!("{name}: {err}"));
            }
        }
    }

    refused.extend(tune(state, drm));
    // Taken out of `state` while this runs, so the monitors are not seen.
    state
        .handle
        .insert_idle(crate::hdr::protocol::changed);

    if !(strict && !refused.is_empty()) {
        for name in gone {
            state.detach_screen(&name);
        }
    }
    state.arrange_screens();
    state.schedule_redraw();
    refused
}

/// Apply `state.wanted`.
pub fn apply(state: &mut Nexus) -> Result<(), String> {
    let refused = with(state, |state, drm| scan(state, drm, true));
    if refused.is_empty() {
        Ok(())
    } else {
        Err(refused.join("; "))
    }
}

/// Put every lit monitor into HDR or SDR as it should be, and note why
/// the others cannot. Returns what was refused.
fn tune(state: &mut Nexus, drm: &mut Drm) -> Vec<String> {
    let mut refused = Vec::new();
    for monitor in &mut drm.monitors {
        let lit = drm.heads.iter().find(|h| h.name == monitor.name);
        monitor.hdr_refusal = match lit {
            Some(head) => head.colour.refusal(&monitor.colour, drm.can_float),
            None => crate::hdr::edid::monitor_refusal(&monitor.colour),
        };
    }
    for head in &mut drm.heads {
        let Some(monitor) = drm.monitors.iter().find(|m| m.name == head.name) else {
            continue;
        };
        // The login screen stays in SDR: it has no user's settings.
        let wanted = state.hdr_wanted(&head.name).filter(|_| !state.greeter);
        let nits = wanted.filter(|_| monitor.hdr_refusal.is_none());
        let formats = drm.renderer.egl_context().dmabuf_render_formats();
        let allocator = drm.manager.allocator().clone();
        match head.colour.set(
            drm.manager.device(),
            head.connector,
            &head.surface,
            allocator,
            formats,
            &monitor.colour,
            nits.is_some(),
        ) {
            Ok(changed) => {
                if changed {
                    head.surface.reset_buffers();
                    state.hdr.drop_canvas(&head.name);
                }
                match nits {
                    Some(nits) => state.hdr.on.insert(head.name.clone(), nits),
                    None => state.hdr.on.remove(&head.name),
                };
            }
            Err(err) => {
                tracing::warn!(name = head.name, "cannot use HDR: {err}");
                // The buffers were swapped and back: draw them all anew.
                head.surface.reset_buffers();
                state.hdr.on.remove(&head.name);
                state.hdr.drop_canvas(&head.name);
                refused.push(format!("{}: HDR: {err}", head.name));
            }
        }
    }
    refused
}

/// Leave every monitor in SDR, for whoever has the screens next.
fn restore_colour(drm: &mut Drm) {
    for head in &mut drm.heads {
        head.colour.restore(drm.manager.device(), head.connector);
    }
}

/// The compositor is ending.
pub fn shutdown(state: &mut Nexus) {
    with(state, |_, drm| {
        if drm.active {
            restore_colour(drm);
        }
    });
}

fn connector_name(info: &connector::Info) -> String {
    format!("{}-{}", info.interface().as_str(), info.interface_id())
}

fn ipc_mode(mode: smithay::reexports::drm::control::Mode) -> nexus_ipc::Mode {
    let mode = Mode::from(mode);
    nexus_ipc::Mode {
        width: mode.size.w,
        height: mode.size.h,
        refresh: mode.refresh,
    }
}

/// What the monitor says about itself in its EDID.
fn identify(device: &DrmDevice, info: &connector::Info, name: &str) -> crate::monitors::Info {
    let edid = device
        .get_properties(info.handle())
        .ok()
        .and_then(|properties| {
            properties.iter().find_map(|(handle, value)| {
                let property = device.get_property(*handle).ok()?;
                (property.name().to_bytes() == b"EDID")
                    .then(|| device.get_property_blob(*value).ok())
                    .flatten()
            })
        })
        .unwrap_or_default();
    let (make, model, serial) = crate::monitors::edid_identity(&edid);
    crate::monitors::Info {
        name: name.to_owned(),
        make,
        model,
        serial,
        colour: hdr::edid::parse(&edid),
        ..Default::default()
    }
}

fn internal(c: &connector::Info) -> bool {
    matches!(
        c.interface(),
        connector::Interface::EmbeddedDisplayPort
            | connector::Interface::LVDS
            | connector::Interface::DSI
    )
}

/// The mode asked for, else the configured one, else the monitor's preferred.
fn choose_mode(
    state: &Nexus,
    name: &str,
    info: &connector::Info,
) -> smithay::reexports::drm::control::Mode {
    let modes = info.modes();
    let asked = state.wanted.get(name).and_then(|w| w.mode);
    let configured = state
        .config
        .monitors
        .get(name)
        .and_then(|m| m.wanted_mode());
    asked
        .and_then(|a| modes.iter().find(|m| ipc_mode(**m) == a))
        .or_else(|| {
            configured.and_then(|(w, h, rate)| {
                modes
                    .iter()
                    .find(|m| m.size() == (w, h) && rate.is_none_or(|r| m.vrefresh() == r))
            })
        })
        .or_else(|| {
            modes
                .iter()
                .find(|m| m.mode_type().contains(ModeTypeFlags::PREFERRED))
        })
        .unwrap_or(&modes[0])
        .to_owned()
}

/// Prefer the controller the splash used, so the picture does not blink.
fn choose_crtc(
    device: &DrmDevice,
    resources: &smithay::reexports::drm::control::ResourceHandles,
    info: &connector::Info,
    used: &[crtc::Handle],
) -> Option<crtc::Handle> {
    let current = info
        .current_encoder()
        .and_then(|e| device.get_encoder(e).ok()?.crtc())
        .filter(|c| !used.contains(c));
    current.or_else(|| {
        info.encoders()
            .iter()
            .filter_map(|e| device.get_encoder(*e).ok())
            .flat_map(|e| resources.filter_crtcs(e.possible_crtcs()))
            .find(|c| !used.contains(c))
    })
}

/// How to light a monitor.
struct Lit {
    crtc: crtc::Handle,
    mode: smithay::reexports::drm::control::Mode,
    scale: f64,
    transform: Transform,
    name: String,
    mirror_of: Option<String>,
}

fn light(
    state: &mut Nexus,
    drm: &mut Drm,
    info: &connector::Info,
    lit: Lit,
) -> Result<Head, Box<dyn std::error::Error>> {
    let Lit {
        crtc,
        mode,
        scale,
        transform,
        name,
        mirror_of,
    } = lit;
    let (w, h) = info.size().unwrap_or((0, 0));
    let output = Output::new(
        name.clone(),
        PhysicalProperties {
            size: (w as i32, h as i32).into(),
            subpixel: Subpixel::Unknown,
            make: "Unknown".into(),
            model: name.clone(),
        },
    );
    let wl_mode = Mode::from(mode);
    output.set_preferred(wl_mode);
    output.change_current_state(
        Some(wl_mode),
        Some(transform),
        Some(Scale::Fractional(scale)),
        None,
    );

    let device = drm.manager.device();
    let mut planes = device.planes(&crtc)?;
    // Overlay planes misbehave on NVIDIA's driver.
    if device
        .get_driver()
        .is_ok_and(|d| d.name().to_string_lossy().contains("nvidia"))
    {
        planes.overlay.clear();
    }
    // Switching the screen on shows a picture at once: the splash's, not black.
    let mut first = DrmOutputRenderElements::default();
    let (elements, colour) = render::intro::first_picture(
        state,
        &mut drm.renderer,
        transform.transform_size(wl_mode.size),
        scale,
    );
    first.add_output(&crtc, colour, elements);
    let surface = drm.manager.initialize_output::<_, Element>(
        crtc,
        mode,
        &[info.handle()],
        &output,
        Some(planes),
        &mut drm.renderer,
        &first,
    )?;
    tracing::info!(name, ?wl_mode, scale, ?mirror_of, "monitor connected");
    if mirror_of.is_none() {
        let global = output.create_global::<Nexus>(&state.display);
        state.attach_screen(output.clone(), global);
    }
    let colour = hdr::Head::new(drm.manager.device(), info.handle(), crtc, &surface);
    Ok(Head {
        colour,
        mirror_of,
        name,
        connector: info.handle(),
        crtc,
        surface,
        output,
        mode,
        pending: false,
        dirty: false,
        failures: 0,
        queued: Default::default(),
        on_screen: Default::default(),
    })
}

fn change_mode(
    state: &mut Nexus,
    renderer: &mut GlesRenderer,
    head: &mut Head,
    mode: smithay::reexports::drm::control::Mode,
) -> Result<(), String> {
    head.surface
        .use_mode::<_, Element>(mode, renderer, &DrmOutputRenderElements::default())
        .map_err(|err| {
            tracing::warn!(name = head.name, "cannot change the mode: {err}");
            err.to_string()
        })?;
    head.mode = mode;
    head.pending = false;
    let wl_mode = Mode::from(mode);
    head.output.set_preferred(wl_mode);
    head.output
        .change_current_state(Some(wl_mode), None, None, None);
    tracing::info!(name = head.name, ?wl_mode, "mode changed");
    state.schedule_redraw();
    Ok(())
}

/// What a capture can be drawn into straight on the GPU.
fn capture_formats(renderer: &GlesRenderer) -> Vec<(Fourcc, Vec<u64>)> {
    let formats = renderer.egl_context().dmabuf_render_formats();
    [Fourcc::Xrgb8888, Fourcc::Argb8888]
        .into_iter()
        .map(|code| {
            let modifiers = formats
                .iter()
                .filter(|f| f.code == code)
                .map(|f| u64::from(f.modifier))
                .collect();
            (code, modifiers)
        })
        .filter(|(_, m): &(_, Vec<u64>)| !m.is_empty())
        .collect()
}

/// Draw every monitor that is free to take a frame.
pub fn redraw(state: &mut Nexus) {
    with(state, |state, drm| {
        let now = state.now();
        state.frame_done(now);
        // Also with the screens dark, so that another computer sees them.
        if drm.active {
            remote::run(state, &mut drm.renderer);
        }
        if !drm.active || drm.screens_off {
            report_lock(state, drm);
            return;
        }
        for i in 0..drm.heads.len() {
            drm.heads[i].dirty = true;
            if !drm.heads[i].pending {
                draw(state, drm, i, now);
            }
        }
        if !state.screencopies.is_empty() {
            screencopy::run(state, &mut drm.renderer);
        }
        if !state.captures.is_empty() {
            capture::run(state, &mut drm.renderer);
        }
        report_lock(state, drm);
    });
}

/// How much of the current lock the least covered monitor shows.
fn report_lock(state: &mut Nexus, drm: &Drm) {
    use crate::lockdown::Cover;
    if !state.locked {
        return;
    }
    let shown = if !drm.active || drm.screens_off {
        Cover::Picture
    } else {
        drm.heads
            .iter()
            .map(|h| {
                if h.on_screen.epoch == state.guard.epoch {
                    h.on_screen.cover
                } else {
                    Cover::None
                }
            })
            .min()
            .unwrap_or(Cover::Picture)
    };
    state.lock_shown(shown);
}

fn render_head<E>(
    surface: &mut Surface,
    renderer: &mut GlesRenderer,
    elements: &[E],
    flags: FrameFlags,
) -> Result<bool, String>
where
    E: RenderElement<GlesRenderer>,
{
    surface
        .render_frame(renderer, elements, WALLPAPER.to_f32(), flags)
        .map(|frame| {
            // Without fences the kernel cannot wait for the GPU for us.
            if !frame.is_empty
                && frame.needs_sync()
                && let PrimaryPlaneElement::Swapchain(ref primary) = frame.primary_element
                && primary.sync.wait().is_err()
            {
                tracing::warn!("waiting for the GPU was interrupted");
            }
            frame.is_empty
        })
        .map_err(|err| err.to_string())
}

/// A source screen's elements, scaled to fit a monitor that copies it.
fn fit(
    state: &Nexus,
    si: usize,
    head: &Output,
    elements: Vec<Element>,
) -> Vec<RelocateRenderElement<RescaleRenderElement<Element>>> {
    let size = |o: &Output| {
        o.current_mode()
            .map(|m| o.current_transform().transform_size(m.size))
            .unwrap_or_default()
    };
    let (from, to) = (size(&state.screens[si].output), size(head));
    let k = (f64::from(to.w) / f64::from(from.w.max(1)))
        .min(f64::from(to.h) / f64::from(from.h.max(1)));
    let spare = |to: i32, from: i32| ((f64::from(to) - f64::from(from) * k) / 2.0).round() as i32;
    let at: Point<i32, Physical> = (spare(to.w, from.w), spare(to.h, from.h)).into();
    elements
        .into_iter()
        .map(|e| {
            RelocateRenderElement::from_element(
                RescaleRenderElement::from_element(e, (0, 0).into(), k),
                at,
                Relocate::Relative,
            )
        })
        .collect()
}

fn draw(state: &mut Nexus, drm: &mut Drm, i: usize, now: Duration) {
    let head = &mut drm.heads[i];
    head.dirty = false;
    let mirror = head.mirror_of.is_some();
    let si = state.screen_index(head.mirror_of.as_deref().unwrap_or(&head.name));
    let held = state.lock_frame(si);
    let sdr = state.hdr.sdr(&head.name);
    // Direct scanout would slip past the night light, the grey picture, and
    // HDR's last pass.
    let flags = if state.night > 0 || state.grey || sdr.is_some() {
        FrameFlags::empty()
    } else {
        FrameFlags::DEFAULT
    };
    let output = head.output.clone();
    let bring_down = sdr.is_none() && !mirror && hdr::needs_linear(state, &head.name);
    let result = match sdr {
        Some(sdr) => hdr_frame(state, &mut drm.renderer, now, si, mirror, &output, sdr)
            .and_then(|e| render_head(&mut head.surface, &mut drm.renderer, &[e], flags)),
        None if bring_down => sdr_frame(state, &mut drm.renderer, now, si, &output).and_then(|e| {
            render_head(&mut head.surface, &mut drm.renderer, &[e], FrameFlags::empty())
        }),
        None if state.grey => {
            state.hdr.drop_canvas(&head.name);
            grey_frame(state, &mut drm.renderer, now, si, mirror, &output).and_then(|e| {
                render_head(&mut head.surface, &mut drm.renderer, &[e], flags)
            })
        }
        None => {
            state.hdr.drop_canvas(&head.name);
            let elements = render::frame(state, &mut drm.renderer, now, si);
            if mirror {
                let elements = fit(state, si, &output, elements);
                render_head(&mut head.surface, &mut drm.renderer, &elements, flags)
            } else {
                render_head(&mut head.surface, &mut drm.renderer, &elements, flags)
            }
        }
    };
    render::snapshot::take(state, &drm.renderer);

    let result = match result {
        Ok(true) => {
            // Nothing changed, so the last frame holds what this one would.
            head.queued = held;
            if !head.pending {
                head.on_screen = held;
            }
            // Nothing changed: answer frame callbacks a frame later, so a
            // client committing without damage cannot spin us.
            if !mirror {
                frames_later(state, si, frame_time(&head.output));
            }
            Ok(())
        }
        Ok(false) => {
            let feedback = if mirror {
                OutputPresentationFeedback::new(&head.output)
            } else {
                super::take_feedback(state, si)
            };
            head.surface
                .queue_frame(feedback)
                .map(|()| {
                    head.pending = true;
                    head.queued = held;
                    state.frames += 1;
                    if !mirror {
                        super::send_frames(state, si);
                    }
                })
                .map_err(|err| err.to_string())
        }
        Err(err) => Err(err),
    };
    match result {
        Ok(()) => head.failures = 0,
        Err(err) => {
            head.failures += 1;
            tracing::warn!(name = head.name, "frame failed: {err}");
            if head.failures == 2 && head.colour.changed() {
                tracing::warn!(name = head.name, "giving up on HDR");
                head.colour.give_up(
                    drm.manager.device(),
                    head.connector,
                    &head.surface,
                    drm.manager.allocator().clone(),
                );
                head.surface.reset_buffers();
                state.hdr.on.remove(&head.name);
                state.hdr.drop_canvas(&head.name);
                state.handle.insert_idle(crate::hdr::protocol::changed);
                state.schedule_redraw();
            }
            if head.failures <= RETRIES {
                let reset = head.surface.with_compositor(|c| c.reset_state());
                if let Err(err) = reset {
                    tracing::warn!("cannot reset the screen: {err}");
                }
                later(state, Duration::from_millis(100), Nexus::schedule_redraw);
            }
        }
    }
    // Carry animations on. A queued frame does that from its vblank.
    if !head.pending && render::animating(state) {
        state.schedule_redraw();
    }
}

/// One HDR monitor's picture: screen `si` composed and encoded for it.
fn hdr_frame(
    state: &mut Nexus,
    renderer: &mut GlesRenderer,
    now: Duration,
    si: usize,
    mirror: bool,
    head: &Output,
    sdr: u32,
) -> Result<Element, String> {
    let mode = head.current_mode().ok_or("no mode")?;
    let size = head.current_transform().transform_size(mode.size);
    let scale = head.current_scale().fractional_scale();
    let name = head.name();
    let clear = WALLPAPER.to_f32().into();
    let drawn = if mirror {
        hdr::for_monitor(state, renderer, &name, size, scale, sdr, clear, |s, r| {
            let elements = render::frame(s, r, now, si);
            fit(s, si, head, elements)
        })
    } else {
        hdr::for_monitor(state, renderer, &name, size, scale, sdr, clear, |s, r| {
            render::frame(s, r, now, si)
        })
    };
    drawn.map_err(|err| err.to_string())
}

/// Screen `si` for a monitor in the evening's grey.
fn grey_frame(
    state: &mut Nexus,
    renderer: &mut GlesRenderer,
    now: Duration,
    si: usize,
    mirror: bool,
    head: &Output,
) -> Result<Element, String> {
    let mode = head.current_mode().ok_or("no mode")?;
    let size = head.current_transform().transform_size(mode.size);
    let scale = head.current_scale().fractional_scale();
    let name = head.name();
    let elements = render::frame(state, renderer, now, si);
    let drawn = if mirror {
        let elements = fit(state, si, head, elements);
        render::grey_frame(state, renderer, &name, size, scale, &elements)
    } else {
        render::grey_frame(state, renderer, &name, size, scale, &elements)
    };
    drawn.map_err(|err| err.to_string())
}

/// An SDR monitor showing HDR content: screen `si`, brought down to sRGB.
fn sdr_frame(
    state: &mut Nexus,
    renderer: &mut GlesRenderer,
    now: Duration,
    si: usize,
    head: &Output,
) -> Result<Element, String> {
    let mode = head.current_mode().ok_or("no mode")?;
    let look = hdr::render::Look {
        size: head.current_transform().transform_size(mode.size),
        scale: head.current_scale().fractional_scale(),
        transform: Transform::Normal,
        sdr: hdr::color::SDR_NITS.2 as f32,
        clear: WALLPAPER.to_f32().into(),
        grey: render::grey_white(state),
    };
    hdr::for_screenshot(state, renderer, &mut None, look, |s, r| {
        render::frame(s, r, now, si)
    })
    .map_err(|err| err.to_string())
}

fn frame_time(output: &Output) -> Duration {
    let refresh = output.current_mode().map_or(60_000, |m| m.refresh).max(1);
    Duration::from_secs_f64(1000.0 / f64::from(refresh))
}

fn later(state: &mut Nexus, wait: Duration, f: impl Fn(&mut Nexus) + 'static) {
    if let Err(err) = state
        .handle
        .insert_source(Timer::from_duration(wait), move |_, _, state| {
            f(state);
            TimeoutAction::Drop
        })
    {
        tracing::error!("cannot set a timer: {err}");
    }
}

fn frames_later(state: &mut Nexus, si: usize, wait: Duration) {
    later(state, wait, move |state| super::send_frames(state, si));
}

fn vblank(state: &mut Nexus, crtc: crtc::Handle, metadata: Option<DrmEventMetadata>) {
    let again = with(state, |state, drm| {
        let Some(head) = drm.heads.iter_mut().find(|h| h.crtc == crtc) else {
            return false;
        };
        head.pending = false;
        head.on_screen = head.queued;
        match head.surface.frame_submitted() {
            Ok(Some(mut feedback)) => {
                let hardware = metadata.as_ref().and_then(|m| match m.time {
                    DrmEventTime::Monotonic(t) if !t.is_zero() => Some(t),
                    _ => None,
                });
                let sequence = metadata.as_ref().map_or(0, |m| m.sequence);
                let mut flags = wp_presentation_feedback::Kind::Vsync;
                let time = match hardware {
                    Some(t) => {
                        flags |= wp_presentation_feedback::Kind::HwClock
                            | wp_presentation_feedback::Kind::HwCompletion;
                        t.into()
                    }
                    None => state.clock.now(),
                };
                feedback.presented(
                    time,
                    Refresh::Fixed(frame_time(&head.output)),
                    u64::from(sequence),
                    flags,
                );
            }
            Ok(None) => {}
            Err(err) => tracing::warn!("frame was not shown: {err}"),
        }
        let dirty = head.dirty;
        report_lock(state, drm);
        if !drm.shown {
            drm.shown = true;
            state.display_ready();
        }
        dirty
    });
    if again || render::animating(state) {
        state.schedule_redraw();
    }
}

/// Screens off (display power saving) and on again.
pub fn set_screens(state: &mut Nexus, on: bool) {
    with(state, |state, drm| {
        if drm.screens_off != on || !drm.active {
            return;
        }
        drm.screens_off = !on;
        tracing::info!(on, "screens");
        for head in &mut drm.heads {
            head.pending = false;
            head.failures = 0;
            let result = head
                .surface
                .with_compositor(|c| if on { c.reset_state() } else { c.clear() });
            if let Err(err) = result {
                tracing::warn!(name = head.name, "cannot switch the screen: {err}");
            }
            if on {
                head.surface.reset_buffers();
            }
        }
        if on {
            state.schedule_redraw();
        }
    });
}

pub fn set_lid(state: &mut Nexus, closed: bool) {
    with(state, |state, drm| {
        drm.lid_closed = closed;
        scan(state, drm, false);
    });
}

pub fn change_vt(state: &mut Nexus, vt: i32) {
    with(state, |state, drm| {
        restore_colour(drm);
        if let Err(err) = drm.session.change_vt(vt) {
            tracing::warn!(vt, "cannot switch consoles: {err}");
            tune(state, drm);
        }
    });
}

/// Whether a keyboard is plugged in or paired, beside the built-in one.
pub fn external_keyboard(state: &mut Nexus) -> bool {
    /// The letter A, which buttons and lids that call themselves keyboards lack.
    const KEY_A: u32 = 30;
    with(state, |_, drm| {
        drm.devices.iter().any(|d| {
            d.has_capability(DeviceCapability::Keyboard)
                && d.keyboard_has_key(KEY_A).unwrap_or(false)
                && std::fs::read_to_string(format!(
                    "/sys/class/input/{}/device/id/bustype",
                    d.sysname()
                ))
                // USB and Bluetooth.
                .is_ok_and(|bus| matches!(bus.trim(), "0003" | "0005"))
        })
    })
}

pub fn set_leds(state: &mut Nexus, leds: LedState) {
    with(state, |_, drm| {
        for device in &mut drm.devices {
            if device.has_capability(DeviceCapability::Keyboard) {
                device.led_update(led_bits(leds));
            }
        }
    });
}

/// Apply new monitor and pointer settings.
pub fn reload(state: &mut Nexus) {
    with(state, |state, drm| {
        for device in &mut drm.devices {
            configure(device, &state.config);
        }
        scan(state, drm, false);
    });
}
