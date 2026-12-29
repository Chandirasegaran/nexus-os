//! Updates of NexusOS and Debian, on top of the app service: checking the
//! sources, what is offered, the person's choices, history and notices. The
//! work that changes packages is `work`; see docs/upgrades.md.

mod automatic;
pub mod check;
pub mod choices;
pub mod history;
pub mod news;
pub mod notice;
pub mod offer;
pub mod origin;
pub mod tonight;

/// The package that is NexusOS itself.
pub const PACKAGE: &str = "nexusos";

/// What the desktop reads to draw the dot and "Update and restart": a file in
/// the person's runtime folder, gone at sign-out.
pub fn waiting_file() -> Option<std::path::PathBuf> {
    Some(std::path::PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("nexus-update"))
}

/// Tell the desktop whether an update waits.
pub fn say_waiting(waiting: bool) {
    let Some(path) = waiting_file() else { return };
    // Best-effort: without it there is no dot, and the page still says it.
    let _ = if waiting {
        crate::write_atomic(&path, b"")
    } else {
        crate::work::remove_if_exists(&path)
    };
}

/// Where the root side keeps what it learnt; anybody may read it.
pub fn state_dir() -> std::path::PathBuf {
    std::env::var_os("NEXUS_UPDATE_STATE")
        .map_or_else(|| crate::work::STATE.into(), std::path::PathBuf::from)
}

/// Compare two Debian versions of ours (digits and dots, `~` for a
/// pre-release). Enough for NexusOS's own numbers.
pub fn newer(a: &str, b: &str) -> bool {
    key(a) > key(b)
}

fn key(v: &str) -> (Vec<u64>, u8, u64) {
    let (main, pre) = v.split_once('~').map_or((v, None), |(a, b)| (a, Some(b)));
    let parts = main
        .split('.')
        .map(|p| p.parse().unwrap_or(0))
        .collect::<Vec<u64>>();
    // A pre-release comes before the release itself.
    let number = pre.map_or(0, |p| {
        p.trim_start_matches(|c: char| !c.is_ascii_digit())
            .parse()
            .unwrap_or(0)
    });
    (parts, u8::from(pre.is_none()), number)
}

/// Whether `new` only fixes what `old` has: the same first two numbers.
pub fn is_fix(old: &str, new: &str) -> bool {
    let two = |v: &str| v.split(['.', '~']).take(2).collect::<Vec<_>>().join(".");
    two(old) == two(new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(newer("0.1.1", "0.1.0"));
        assert!(newer("0.1.10", "0.1.9"));
        assert!(newer("0.2.0", "0.1.9"));
        assert!(newer("0.2.0", "0.2.0~rc1"));
        assert!(!newer("0.1.1", "0.1.1"));
        assert!(is_fix("0.1.0", "0.1.2"));
        assert!(!is_fix("0.1.2", "0.2.0"));
    }
}
