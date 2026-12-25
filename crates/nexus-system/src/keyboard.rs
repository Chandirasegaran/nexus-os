//! The keyboard backlight: its levels, `auto` where the driver has it, and the
//! changes the firmware makes by itself (Fn keys). Levels are set through
//! logind; only `auto` needs the root helper.

use std::{
    io::{Read, Seek},
    os::fd::AsRawFd,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Step {
    Up,
    Down,
    /// Off, each level, auto, off again.
    Cycle,
}

/// The first keyboard light: (name, folder).
pub fn find(sys: &Path) -> Option<(String, PathBuf)> {
    let mut all: Vec<(String, PathBuf)> = std::fs::read_dir(sys.join("class/leds"))
        .ok()?
        .filter_map(|e| {
            let e = e.ok()?;
            Some((e.file_name().into_string().ok()?, e.path()))
        })
        .filter(|(name, _)| name.ends_with("kbd_backlight"))
        .collect();
    all.sort();
    all.into_iter().next()
}

/// `Some` when the driver can dim and light by itself.
pub fn auto(led: &Path) -> Option<bool> {
    let text = std::fs::read_to_string(led.join("als_enabled")).ok()?;
    Some(text.trim() == "1")
}

/// Root only: hand the light to the driver, or take it back.
pub fn set_auto(sys: &Path, on: bool) -> Result<(), String> {
    let (_, led) = find(sys).ok_or("there is no keyboard light")?;
    let file = led.join("als_enabled");
    if !file.exists() {
        return Err("this keyboard light has no automatic mode".into());
    }
    std::fs::write(file, if on { "1" } else { "0" }).map_err(|e| e.to_string())
}

/// What a key leads to: `None` for auto, else the level.
pub fn next(step: Step, level: u32, max: u32, auto: Option<bool>) -> Option<u32> {
    let level = level.min(max);
    let in_auto = auto == Some(true);
    match step {
        Step::Up if in_auto => Some(1.min(max)),
        Step::Up => Some((level + 1).min(max)),
        Step::Down if in_auto => Some(0),
        Step::Down => Some(level.saturating_sub(1)),
        Step::Cycle if in_auto => Some(0),
        Step::Cycle if level < max => Some(level + 1),
        Step::Cycle if auto.is_some() => None,
        Step::Cycle => Some(0),
    }
}

/// As people say it: Off, Low, High, Auto.
pub fn name(level: u32, max: u32, auto: Option<bool>) -> String {
    match (level, max) {
        _ if auto == Some(true) => "Auto".into(),
        (0, _) => "Off".into(),
        (_, 1) => "On".into(),
        (1, 2) => "Low".into(),
        (2, 2) => "High".into(),
        _ => format!("{}%", (level * 100 + max / 2) / max.max(1)),
    }
}

/// Call `on` when the firmware changes the light. A thread that sleeps in
/// `poll` until then; it ends when `on` returns false.
pub fn watch(led: &Path, on: impl Fn() -> bool + Send + 'static) {
    let Ok(mut file) = std::fs::File::open(led.join("brightness_hw_changed")) else {
        return;
    };
    let spawned = std::thread::Builder::new()
        .name("nexus-kbdlight".into())
        .stack_size(64 * 1024)
        .spawn(move || {
            let mut text = [0u8; 16];
            loop {
                // Reading arms the next `poll`; before the first change it
                // fails with "no data", which arms it too.
                let _ = file.rewind();
                let _ = file.read(&mut text);
                let mut fds = libc::pollfd {
                    fd: file.as_raw_fd(),
                    events: libc::POLLPRI,
                    revents: 0,
                };
                // SAFETY: one descriptor that we own.
                let n = unsafe { libc::poll(&mut fds, 1, -1) };
                if n < 0 {
                    if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                        continue;
                    }
                    return;
                }
                // The light is gone (unplugged keyboard).
                if fds.revents & libc::POLLPRI == 0 || !on() {
                    return;
                }
            }
        });
    if let Err(e) = spawned {
        eprintln!("nexus-system: the keyboard light's own keys are not seen: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_steps_through_off_low_high_auto() {
        let cycle = |level, auto| next(Step::Cycle, level, 2, auto);
        assert_eq!(cycle(0, Some(false)), Some(1));
        assert_eq!(cycle(2, Some(false)), None);
        assert_eq!(cycle(2, Some(true)), Some(0));
        assert_eq!(cycle(2, None), Some(0));
        assert_eq!(next(Step::Up, 2, 2, None), Some(2));
        assert_eq!(next(Step::Down, 0, 2, None), Some(0));
        assert_eq!(name(1, 2, None), "Low");
        assert_eq!(name(2, 2, Some(false)), "High");
        assert_eq!(name(0, 2, Some(true)), "Auto");
        assert_eq!(name(1, 1, None), "On");
        assert_eq!(name(5, 10, None), "50%");
    }
}
