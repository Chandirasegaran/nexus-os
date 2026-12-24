//! The processes. What cannot change for a process is read once.

use crate::clean;
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Debug, Clone, Default)]
pub struct Fixed {
    pub pid: i32,
    pub start: u64,
    pub ppid: i32,
    pub uid: u32,
    /// The kernel's short name, or the program's file name when that says more.
    pub name: String,
    pub command: String,
    /// The systemd unit that holds it.
    pub unit: String,
    pub kernel: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Process {
    pub fixed: std::sync::Arc<Fixed>,
    pub state: u8,
    pub threads: u32,
    pub nice: i8,
    /// Part of one core, in percent.
    pub cpu: f32,
    /// Memory that is its own, in bytes.
    pub memory: u64,
    /// Bytes read and written per second, for our own processes.
    pub disk: Option<f32>,
}

impl Process {
    pub fn pid(&self) -> i32 {
        self.fixed.pid
    }
}

struct Last {
    fixed: std::sync::Arc<Fixed>,
    ticks: u64,
    io: Option<u64>,
    seen: u64,
}

pub struct Table {
    root: PathBuf,
    last: HashMap<i32, Last>,
    at: Option<Instant>,
    round: u64,
    hz: f32,
    page: u64,
    me: u32,
    buf: Vec<u8>,
}

fn read_into<'a>(path: &Path, buf: &'a mut Vec<u8>) -> Option<&'a [u8]> {
    buf.clear();
    fs::File::open(path)
        .ok()?
        .take(64 * 1024)
        .read_to_end(buf)
        .ok()?;
    Some(buf)
}

/// What one line of `/proc/PID/stat` says.
#[derive(Debug, PartialEq)]
pub struct Stat {
    pub name: String,
    pub state: u8,
    pub ppid: i32,
    pub flags: u64,
    pub ticks: u64,
    pub nice: i8,
    pub threads: u32,
    pub start: u64,
}

pub fn parse_stat(b: &[u8]) -> Option<Stat> {
    let open = b.iter().position(|&c| c == b'(')?;
    let close = b.iter().rposition(|&c| c == b')')?;
    let name = clean(&String::from_utf8_lossy(b.get(open + 1..close)?));
    let rest = std::str::from_utf8(b.get(close + 2..)?).ok()?;
    let f: Vec<&str> = rest.split_ascii_whitespace().take(20).collect();
    if f.len() < 20 {
        return None;
    }
    Some(Stat {
        name,
        state: f[0].bytes().next()?,
        ppid: f[1].parse().ok()?,
        flags: f[6].parse().ok()?,
        ticks: f[11].parse::<u64>().ok()? + f[12].parse::<u64>().ok()?,
        nice: f[16].parse().ok()?,
        threads: f[17].parse().ok()?,
        start: f[19].parse().ok()?,
    })
}

/// The unit in a line of `/proc/PID/cgroup`.
pub fn unit_of(cgroup: &str) -> String {
    cgroup
        .lines()
        .next()
        .and_then(|l| {
            l.rsplit('/')
                .find(|p| p.ends_with(".service") || p.ends_with(".scope"))
        })
        .map(unescape_unit)
        .unwrap_or_default()
}

fn unescape_unit(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("\\x") {
        out.push_str(&rest[..i]);
        let code = rest
            .get(i + 2..i + 4)
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match code {
            Some(c) => {
                out.push(char::from(c));
                rest = &rest[i + 4..];
            }
            None => {
                out.push_str("\\x");
                rest = &rest[i + 2..];
            }
        }
    }
    out.push_str(rest);
    clean(&out)
}

impl Table {
    pub fn new() -> Self {
        Self::at("/proc")
    }

    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            last: HashMap::new(),
            at: None,
            round: 0,
            hz: rustix::param::clock_ticks_per_second() as f32,
            page: rustix::param::page_size() as u64,
            me: rustix::process::getuid().as_raw(),
            buf: Vec::with_capacity(4096),
        }
    }

    fn fixed(&mut self, dir: &Path, pid: i32, stat: &Stat) -> Fixed {
        let uid = fs::metadata(dir).map_or(u32::MAX, |m| m.uid());
        // PF_KTHREAD.
        let kernel = stat.flags & 0x0020_0000 != 0;
        let mut command = String::new();
        let mut name = stat.name.clone();
        if !kernel && let Some(b) = read_into(&dir.join("cmdline"), &mut self.buf) {
            let mut words = b.split(|&c| c == 0).filter(|w| !w.is_empty());
            if let Some(first) = words.next() {
                let base = first.rsplit(|&c| c == b'/').next().unwrap_or(first);
                let base = String::from_utf8_lossy(base);
                // The kernel cuts names at 15 bytes.
                if stat.name.len() >= 15 && base.starts_with(stat.name.as_str()) {
                    name = clean(base.split(' ').next().unwrap_or(&base));
                }
            }
            let all: Vec<_> = b
                .split(|&c| c == 0)
                .filter(|w| !w.is_empty())
                .map(String::from_utf8_lossy)
                .collect();
            command = clean(&all.join(" "));
        }
        let unit = read_into(&dir.join("cgroup"), &mut self.buf)
            .map(|b| unit_of(&String::from_utf8_lossy(b)))
            .unwrap_or_default();
        Fixed {
            pid,
            start: stat.start,
            ppid: stat.ppid,
            uid,
            name,
            command,
            unit,
            kernel,
        }
    }

    /// Read every process. Shares of the processor and disk rates compare with
    /// the last reading.
    pub fn read(&mut self) -> Vec<Process> {
        let now = Instant::now();
        let secs = self.at.map_or(0.0, |t| now.duration_since(t).as_secs_f32());
        self.at = Some(now);
        self.round += 1;
        let Ok(dir) = fs::read_dir(&self.root) else {
            return Vec::new();
        };
        let mut out = Vec::with_capacity(self.last.len() + 16);
        let mut path = PathBuf::new();
        for entry in dir.flatten() {
            let name = entry.file_name();
            let Some(pid) = name.to_str().and_then(|n| n.parse::<i32>().ok()) else {
                continue;
            };
            path.clone_from(&self.root);
            path.push(&name);
            // A process may end at any moment: whatever is gone is left out.
            let Some(stat) = read_into(&path.join("stat"), &mut self.buf).and_then(parse_stat)
            else {
                continue;
            };
            let known = self
                .last
                .get(&pid)
                .is_some_and(|l| l.fixed.start == stat.start && l.fixed.ppid == stat.ppid);
            if !known {
                let fixed = std::sync::Arc::new(self.fixed(&path, pid, &stat));
                self.last.insert(
                    pid,
                    Last {
                        fixed,
                        ticks: stat.ticks,
                        io: None,
                        seen: 0,
                    },
                );
            }
            let memory = read_into(&path.join("statm"), &mut self.buf)
                .and_then(|b| {
                    let mut f = std::str::from_utf8(b).ok()?.split_ascii_whitespace();
                    let resident: u64 = f.nth(1)?.parse().ok()?;
                    let shared: u64 = f.next()?.parse().ok()?;
                    Some(resident.saturating_sub(shared) * self.page)
                })
                .unwrap_or(0);
            let io = (self.last[&pid].fixed.uid == self.me)
                .then(|| {
                    let b = read_into(&path.join("io"), &mut self.buf)?;
                    let text = std::str::from_utf8(b).ok()?;
                    let of = |key: &str| {
                        text.lines()
                            .find_map(|l| l.strip_prefix(key)?.trim().parse::<u64>().ok())
                    };
                    Some(of("read_bytes:")? + of("write_bytes:")?)
                })
                .flatten();
            let Some(last) = self.last.get_mut(&pid) else {
                continue;
            };
            let cpu = if secs > 0.0 && last.seen > 0 {
                stat.ticks.saturating_sub(last.ticks) as f32 / self.hz / secs * 100.0
            } else {
                0.0
            };
            let disk = match (io, last.io) {
                (Some(now), Some(then)) if secs > 0.0 => {
                    Some(now.saturating_sub(then) as f32 / secs)
                }
                (Some(_), _) => Some(0.0),
                _ => None,
            };
            last.ticks = stat.ticks;
            last.io = io;
            last.seen = self.round;
            out.push(Process {
                fixed: last.fixed.clone(),
                state: stat.state,
                threads: stat.threads,
                nice: stat.nice,
                cpu,
                memory,
                disk,
            });
        }
        let round = self.round;
        self.last.retain(|_, l| l.seen == round);
        out
    }
}

impl Default for Table {
    fn default() -> Self {
        Self::new()
    }
}

/// The proportional share of memory of a process: its own, and its part of
/// what it shares. Only readable for our own.
pub fn pss(pid: i32) -> Option<u64> {
    let s = fs::read_to_string(format!("/proc/{pid}/smaps_rollup")).ok()?;
    let line = s.lines().find_map(|l| l.strip_prefix("Pss:"))?;
    Some(line.split_ascii_whitespace().next()?.parse::<u64>().ok()? * 1024)
}
