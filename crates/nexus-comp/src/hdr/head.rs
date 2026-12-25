//! What one lit monitor on the graphics card was told about colour, and
//! changing it: HDR, or ten bits a colour in SDR where the monitor has them.

use super::{edid, kms};
use smithay::{
    backend::{
        allocator::{Format, Fourcc, Modifier, format::FormatSet, gbm::GbmAllocator},
        drm::{DrmDevice, DrmDeviceFd, exporter::gbm::GbmFramebufferExporter, output::DrmOutput},
    },
    desktop::utils::OutputPresentationFeedback,
    reexports::drm::control::{connector, crtc},
};

type Surface = DrmOutput<
    GbmAllocator<DrmDeviceFd>,
    GbmFramebufferExporter<DrmDeviceFd>,
    OutputPresentationFeedback,
    DrmDeviceFd,
>;

const TEN_BIT: [Fourcc; 2] = [Fourcc::Xrgb2101010, Fourcc::Xbgr2101010];

#[derive(Debug)]
pub struct Head {
    props: kms::Props,
    /// The plane takes a ten-bit picture.
    ten_bit: bool,
    /// The buffers it started with.
    eight: (Fourcc, Vec<Modifier>),
    /// HDR and deep colour as last sent; `None` before the first look.
    sent: Option<(bool, bool)>,
}

impl Head {
    pub fn new(
        device: &DrmDevice,
        connector: connector::Handle,
        crtc: crtc::Handle,
        surface: &Surface,
    ) -> Self {
        let ten_bit = device.planes(&crtc).is_ok_and(|planes| {
            planes
                .primary
                .first()
                .is_some_and(|p| p.formats.iter().any(|f: &Format| TEN_BIT.contains(&f.code)))
        });
        Self {
            props: kms::Props::read(device, connector),
            ten_bit,
            eight: surface.with_compositor(|c| (c.format(), c.modifiers().to_vec())),
            sent: None,
        }
    }

    pub fn refusal(&self, monitor: &edid::Colour, can_float: bool) -> Option<&'static str> {
        edid::refusal(monitor, &self.props.card(self.ten_bit, can_float))
    }

    /// Whoever had the screen meanwhile may have changed what we sent.
    pub fn forget(&mut self) {
        self.sent = None;
    }

    /// Bring the monitor to HDR or SDR. `Ok(true)` if something was changed,
    /// `Err` only when HDR was wanted and is not to be had; the monitor is then
    /// in SDR. A monitor that needs nothing is not touched.
    #[allow(clippy::too_many_arguments)]
    pub fn set(
        &mut self,
        device: &DrmDevice,
        connector: connector::Handle,
        surface: &Surface,
        allocator: GbmAllocator<DrmDeviceFd>,
        formats: &FormatSet,
        monitor: &edid::Colour,
        hdr: bool,
    ) -> Result<bool, String> {
        let deep = monitor.deep && self.ten_bit && self.props.highest_bpc() >= 10;
        if self.sent == Some((hdr, deep)) {
            return Ok(false);
        }
        if self.sent.is_none() && !hdr && !deep && !self.props.sends_hdr(device, connector) {
            self.sent = Some((false, false));
            return Ok(false);
        }
        let pictures = |surface: &Surface, allocator, ten: bool| {
            if ten {
                TEN_BIT.iter().any(|code| {
                    let modifiers = formats
                        .iter()
                        .filter(|f| f.code == *code)
                        .map(|f| f.modifier)
                        .collect::<Vec<_>>();
                    surface
                        .with_compositor(|c| {
                            c.set_format(GbmAllocator::clone(&allocator), *code, modifiers)
                        })
                        .inspect_err(|err| tracing::debug!(?code, "ten bits refused: {err}"))
                        .is_ok()
                })
            } else {
                let (code, modifiers) = self.eight.clone();
                surface
                    .with_compositor(|c| c.set_format(allocator, code, modifiers))
                    .inspect_err(|err| tracing::warn!("cannot go back to 8 bits: {err}"))
                    .is_ok()
            }
        };
        let ten = pictures(surface, allocator.clone(), hdr || deep);
        let data = hdr.then(|| kms::metadata(monitor));
        let result = if hdr && !ten {
            Err("the graphics chip has no ten-bit picture".to_owned())
        } else {
            self.props
                .send(device, connector, data.as_ref(), deep && ten)
        };
        match result {
            Ok(()) => {
                tracing::info!(hdr, ten_bit = ten && (hdr || deep), "screen colour");
                self.sent = Some((hdr, deep));
                Ok(true)
            }
            Err(err) => {
                pictures(surface, allocator, false);
                if let Err(err) = self.props.send(device, connector, None, false) {
                    tracing::warn!("cannot put the screen back to SDR: {err}");
                }
                // Not tried again until something changes.
                self.sent = Some((false, deep));
                if hdr { Err(err) } else { Ok(true) }
            }
        }
    }

    /// Back to SDR metadata and colour space, for the next user of the screen.
    pub fn restore(&mut self, device: &DrmDevice, connector: connector::Handle) {
        if self.sent.is_some_and(|(hdr, _)| hdr) {
            if let Err(err) = self.props.send(device, connector, None, false) {
                tracing::warn!("cannot restore SDR: {err}");
            }
            self.sent = None;
        }
    }
}
