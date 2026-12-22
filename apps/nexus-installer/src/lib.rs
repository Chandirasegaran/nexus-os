//! Ubuntu-style dual-boot installer engine (`nexus-installer`).

pub const MIN_WINDOWS_FREE_GIB: u64 = 20;
pub const MIN_NEXUS_GIB: u64 = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WizardStep {
    Welcome,
    Accessibility,
    Keyboard,
    Network,
    TryOrInstall,
    HardwareDrivers,
    Partitioning,
    UserAndBiometrics,
    Summary,
    Installing,
    Done,
}

impl WizardStep {
    pub const ORDER: &'static [Self] = &[
        Self::Welcome,
        Self::Accessibility,
        Self::Keyboard,
        Self::Network,
        Self::TryOrInstall,
        Self::HardwareDrivers,
        Self::Partitioning,
        Self::UserAndBiometrics,
        Self::Summary,
        Self::Installing,
        Self::Done,
    ];

    pub fn next(self) -> Self {
        let idx = Self::ORDER.iter().position(|s| *s == self).unwrap_or(0);
        Self::ORDER.get(idx + 1).copied().unwrap_or(Self::Done)
    }

    pub fn prev(self) -> Self {
        let idx = Self::ORDER.iter().position(|s| *s == self).unwrap_or(0);
        if idx == 0 || matches!(self, Self::Installing | Self::Done) {
            self
        } else {
            Self::ORDER[idx - 1]
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PartitionFs {
    Fat32Esp,
    Ntfs,
    Ext4,
    Btrfs,
    Swap,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Partition {
    pub id: String,
    pub fs: PartitionFs,
    pub size_gib: u64,
    pub used_gib: u64,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DualBootPlan {
    pub reuse_esp: String,
    pub windows_id: String,
    pub windows_new_size_gib: u64,
    pub nexus_root_size_gib: u64,
    pub luks2_encrypted: bool,
    pub wipe_esp: bool,
}

pub fn is_safe_dev_path(id: &str) -> bool {
    id.starts_with("/dev/")
        && id.len() > 5
        && !id.ends_with('/')
        && !id.contains("//")
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'/' || b == b'_' || b == b'-')
}

/// Safely computes a dual-boot layout reusing the existing EFI System Partition.
pub fn plan_dual_boot(
    parts: &[Partition],
    nexus_requested_gib: u64,
    luks2_encrypted: bool,
) -> Result<DualBootPlan, &'static str> {
    let esp = parts
        .iter()
        .find(|p| p.fs == PartitionFs::Fat32Esp)
        .ok_or("no EFI System Partition found for dual boot")?;
    let win = parts
        .iter()
        .find(|p| p.fs == PartitionFs::Ntfs)
        .ok_or("no existing Windows NTFS partition detected")?;

    if !is_safe_dev_path(&esp.id) || !is_safe_dev_path(&win.id) {
        return Err("invalid device path");
    }

    if nexus_requested_gib < MIN_NEXUS_GIB {
        return Err("NexusOS requires at least 24 GiB");
    }
    let min_win = win.used_gib.saturating_add(MIN_WINDOWS_FREE_GIB);
    let max_shrink = win.size_gib.saturating_sub(min_win);
    if nexus_requested_gib > max_shrink {
        return Err("insufficient free space on Windows partition for dual boot");
    }

    Ok(DualBootPlan {
        reuse_esp: esp.id.clone(),
        windows_id: win.id.clone(),
        windows_new_size_gib: win.size_gib - nexus_requested_gib,
        nexus_root_size_gib: nexus_requested_gib,
        luks2_encrypted,
        wipe_esp: false, // NEVER wipe existing ESP during dual boot
    })
}

/// Generates `/etc/default/grub` enabling `os-prober` so Windows Boot Manager appears alongside NexusOS.
pub fn grub_default_config(timeout_secs: u8) -> String {
    format!(
        "GRUB_DEFAULT=0\n\
GRUB_TIMEOUT_STYLE=menu\n\
GRUB_TIMEOUT={timeout_secs}\n\
GRUB_DISTRIBUTOR=\"NexusOS\"\n\
GRUB_CMDLINE_LINUX_DEFAULT=\"quiet splash\"\n\
GRUB_DISABLE_OS_PROBER=false\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_win_disk() -> Vec<Partition> {
        vec![
            Partition { id: "/dev/nvme0n1p1".into(), fs: PartitionFs::Fat32Esp, size_gib: 1, used_gib: 1, label: "ESP".into() },
            Partition { id: "/dev/nvme0n1p3".into(), fs: PartitionFs::Ntfs, size_gib: 500, used_gib: 180, label: "Windows".into() },
        ]
    }

    #[test]
    fn dual_boot_plan_reuses_esp_and_never_wipes() {
        let plan = plan_dual_boot(&sample_win_disk(), 120, true).unwrap();
        assert_eq!(plan.reuse_esp, "/dev/nvme0n1p1");
        assert_eq!(plan.windows_new_size_gib, 380);
        assert_eq!(plan.nexus_root_size_gib, 120);
        assert!(plan.luks2_encrypted);
        assert!(!plan.wipe_esp);
    }

    #[test]
    fn dual_boot_rejects_unsafe_layouts() {
        let no_esp = vec![Partition { id: "/dev/sda1".into(), fs: PartitionFs::Ntfs, size_gib: 500, used_gib: 100, label: "W".into() }];
        assert!(plan_dual_boot(&no_esp, 60, false).is_err());
        let no_win = vec![Partition { id: "/dev/sda1".into(), fs: PartitionFs::Fat32Esp, size_gib: 1, used_gib: 1, label: "E".into() }];
        assert!(plan_dual_boot(&no_win, 60, false).is_err());
        assert!(plan_dual_boot(&sample_win_disk(), 10, false).is_err()); // below 24 GiB
        assert!(plan_dual_boot(&sample_win_disk(), 400, false).is_err()); // leaves Windows too full
        // Exact boundary: 500 - (180 + 20) = 300 GiB allowed, 301 rejected
        assert!(plan_dual_boot(&sample_win_disk(), 300, false).is_ok());
        assert!(plan_dual_boot(&sample_win_disk(), 301, false).is_err());
    }

    #[test]
    fn wizard_navigation_and_grub_os_prober() {
        assert_eq!(WizardStep::Welcome.prev(), WizardStep::Welcome);
        assert_eq!(WizardStep::Welcome.next(), WizardStep::Accessibility);
        assert_eq!(WizardStep::Installing.prev(), WizardStep::Installing);
        assert_eq!(WizardStep::Done.prev(), WizardStep::Done);
        assert_eq!(WizardStep::Done.next(), WizardStep::Done);
        let grub = grub_default_config(5);
        assert!(grub.contains("GRUB_DISABLE_OS_PROBER=false"));
        assert!(grub.contains("GRUB_DISTRIBUTOR=\"NexusOS\""));
    }

    #[test]
    fn security_rejects_injected_device_paths() {
        assert!(!is_safe_dev_path("/dev/"));
        assert!(!is_safe_dev_path("/dev///"));
        assert!(!is_safe_dev_path("/dev/sda/"));
        assert!(!is_safe_dev_path("/dev/sda;rm -rf /"));
        assert!(!is_safe_dev_path("../etc/shadow"));
        assert!(is_safe_dev_path("/dev/nvme0n1p1"));
        let bad = vec![
            Partition { id: "/dev/sda;evil".into(), fs: PartitionFs::Fat32Esp, size_gib: 1, used_gib: 1, label: "E".into() },
            Partition { id: "/dev/sda2".into(), fs: PartitionFs::Ntfs, size_gib: 500, used_gib: 100, label: "W".into() },
        ];
        assert_eq!(plan_dual_boot(&bad, 64, false), Err("invalid device path"));
    }
}
