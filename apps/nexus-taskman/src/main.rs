use nexus_taskman::{format_uptime, parse_meminfo, parse_uptime_secs};
use shell_core::OS_NAME;

fn main() {
    let mem = std::fs::read_to_string("/proc/meminfo")
        .map(|s| parse_meminfo(&s))
        .unwrap_or(nexus_taskman::MemInfo { total_kb: 0, available_kb: 0 });
    let up = std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| parse_uptime_secs(&s))
        .unwrap_or(0.0) as u64;
    println!(
        "{OS_NAME} Task Manager — RAM {:.1}% used, uptime {}",
        mem.used_pct(),
        format_uptime(up)
    );
}
