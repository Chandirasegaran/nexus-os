//! `$XDG_CONFIG_HOME/nexus/settings.toml`, shared by every NexusOS program.
//!
//! Each section is read on its own: a mistake in one is reported and only
//! that section falls back to its defaults. Sections this crate does not
//! know (the compositor's `[bindings]`, `[pointer]` and so on) are kept as
//! they are when settings are saved.

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::BTreeMap,
    io::{self, Write},
    path::{Path, PathBuf},
};
pub use toml;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub dark: bool,
    /// `#RRGGBB`.
    pub accent: String,
    pub reduce_motion: bool,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            dark: true,
            accent: "#F4C430".into(),
            reduce_motion: false,
        }
    }
}

impl Appearance {
    /// The accent as `0xRRGGBB`, the default if it is not a colour.
    pub fn accent_rgb(&self) -> u32 {
        self.accent
            .strip_prefix('#')
            .filter(|h| h.len() == 6)
            .and_then(|h| u32::from_str_radix(h, 16).ok())
            .unwrap_or(0xF4C430)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Align {
    #[default]
    Center,
    Left,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum BarSize {
    Small,
    #[default]
    Medium,
    Large,
}

impl BarSize {
    /// Bar height, button size and icon size.
    pub fn metrics(self) -> (u32, f32, f32) {
        match self {
            Self::Small => (48, 40.0, 28.0),
            Self::Medium => (60, 46.0, 34.0),
            Self::Large => (72, 56.0, 42.0),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Taskbar {
    pub align: Align,
    pub size: BarSize,
    pub auto_hide: bool,
    pub labels: bool,
    pub search_box: bool,
    pub weather: bool,
    /// Put a task bar on every monitor, not only the first.
    pub all_monitors: bool,
    /// Desktop file ids, without `.desktop`.
    pub pins: Vec<String>,
}

impl Default for Taskbar {
    fn default() -> Self {
        Self {
            align: Align::Center,
            size: BarSize::Medium,
            auto_hide: false,
            labels: false,
            search_box: true,
            weather: true,
            all_monitors: true,
            pins: [
                "org.nexusos.Files",
                "nexus-notes",
                "org.nexusos.Terminal",
                "firefox",
                "nexus-photos",
                "nexus-music",
                "nexus-calendar",
                "nexus-settings",
            ]
            .map(String::from)
            .to_vec(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Start {
    pub pins: Vec<String>,
    pub recent: bool,
}

impl Default for Start {
    fn default() -> Self {
        Self {
            pins: [
                "org.nexusos.Files",
                "org.nexusos.Terminal",
                "firefox",
                "org.nexusos.Calculator",
                "nexus-settings",
                "nexus-photos",
                "nexus-music",
                "nexus-calendar",
                "nexus-notes",
            ]
            .map(String::from)
            .to_vec(),
            recent: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Clock {
    pub h24: bool,
    pub show_date: bool,
}

impl Default for Clock {
    fn default() -> Self {
        Self {
            h24: true,
            show_date: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TopBar {
    pub show: bool,
    /// Always show the workspace maps in the middle; without it they appear
    /// while a window is dragged and just after a switch.
    pub workspaces: bool,
}

impl Default for TopBar {
    fn default() -> Self {
        Self {
            show: true,
            workspaces: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wallpaper {
    /// A built-in name (`confluence`, `delta`, `passage`, `night-water`) or
    /// the path of a PNG or JPEG file.
    pub picture: String,
    /// Other choices per monitor, by output name.
    pub outputs: BTreeMap<String, String>,
}

impl Default for Wallpaper {
    fn default() -> Self {
        Self {
            picture: "confluence".into(),
            outputs: BTreeMap::new(),
        }
    }
}

impl Wallpaper {
    pub fn for_output(&self, name: &str) -> &str {
        self.outputs.get(name).unwrap_or(&self.picture)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notifications {
    pub do_not_disturb: bool,
    pub toasts: bool,
}

impl Default for Notifications {
    fn default() -> Self {
        Self {
            do_not_disturb: false,
            toasts: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct City {
    pub name: String,
    pub latitude: f64,
    pub longitude: f64,
}

/// Off until the user picks a city. No automatic location.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Weather {
    pub city: Option<City>,
    pub fahrenheit: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Emoji {
    /// 0 is the default yellow, 1 to 5 the skin tones from light to dark.
    pub skin_tone: u8,
    pub recent: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Clipboard {
    pub history: bool,
}

impl Default for Clipboard {
    fn default() -> Self {
        Self { history: true }
    }
}

/// Warmer colours, by hand or on a schedule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NightLight {
    /// Turned on by hand.
    pub on: bool,
    /// Also on between `from` and `to`.
    pub scheduled: bool,
    /// `HH:MM`, local time.
    pub from: String,
    pub to: String,
    /// Colour temperature in kelvin, 2500 (warmest) to 6000.
    pub temperature: u32,
}

impl Default for NightLight {
    fn default() -> Self {
        Self {
            on: false,
            scheduled: false,
            from: "20:00".into(),
            to: "07:00".into(),
            temperature: 4000,
        }
    }
}

/// `HH:MM` as minutes after midnight.
pub fn minutes_of(time: &str) -> Option<u32> {
    let (h, m) = time.split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

impl NightLight {
    /// Whether the schedule asks for it at `now`, minutes after midnight.
    pub fn in_schedule(&self, now: u32) -> bool {
        let (Some(from), Some(to)) = (minutes_of(&self.from), minutes_of(&self.to)) else {
            return false;
        };
        self.scheduled
            && if from <= to {
                (from..to).contains(&now)
            } else {
                now >= from || now < to
            }
    }
}

/// Where the battery's percent is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Percent {
    #[default]
    Off,
    Inside,
    Next,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Battery {
    pub percent: Percent,
}

/// Which on-screen notices are shown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notices {
    pub volume: bool,
    pub brightness: bool,
    pub microphone: bool,
    pub caps_lock: bool,
    pub num_lock: bool,
    pub airplane: bool,
    pub charger: bool,
    pub media: bool,
    pub keyboard_layout: bool,
}

impl Default for Notices {
    fn default() -> Self {
        Self {
            volume: true,
            brightness: true,
            microphone: true,
            caps_lock: true,
            num_lock: true,
            airplane: true,
            charger: true,
            media: true,
            keyboard_layout: true,
        }
    }
}

/// One tile of quick settings. Names this version does not know are kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tile {
    pub name: String,
    #[serde(default = "wide")]
    pub wide: bool,
}

fn wide() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct QuickSettings {
    /// In order; empty means the default. A list that cannot be read is the
    /// default too, and the rest of the section stays.
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Vec::is_empty")]
    pub tiles: Vec<Tile>,
    /// Moving one screen's brightness moves the others by the same share.
    pub all_screens_together: bool,
}

fn lenient<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Tile>, D::Error> {
    let value = toml::Value::deserialize(d)?;
    Ok(value.try_into().unwrap_or_default())
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Settings {
    pub appearance: Appearance,
    pub taskbar: Taskbar,
    pub start: Start,
    pub clock: Clock,
    pub top_bar: TopBar,
    pub wallpaper: Wallpaper,
    pub notifications: Notifications,
    pub weather: Weather,
    pub emoji: Emoji,
    pub clipboard: Clipboard,
    pub night_light: NightLight,
    pub battery: Battery,
    pub notices: Notices,
    pub quick_settings: QuickSettings,
}

/// The file as read.
#[derive(Debug, Clone, Default)]
pub struct Loaded {
    pub settings: Settings,
    /// Every section of the file, for programs with sections of their own.
    pub table: toml::Table,
    /// What was wrong, in words for the user.
    pub warnings: Vec<String>,
}

fn section<T: DeserializeOwned + Default>(
    table: &toml::Table,
    name: &str,
    warnings: &mut Vec<String>,
) -> T {
    match table.get(name) {
        None => T::default(),
        Some(v) => v.clone().try_into().unwrap_or_else(|err| {
            warnings.push(format!("[{name}] in settings.toml: {err}"));
            T::default()
        }),
    }
}

pub fn parse(text: &str) -> Loaded {
    let mut warnings = Vec::new();
    let table: toml::Table = toml::from_str(text).unwrap_or_else(|err| {
        warnings.push(format!("settings.toml is not valid, using defaults: {err}"));
        toml::Table::new()
    });
    let w = &mut warnings;
    let settings = Settings {
        appearance: section(&table, "appearance", w),
        taskbar: section(&table, "taskbar", w),
        start: section(&table, "start", w),
        clock: section(&table, "clock", w),
        top_bar: section(&table, "top_bar", w),
        wallpaper: section(&table, "wallpaper", w),
        notifications: section(&table, "notifications", w),
        weather: section(&table, "weather", w),
        emoji: section(&table, "emoji", w),
        clipboard: section(&table, "clipboard", w),
        night_light: section(&table, "night_light", w),
        battery: section(&table, "battery", w),
        notices: section(&table, "notices", w),
        quick_settings: section(&table, "quick_settings", w),
    };
    Loaded {
        settings,
        table,
        warnings,
    }
}

fn xdg(var: &str, fallback: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(fallback)))
}

/// `$XDG_CONFIG_HOME/nexus`.
pub fn config_dir() -> Option<PathBuf> {
    Some(xdg("XDG_CONFIG_HOME", ".config")?.join("nexus"))
}

/// `$XDG_DATA_HOME/nexus`, for state such as pinned clipboard items.
pub fn data_dir() -> Option<PathBuf> {
    Some(xdg("XDG_DATA_HOME", ".local/share")?.join("nexus"))
}

/// `$XDG_CACHE_HOME/nexus`.
pub fn cache_dir() -> Option<PathBuf> {
    Some(xdg("XDG_CACHE_HOME", ".cache")?.join("nexus"))
}

pub fn path() -> Option<PathBuf> {
    Some(config_dir()?.join("settings.toml"))
}

/// Read the settings. A missing file is the defaults, not a problem.
pub fn load() -> Loaded {
    let Some(path) = path() else {
        return Loaded::default();
    };
    match std::fs::read_to_string(&path) {
        Ok(text) => parse(&text),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Loaded::default(),
        Err(err) => Loaded {
            warnings: vec![format!("cannot read {}: {err}", path.display())],
            ..Loaded::default()
        },
    }
}

/// Write a file so that readers see the old content or the new, never half.
/// Only the user can read it.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    std::fs::create_dir_all(dir)?;
    let mut name = path
        .file_name()
        .ok_or(io::ErrorKind::InvalidInput)?
        .to_owned();
    name.push(format!(".{}.tmp", std::process::id()));
    let tmp = dir.join(name);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    std::fs::rename(&tmp, path)
}

fn put<T: Serialize>(table: &mut toml::Table, name: &str, value: &T) -> io::Result<()> {
    let value = toml::Value::try_from(value).map_err(io::Error::other)?;
    table.insert(name.into(), value);
    Ok(())
}

/// The file's new text: `s` over whatever else `old` holds.
pub fn merge(old: &str, s: &Settings) -> io::Result<String> {
    let mut t: toml::Table = toml::from_str(old).unwrap_or_default();
    put(&mut t, "appearance", &s.appearance)?;
    put(&mut t, "taskbar", &s.taskbar)?;
    put(&mut t, "start", &s.start)?;
    put(&mut t, "clock", &s.clock)?;
    put(&mut t, "top_bar", &s.top_bar)?;
    put(&mut t, "wallpaper", &s.wallpaper)?;
    put(&mut t, "notifications", &s.notifications)?;
    put(&mut t, "weather", &s.weather)?;
    put(&mut t, "emoji", &s.emoji)?;
    put(&mut t, "clipboard", &s.clipboard)?;
    put(&mut t, "night_light", &s.night_light)?;
    put(&mut t, "battery", &s.battery)?;
    put(&mut t, "notices", &s.notices)?;
    put(&mut t, "quick_settings", &s.quick_settings)?;
    toml::to_string_pretty(&t).map_err(io::Error::other)
}

/// Save the settings, keeping other programs' sections. A file that could
/// not be read as TOML is kept beside the new one.
pub fn save(s: &Settings) -> io::Result<()> {
    let path = path().ok_or(io::ErrorKind::NotFound)?;
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    if toml::from_str::<toml::Table>(&old).is_err() {
        std::fs::rename(&path, path.with_extension("toml.bad"))?;
    }
    write_atomic(&path, merge(&old, s)?.as_bytes())
}

/// A new inotify instance. A user has only so many; when all are taken, this
/// waits for one instead of failing, trying again after 1 s, then up to 30 s.
pub fn notifier() -> io::Result<std::os::fd::OwnedFd> {
    use rustix::fs::inotify::{self, CreateFlags};
    let mut pause = 1;
    loop {
        match inotify::init(CreateFlags::CLOEXEC) {
            Err(rustix::io::Errno::MFILE) => {
                std::thread::sleep(std::time::Duration::from_secs(pause));
                pause = (pause * 2).min(30);
            }
            result => return result.map_err(Into::into),
        }
    }
}

/// Call `changed` whenever the settings file is written, replaced or removed.
/// Sleeps on inotify; nothing polls.
pub fn watch(mut changed: impl FnMut() + Send + 'static) -> io::Result<()> {
    use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
    let dir = config_dir().ok_or(io::ErrorKind::NotFound)?;
    std::fs::create_dir_all(&dir)?;
    let start = move |fd: &std::os::fd::OwnedFd| {
        inotify::add_watch(
            fd,
            &dir,
            WatchFlags::CLOSE_WRITE | WatchFlags::MOVED_TO | WatchFlags::DELETE,
        )
    };
    let first = match inotify::init(CreateFlags::CLOEXEC) {
        Ok(fd) => {
            start(&fd)?;
            Some(fd)
        }
        Err(rustix::io::Errno::MFILE) => None,
        Err(err) => return Err(err.into()),
    };
    std::thread::Builder::new()
        .name("settings-watch".into())
        .spawn(move || {
            let fd = match first {
                Some(fd) => fd,
                None => {
                    let Ok(fd) = notifier() else { return };
                    if start(&fd).is_err() {
                        return;
                    }
                    // Written while nobody watched, perhaps.
                    changed();
                    fd
                }
            };
            let mut buffer = [std::mem::MaybeUninit::uninit(); 4096];
            let mut reader = inotify::Reader::new(&fd, &mut buffer);
            loop {
                let mut hit = false;
                loop {
                    match reader.next() {
                        Ok(event) => {
                            hit |= event
                                .file_name()
                                .is_some_and(|n| n.to_bytes() == b"settings.toml");
                        }
                        Err(rustix::io::Errno::INTR) => continue,
                        Err(_) => return,
                    }
                    if reader.is_buffer_empty() {
                        break;
                    }
                }
                if hit {
                    changed();
                }
            }
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_broken_tile_list_is_the_default_and_nothing_else_is_lost() {
        let text = "[quick_settings]\ntiles = 7\nall_screens_together = true\n[battery]\npercent = \"inside\"\n";
        let loaded = super::parse(text);
        assert!(loaded.settings.quick_settings.tiles.is_empty());
        assert!(loaded.settings.quick_settings.all_screens_together);
        assert_eq!(loaded.settings.battery.percent, super::Percent::Inside);
    }

    #[test]
    fn tiles_keep_their_order_through_a_save() {
        let mut s = super::Settings::default();
        s.quick_settings.tiles = ["dark", "from-the-future", "wifi"]
            .map(|n| super::Tile {
                name: n.into(),
                wide: n != "dark",
            })
            .to_vec();
        let text = super::merge("[bindings]\nx = 1\n", &s).unwrap();
        assert_eq!(super::parse(&text).settings, s);
        assert!(text.contains("[bindings]"));
    }

    use super::*;

    #[test]
    fn a_bad_section_falls_back_alone_and_says_so() {
        let l = parse("[appearance]\ndark = true\n[taskbar]\nsize = \"huge\"\n");
        assert!(l.settings.appearance.dark);
        assert_eq!(l.settings.taskbar.size, BarSize::Medium);
        assert_eq!(l.warnings.len(), 1, "{:?}", l.warnings);
        let l = parse("not [ toml");
        assert_eq!(l.settings, Settings::default());
        assert_eq!(l.warnings.len(), 1);
    }

    #[test]
    fn night_light_schedule_may_cross_midnight() {
        let mut n = NightLight {
            scheduled: true,
            ..NightLight::default()
        };
        assert!(n.in_schedule(23 * 60) && n.in_schedule(6 * 60 + 59));
        assert!(!n.in_schedule(7 * 60) && !n.in_schedule(12 * 60));
        n.from = "09:00".into();
        n.to = "17:00".into();
        assert!(n.in_schedule(9 * 60) && !n.in_schedule(8 * 60));
        n.from = "nonsense".into();
        assert!(!n.in_schedule(12 * 60));
    }

    #[test]
    fn saving_keeps_other_sections() {
        let mut s = Settings::default();
        s.appearance.accent = "#112233".into();
        s.weather.city = Some(City {
            name: "Chennai".into(),
            latitude: 13.08,
            longitude: 80.27,
        });
        let text = merge("[bindings]\n\"super+g\" = \"overview\"\n", &s).unwrap();
        let l = parse(&text);
        assert!(l.warnings.is_empty(), "{:?}", l.warnings);
        assert_eq!(l.settings, s);
        assert_eq!(l.settings.appearance.accent_rgb(), 0x112233);
        assert!(l.table.contains_key("bindings"));
    }

    #[test]
    fn writes_are_atomic_and_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("nexus-config-{}", std::process::id()));
        let file = dir.join("a/b.toml");
        write_atomic(&file, b"one").unwrap();
        write_atomic(&file, b"two").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"two");
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(std::fs::read_dir(dir.join("a")).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
