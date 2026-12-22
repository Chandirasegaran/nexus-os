use nexus_drivers::resolve_packages;
use nexus_installer::{plan_dual_boot, Partition, PartitionFs, WizardStep};
use shell_core::OS_NAME;

fn main() {
    let disk = vec![
        Partition { id: "/dev/nvme0n1p1".into(), fs: PartitionFs::Fat32Esp, size_gib: 1, used_gib: 1, label: "ESP".into() },
        Partition { id: "/dev/nvme0n1p3".into(), fs: PartitionFs::Ntfs, size_gib: 512, used_gib: 160, label: "Windows".into() },
    ];
    let plan = plan_dual_boot(&disk, 128, true).expect("valid dual-boot plan");
    let drv = resolve_packages(&["pci:v00001002d0000744C", "usb:v04F3p0C4B"], "AuthenticAMD");
    println!(
        "{OS_NAME} Installer (dry-run) — steps={}, ESP={}, win->{}GiB, nexus={}GiB (LUKS2={}), drivers={:?}",
        WizardStep::ORDER.len(),
        plan.reuse_esp,
        plan.windows_new_size_gib,
        plan.nexus_root_size_gib,
        plan.luks2_encrypted,
        drv
    );
}
