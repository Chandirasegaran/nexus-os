//! What the kernel says about memory. All of it is readable by anybody.

/// One look. Sizes in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Reading {
    pub total: u64,
    pub available: u64,
    pub swap_total: u64,
    pub swap_free: u64,
    /// Microseconds in which every task waited for memory, since the start.
    pub stalled_us: u64,
    /// Programs the kernel ended for lack of memory, since the start.
    pub kills: u64,
}

impl Reading {
    /// Memory and swap that can still be had.
    pub fn room(&self) -> u64 {
        self.available.saturating_add(self.swap_free)
    }
}

/// The value after `name` at the start of a line.
fn field(text: &str, name: &str) -> Option<u64> {
    text.lines()
        .find_map(|l| l.strip_prefix(name))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|v| v.parse().ok())
}

/// `None` without the two lines everything hangs on.
pub fn parse(meminfo: &str, pressure: &str, vmstat: &str) -> Option<Reading> {
    let bytes = |name| field(meminfo, name).map(|kb| kb.saturating_mul(1024));
    Some(Reading {
        total: bytes("MemTotal:")?,
        available: bytes("MemAvailable:")?,
        swap_total: bytes("SwapTotal:").unwrap_or(0),
        swap_free: bytes("SwapFree:").unwrap_or(0),
        stalled_us: pressure
            .lines()
            .find_map(|l| l.strip_prefix("full "))
            .and_then(|l| l.rsplit_once("total="))
            .and_then(|(_, v)| v.trim().parse().ok())
            .unwrap_or(0),
        kills: field(vmstat, "oom_kill ").unwrap_or(0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_kernels_files() {
        let r = parse(
            "MemTotal:  2048 kB\nMemFree: 1 kB\nMemAvailable:  1024 kB\nSwapTotal: 100 kB\nSwapFree:  50 kB\n",
            "some avg10=1.00 avg60=0.00 avg300=0.00 total=900\nfull avg10=0.50 avg60=0.00 avg300=0.00 total=700\n",
            "nr_free_pages 3\noom_kill 2\n",
        )
        .unwrap();
        assert_eq!(
            (r.total, r.available, r.swap_total, r.swap_free),
            (2048 << 10, 1024 << 10, 100 << 10, 50 << 10)
        );
        assert_eq!((r.stalled_us, r.kills), (700, 2));
        assert_eq!(r.room(), 1074 << 10);
        assert_eq!(parse("MemTotal: 1 kB\n", "", ""), None);
    }
}
