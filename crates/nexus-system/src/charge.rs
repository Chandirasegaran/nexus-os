//! The battery's charge limit (80 %), through whichever switch the laptop's
//! driver has. `power` reads it; only the root helper writes it, to fixed paths
//! with fixed values.

use std::path::{Path, PathBuf};

/// Where the choice is kept, to be set again after a restart.
pub const SAVED: &str = "/var/lib/nexus/power/charge-limit";

enum Switch {
    /// Takes a percentage.
    Threshold(PathBuf),
    /// Lenovo's IdeaPad and Yoga: 1 holds the battery near 80 % (60 % on old
    /// models), 0 charges fully.
    Conservation(PathBuf),
}

fn children(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut all: Vec<(String, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let e = e.ok()?;
            Some((e.file_name().into_string().ok()?, e.path()))
        })
        .collect();
    all.sort();
    all
}

/// The batteries' own threshold where there is one, else Lenovo's switch.
fn switches(sys: &Path) -> Vec<Switch> {
    let thresholds: Vec<Switch> = children(&sys.join("class/power_supply"))
        .into_iter()
        .filter(|(name, _)| name.starts_with("BAT"))
        .map(|(_, p)| p.join("charge_control_end_threshold"))
        .filter(|f| f.exists())
        .map(Switch::Threshold)
        .collect();
    if !thresholds.is_empty() {
        return thresholds;
    }
    children(&sys.join("bus/platform/drivers/ideapad_acpi"))
        .into_iter()
        .map(|(_, p)| p.join("conservation_mode"))
        .filter(|f| f.exists())
        .map(Switch::Conservation)
        .collect()
}

/// Where charging stops now; `None` when the hardware cannot be told.
pub fn read(sys: &Path) -> Option<u8> {
    let number = |f: &Path| -> Option<u8> { std::fs::read_to_string(f).ok()?.trim().parse().ok() };
    switches(sys).iter().find_map(|s| match s {
        Switch::Threshold(f) => number(f),
        Switch::Conservation(f) => number(f).map(|on| if on == 1 { 80 } else { 100 }),
    })
}

/// Stop at 80 %, or charge fully. Nothing else can be asked for.
pub fn write(sys: &Path, percent: u8) -> Result<(), String> {
    if percent != 80 && percent != 100 {
        return Err("80 or 100".into());
    }
    let all = switches(sys);
    if all.is_empty() {
        return Err("this battery has no charge limit".into());
    }
    for switch in all {
        let (file, value) = match switch {
            Switch::Threshold(f) => (f, percent.to_string()),
            Switch::Conservation(f) => (f, u8::from(percent == 80).to_string()),
        };
        std::fs::write(file, value).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Remember an 80 % limit; full charging is what the hardware starts with.
pub fn save(saved: &Path, percent: u8) -> Result<(), String> {
    let done = if percent == 80 {
        saved
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(saved, "80\n"))
    } else {
        std::fs::remove_file(saved).or_else(|e| match e.kind() {
            std::io::ErrorKind::NotFound => Ok(()),
            _ => Err(e),
        })
    };
    done.map_err(|e| format!("the choice cannot be kept: {e}"))
}

/// Set the limit again if it was chosen, after a start.
pub fn restore(sys: &Path, saved: &Path) -> Result<(), String> {
    match std::fs::read_to_string(saved) {
        // Only the one value we save is believed.
        Ok(text) if text.trim() == "80" && !switches(sys).is_empty() => write(sys, 80),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nx-charge-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_threshold_is_set_and_comes_back_after_a_restart() {
        let root = temp("threshold");
        let battery = root.join("class/power_supply/BAT0");
        std::fs::create_dir_all(&battery).unwrap();
        let file = battery.join("charge_control_end_threshold");
        std::fs::write(&file, "100").unwrap();
        let saved = root.join("state/charge-limit");
        assert_eq!(read(&root), Some(100));
        write(&root, 80).unwrap();
        save(&saved, 80).unwrap();
        assert_eq!(read(&root), Some(80));
        std::fs::write(&file, "100").unwrap();
        restore(&root, &saved).unwrap();
        assert_eq!(read(&root), Some(80));
        assert!(write(&root, 50).is_err());
        save(&saved, 100).unwrap();
        save(&saved, 100).unwrap();
        std::fs::write(&file, "100").unwrap();
        restore(&root, &saved).unwrap();
        assert_eq!(read(&root), Some(100));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn lenovo_conservation_mode_counts_as_80() {
        let root = temp("ideapad");
        assert_eq!(read(&root), None);
        assert!(write(&root, 80).is_err());
        let device = root.join("bus/platform/drivers/ideapad_acpi/VPC2004:00");
        std::fs::create_dir_all(&device).unwrap();
        let file = device.join("conservation_mode");
        std::fs::write(&file, "0").unwrap();
        assert_eq!(read(&root), Some(100));
        write(&root, 80).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "1");
        assert_eq!(read(&root), Some(80));
        write(&root, 100).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "0");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_battery_that_comes_late_still_gets_the_limit() {
        let root = temp("late");
        let saved = root.join("state/charge-limit");
        save(&saved, 80).unwrap();
        // At start-up the driver is not there yet: nothing to do, no error.
        restore(&root, &saved).unwrap();
        let battery = root.join("class/power_supply/BAT1");
        std::fs::create_dir_all(&battery).unwrap();
        std::fs::write(battery.join("charge_control_end_threshold"), "100").unwrap();
        // What udev runs when it appears.
        restore(&root, &saved).unwrap();
        assert_eq!(read(&root), Some(80));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn udev_and_not_a_wait_brings_the_limit_to_late_hardware() {
        let distro = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../distro/overlay");
        let read = |p: &str| std::fs::read_to_string(distro.join(p)).unwrap();
        let rules = read("usr/lib/udev/rules.d/75-nexus-charge.rules");
        for appears in [
            r#"ACTION=="add", SUBSYSTEM=="power_supply""#,
            r#"ACTION=="bind", SUBSYSTEM=="platform""#,
        ] {
            let rule = rules.lines().find(|l| l.starts_with(appears)).unwrap();
            assert!(rule.ends_with(r#"nexus-system-helper apply-charge""#));
        }
        assert!(!read("etc/systemd/system/nexus-charge.service").contains("udev-settle"));
    }
}
