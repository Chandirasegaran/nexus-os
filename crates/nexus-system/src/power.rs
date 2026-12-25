//! Battery (UPower), power modes (power-profiles-daemon), brightness and
//! keyboard light (logind and sysfs), lid, sleep and battery warnings.

use std::{
    path::{Path, PathBuf},
    process::Command as Process,
    sync::Arc,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use zbus::{Connection, MatchRule, message::Type, zvariant::OwnedObjectPath};

use crate::{
    Handle, Hub, bluetooth,
    dbus::{self, Props, get},
    helper::{self, Action},
    keyboard,
    network::forward_into,
    uevent,
};

const UPOWER: &str = "org.freedesktop.UPower";
const UPOWER_PATH: &str = "/org/freedesktop/UPower";
const UPOWER_DEVICE: &str = "org.freedesktop.UPower.Device";
const LOGIND: &str = "org.freedesktop.login1";
/// power-profiles-daemon's new and old names.
const PROFILES: [(&str, &str); 2] = [
    (
        "org.freedesktop.UPower.PowerProfiles",
        "/org/freedesktop/UPower/PowerProfiles",
    ),
    ("net.hadess.PowerProfiles", "/net/hadess/PowerProfiles"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Charge {
    #[default]
    Unknown,
    Charging,
    Discharging,
    Full,
    /// Plugged in but held, for example at a charge limit.
    Holding,
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct Battery {
    pub percent: u8,
    pub charge: Charge,
    pub seconds_to_empty: Option<u64>,
    pub seconds_to_full: Option<u64>,
    /// Full capacity now against when new.
    pub health_percent: Option<u8>,
    /// Stops charging here; `None` when the driver cannot.
    pub charge_limit: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct Peripheral {
    pub name: String,
    pub percent: u8,
    pub charging: bool,
    /// What it is, when it plays sound and is not a Bluetooth device.
    pub sound: Option<bluetooth::Kind>,
}

/// A monitor whose brightness goes over the cable (DDC/CI).
#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct External {
    pub display: u32,
    pub name: String,
    pub percent: Option<u8>,
    /// The connector it is plugged into, such as `DP-1`, when ddcutil says.
    pub output: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct State {
    /// UPower answers.
    pub available: bool,
    pub on_battery: bool,
    pub lid_closed: Option<bool>,
    pub battery: Option<Battery>,
    pub peripherals: Vec<Peripheral>,
    /// Empty when there is no power-profiles-daemon.
    pub profiles: Vec<String>,
    pub profile: Option<String>,
    /// Why performance is held back, if it is.
    pub degraded: Option<String>,
    /// Built-in screen brightness, 0 to 100.
    pub brightness: Option<u8>,
    /// (level, highest) of the keyboard light.
    pub keyboard_light: Option<(u32, u32)>,
    /// Whether the driver dims it by itself; `None` when it cannot.
    pub keyboard_auto: Option<bool>,
    pub external: Vec<External>,
    /// Whether the monitors have been asked since the last `DetectMonitors`.
    pub detected: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Warning {
    /// 20 percent.
    Low,
    /// 10 percent.
    VeryLow,
    /// 5 percent.
    Critical,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Event {
    Warning {
        level: Warning,
        percent: u8,
    },
    ChargerIn,
    ChargerOut,
    /// Lock the screen now.
    Sleeping,
    Woke,
    /// The keyboard light changed by a key of ours or of the firmware's.
    KeyboardLight {
        level: u32,
        max: u32,
        auto: Option<bool>,
    },
    Failed {
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "kebab-case")]
pub enum Command {
    SetProfile {
        profile: String,
    },
    /// Switch to these modes when the charger goes in or out; kept until the
    /// next call. `None` leaves the mode alone.
    AutoProfile {
        on_battery: Option<String>,
        on_mains: Option<String>,
    },
    SetBrightness {
        percent: u8,
    },
    SetKeyboardLight {
        level: u32,
    },
    StepKeyboardLight {
        step: keyboard::Step,
    },
    SetChargeLimit {
        percent: u8,
    },
    /// Ask monitors over the cable; takes a few seconds.
    DetectMonitors,
    SetMonitorBrightness {
        display: u32,
        percent: u8,
    },
}

/// The warning for this charge, if it is running down.
pub fn warning(percent: u8, discharging: bool) -> Option<Warning> {
    if !discharging {
        None
    } else if percent <= 5 {
        Some(Warning::Critical)
    } else if percent <= 10 {
        Some(Warning::VeryLow)
    } else {
        (percent <= 20).then_some(Warning::Low)
    }
}

fn sysfs() -> PathBuf {
    std::env::var_os("NEXUS_SYSFS").map_or_else(|| "/sys".into(), PathBuf::from)
}

fn number(path: &Path) -> Option<u32> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

fn entries(dir: &Path) -> Vec<(String, PathBuf)> {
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

/// The backlight to use: firmware control first, then platform, then raw.
pub fn backlight(root: &Path) -> Option<(String, PathBuf)> {
    entries(&root.join("class/backlight"))
        .into_iter()
        .min_by_key(|(_, p)| {
            match std::fs::read_to_string(p.join("type"))
                .as_deref()
                .map(str::trim)
            {
                Ok("firmware") => 0,
                Ok("platform") => 1,
                _ => 2,
            }
        })
}

pub fn percent_of(value: u32, max: u32) -> u8 {
    if max == 0 {
        0
    } else {
        ((u64::from(value) * 100 + u64::from(max) / 2) / u64::from(max)).min(100) as u8
    }
}

/// Never fully off: a black screen looks broken.
pub fn raw_of(percent: u8, max: u32) -> u32 {
    ((u64::from(percent.min(100)) * u64::from(max) + 50) / 100).max(1) as u32
}

/// `ddcutil detect --terse`
pub fn parse_detect(text: &str) -> Vec<External> {
    let mut out: Vec<External> = Vec::new();
    let mut valid = false;
    for line in text.lines() {
        if let Some(n) = line.strip_prefix("Display ") {
            valid = n
                .trim()
                .parse()
                .map(|display| {
                    out.push(External {
                        display,
                        ..External::default()
                    });
                })
                .is_ok();
        } else if !line.starts_with(' ') {
            valid = false;
        } else if valid
            && let Some((key, connector)) = line.split_once(':')
            && key.to_ascii_lowercase().ends_with("connector")
            && let Some(last) = out.last_mut()
        {
            // `card1-DP-1` is `DP-1`.
            last.output = connector
                .trim()
                .split_once('-')
                .map(|(_, name)| name.to_string());
        } else if valid
            && let Some(monitor) = line.trim().strip_prefix("Monitor:")
            && let Some(last) = out.last_mut()
        {
            last.name = monitor
                .trim()
                .split(':')
                .nth(1)
                .unwrap_or(monitor.trim())
                .to_string();
        }
    }
    out
}

/// `ddcutil getvcp 10 --terse`: `VCP 10 C <current> <max>`.
pub fn parse_vcp(text: &str) -> Option<u8> {
    let f: Vec<&str> = text.split_whitespace().collect();
    match f[..] {
        ["VCP", "10", "C", current, max] => {
            Some(percent_of(current.parse().ok()?, max.parse().ok()?))
        }
        _ => None,
    }
}

async fn ddc(args: &[&str]) -> Result<String, String> {
    let mut command = Process::new("ddcutil");
    command.args(args);
    match helper::run(command, None).await {
        Ok(out) if out.status.success() => Ok(String::from_utf8_lossy(&out.stdout).into_owned()),
        Ok(out) => Err(String::from_utf8_lossy(&out.stderr).trim().to_string()),
        Err(e) => Err(format!("ddcutil: {e}")),
    }
}

enum Ddc {
    Detect,
    Set { display: u32, percent: u8 },
}

/// DDC/CI takes up to seconds, so it runs beside the service: one `ddcutil` at
/// a time, and of the values waiting for a monitor only the newest.
async fn ddc_worker(jobs: async_channel::Receiver<Ddc>, done: async_channel::Sender<Input>) {
    while let Ok(first) = jobs.recv().await {
        let mut detect = false;
        let mut sets: Vec<(u32, u8)> = Vec::new();
        let mut next = Some(first);
        while let Some(job) = next {
            match job {
                Ddc::Detect => detect = true,
                Ddc::Set { display, percent } => {
                    sets.retain(|s| s.0 != display);
                    sets.push((display, percent));
                }
            }
            next = jobs.try_recv().ok();
        }
        if detect {
            let found = match ddc(&["detect", "--terse"]).await {
                Ok(text) => {
                    let mut found = parse_detect(&text);
                    for monitor in &mut found {
                        let n = monitor.display.to_string();
                        monitor.percent = ddc(&["--display", &n, "getvcp", "10", "--terse"])
                            .await
                            .ok()
                            .and_then(|t| parse_vcp(&t));
                    }
                    Ok(found)
                }
                Err(e) => Err(e),
            };
            let _ = done.try_send(Input::Monitors(found));
        }
        for (display, percent) in sets {
            let (n, value) = (display.to_string(), percent.to_string());
            if let Err(e) = ddc(&["--display", &n, "setvcp", "10", &value]).await {
                let _ = done.try_send(Input::DdcFailed(e));
            }
        }
    }
}

fn charge_of(state: u32) -> Charge {
    match state {
        1 => Charge::Charging,
        2 | 3 | 6 => Charge::Discharging,
        4 => Charge::Full,
        5 => Charge::Holding,
        _ => Charge::Unknown,
    }
}

enum Input {
    Command(Command),
    Changed,
    Sleep(bool),
    Monitors(Result<Vec<External>, String>),
    /// The firmware changed the keyboard light.
    Firmware,
    DdcFailed(String),
}

struct Service {
    conn: Connection,
    hub: Arc<Hub<State, Event>>,
    profiles_at: Option<(&'static str, &'static str)>,
    auto: (Option<String>, Option<String>),
    external: Vec<External>,
    detected: bool,
    ddc: async_channel::Sender<Ddc>,
    warned: Option<Warning>,
    seen: bool,
}

pub fn start() -> Handle<State, Command, Event> {
    crate::spawn("power", async |hub, commands, executor| {
        let conn = dbus::connect(true).await;
        let (queue, inputs) = async_channel::unbounded();
        let (dirty, changes) = dbus::Dirty::new();
        dbus::mark_on(
            &conn,
            executor,
            vec![
                dbus::under(UPOWER_PATH),
                dbus::under("/net/hadess/PowerProfiles"),
                dbus::owner_of(UPOWER),
                dbus::owner_of(PROFILES[0].0),
                dbus::owner_of(PROFILES[1].0),
            ],
            &dirty,
        )
        .await;
        let marker = dirty.clone();
        uevent::watch(executor, &["backlight", "leds"], move || marker.mark());
        if let Ok(rule) = MatchRule::builder()
            .msg_type(Type::Signal)
            .interface("org.freedesktop.login1.Manager")
            .and_then(|b| b.member("PrepareForSleep"))
            && let Ok(stream) = dbus::signals(&conn, rule.build()).await
        {
            dbus::forward(executor, stream, queue.clone(), |m| {
                m.body().deserialize::<bool>().ok().map(Input::Sleep)
            });
        }
        forward_into(executor, commands, queue.clone(), Input::Command);
        if let Some((_, led)) = keyboard::find(&sysfs()) {
            let queue = queue.clone();
            keyboard::watch(&led, move || queue.try_send(Input::Firmware).is_ok());
        }
        forward_into(executor, changes, queue.clone(), |()| Input::Changed);
        let (ddc_jobs, jobs) = async_channel::unbounded();
        executor.spawn(ddc_worker(jobs, queue.clone())).detach();
        let mut service = Service {
            conn,
            hub,
            profiles_at: None,
            auto: (None, None),
            external: Vec::new(),
            detected: false,
            ddc: ddc_jobs,
            warned: None,
            seen: false,
        };
        service.refresh().await;
        while let Ok(input) = inputs.recv().await {
            match input {
                Input::Changed => {
                    async_io::Timer::after(Duration::from_millis(100)).await;
                    service.refresh().await;
                }
                Input::Command(command) => {
                    service.command(command).await;
                    service.refresh().await;
                }
                Input::Monitors(found) => {
                    service.detected = true;
                    match found {
                        Ok(found) => service.external = found,
                        Err(e) => service.failed(e),
                    }
                    service.refresh().await;
                }
                Input::DdcFailed(e) => service.failed(e),
                Input::Firmware => {
                    service.refresh().await;
                    service.light_changed();
                }
                Input::Sleep(before) => {
                    service
                        .hub
                        .event(if before { Event::Sleeping } else { Event::Woke });
                    service.refresh().await;
                }
            }
        }
    })
}

impl Service {
    async fn refresh(&mut self) {
        let root = sysfs();
        let mut state = State::default();
        if let Some(upower) = dbus::get_all(&self.conn, UPOWER, UPOWER_PATH, UPOWER).await {
            state.available = true;
            state.on_battery = get(&upower, "OnBattery").unwrap_or(false);
            if get::<bool>(&upower, "LidIsPresent") == Some(true) {
                state.lid_closed = get(&upower, "LidIsClosed");
            }
            self.batteries(&mut state, &root).await;
        }
        self.profiles_at = None;
        for (name, path) in PROFILES {
            if let Some(p) = dbus::get_all(&self.conn, name, path, name).await {
                self.profiles_at = Some((name, path));
                state.profile = get(&p, "ActiveProfile");
                state.degraded = get::<String>(&p, "PerformanceDegraded").filter(|s| !s.is_empty());
                state.profiles = p
                    .get("Profiles")
                    .and_then(|v| v.try_clone().ok())
                    .and_then(|v| Vec::<Props>::try_from(v).ok())
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|p| get(p, "Profile"))
                    .collect();
                break;
            }
        }
        state.brightness = backlight(&root).and_then(|(_, p)| {
            Some(percent_of(
                number(&p.join("brightness"))?,
                number(&p.join("max_brightness"))?,
            ))
        });
        state.keyboard_light = keyboard::find(&root).and_then(|(_, p)| {
            Some((
                number(&p.join("brightness"))?,
                number(&p.join("max_brightness"))?,
            ))
        });
        state.keyboard_auto = keyboard::find(&root).and_then(|(_, p)| keyboard::auto(&p));
        state.external = self.external.clone();
        state.detected = self.detected;

        let before = self.hub.state();
        let discharging = state
            .battery
            .as_ref()
            .is_some_and(|b| b.charge == Charge::Discharging || state.on_battery);
        let level = state
            .battery
            .as_ref()
            .and_then(|b| warning(b.percent, discharging));
        let percent = state.battery.as_ref().map_or(0, |b| b.percent);
        let charger = (self.seen
            && before.available
            && state.available
            && before.on_battery != state.on_battery)
            .then_some(!state.on_battery);
        let on_battery = state.on_battery;
        let switch = charger.is_some() || (!self.seen && state.available);
        self.seen |= state.available;
        self.hub.publish(state);
        if let Some(plugged) = charger {
            self.hub.event(if plugged {
                Event::ChargerIn
            } else {
                Event::ChargerOut
            });
        }
        if level > self.warned
            && let Some(level) = level
        {
            self.hub.event(Event::Warning { level, percent });
        }
        // Forget once charging again; a flickering percent must not repeat.
        if level.is_none() && !discharging {
            self.warned = None;
        } else {
            self.warned = self.warned.max(level);
        }
        if switch {
            let wanted = if on_battery {
                &self.auto.0
            } else {
                &self.auto.1
            };
            if let Some(profile) = wanted.clone() {
                self.set_profile(&profile).await;
            }
        }
    }

    async fn batteries(&self, state: &mut State, root: &Path) {
        let paths: Vec<OwnedObjectPath> = self
            .conn
            .call_method(
                Some(UPOWER),
                UPOWER_PATH,
                Some(UPOWER),
                "EnumerateDevices",
                &(),
            )
            .await
            .ok()
            .and_then(|r| r.body().deserialize().ok())
            .unwrap_or_default();
        let mut health = None;
        for path in paths {
            let Some(p) = dbus::get_all(&self.conn, UPOWER, path.as_str(), UPOWER_DEVICE).await
            else {
                continue;
            };
            let kind = get::<u32>(&p, "Type").unwrap_or(0);
            let supply = get::<bool>(&p, "PowerSupply").unwrap_or(false);
            if kind == 2 && supply {
                health = health.or_else(|| {
                    get::<f64>(&p, "Capacity")
                        .filter(|c| *c > 0.0)
                        .map(|c| c.min(100.0).round() as u8)
                });
            } else if !supply
                && kind != 1
                && get::<bool>(&p, "IsPresent") != Some(false)
                && get::<u32>(&p, "BatteryLevel").is_none_or(|l| l <= 1)
                && let Some(percent) = get::<f64>(&p, "Percentage").filter(|p| *p > 0.0)
            {
                state.peripherals.push(Peripheral {
                    name: get(&p, "Model").unwrap_or_default(),
                    percent: percent.round().min(100.0) as u8,
                    charging: get::<u32>(&p, "State") == Some(1),
                    // Bluetooth ones are listed there.
                    sound: match kind {
                        _ if get::<String>(&p, "NativePath")
                            .is_some_and(|n| n.starts_with("/org/bluez")) =>
                        {
                            None
                        }
                        17 => Some(bluetooth::Kind::Headset),
                        18 => Some(bluetooth::Kind::Speaker),
                        19 => Some(bluetooth::Kind::Headphones),
                        _ => None,
                    },
                });
            }
        }
        state.peripherals.sort_by(|a, b| a.name.cmp(&b.name));
        let display = format!("{UPOWER_PATH}/devices/DisplayDevice");
        if let Some(d) = dbus::get_all(&self.conn, UPOWER, &display, UPOWER_DEVICE).await
            && get::<bool>(&d, "IsPresent") == Some(true)
            && get::<u32>(&d, "Type") == Some(2)
        {
            let time = |key| get::<i64>(&d, key).filter(|t| *t > 0).map(|t| t as u64);
            state.battery = Some(Battery {
                percent: get::<f64>(&d, "Percentage")
                    .unwrap_or(0.0)
                    .round()
                    .clamp(0.0, 100.0) as u8,
                charge: charge_of(get(&d, "State").unwrap_or(0)),
                seconds_to_empty: time("TimeToEmpty"),
                seconds_to_full: time("TimeToFull"),
                health_percent: health,
                charge_limit: crate::charge::read(root),
            });
        }
    }

    fn failed(&self, message: impl Into<String>) {
        self.hub.event(Event::Failed {
            message: message.into(),
        });
    }

    async fn set_profile(&self, profile: &str) {
        let Some((name, path)) = self.profiles_at else {
            return;
        };
        if let Err(e) = dbus::set(
            &self.conn,
            name,
            path,
            name,
            "ActiveProfile",
            profile.into(),
        )
        .await
        {
            self.failed(dbus::reason(&e));
        }
    }

    /// logind lets the active session's user set lights without root.
    async fn set_light(&self, subsystem: &str, name: &str, value: u32) {
        let result = self
            .conn
            .call_method(
                Some(LOGIND),
                "/org/freedesktop/login1/session/auto",
                Some("org.freedesktop.login1.Session"),
                "SetBrightness",
                &(subsystem, name, value),
            )
            .await;
        if let Err(e) = result {
            self.failed(dbus::reason(&e));
        }
    }

    async fn step_light(&mut self, root: &Path, step: keyboard::Step) {
        let Some((name, led)) = keyboard::find(root) else {
            return;
        };
        let level = number(&led.join("brightness")).unwrap_or(0);
        let max = number(&led.join("max_brightness")).unwrap_or(0);
        let auto = keyboard::auto(&led);
        let next = keyboard::next(step, level, max, auto);
        // Out of auto before a level is set, else the driver overrules it.
        if auto.is_some() && auto != Some(next.is_none()) {
            let on = next.is_none();
            if let Err(e) = helper::ask(&Action::KeyboardAuto { on }).await {
                self.failed(e);
                return;
            }
        }
        if let Some(level) = next {
            self.set_light("leds", &name, level).await;
        }
        self.refresh().await;
        self.light_changed();
    }

    /// Say what the light is now.
    fn light_changed(&self) {
        let state = self.hub.state();
        if let Some((level, max)) = state.keyboard_light {
            self.hub.event(Event::KeyboardLight {
                level,
                max,
                auto: state.keyboard_auto,
            });
        }
    }

    async fn command(&mut self, command: Command) {
        let root = sysfs();
        match command {
            Command::SetProfile { profile } => self.set_profile(&profile).await,
            Command::AutoProfile {
                on_battery,
                on_mains,
            } => {
                self.auto = (on_battery, on_mains);
                let state = self.hub.state();
                let wanted = if state.on_battery {
                    &self.auto.0
                } else {
                    &self.auto.1
                };
                if let Some(profile) = wanted.clone() {
                    self.set_profile(&profile).await;
                }
            }
            Command::SetBrightness { percent } => {
                if let Some((name, path)) = backlight(&root)
                    && let Some(max) = number(&path.join("max_brightness"))
                {
                    self.set_light("backlight", &name, raw_of(percent, max))
                        .await;
                }
            }
            Command::SetKeyboardLight { level } => {
                if let Some((name, path)) = keyboard::find(&root) {
                    let max = number(&path.join("max_brightness")).unwrap_or(0);
                    self.set_light("leds", &name, level.min(max)).await;
                }
            }
            Command::StepKeyboardLight { step } => self.step_light(&root, step).await,
            Command::SetChargeLimit { percent } => {
                if let Err(e) = helper::ask(&Action::ChargeLimit { percent }).await {
                    self.failed(e);
                }
            }
            Command::DetectMonitors => {
                self.detected = false;
                let _ = self.ddc.try_send(Ddc::Detect);
            }
            Command::SetMonitorBrightness { display, percent } => {
                let percent = percent.min(100);
                // Shown at once; the monitor follows when it can.
                for m in &mut self.external {
                    if m.display == display {
                        m.percent = Some(percent);
                    }
                }
                let _ = self.ddc.try_send(Ddc::Set { display, percent });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warnings_at_20_10_and_5() {
        assert_eq!(warning(21, true), None);
        assert_eq!(warning(20, true), Some(Warning::Low));
        assert_eq!(warning(10, true), Some(Warning::VeryLow));
        assert_eq!(warning(5, true), Some(Warning::Critical));
        assert_eq!(warning(3, false), None);
        assert!(Some(Warning::Low) > None);
    }

    #[test]
    fn brightness_never_goes_black() {
        assert_eq!(raw_of(0, 255), 1);
        assert_eq!(raw_of(100, 255), 255);
        assert_eq!(percent_of(128, 255), 50);
        assert_eq!(percent_of(1, 0), 0);
    }

    #[test]
    fn reads_ddcutil() {
        let text = "Display 1\n   I2C bus:  /dev/i2c-4\n   Monitor:  DEL:DELL U2720Q:ABC\n\nInvalid display\n   Monitor: X:Y:Z\n";
        let found = parse_detect(text);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "DELL U2720Q");
        let two = parse_detect(
            "Display 1\n   DRM connector:    card1-DP-2\n   Monitor:  DEL:DELL U2720Q:A\n",
        );
        assert_eq!(two[0].output.as_deref(), Some("DP-2"));
        assert_eq!(parse_vcp("VCP 10 C 30 100\n"), Some(30));
        assert_eq!(parse_vcp("VCP 10 ERR"), None);
    }

    #[test]
    fn prefers_the_firmware_backlight() {
        let root = std::env::temp_dir().join(format!("nexus-bl-{}", std::process::id()));
        for (name, kind) in [("intel_backlight", "raw"), ("acpi_video0", "firmware")] {
            let dir = root.join("class/backlight").join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("type"), kind).unwrap();
        }
        assert_eq!(backlight(&root).unwrap().0, "acpi_video0");
        let _ = std::fs::remove_dir_all(root);
    }
}
