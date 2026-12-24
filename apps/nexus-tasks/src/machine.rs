//! The machine as a whole: processor, memory, disks, network, graphics and
//! battery.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Debug, Clone, Default)]
pub struct Memory {
    pub total: u64,
    /// Without what the kernel can free at once.
    pub used: u64,
    pub cached: u64,
    pub swap_total: u64,
    pub swap_used: u64,
    /// What compressed swap holds, and what that takes in memory.
    pub zram: Option<(u64, u64)>,
}

#[derive(Debug, Clone, Default)]
pub struct Disk {
    pub name: String,
    pub size: u64,
    pub read: f32,
    pub write: f32,
}

#[derive(Debug, Clone, Default)]
pub struct Net {
    pub name: String,
    pub receive: f32,
    pub send: f32,
    pub up: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Card {
    pub name: String,
    /// Percent busy, when the driver says.
    pub busy: Option<f32>,
    pub memory: Option<(u64, u64)>,
    pub speed_mhz: Option<u32>,
    pub temperature: Option<f32>,
}

#[derive(Debug, Clone, Default)]
pub struct Battery {
    pub percent: u8,
    pub state: String,
    /// Watts in or out.
    pub power: Option<f32>,
}

#[derive(Debug, Clone, Default)]
pub struct Machine {
    /// Percent busy, all cores together, then each.
    pub cpu: f32,
    pub cores: Vec<f32>,
    pub mhz: Option<u32>,
    pub temperature: Option<f32>,
    pub memory: Memory,
    pub disks: Vec<Disk>,
    pub nets: Vec<Net>,
    pub cards: Vec<Card>,
    pub battery: Option<Battery>,
    pub uptime: u64,
}

fn read(p: impl AsRef<Path>) -> Option<String> {
    fs::read_to_string(p).ok().map(|s| s.trim().to_owned())
}

fn number<T: std::str::FromStr>(p: impl AsRef<Path>) -> Option<T> {
    read(p)?.parse().ok()
}

/// (busy, all) ticks of the line for all cores, then each core.
pub fn parse_stat(text: &str) -> Vec<(u64, u64)> {
    text.lines()
        .take_while(|l| l.starts_with("cpu"))
        .map(|l| {
            let v: Vec<u64> = l
                .split_ascii_whitespace()
                .skip(1)
                .take(8)
                .filter_map(|s| s.parse().ok())
                .collect();
            let all: u64 = v.iter().sum();
            let idle = v.get(3).copied().unwrap_or(0) + v.get(4).copied().unwrap_or(0);
            (all.saturating_sub(idle), all)
        })
        .collect()
}

pub fn parse_meminfo(text: &str) -> Memory {
    let map: HashMap<&str, u64> = text
        .lines()
        .filter_map(|l| {
            let (k, v) = l.split_once(':')?;
            Some((
                k,
                v.split_ascii_whitespace().next()?.parse::<u64>().ok()? * 1024,
            ))
        })
        .collect();
    let of = |k: &str| map.get(k).copied().unwrap_or(0);
    Memory {
        total: of("MemTotal"),
        used: of("MemTotal").saturating_sub(of("MemAvailable")),
        cached: (of("Cached") + of("Buffers") + of("SReclaimable")).saturating_sub(of("Shmem")),
        swap_total: of("SwapTotal"),
        swap_used: of("SwapTotal").saturating_sub(of("SwapFree")),
        zram: None,
    }
}

#[derive(Default)]
pub struct Reader {
    cpu: Vec<(u64, u64)>,
    disk: HashMap<String, (u64, u64)>,
    net: HashMap<String, (u64, u64)>,
    at: Option<Instant>,
    /// The hottest-named sensor of the processor.
    sensor: Option<Option<PathBuf>>,
}

fn find_sensor() -> Option<PathBuf> {
    let dir = fs::read_dir("/sys/class/hwmon").ok()?;
    dir.flatten().find_map(|e| {
        let name = read(e.path().join("name"))?;
        matches!(
            name.as_str(),
            "coretemp" | "k10temp" | "zenpower" | "cpu_thermal"
        )
        .then(|| e.path().join("temp1_input"))
    })
}

fn zram() -> Option<(u64, u64)> {
    let mut held = (0, 0);
    let mut any = false;
    for e in fs::read_dir("/sys/block").ok()?.flatten() {
        if !e.file_name().to_string_lossy().starts_with("zram") {
            continue;
        }
        if let Some(s) = read(e.path().join("mm_stat")) {
            let v: Vec<u64> = s
                .split_ascii_whitespace()
                .filter_map(|x| x.parse().ok())
                .collect();
            if v.len() > 2 {
                held = (held.0 + v[0], held.1 + v[2]);
                any = true;
            }
        }
    }
    any.then_some(held)
}

fn cards() -> Vec<Card> {
    let Ok(dir) = fs::read_dir("/sys/class/drm") else {
        return Vec::new();
    };
    let mut out: Vec<(String, Card)> = dir
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let n = name.strip_prefix("card")?;
            n.parse::<u32>().ok()?;
            let dev = e.path().join("device");
            let vendor = read(dev.join("vendor")).unwrap_or_default();
            let kind = match vendor.as_str() {
                "0x8086" => "Intel graphics",
                "0x1002" => "AMD graphics",
                "0x10de" => "NVIDIA graphics",
                _ => "Graphics",
            };
            let temperature = fs::read_dir(dev.join("hwmon"))
                .ok()
                .and_then(|d| {
                    d.flatten()
                        .find_map(|h| number::<f32>(h.path().join("temp1_input")))
                })
                .map(|t| t / 1000.0);
            let mut card = Card {
                name: kind.into(),
                busy: number(dev.join("gpu_busy_percent")),
                memory: number(dev.join("mem_info_vram_used"))
                    .zip(number(dev.join("mem_info_vram_total"))),
                speed_mhz: number(e.path().join("gt_cur_freq_mhz"))
                    .or_else(|| number(e.path().join("gt/gt0/rps_cur_freq_mhz"))),
                temperature,
            };
            if vendor == "0x10de" {
                nvidia(&mut card);
            }
            Some((name, card))
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out.into_iter().map(|c| c.1).collect()
}

/// NVIDIA's own driver tells only through its tool.
fn nvidia(card: &mut Card) {
    let Ok(out) = std::process::Command::new("nvidia-smi")
        .args([
            "--query-gpu=utilization.gpu,memory.used,memory.total,temperature.gpu",
            "--format=csv,noheader,nounits",
        ])
        .output()
    else {
        return;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let v: Vec<f32> = text
        .lines()
        .next()
        .unwrap_or("")
        .split(',')
        .filter_map(|s| s.trim().parse().ok())
        .collect();
    if v.len() == 4 {
        card.busy = Some(v[0]);
        card.memory = Some(((v[1] * 1048576.0) as u64, (v[2] * 1048576.0) as u64));
        card.temperature = Some(v[3]);
    }
}

fn battery() -> Option<Battery> {
    let dir = fs::read_dir("/sys/class/power_supply").ok()?;
    dir.flatten().find_map(|e| {
        let p = e.path();
        if read(p.join("type"))? != "Battery" || read(p.join("scope")).as_deref() == Some("Device")
        {
            return None;
        }
        let micro = |f: &str| number::<f64>(p.join(f));
        let power = micro("power_now")
            .or_else(|| Some(micro("current_now")? * micro("voltage_now")? / 1e6))
            .map(|w| (w.abs() / 1e6) as f32);
        Some(Battery {
            percent: number(p.join("capacity"))?,
            state: read(p.join("status")).unwrap_or_default(),
            power,
        })
    })
}

impl Reader {
    pub fn read(&mut self) -> Machine {
        let now = Instant::now();
        let secs = self.at.map_or(0.0, |t| now.duration_since(t).as_secs_f32());
        self.at = Some(now);
        let mut m = Machine::default();
        let stat = read("/proc/stat")
            .map(|s| parse_stat(&s))
            .unwrap_or_default();
        let share: Vec<f32> = stat
            .iter()
            .enumerate()
            .map(|(i, &(busy, all))| match self.cpu.get(i) {
                Some(&(b, a)) if all > a => {
                    (busy.saturating_sub(b) as f32 / (all - a) as f32 * 100.0).min(100.0)
                }
                _ => 0.0,
            })
            .collect();
        m.cpu = share.first().copied().unwrap_or(0.0);
        m.cores = share.into_iter().skip(1).collect();
        self.cpu = stat;
        let speeds: Vec<u32> = (0..m.cores.len())
            .filter_map(|i| {
                number::<u32>(format!(
                    "/sys/devices/system/cpu/cpu{i}/cpufreq/scaling_cur_freq"
                ))
            })
            .collect();
        m.mhz = speeds.iter().max().map(|k| k / 1000);
        let sensor = self.sensor.get_or_insert_with(find_sensor);
        m.temperature = sensor.as_ref().and_then(number::<f32>).map(|t| t / 1000.0);
        m.memory = read("/proc/meminfo")
            .map(|s| parse_meminfo(&s))
            .unwrap_or_default();
        m.memory.zram = zram();
        self.read_disks(&mut m, secs);
        self.read_nets(&mut m, secs);
        m.cards = cards();
        m.battery = battery();
        m.uptime = read("/proc/uptime")
            .and_then(|s| s.split('.').next()?.parse().ok())
            .unwrap_or(0);
        m
    }

    fn rate(now: u64, then: Option<u64>, secs: f32) -> f32 {
        match then {
            Some(t) if secs > 0.0 => now.saturating_sub(t) as f32 / secs,
            _ => 0.0,
        }
    }

    fn read_disks(&mut self, m: &mut Machine, secs: f32) {
        let Some(text) = read("/proc/diskstats") else {
            return;
        };
        for line in text.lines() {
            let f: Vec<&str> = line.split_ascii_whitespace().collect();
            let (Some(&name), Some(read_s), Some(write_s)) = (f.get(2), f.get(5), f.get(9)) else {
                continue;
            };
            // Whole drives only.
            let sys = Path::new("/sys/block").join(name);
            if !sys.exists()
                || ["loop", "ram", "zram", "dm-", "sr", "fd", "md"]
                    .iter()
                    .any(|p| name.starts_with(p))
            {
                continue;
            }
            let now = (
                read_s.parse::<u64>().unwrap_or(0) * 512,
                write_s.parse::<u64>().unwrap_or(0) * 512,
            );
            let then = self.disk.insert(name.to_owned(), now);
            m.disks.push(Disk {
                name: name.to_owned(),
                size: number::<u64>(sys.join("size")).unwrap_or(0) * 512,
                read: Self::rate(now.0, then.map(|t| t.0), secs),
                write: Self::rate(now.1, then.map(|t| t.1), secs),
            });
        }
    }

    fn read_nets(&mut self, m: &mut Machine, secs: f32) {
        let Some(text) = read("/proc/net/dev") else {
            return;
        };
        for line in text.lines() {
            let Some((name, rest)) = line.split_once(':') else {
                continue;
            };
            let name = name.trim();
            // Real adapters have a device behind them.
            if !Path::new("/sys/class/net")
                .join(name)
                .join("device")
                .exists()
            {
                continue;
            }
            let f: Vec<u64> = rest
                .split_ascii_whitespace()
                .filter_map(|x| x.parse().ok())
                .collect();
            let (Some(&rx), Some(&tx)) = (f.first(), f.get(8)) else {
                continue;
            };
            let then = self.net.insert(name.to_owned(), (rx, tx));
            m.nets.push(Net {
                name: name.to_owned(),
                receive: Self::rate(rx, then.map(|t| t.0), secs),
                send: Self::rate(tx, then.map(|t| t.1), secs),
                up: read(format!("/sys/class/net/{name}/operstate")).as_deref() == Some("up"),
            });
        }
    }
}
