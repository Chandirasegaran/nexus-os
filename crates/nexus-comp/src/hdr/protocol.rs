//! `wp_color_management_v1`, version 1: parametric descriptions with named
//! primaries and curves. A surface says what its pixels mean, and learns what
//! the screen it is on would like. No ICC files.

use super::{
    Described,
    color::{Primaries, Source, Tf},
};
use crate::state::Nexus;
use smithay::{
    backend::{
        allocator::{Buffer as _, Fourcc},
        renderer::{element::Id, utils::RendererSurfaceStateUserData},
    },
    output::Output,
    reexports::{
        wayland_protocols::wp::color_management::v1::server::{
            wp_color_management_output_v1::{self, WpColorManagementOutputV1},
            wp_color_management_surface_feedback_v1::{self, WpColorManagementSurfaceFeedbackV1},
            wp_color_management_surface_v1::{self, WpColorManagementSurfaceV1},
            wp_color_manager_v1::{
                self, Feature, RenderIntent, TransferFunction, WpColorManagerV1,
            },
            wp_image_description_creator_params_v1::{self, WpImageDescriptionCreatorParamsV1},
            wp_image_description_info_v1::WpImageDescriptionInfoV1,
            wp_image_description_v1::{self, WpImageDescriptionV1},
        },
        wayland_server::{
            Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum, Weak,
            backend::GlobalId, protocol::wl_surface::WlSurface,
        },
    },
    wayland::{
        compositor::{
            Cacheable, SurfaceData, TraversalAction, get_parent, with_states,
            with_surface_tree_downward,
        },
        dmabuf::get_dmabuf,
    },
};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

type NamedPrimaries = wp_color_manager_v1::Primaries;

/// One image description.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Info {
    pub source: Source,
    /// Luminances of the signal, and of normal white, in nits.
    pub min: f32,
    pub max: f32,
    pub reference: f32,
    /// What the content, or the screen, really reaches.
    pub target_max: f32,
}

impl Info {
    /// What a normal screen is.
    const SDR: Self = Self {
        source: Source {
            tf: Tf::Srgb,
            primaries: Primaries::Srgb,
            yuv: false,
        },
        min: 0.2,
        max: 80.0,
        reference: 80.0,
        target_max: 80.0,
    };

    /// The same description, the same number; never 0.
    fn identity(&self) -> u32 {
        let mut h = DefaultHasher::new();
        (self.source.tf as u8, self.source.primaries as u8).hash(&mut h);
        [self.min, self.max, self.reference, self.target_max]
            .map(f32::to_bits)
            .hash(&mut h);
        (h.finish() as u32) | 1
    }

    /// What the renderer needs; `None` when it is plain sRGB.
    fn described(&self) -> Option<Described> {
        let hdr = matches!(self.source.tf, Tf::Pq | Tf::ScRgb);
        let plain = matches!(self.source.tf, Tf::Srgb | Tf::Gamma22)
            && self.source.primaries == Primaries::Srgb;
        (!plain).then_some(Described {
            source: self.source,
            max_nits: if hdr { self.target_max } else { 0.0 },
        })
    }
}

/// What a surface said, applied with its next commit.
#[derive(Debug, Default, Clone, Copy)]
struct Colour(Option<Info>);

impl Cacheable for Colour {
    fn commit(&mut self, _: &DisplayHandle) -> Self {
        *self
    }
    fn merge_into(self, into: &mut Self, _: &DisplayHandle) {
        *into = self;
    }
}

/// The surface has a colour object; only one is allowed.
#[derive(Default)]
struct Taken(AtomicBool);

#[derive(Default)]
pub struct Params {
    tf: Option<Tf>,
    primaries: Option<Primaries>,
    luminances: Option<(f32, f32, f32)>,
    mastering_max: Option<f32>,
    max_cll: Option<f32>,
    max_fall: bool,
}

/// Objects to tell when a screen changes.
#[derive(Default)]
pub struct Watchers {
    outputs: Vec<(WpColorManagementOutputV1, u32)>,
    surfaces: Vec<(WpColorManagementSurfaceFeedbackV1, Weak<WlSurface>, u32)>,
    /// There only while a screen is in HDR.
    global: Option<GlobalId>,
    /// A surface was ever described: from then on commits are looked at.
    pub used: bool,
}

/// Offer the protocol only while some screen is in HDR, so that with HDR off
/// apps draw exactly as they did before it existed.
fn advertise(state: &mut Nexus) {
    let wanted = !state.hdr.on.is_empty();
    match (&state.hdr.watchers.global, wanted) {
        (None, true) => {
            let id = state
                .display
                .create_global::<Nexus, WpColorManagerV1, ()>(1, ());
            state.hdr.watchers.global = Some(id);
        }
        (Some(_), false) => {
            if let Some(id) = state.hdr.watchers.global.take() {
                state.display.disable_global::<Nexus>(id);
            }
        }
        _ => {}
    }
}

/// What screen `name` would like to be sent.
fn screen_info(state: &Nexus, name: &str) -> Info {
    let Some(sdr) = state.hdr.sdr(name) else {
        return Info::SDR;
    };
    let max = crate::backend::monitors(state)
        .iter()
        .find(|m| m.name == name)
        .and_then(|m| m.colour.max_nits)
        .unwrap_or(1000);
    Info {
        source: Source {
            tf: Tf::Pq,
            primaries: Primaries::Bt2020,
            yuv: false,
        },
        min: 0.005,
        max: super::color::PQ_PEAK,
        reference: sdr as f32,
        target_max: f32::from(max),
    }
}

/// What the screen showing `surface` would like.
fn surface_info(state: &Nexus, surface: &WlSurface) -> Info {
    let mut root = surface.clone();
    while let Some(parent) = get_parent(&root) {
        root = parent;
    }
    let name = state
        .windows
        .iter()
        .find(|w| w.surface().is_some_and(|s| s == root))
        .map(|w| w.screen.clone())
        .or_else(|| state.screens.first().map(|s| s.name()))
        .unwrap_or_default();
    screen_info(state, &name)
}

/// Tell whoever asked that what their screen likes has changed.
pub fn changed(state: &mut Nexus) {
    advertise(state);
    let mut watchers = std::mem::take(&mut state.hdr.watchers);
    watchers.outputs.retain(|(o, _)| o.is_alive());
    watchers.surfaces.retain(|(o, ..)| o.is_alive());
    for (object, last) in &mut watchers.outputs {
        let name = object.data::<String>().cloned().unwrap_or_default();
        let now = screen_info(state, &name).identity();
        if *last != now {
            *last = now;
            object.image_description_changed();
        }
    }
    for (object, surface, last) in &mut watchers.surfaces {
        let Ok(surface) = surface.upgrade() else {
            continue;
        };
        let now = surface_info(state, &surface).identity();
        if *last != now {
            *last = now;
            object.preferred_changed(now);
        }
    }
    state.hdr.watchers = watchers;
}

/// Take in what the committed surfaces say. Cheap until a client has used the
/// protocol.
pub fn commit(state: &mut Nexus, surface: &WlSurface) {
    if !state.hdr.watchers.surfaces.is_empty() {
        changed(state);
    }
    if !state.hdr.watchers.used {
        return;
    }
    // A synchronised subsurface takes effect with its parent's commit.
    let mut seen = Vec::new();
    let mut yuv = Vec::new();
    with_surface_tree_downward(
        surface,
        (),
        |_, _, _| TraversalAction::DoChildren(()),
        |surface, states, _| {
            if holds_yuv(states) {
                yuv.push(Id::from_wayland_resource(surface));
            }
            let colour = *states.cached_state.get::<Colour>().current();
            seen.push((Id::from_wayland_resource(surface), colour.0));
        },
        |_, _, _| true,
    );
    for (id, info) in seen {
        match info.and_then(|i| i.described()).map(|mut d| {
            d.source.yuv = yuv.contains(&id);
            d
        }) {
            Some(described) => state.hdr.surfaces.insert(id, described),
            None => state.hdr.surfaces.remove(&id),
        };
    }
}

/// Whether the surface shows a YUV buffer, as video does.
fn holds_yuv(states: &SurfaceData) -> bool {
    use Fourcc::{Nv12, Nv21, P010, P012, P016, Yuv420, Yvu420};
    states
        .data_map
        .get::<RendererSurfaceStateUserData>()
        .and_then(|data| {
            let data = data.lock().unwrap_or_else(|e| e.into_inner());
            let format = get_dmabuf(data.buffer()?).ok()?.format().code;
            Some(matches!(
                format,
                Nv12 | Nv21 | P010 | P012 | P016 | Yuv420 | Yvu420
            ))
        })
        .unwrap_or(false)
}

pub fn destroyed(state: &mut Nexus, surface: &WlSurface) {
    if !state.hdr.surfaces.is_empty() {
        state
            .hdr
            .surfaces
            .remove(&Id::from_wayland_resource(surface));
    }
}

/// What an image description object holds.
pub struct Picture {
    info: Info,
    /// Descriptions of our screens may be asked what they are; those a client
    /// made may not.
    ask: bool,
}

fn describe(
    data_init: &mut DataInit<'_, Nexus>,
    new: New<WpImageDescriptionV1>,
    info: Info,
    ask: bool,
) {
    data_init
        .init(new, Picture { info, ask })
        .ready(info.identity());
}

/// The description, in the protocol's units.
fn send_info(object: &WpImageDescriptionInfoV1, i: &Info) {
    let [r, g, b, w] = i
        .source
        .primaries
        .chroma()
        .map(|c| c.map(|v| (v * 1_000_000.0).round() as i32));
    object.primaries(r[0], r[1], g[0], g[1], b[0], b[1], w[0], w[1]);
    object.primaries_named(match i.source.primaries {
        Primaries::Srgb => NamedPrimaries::Srgb,
        Primaries::Bt2020 => NamedPrimaries::Bt2020,
        Primaries::DisplayP3 => NamedPrimaries::DisplayP3,
    });
    object.tf_named(match i.source.tf {
        Tf::Srgb => TransferFunction::Srgb,
        Tf::Gamma22 => TransferFunction::Gamma22,
        Tf::Pq => TransferFunction::St2084Pq,
        Tf::ExtLinear | Tf::ScRgb => TransferFunction::ExtLinear,
    });
    let min = (i.min * 10_000.0).round() as u32;
    object.luminances(min, i.max.round() as u32, i.reference.round() as u32);
    object.target_primaries(r[0], r[1], g[0], g[1], b[0], b[1], w[0], w[1]);
    object.target_luminance(min, i.target_max.round() as u32);
    object.done();
}

impl GlobalDispatch<WpColorManagerV1, ()> for Nexus {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WpColorManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let m = data_init.init(resource, ());
        m.supported_intent(RenderIntent::Perceptual);
        for f in [
            Feature::Parametric,
            Feature::SetLuminances,
            Feature::SetMasteringDisplayPrimaries,
            Feature::ExtendedTargetVolume,
            Feature::WindowsScrgb,
        ] {
            m.supported_feature(f);
        }
        for tf in [
            TransferFunction::Srgb,
            TransferFunction::Gamma22,
            TransferFunction::St2084Pq,
            TransferFunction::ExtLinear,
        ] {
            m.supported_tf_named(tf);
        }
        for p in [
            NamedPrimaries::Srgb,
            NamedPrimaries::Bt2020,
            NamedPrimaries::DisplayP3,
        ] {
            m.supported_primaries_named(p);
        }
        m.done();
    }
}

impl Dispatch<WpColorManagerV1, ()> for Nexus {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &WpColorManagerV1,
        request: wp_color_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        use wp_color_manager_v1::{Error, Request};
        match request {
            Request::GetOutput { id, output } => {
                let name = Output::from_resource(&output)
                    .map(|o| o.name())
                    .unwrap_or_default();
                let now = screen_info(state, &name).identity();
                let object = data_init.init(id, name);
                state.hdr.watchers.outputs.push((object, now));
            }
            Request::GetSurface { id, surface } => {
                let taken = with_states(&surface, |s| {
                    s.data_map.insert_if_missing_threadsafe(Taken::default);
                    s.data_map
                        .get::<Taken>()
                        .is_some_and(|t| t.0.swap(true, Ordering::Relaxed))
                });
                if taken {
                    resource.post_error(Error::SurfaceExists, "the surface has one already");
                }
                state.hdr.watchers.used = true;
                data_init.init(id, surface.downgrade());
            }
            Request::GetSurfaceFeedback { id, surface } => {
                let now = surface_info(state, &surface).identity();
                let object = data_init.init(id, surface.downgrade());
                state
                    .hdr
                    .watchers
                    .surfaces
                    .push((object, surface.downgrade(), now));
            }
            Request::CreateParametricCreator { obj } => {
                data_init.init(obj, Mutex::new(Params::default()));
            }
            Request::CreateWindowsScrgb { image_description } => {
                let info = Info {
                    source: Source {
                        tf: Tf::ScRgb,
                        primaries: Primaries::Srgb,
                        yuv: false,
                    },
                    min: 0.2,
                    max: 80.0,
                    reference: 203.0,
                    target_max: 1000.0,
                };
                describe(data_init, image_description, info, false);
            }
            Request::CreateIccCreator { .. } => {
                resource.post_error(Error::UnsupportedFeature, "ICC files are not supported");
            }
            _ => {}
        }
    }
}

impl Dispatch<WpColorManagementOutputV1, String> for Nexus {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &WpColorManagementOutputV1,
        request: wp_color_management_output_v1::Request,
        name: &String,
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let wp_color_management_output_v1::Request::GetImageDescription { image_description } =
            request
        {
            let info = screen_info(state, name);
            describe(data_init, image_description, info, true);
        }
    }
}

impl Dispatch<WpColorManagementSurfaceFeedbackV1, Weak<WlSurface>> for Nexus {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &WpColorManagementSurfaceFeedbackV1,
        request: wp_color_management_surface_feedback_v1::Request,
        surface: &Weak<WlSurface>,
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        use wp_color_management_surface_feedback_v1::{Error, Request};
        let new = match request {
            Request::GetPreferred { image_description }
            | Request::GetPreferredParametric { image_description } => image_description,
            _ => return,
        };
        let Ok(surface) = surface.upgrade() else {
            resource.post_error(Error::Inert, "the surface is gone");
            return;
        };
        let info = surface_info(state, &surface);
        describe(data_init, new, info, true);
    }
}

impl Dispatch<WpColorManagementSurfaceV1, Weak<WlSurface>> for Nexus {
    fn request(
        _: &mut Self,
        _: &Client,
        resource: &WpColorManagementSurfaceV1,
        request: wp_color_management_surface_v1::Request,
        surface: &Weak<WlSurface>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        use wp_color_management_surface_v1::{Error, Request};
        let info = match request {
            Request::SetImageDescription {
                image_description,
                render_intent,
            } => {
                if render_intent != WEnum::Value(RenderIntent::Perceptual) {
                    resource.post_error(Error::RenderIntent, "only perceptual");
                    return;
                }
                match image_description.data::<Picture>() {
                    Some(p) => Some(p.info),
                    None => {
                        resource.post_error(Error::ImageDescription, "not a description");
                        return;
                    }
                }
            }
            Request::UnsetImageDescription => None,
            _ => return,
        };
        match surface.upgrade() {
            Ok(surface) => with_states(&surface, |s| {
                s.cached_state.get::<Colour>().pending().0 = info;
            }),
            Err(_) => resource.post_error(Error::Inert, "the surface is gone"),
        }
    }

    fn destroyed(
        _: &mut Self,
        _: smithay::reexports::wayland_server::backend::ClientId,
        _: &WpColorManagementSurfaceV1,
        surface: &Weak<WlSurface>,
    ) {
        // Destroying the object takes the description away, at the next commit.
        if let Ok(surface) = surface.upgrade() {
            with_states(&surface, |s| {
                s.cached_state.get::<Colour>().pending().0 = None;
                if let Some(t) = s.data_map.get::<Taken>() {
                    t.0.store(false, Ordering::Relaxed);
                }
            });
        }
    }
}

impl Dispatch<WpImageDescriptionCreatorParamsV1, Mutex<Params>> for Nexus {
    fn request(
        _: &mut Self,
        _: &Client,
        resource: &WpImageDescriptionCreatorParamsV1,
        request: wp_image_description_creator_params_v1::Request,
        params: &Mutex<Params>,
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        use wp_image_description_creator_params_v1::{Error, Request};
        let mut p = params.lock().unwrap_or_else(|e| e.into_inner());
        let error = |code, why: &str| resource.post_error(code, why.to_owned());
        match request {
            Request::Create { image_description } => match built(&p) {
                Ok(info) => describe(data_init, image_description, info, false),
                Err((code, why)) => {
                    error(code, why);
                    // The object must still exist for the server's books.
                    describe(data_init, image_description, Info::SDR, false);
                }
            },
            Request::SetTfNamed { tf } => {
                let tf = match tf {
                    WEnum::Value(TransferFunction::Srgb) => Tf::Srgb,
                    WEnum::Value(TransferFunction::Gamma22 | TransferFunction::Bt1886) => {
                        Tf::Gamma22
                    }
                    WEnum::Value(TransferFunction::St2084Pq) => Tf::Pq,
                    WEnum::Value(TransferFunction::ExtLinear) => Tf::ExtLinear,
                    _ => return error(Error::InvalidTf, "this curve is not supported"),
                };
                if p.tf.replace(tf).is_some() {
                    error(Error::AlreadySet, "the curve is set already");
                }
            }
            Request::SetPrimariesNamed { primaries } => {
                let named = match primaries {
                    WEnum::Value(NamedPrimaries::Srgb) => Primaries::Srgb,
                    WEnum::Value(NamedPrimaries::Bt2020) => Primaries::Bt2020,
                    WEnum::Value(NamedPrimaries::DisplayP3) => Primaries::DisplayP3,
                    _ => {
                        return error(Error::InvalidPrimariesNamed, "these are not supported");
                    }
                };
                if p.primaries.replace(named).is_some() {
                    error(Error::AlreadySet, "the primaries are set already");
                }
            }
            Request::SetLuminances {
                min_lum,
                max_lum,
                reference_lum,
            } => {
                let min = min_lum as f32 / 10_000.0;
                let (max, reference) = (max_lum as f32, reference_lum as f32);
                if max <= min || reference <= min {
                    error(Error::InvalidLuminance, "the luminances are out of order");
                } else if p.luminances.replace((min, max, reference)).is_some() {
                    error(Error::AlreadySet, "the luminances are set already");
                }
            }
            Request::SetMasteringDisplayPrimaries { .. } => {}
            Request::SetMasteringLuminance { min_lum, max_lum } => {
                if max_lum as f32 <= min_lum as f32 / 10_000.0 {
                    error(Error::InvalidLuminance, "the luminances are out of order");
                } else if p.mastering_max.replace(max_lum as f32).is_some() {
                    error(Error::AlreadySet, "the luminance is set already");
                }
            }
            Request::SetMaxCll { max_cll } => {
                if p.max_cll.replace(max_cll as f32).is_some() {
                    error(Error::AlreadySet, "max_cll is set already");
                }
            }
            Request::SetMaxFall { .. } => {
                if std::mem::replace(&mut p.max_fall, true) {
                    error(Error::AlreadySet, "max_fall is set already");
                }
            }
            Request::SetTfPower { .. } | Request::SetPrimaries { .. } => {
                error(Error::UnsupportedFeature, "only named curves and primaries");
            }
            _ => {}
        }
    }
}

/// The description the parameters make.
fn built(
    p: &Params,
) -> Result<Info, (wp_image_description_creator_params_v1::Error, &'static str)> {
    use wp_image_description_creator_params_v1::Error;
    let (Some(tf), Some(primaries)) = (p.tf, p.primaries) else {
        return Err((Error::IncompleteSet, "a curve and primaries are needed"));
    };
    let (min, max, reference) = p.luminances.unwrap_or(match tf {
        Tf::Pq => (0.005, super::color::PQ_PEAK, 203.0),
        _ => (0.2, 80.0, 80.0),
    });
    let hdr = tf == Tf::Pq;
    let reaches = p.max_cll.filter(|c| *c > 0.0).or(p.mastering_max);
    Ok(Info {
        source: Source {
            tf,
            primaries,
            yuv: false,
        },
        min,
        max: if tf == Tf::Pq {
            min + super::color::PQ_PEAK
        } else {
            max
        },
        reference,
        target_max: reaches
            .unwrap_or(if hdr { 1000.0 } else { max })
            .min(super::color::PQ_PEAK),
    })
}

impl Dispatch<WpImageDescriptionV1, Picture> for Nexus {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &WpImageDescriptionV1,
        request: wp_image_description_v1::Request,
        picture: &Picture,
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let wp_image_description_v1::Request::GetInformation { information } = request {
            let object = data_init.init(information, ());
            if picture.ask {
                // Sent after this request returns: the last event destroys the object, which
                // the Wayland library cannot take from inside the request that made it.
                let info = picture.info;
                state.handle.insert_idle(move |_| send_info(&object, &info));
            } else {
                resource.post_error(
                    wp_image_description_v1::Error::NoInformation,
                    "only the screen's descriptions can be read",
                );
            }
        }
    }
}

impl Dispatch<WpImageDescriptionInfoV1, ()> for Nexus {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WpImageDescriptionInfoV1,
        _: <WpImageDescriptionInfoV1 as Resource>::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptions_are_completed_and_told_apart() {
        assert!(built(&Params::default()).is_err());
        let mut p = Params {
            tf: Some(Tf::Pq),
            primaries: Some(Primaries::Bt2020),
            ..Params::default()
        };
        let pq = built(&p).unwrap();
        assert_eq!((pq.reference, pq.target_max), (203.0, 1000.0));
        assert_eq!(pq.described().map(|d| d.max_nits), Some(1000.0));
        p.max_cll = Some(400.0);
        assert_eq!(built(&p).unwrap().target_max, 400.0);
        assert_ne!(built(&p).unwrap().identity(), pq.identity());
        assert!(Info::SDR.described().is_none());
        assert_ne!(Info::SDR.identity(), 0);
    }
}
