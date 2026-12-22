//! Selective hardware-matched driver & firmware resolver for NexusOS installer.
//! Scans PCI/USB modalias strings so target installs only pull required `.deb` packages.

use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Modalias {
    Pci { vendor: String, device: String },
    Usb { vendor: String, product: String },
}

pub fn parse_modalias(raw: &str) -> Option<Modalias> {
    let s = raw.trim().to_ascii_lowercase();
    if let Some(rest) = s.strip_prefix("pci:v") {
        // Format: pci:v0000VVVVd0000DDDD... (vendor IDs like NVIDIA 10de contain hex 'd'!)
        let vendor = rest.get(4..8)?;
        if rest.as_bytes().get(8) != Some(&b'd') {
            return None;
        }
        let device = rest.get(13..17)?;
        if !vendor.bytes().all(|b| b.is_ascii_hexdigit())
            || !device.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return None;
        }
        return Some(Modalias::Pci {
            vendor: vendor.to_string(),
            device: device.to_string(),
        });
    }
    if let Some(rest) = s.strip_prefix("usb:v") {
        // Format: usb:vVVVVpPPPP...
        let vendor = rest.get(0..4)?;
        if rest.as_bytes().get(4) != Some(&b'p') {
            return None;
        }
        let product = rest.get(5..9)?;
        if !vendor.bytes().all(|b| b.is_ascii_hexdigit())
            || !product.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return None;
        }
        return Some(Modalias::Usb {
            vendor: vendor.to_string(),
            product: product.to_string(),
        });
    }
    None
}

/// Resolves detected modalias strings + CPU vendor to minimal Debian packages.
pub fn resolve_packages(modaliases: &[&str], cpu_vendor: &str) -> Vec<&'static str> {
    let mut pkgs: BTreeSet<&'static str> = BTreeSet::new();
    match cpu_vendor.to_ascii_lowercase().as_str() {
        v if v.contains("intel") => { pkgs.insert("intel-microcode"); }
        v if v.contains("amd") => { pkgs.insert("amd64-microcode"); }
        _ => {}
    }

    for raw in modaliases {
        let Some(m) = parse_modalias(raw) else { continue; };
        match m {
            Modalias::Pci { vendor, .. } => match vendor.as_str() {
                "1002" => { pkgs.insert("firmware-amd-graphics"); pkgs.insert("mesa-vulkan-drivers"); }
                "8086" => { pkgs.insert("firmware-intel-graphics"); pkgs.insert("firmware-iwlwifi"); pkgs.insert("mesa-vulkan-drivers"); }
                "10de" => { pkgs.insert("nvidia-driver"); pkgs.insert("firmware-misc-nonfree"); }
                "10ec" => { pkgs.insert("firmware-realtek"); }
                "14c3" => { pkgs.insert("firmware-mediatek"); }
                "17cb" | "168c" => { pkgs.insert("firmware-atheros"); }
                _ => {}
            },
            Modalias::Usb { vendor, .. } => match vendor.as_str() {
                // Common fingerprint sensor vendors (Elan, Goodix, Synaptics)
                "04f3" | "27c6" | "06cb" => { pkgs.insert("fprintd"); pkgs.insert("libpam-fprintd"); }
                // Intel/Realtek BT dongles
                "8087" => { pkgs.insert("firmware-iwlwifi"); }
                "0bda" => { pkgs.insert("firmware-realtek"); }
                _ => {}
            },
        }
    }
    pkgs.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pci_and_usb_modaliases() {
        assert_eq!(
            parse_modalias("pci:v00001002d0000744Csv00001002"),
            Some(Modalias::Pci { vendor: "1002".into(), device: "744c".into() })
        );
        assert_eq!(
            parse_modalias("usb:v04F3p0C4Bd0100"),
            Some(Modalias::Usb { vendor: "04f3".into(), product: "0c4b".into() })
        );
        assert_eq!(parse_modalias("garbage"), None);
        assert_eq!(parse_modalias("pci:v0000ZZZZd0000744C"), None);
        assert_eq!(parse_modalias("pci:v0000d0000744C"), None);
        assert_eq!(parse_modalias("pci:v00001002d00"), None);
        assert_eq!(parse_modalias("usb:vZZZZp0C4B"), None);
        assert_eq!(parse_modalias("pci:v\u{00e9}\u{00e9}\u{00e9}\u{00e9}d0000744C"), None);
    }

    #[test]
    fn resolves_only_matched_drivers_and_dedups() {
        let list = [
            "pci:v00001002d0000744C",
            "pci:v00001002d0000744C", // dup
            "pci:v000010ECd00008168",
            "usb:v04F3p0C4B", // fingerprint reader
            "pci:v0000FFFFd00000001", // unknown ignored
        ];
        let pkgs = resolve_packages(&list, "AuthenticAMD");
        assert_eq!(
            pkgs,
            vec!["amd64-microcode", "firmware-amd-graphics", "firmware-realtek", "fprintd", "libpam-fprintd", "mesa-vulkan-drivers"]
        );
        assert!(!pkgs.contains(&"nvidia-driver"));
        assert!(!pkgs.contains(&"intel-microcode"));
    }

    #[test]
    fn resolves_intel_nvidia_and_empty_inputs() {
        assert!(resolve_packages(&[], "UnknownCPU").is_empty());
        let pkgs = resolve_packages(
            &["pci:v00008086d00004680", "pci:v000010DEd00002684", "pci:v000014C3d00007961", "usb:v0BDAp8771"],
            "GenuineIntel",
        );
        for expected in ["intel-microcode", "firmware-intel-graphics", "firmware-iwlwifi", "nvidia-driver", "firmware-mediatek", "firmware-realtek"] {
            assert!(pkgs.contains(&expected), "missing {expected}");
        }
    }
}
