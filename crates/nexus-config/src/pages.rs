//! Every row of Settings that search can find, for the app and for the desktop
//! search. `words` are other names people use for it.

/// A page of Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Page {
    /// What `nexus-settings --page` takes.
    pub id: &'static str,
    pub name: &'static str,
}

/// In the order of the side bar.
pub const PAGES: &[Page] = &[
    page("network", "Network"),
    page("devices", "Bluetooth and devices"),
    page("display", "Display"),
    page("sound", "Sound"),
    page("notifications", "Notifications"),
    page("power", "Power and battery"),
    page("personalize", "Personalize"),
    page("windows", "Windows and workspaces"),
    page("time", "Time and language"),
    page("privacy", "Privacy and security"),
    page("accessibility", "Accessibility"),
    page("about", "About"),
];

const fn page(id: &'static str, name: &'static str) -> Page {
    Page { id, name }
}

pub fn page_name(id: &str) -> Option<&'static str> {
    PAGES.iter().find(|p| p.id == id).map(|p| p.name)
}

/// One row that can be searched for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub page: &'static str,
    /// What `--row` takes; the row's id in the app.
    pub row: &'static str,
    pub name: &'static str,
    pub words: &'static str,
}

const fn e(
    page: &'static str,
    row: &'static str,
    name: &'static str,
    words: &'static str,
) -> Entry {
    Entry {
        page,
        row,
        name,
        words,
    }
}

pub const ENTRIES: &[Entry] = &[
    // Network
    e(
        "network",
        "wifi",
        "Wi-Fi",
        "wireless internet networks wlan connect",
    ),
    e(
        "network",
        "airplane",
        "Aeroplane mode",
        "airplane flight radios off",
    ),
    e(
        "network",
        "wifi-hidden",
        "Join a hidden network",
        "ssid wifi",
    ),
    e("network", "ethernet", "Ethernet", "cable wired lan"),
    e(
        "network",
        "hotspot",
        "Mobile hotspot",
        "share internet tethering access point",
    ),
    e("network", "vpn", "VPN", "wireguard openvpn private network"),
    e("network", "proxy", "Proxy", "http socks server"),
    e(
        "network",
        "ip",
        "IP address and DNS",
        "ipv4 gateway router manual static dhcp",
    ),
    // Bluetooth and devices
    e(
        "devices",
        "bluetooth",
        "Bluetooth",
        "wireless pair headphones",
    ),
    e(
        "devices",
        "bt-pair",
        "Add a Bluetooth device",
        "pair new connect",
    ),
    e(
        "devices",
        "printers",
        "Printers",
        "print cups scanner add printer",
    ),
    e(
        "devices",
        "mouse-speed",
        "Mouse speed",
        "pointer sensitivity",
    ),
    e(
        "devices",
        "mouse-natural",
        "Mouse natural scrolling",
        "reverse scroll direction",
    ),
    e("devices", "mouse-left", "Left handed mouse", "swap buttons"),
    e(
        "devices",
        "touchpad-speed",
        "Touchpad speed",
        "trackpad pointer sensitivity",
    ),
    e("devices", "tap", "Tap to click", "touchpad trackpad tap"),
    e(
        "devices",
        "touchpad-natural",
        "Touchpad natural scrolling",
        "trackpad reverse scroll direction",
    ),
    e(
        "devices",
        "dwt",
        "Ignore touchpad while typing",
        "trackpad palm disable",
    ),
    e(
        "devices",
        "gesture-workspaces",
        "Swipe sideways for workspaces",
        "three finger gesture touchpad",
    ),
    e(
        "devices",
        "gesture-overview",
        "Swipe up for Overview",
        "three finger gesture touchpad",
    ),
    e(
        "devices",
        "gesture-desktop",
        "Swipe down to show desktop",
        "three finger gesture touchpad",
    ),
    e(
        "devices",
        "layouts",
        "Keyboard layouts",
        "language tamil input typing keyboard",
    ),
    e(
        "devices",
        "repeat-rate",
        "Key repeat speed",
        "keyboard held key",
    ),
    e(
        "devices",
        "repeat-delay",
        "Delay before a key repeats",
        "keyboard held key",
    ),
    // Display
    e(
        "display",
        "arrange",
        "Arrange screens",
        "monitor position multiple displays",
    ),
    e(
        "display",
        "projection",
        "Projection",
        "project duplicate extend mirror second screen",
    ),
    e("display", "resolution", "Resolution", "screen size pixels"),
    e("display", "rate", "Refresh rate", "hertz hz smooth"),
    e(
        "display",
        "scale",
        "Scale",
        "zoom dpi size of everything text bigger",
    ),
    e(
        "display",
        "brightness",
        "Brightness",
        "backlight dim screen",
    ),
    e(
        "display",
        "night-light",
        "Night light",
        "warm blue light eyes",
    ),
    e(
        "display",
        "night-strength",
        "Night light strength",
        "temperature warmer colour",
    ),
    e(
        "display",
        "night-schedule",
        "Night light on a schedule",
        "time automatic",
    ),
    // Sound
    e(
        "sound",
        "output",
        "Output device",
        "speakers headphones hdmi play through",
    ),
    e("sound", "volume", "Volume", "loud sound speaker mute"),
    e("sound", "input", "Input device", "microphone mic record"),
    e(
        "sound",
        "input-volume",
        "Input volume",
        "microphone level gain",
    ),
    e("sound", "meter", "Test your microphone", "level meter mic"),
    e(
        "sound",
        "app-volumes",
        "Volume of each app",
        "mixer per application",
    ),
    e("sound", "test", "Test sound", "speaker check"),
    e(
        "sound",
        "system-sounds",
        "System sounds",
        "event beep alert notification sound",
    ),
    e(
        "sound",
        "startup-sound",
        "Start-up sound",
        "boot login sound",
    ),
    // Notifications
    e(
        "notifications",
        "toasts",
        "Pop-up messages",
        "toast banner notifications",
    ),
    e(
        "notifications",
        "dnd",
        "Do not disturb",
        "quiet silent focus",
    ),
    e(
        "notifications",
        "dnd-schedule",
        "Do not disturb on a schedule",
        "quiet hours night time",
    ),
    e(
        "notifications",
        "toast-seconds",
        "How long messages stay",
        "duration timeout seconds",
    ),
    e(
        "notifications",
        "apps",
        "Notifications of each app",
        "mute application",
    ),
    // Power
    e(
        "power",
        "power-mode",
        "Power mode",
        "performance balanced saver battery",
    ),
    e(
        "power",
        "screen-off",
        "Turn the screen off after",
        "blank idle timeout",
    ),
    e(
        "power",
        "charge-limit",
        "Stop charging at 80 %",
        "battery life care limit",
    ),
    e("power", "battery", "Battery", "health charge level"),
    e(
        "power",
        "battery-percent",
        "Battery percentage",
        "show number icon",
    ),
    // Personalize
    e(
        "personalize",
        "theme",
        "Dark mode",
        "light theme night mode appearance",
    ),
    e(
        "personalize",
        "theme-auto",
        "Dark mode by time",
        "automatic schedule sunset theme",
    ),
    e(
        "personalize",
        "accent",
        "Accent colour",
        "color highlight theme",
    ),
    e(
        "personalize",
        "wallpaper",
        "Wallpaper",
        "background picture desktop image",
    ),
    e(
        "personalize",
        "wallpaper-fit",
        "Picture fit",
        "fill stretch center wallpaper",
    ),
    e(
        "personalize",
        "taskbar-align",
        "Task bar icon position",
        "center left taskbar start",
    ),
    e(
        "personalize",
        "taskbar-size",
        "Task bar size",
        "height icons small large taskbar",
    ),
    e(
        "personalize",
        "taskbar-hide",
        "Hide the task bar automatically",
        "auto hide taskbar",
    ),
    e(
        "personalize",
        "taskbar-labels",
        "Names of open apps",
        "labels taskbar",
    ),
    e(
        "personalize",
        "taskbar-search",
        "Search on the task bar",
        "taskbar search box",
    ),
    e(
        "personalize",
        "taskbar-weather",
        "Weather on the task bar",
        "taskbar temperature",
    ),
    e(
        "personalize",
        "taskbar-all",
        "Task bar on every screen",
        "monitors taskbar",
    ),
    e(
        "personalize",
        "start-recent",
        "Recent files in Start",
        "start menu history",
    ),
    e("personalize", "top-bar", "Top bar", "panel clock status"),
    e(
        "personalize",
        "clock-date",
        "Date beside the clock",
        "top bar show date",
    ),
    e(
        "personalize",
        "motion",
        "Animations",
        "motion effects reduce",
    ),
    // Windows and workspaces
    e(
        "windows",
        "snap",
        "Snap to edges",
        "tile half quarter drag window",
    ),
    e(
        "windows",
        "gap",
        "Gap between windows",
        "space margin tiled snapped",
    ),
    e(
        "windows",
        "corner-top-left",
        "Top left corner",
        "hot corners active screen edge",
    ),
    e(
        "windows",
        "corner-top-right",
        "Top right corner",
        "hot corners active screen edge",
    ),
    e(
        "windows",
        "corner-bottom-left",
        "Bottom left corner",
        "hot corners active screen edge",
    ),
    e(
        "windows",
        "corner-bottom-right",
        "Bottom right corner",
        "hot corners active screen edge show desktop",
    ),
    e(
        "windows",
        "workspace-maps",
        "Workspace maps",
        "virtual desktops top bar always",
    ),
    // Time and language
    e(
        "time",
        "auto-time",
        "Set the time automatically",
        "ntp network clock sync",
    ),
    e("time", "timezone", "Time zone", "region city utc"),
    e("time", "h24", "24-hour clock", "time format am pm"),
    e(
        "time",
        "language",
        "Language",
        "locale tamil english translation",
    ),
    e(
        "time",
        "formats",
        "Formats",
        "date number currency region locale",
    ),
    e(
        "time",
        "keyboards",
        "Keyboards and input languages",
        "layout tamil typing",
    ),
    // Privacy and security
    e(
        "privacy",
        "recent-keep",
        "Keep recently used files and programs",
        "history recent search privacy",
    ),
    e(
        "privacy",
        "recent-clear",
        "Clear recently used",
        "history delete empty recent privacy",
    ),
    e(
        "privacy",
        "camera",
        "Camera",
        "webcam permission privacy apps",
    ),
    e(
        "privacy",
        "microphone",
        "Microphone",
        "mic permission privacy apps recording",
    ),
    e(
        "privacy",
        "location",
        "Location",
        "gps where permission privacy",
    ),
    e(
        "privacy",
        "screen-share",
        "Screen sharing",
        "record capture permission privacy",
    ),
    e(
        "privacy",
        "firewall",
        "Firewall",
        "network security nftables",
    ),
    e(
        "privacy",
        "encryption",
        "Disk encryption",
        "luks encrypted security",
    ),
    e(
        "privacy",
        "secure-boot",
        "Secure Boot",
        "uefi security startup",
    ),
    // Accessibility
    e(
        "accessibility",
        "text-size",
        "Text size",
        "larger font bigger letters",
    ),
    e(
        "accessibility",
        "pointer-size",
        "Pointer size",
        "mouse cursor bigger",
    ),
    e(
        "accessibility",
        "contrast",
        "High contrast",
        "visibility lines stronger",
    ),
    e(
        "accessibility",
        "less-motion",
        "Less motion",
        "animations reduce effects",
    ),
    // About
    e(
        "about",
        "computer-name",
        "Computer name",
        "hostname rename device",
    ),
    e("about", "version", "Version", "nexusos os release"),
    e(
        "about",
        "hardware",
        "Hardware",
        "processor memory disk graphics model cpu ram",
    ),
    e("about", "licences", "Licences", "license open source legal"),
    e(
        "about",
        "copy-info",
        "Copy for support",
        "details system information",
    ),
];

/// The rows that match: by name first, then by other words. `query` is what
/// the user typed.
pub fn search(query: &str) -> Vec<&'static Entry> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    // Every word typed must begin a word of the row or of its page.
    let rank = |e: &Entry| -> Option<u8> {
        let name = e.name.to_lowercase();
        if name.starts_with(&q) {
            return Some(0);
        }
        let begins = |text: &str, w: &str| text.split([' ', '-']).any(|t| t.starts_with(w));
        if q.split_whitespace().all(|w| begins(&name, w)) {
            return Some(1);
        }
        let page = page_name(e.page).unwrap_or_default().to_lowercase();
        let all = format!("{name} {} {page}", e.words);
        q.split_whitespace().all(|w| begins(&all, w)).then_some(2)
    };
    let mut found: Vec<(u8, &Entry)> = ENTRIES.iter().filter_map(|e| Some((rank(e)?, e))).collect();
    found.sort_by_key(|f| f.0);
    found.into_iter().map(|f| f.1).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn found_by_name_and_by_other_words() {
        let first = |q: &str| search(q).first().map(|e| e.row);
        assert_eq!(first("night mode"), Some("theme"));
        assert_eq!(first("dark"), Some("theme"));
        assert_eq!(first("Night li"), Some("night-light"));
        assert_eq!(first("trackpad tap"), Some("tap"));
        assert!(search("").is_empty() && search("zzz").is_empty());
    }

    #[test]
    fn every_entry_is_on_a_page_and_named_once() {
        let mut seen = std::collections::HashSet::new();
        for e in ENTRIES {
            assert!(page_name(e.page).is_some(), "{}", e.row);
            assert!(seen.insert(e.row), "{} twice", e.row);
        }
    }
}
