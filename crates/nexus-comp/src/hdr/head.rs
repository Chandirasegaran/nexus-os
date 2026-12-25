//! What one lit monitor on the graphics card was told about colour, and
//! changing it. With HDR off a monitor is left exactly as it is.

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
    /// Whether HDR was last sent; `None` before the first look.
    sent: Option<bool>,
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
        let left = || self.props.sends_hdr(device, connector);
        if !touches(self.sent, hdr, left) {
            self.sent = Some(hdr);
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
        let ten = pictures(surface, allocator.clone(), hdr);
        let data = hdr.then(|| kms::metadata(monitor));
        let result = if hdr && !ten {
            Err("the graphics chip has no ten-bit picture".to_owned())
        } else {
            self.props.send(device, connector, data.as_ref())
        };
        match result {
            Ok(()) => {
                tracing::info!(hdr, "screen colour");
                self.sent = Some(hdr);
                Ok(true)
            }
            Err(err) => {
                pictures(surface, allocator, false);
                if let Err(err) = self.props.send(device, connector, None) {
                    tracing::warn!("cannot put the screen back to SDR: {err}");
                }
                // Not tried again until something changes.
                self.sent = Some(false);
                if hdr { Err(err) } else { Ok(true) }
            }
        }
    }

    /// Whether the monitor was brought away from how it started.
    pub fn changed(&self) -> bool {
        self.sent == Some(true)
    }

    /// Frames do not get through: back to the buffers it started with and SDR,
    /// and no further try until something changes.
    pub fn give_up(
        &mut self,
        device: &DrmDevice,
        connector: connector::Handle,
        surface: &Surface,
        allocator: GbmAllocator<DrmDeviceFd>,
    ) {
        let (code, modifiers) = self.eight.clone();
        if let Err(err) = surface.with_compositor(|c| c.set_format(allocator, code, modifiers)) {
            tracing::warn!("cannot go back to 8 bits: {err}");
        }
        if let Err(err) = self.props.send(device, connector, None) {
            tracing::warn!("cannot put the screen back to SDR: {err}");
        }
        self.sent = self.sent.map(|_| false);
    }

    /// Back to SDR metadata and colour space, for the next user of the screen.
    pub fn restore(&mut self, device: &DrmDevice, connector: connector::Handle) {
        if self.sent == Some(true) {
            if let Err(err) = self.props.send(device, connector, None) {
                tracing::warn!("cannot restore SDR: {err}");
            }
            self.sent = None;
        }
    }
}

/// Whether the monitor has to be told anything. With HDR off and none ever
/// sent, it has only if someone else left it in HDR.
fn touches(sent: Option<bool>, hdr: bool, left_in_hdr: impl FnOnce() -> bool) -> bool {
    match sent {
        Some(sent) => sent != hdr,
        None => hdr || left_in_hdr(),
    }
}

#[cfg(test)]
mod tests {
    use super::touches;

    #[test]
    fn a_monitor_with_hdr_off_is_never_touched() {
        assert!(!touches(None, false, || false));
        assert!(!touches(Some(false), false, || panic!("not asked")));
        // Only to switch HDR on, off again, or to clear what was left behind.
        assert!(touches(None, true, || false));
        assert!(touches(Some(false), true, || false));
        assert!(touches(Some(true), false, || false));
        assert!(touches(None, false, || true));
        assert!(!touches(Some(true), true, || false));
    }
}
