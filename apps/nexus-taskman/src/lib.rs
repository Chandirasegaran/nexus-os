//! Linux `/proc` parser & Task Manager data engine (`nexus-taskman`).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuTimes {
    pub idle: u64,
    pub total: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemInfo {
    pub total_kb: u64,
    pub available_kb: u64,
}

impl MemInfo {
    pub fn used_kb(&self) -> u64 {
        self.total_kb.saturating_sub(self.available_kb)
    }

    pub fn used_pct(&self) -> f64 {
        if self.total_kb == 0 { return 0.0; }
        (self.used_kb() as f64 / self.total_kb as f64) * 100.0
    }
}

pub fn parse_proc_stat_cpu(content: &str) -> Option<CpuTimes> {
    let line = content.lines().find(|l| l.starts_with("cpu "))?;
    let vals: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .filter_map(|s| s.parse().ok())
        .collect();
    if vals.len() < 4 {
        return None;
    }
    let idle = vals[3].saturating_add(vals.get(4).copied().unwrap_or(0));
    let total: u64 = vals.iter().copied().sum();
    Some(CpuTimes { idle, total })
}

pub fn cpu_usage_pct(prev: CpuTimes, curr: CpuTimes) -> f64 {
    let total_delta = curr.total.saturating_sub(prev.total);
    let idle_delta = curr.idle.saturating_sub(prev.idle);
    if total_delta == 0 {
        return 0.0;
    }
    let busy = total_delta.saturating_sub(idle_delta);
    ((busy as f64 / total_delta as f64) * 100.0).clamp(0.0, 100.0)
}

pub fn parse_meminfo(content: &str) -> MemInfo {
    let mut total_kb = 0;
    let mut available_kb = 0;
    for line in content.lines() {
        let mut parts = line.split_whitespace();
        let Some(key) = parts.next() else { continue; };
        let Some(val) = parts.next().and_then(|s| s.parse::<u64>().ok()) else { continue; };
        match key {
            "MemTotal:" => total_kb = val,
            "MemAvailable:" => available_kb = val,
            _ => {}
        }
    }
    MemInfo { total_kb, available_kb }
}

pub fn parse_uptime_secs(content: &str) -> Option<f64> {
    content.split_whitespace().next()?.parse().ok()
}

pub fn format_uptime(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    format!("{h}h {m:02}m {s:02}s")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_proc_stat_and_computes_delta() {
        let s1 = "cpu  100 0 50 850 0 0 0 0\n";
        let s2 = "cpu  150 0 100 900 0 0 0 0\n";
        let c1 = parse_proc_stat_cpu(s1).unwrap();
        let c2 = parse_proc_stat_cpu(s2).unwrap();
        assert!((cpu_usage_pct(c1, c2) - 66.6666).abs() < 0.01);
        assert_eq!(cpu_usage_pct(c1, c1), 0.0); // zero delta edge case
        assert!(parse_proc_stat_cpu("bad line").is_none());
    }

    #[test]
    fn parses_meminfo_and_handles_zero_total() {
        let mem = parse_meminfo("MemTotal:       8192000 kB\nMemAvailable:   6144000 kB\n");
        assert_eq!(mem.used_kb(), 2048000);
        assert!((mem.used_pct() - 25.0).abs() < 0.01);
        assert_eq!(MemInfo { total_kb: 0, available_kb: 0 }.used_pct(), 0.0);
    }

    #[test]
    fn live_proc_smoke_test() {
        if let Ok(m) = std::fs::read_to_string("/proc/meminfo") {
            let info = parse_meminfo(&m);
            assert!(info.total_kb > 0);
        }
        assert_eq!(format_uptime(0), "0h 00m 00s");
        assert_eq!(format_uptime(3661), "1h 01m 01s");
        assert_eq!(parse_uptime_secs("123.45 67.89\n"), Some(123.45));
        assert_eq!(parse_uptime_secs(""), None);
        assert_eq!(parse_uptime_secs("nope"), None);
    }

    #[test]
    fn handles_malformed_and_regressed_proc_data() {
        assert!(parse_proc_stat_cpu("cpu0 1 2 3 4\n").is_none());
        assert!(parse_proc_stat_cpu("cpu  10 20 30\n").is_none());
        let prev = CpuTimes { idle: 500, total: 1000 };
        let curr = CpuTimes { idle: 400, total: 900 }; // counter regression
        assert_eq!(cpu_usage_pct(prev, curr), 0.0);
        let mem = MemInfo { total_kb: 100, available_kb: 200 };
        assert_eq!(mem.used_kb(), 0);
    }
}
