//! Telling the monitor: the connector properties `HDR_OUTPUT_METADATA`,
//! `Colorspace` and `max bpc`. Each change is tried with a test-only commit
//! first. Other properties are left to Smithay, which never touches these.

use super::{color::Primaries, edid};
use smithay::{
    backend::drm::DrmDevice,
    reexports::drm::control::{
        AtomicCommitFlags, Device as _, atomic::AtomicModeReq, connector, property,
    },
};

/// `struct hdr_output_metadata` of the kernel, static metadata type 1.
pub type Metadata = [u8; 32];

/// What the monitor is told about the picture we send: that it was made for a
/// screen like itself, so that it changes as little as it can.
pub fn metadata(monitor: &edid::Colour) -> Metadata {
    let chroma = monitor.chroma.unwrap_or_else(|| Primaries::Bt2020.chroma());
    let max = monitor.max_nits.unwrap_or(1000);
    let average = monitor.max_average_nits.unwrap_or(max.min(400));
    let mut out = [0; 32];
    // Four bytes of metadata type 0, then the infoframe: PQ, static type 1.
    out[4] = 2;
    let mut at = 6;
    let mut put = |v: u16| {
        out[at..at + 2].copy_from_slice(&v.to_ne_bytes());
        at += 2;
    };
    // Primaries and white point in steps of 0.00002.
    for [x, y] in chroma {
        put((x * 50_000.0).round() as u16);
        put((y * 50_000.0).round() as u16);
    }
    put(max);
    // Darkest, in steps of 0.0001 nits.
    put((monitor.min_nits.unwrap_or(0.005) * 10_000.0)
        .round()
        .clamp(1.0, 65_535.0) as u16);
    put(max);
    put(average);
    out
}

/// The connector's properties that HDR and deep colour need.
#[derive(Debug, Default)]
pub struct Props {
    metadata: Option<property::Handle>,
    /// Handle, and the values for BT.2020 RGB and for the default.
    colorspace: Option<(property::Handle, u64, u64)>,
    /// Handle and highest value.
    max_bpc: Option<(property::Handle, u64)>,
    /// The value `max bpc` had when we first looked.
    first_bpc: u64,
}

impl Props {
    pub fn read(device: &DrmDevice, connector: connector::Handle) -> Self {
        let mut out = Self::default();
        let Ok(properties) = device.get_properties(connector) else {
            return out;
        };
        for (handle, value) in properties.iter() {
            let Ok(info) = device.get_property(*handle) else {
                continue;
            };
            match (info.name().to_bytes(), info.value_type()) {
                (b"HDR_OUTPUT_METADATA", _) => out.metadata = Some(*handle),
                (b"Colorspace", property::ValueType::Enum(values)) => {
                    let named = |name: &[u8]| {
                        let (raw, all) = values.values();
                        all.iter()
                            .position(|v| v.name().to_bytes() == name)
                            .and_then(|i| raw.get(i).copied())
                    };
                    out.colorspace = named(b"BT2020_RGB")
                        .zip(named(b"Default"))
                        .map(|(wide, default)| (*handle, wide, default));
                }
                (b"max bpc", property::ValueType::UnsignedRange(_, max)) => {
                    out.max_bpc = Some((*handle, max));
                    out.first_bpc = *value;
                }
                _ => {}
            }
        }
        out
    }

    pub fn card(&self, ten_bit: bool, float_target: bool) -> edid::Card {
        edid::Card {
            metadata: self.metadata.is_some(),
            colorspace: self.colorspace.is_some(),
            max_bpc: self.max_bpc.map_or(0, |(_, max)| max),
            ten_bit,
            float_target,
        }
    }

    /// The highest `max bpc`, 0 without the property.
    pub fn highest_bpc(&self) -> u64 {
        self.max_bpc.map_or(0, |(_, max)| max)
    }

    /// Whether the connector is set to send HDR, by us or by whoever had the
    /// screen before.
    pub fn sends_hdr(&self, device: &DrmDevice, connector: connector::Handle) -> bool {
        let Ok(properties) = device.get_properties(connector) else {
            return false;
        };
        properties.iter().any(|(handle, value)| {
            (Some(*handle) == self.metadata && *value != 0)
                || self
                    .colorspace
                    .is_some_and(|(h, _, default)| h == *handle && *value != default)
        })
    }

    /// Switch the connector to HDR (`Some` metadata) or SDR, with at least ten
    /// bits a colour when `deep`.
    pub fn send(
        &self,
        device: &DrmDevice,
        connector: connector::Handle,
        hdr: Option<&Metadata>,
        deep: bool,
    ) -> Result<(), String> {
        let blob = match hdr {
            Some(data) => Some(
                device
                    .create_property_blob(data)
                    .map_err(|err| format!("cannot make the HDR data: {err}"))?,
            ),
            None => None,
        };
        let mut req = AtomicModeReq::new();
        let mut any = false;
        let mut set = |property, value: property::Value<'_>| {
            req.add_property(connector, property, value);
            any = true;
        };
        if let Some(handle) = self.metadata {
            set(handle, blob.unwrap_or(property::Value::Blob(0)));
        }
        if let Some((handle, wide, default)) = self.colorspace {
            let value = if hdr.is_some() { wide } else { default };
            set(handle, property::Value::Unknown(value));
        }
        if let Some((handle, max)) = self.max_bpc {
            let want = if hdr.is_some() || deep {
                // Ten, or what it had if that was more.
                max.min(10).max(self.first_bpc.min(max))
            } else {
                self.first_bpc
            };
            set(handle, property::Value::UnsignedRange(want));
        }
        let flags = AtomicCommitFlags::ALLOW_MODESET;
        let result = if any {
            device
                .atomic_commit(flags | AtomicCommitFlags::TEST_ONLY, req.clone())
                .and_then(|()| device.atomic_commit(flags, req))
                .map_err(|err| format!("the screen did not take it: {err}"))
        } else {
            Ok(())
        };
        // The connector's state keeps its own hold on the blob.
        if let Some(property::Value::Blob(id)) = blob
            && let Err(err) = device.destroy_property_blob(id)
        {
            tracing::debug!("cannot free the HDR data: {err}");
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_is_laid_out_as_the_kernel_reads_it() {
        let monitor = edid::parse(&edid::tests::edid(&edid::tests::HDR));
        let m = metadata(&monitor);
        let at = |i: usize| u16::from_ne_bytes([m[i], m[i + 1]]);
        assert_eq!((&m[..4], m[4], m[5]), (&[0u8; 4][..], 2, 0));
        // Red x and white y.
        assert!((at(6).abs_diff(32_000)) < 100, "{}", at(6));
        assert!((at(20).abs_diff(16_450)) < 100, "{}", at(20));
        assert_eq!((at(22), at(26), at(28)), (400, 400, 200));
        assert_eq!(
            at(24),
            (monitor.min_nits.unwrap() * 10_000.0).round() as u16
        );
        assert_eq!(&m[30..], [0, 0]);
        // A monitor that says nothing gets BT.2020 and 1000 nits.
        let m = metadata(&edid::Colour::default());
        let at = |i: usize| u16::from_ne_bytes([m[i], m[i + 1]]);
        assert_eq!((at(6), at(8), at(22), at(28)), (35_400, 14_600, 1000, 400));
    }
}
