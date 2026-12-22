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
        let vendor = rest.get(4..8)?.to_string(); // skip leading 0000
        let d_pos = rest.find('d')?;
        let device = rest.get(d_pos + 5..d_pos + 9)?.to_string();
        return Some(Modalias::Pci { vendor, device });
    }
    if let Some(rest) = s.strip_prefix("usb:v") {
        let vendor = rest.get(0..4)?.to_string();
        let p_pos = rest.find('p')?;
        let product = rest.get(p_pos + 1..p_pos + 5)?.to_string();
        return Some(Modalias::Usb { vendor, product });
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
}
