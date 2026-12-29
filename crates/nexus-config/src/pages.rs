//! The categories and pages of Settings, and every row that search can find,
//! for the app and for the desktop search. `words` are other names people use.

/// A category of the side bar, or a page under one. `id` is what
/// `nexus-settings --page` takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Page {
    pub id: &'static str,
    pub name: &'static str,
    /// The category it is found under; a category names itself.
    pub category: &'static str,
    /// One line about what is on it.
    pub help: &'static str,
}

/// In the order of the side bar.
pub const CATEGORIES: &[Page] = &[
    category("home", "Home"),
    category("system", "System"),
    category("devices", "Bluetooth and devices"),
    category("network", "Network and internet"),
    category("personalize", "Personalize"),
    category("accounts", "Accounts"),
    category("time", "Time and language"),
    category("accessibility", "Accessibility"),
    category("privacy", "Privacy and security"),
    category("wellbeing", "Digital wellbeing"),
    category("backup", "Backup"),
    category("update", "Update"),
];

/// In the order shown in their category.
#[rustfmt::skip]
pub const PAGES: &[Page] = &[
    page("display", "Display", "system", "Screens, scale, brightness, night light"),
    page("sound", "Sound", "system", "Output, input, volume of each app"),
    page("notifications", "Notifications", "system", "Pop-up messages, do not disturb"),
    page("power", "Power and battery", "system", "Power mode, screen off, charge limit"),
    page("windows", "Windows and workspaces", "system", "Snapping, gaps, hot corners"),
    page("shortcuts", "Keyboard shortcuts", "system", "See and search every shortcut"),
    page("boot", "Boot menu", "system", "What starts, in which order, after how long"),
    page("remote", "Remote desktop", "system", "Let other computers connect to this one"),
    page("about", "About", "system", "This computer, hardware, versions"),
    page("developer", "Developer", "system", "Who makes NexusOS"),
    page("bluetooth", "Bluetooth", "devices", "Earphones, keyboards, phones"),
    page("mouse", "Touchpad and mouse", "devices", "Speed, tapping, scrolling, gestures"),
    page("keyboard", "Keyboard", "devices", "Layouts, repeat speed"),
    page("printers", "Printers and scanners", "devices", "Add printers, waiting pages, ink"),
    page("casting", "Casting", "devices", "Show the screen on a television, find devices"),
    page("wifi", "Wi-Fi", "network", "Networks near you, saved networks"),
    page("ethernet", "Ethernet and IP", "network", "Cable connection, IP address"),
    page("hotspot", "Mobile hotspot", "network", "Share this connection with your phone"),
    page("vpn", "VPN", "network", "WireGuard and OpenVPN"),
    page("proxy", "Proxy", "network", "A server in between"),
    page("colours", "Colours", "personalize", "Dark or light, accent colour"),
    page("background", "Background", "personalize", "Your wallpaper and how it fits"),
    page("taskbar", "Task bar and Start", "personalize", "Position, size, search, weather, top bar"),
    page("motion", "Animations", "personalize", "Motion everywhere"),
    page("account", "Your account", "accounts", "Name and password"),
    page("signin", "Sign-in options", "accounts", "PIN and fingerprint"),
    page("date", "Date and time", "time", "Time zone, clock"),
    page("language", "Language and formats", "time", "Texts, dates, numbers"),
    page("seeing", "Seeing", "accessibility", "Text size, contrast, pointer"),
    page("movement", "Motion", "accessibility", "Fewer moving things"),
    page("camera", "Camera, microphone, location", "privacy", "Which apps may use them"),
    page("firewall", "Firewall and encryption", "privacy", "Protection of this computer"),
    page("lock", "Lock screen", "privacy", "What it shows while locked"),
    page("recent", "Recently used", "privacy", "Files and programs in search"),
];

const fn category(id: &'static str, name: &'static str) -> Page {
    Page {
        id,
        name,
        category: id,
        help: "",
    }
}

const fn page(
    id: &'static str,
    name: &'static str,
    category: &'static str,
    help: &'static str,
) -> Page {
    Page {
        id,
        name,
        category,
        help,
    }
}

/// The page or category with this id. The ids of the pages before there were
/// categories are all still one of the two.
pub fn find(id: &str) -> Option<&'static Page> {
    PAGES.iter().chain(CATEGORIES).find(|p| p.id == id)
}

pub fn page_name(id: &str) -> Option<&'static str> {
    find(id).map(|p| p.name)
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
    // Update
    e(
        "update",
        "state",
        "Check for updates",
        "update upgrade windows version new release security patch nexusos software",
    ),
    e("update", "news", "What's new", "update upgrade version release notes changes"),
    e("update", "auto", "Install updates by themselves", "automatic update upgrade windows security fixes"),
    e("update", "ask", "Ask before a new version", "update upgrade install automatic"),
    e("update", "from", "I use the computer from", "active hours restart update until"),
    e("update", "pause", "Pause updates", "stop delay postpone upgrade"),
    e("update", "update-metered", "Do not use metered networks for updates", "data limit mobile hotspot upgrade"),
    e("notifications", "update-notices", "Say when an update is there", "notify upgrade new version"),
    e("update", "channel", "Update channel", "stable test beta version upgrade"),
    e("update", "undo", "Undo the last update", "go back rollback version upgrade history"),
    e("update", "make-point", "Make a restore point", "backup snapshot go back rollback timeshift system"),
    // Backup
    e("backup", "now", "Back up now", "backup running copy save files usb disk safe lost deleted external drive"),
    e("backup", "restore", "Bring files back", "backup restore recover deleted lost older version undo file"),
    e("backup", "plan", "Back up every day", "backup schedule daily weekly automatic plan"),
    e("backup", "keep", "Keep older versions", "backup history versions how long"),
    e("backup", "whole-home", "Back up everything in the home folder", "backup which folders documents pictures"),
    e("backup", "add", "Back up another folder", "backup which folders add"),
    e("backup", "password", "Backup password", "backup encryption secret protect"),
    e("backup", "change", "Where the backup is kept", "backup disk folder it usb change"),
    e("backup", "stop-using", "Stop using this backup", "backup off remove turn"),
    // Network
    e(
        "wifi",
        "wifi",
        "Wi-Fi",
        "wireless internet networks wlan connect",
    ),
    e(
        "wifi",
        "airplane",
        "Aeroplane mode",
        "airplane flight radios off",
    ),
    e(
        "wifi",
        "wifi-hidden",
        "Join a hidden network",
        "ssid wifi",
    ),
    e("ethernet", "ethernet", "Ethernet", "cable wired lan"),
    e(
        "hotspot",
        "hotspot",
        "Mobile hotspot",
        "share internet tethering access point",
    ),
    e("vpn", "vpn", "VPN", "wireguard openvpn private network"),
    e("proxy", "proxy", "Proxy", "http socks server"),
    e(
        "ethernet",
        "ip",
        "IP address and DNS",
        "ipv4 gateway router manual static dhcp",
    ),
    // Bluetooth and devices
    e(
        "bluetooth",
        "bluetooth",
        "Bluetooth",
        "wireless pair headphones devices",
    ),
    e(
        "bluetooth",
        "bt-pair",
        "Add a Bluetooth device",
        "pair new connect",
    ),
    e(
        "printers",
        "printer-add",
        "Add a printer",
        "printers print cups scanners ink queue",
    ),
    e(
        "casting",
        "cast-how",
        "Cast to a TV or speaker",
        "cast casting chromecast tv television miracast dlna wireless display mirror",
    ),
    e(
        "remote",
        "remote-on",
        "Let others connect to this computer",
        "remote desktop rdp access from another computer phone screen sharing",
    ),
    e(
        "remote",
        "remote-account",
        "Name and password",
        "remote desktop rdp sign in user password for connecting",
    ),
    e(
        "remote",
        "remote-generate",
        "Password made for you",
        "remote desktop rdp generate random password",
    ),
    e(
        "remote",
        "remote-vpn",
        "Over the internet",
        "remote desktop vpn router port forwarding",
    ),
    e(
        "mouse",
        "mouse-speed",
        "Mouse speed",
        "pointer sensitivity cursor faster slower",
    ),
    e(
        "mouse",
        "mouse-natural",
        "Mouse natural scrolling",
        "reverse scroll direction",
    ),
    e("mouse", "mouse-left", "Left handed mouse", "swap buttons"),
    e(
        "mouse",
        "find-pointer",
        "Show the pointer with Ctrl twice",
        "find locate lost cursor",
    ),
    e(
        "mouse",
        "touchpad-speed",
        "Touchpad speed",
        "trackpad pointer sensitivity",
    ),
    e(
        "mouse",
        "touchpad-scroll",
        "Touchpad scroll speed",
        "trackpad scrolling two fingers faster slower sensitivity wheel",
    ),
    e("mouse", "tap", "Tap to click", "touchpad trackpad tap"),
    e(
        "mouse",
        "touchpad-natural",
        "Touchpad natural scrolling",
        "trackpad reverse scroll direction",
    ),
    e(
        "mouse",
        "dwt",
        "Ignore touchpad while typing",
        "trackpad palm disable",
    ),
    e(
        "mouse",
        "gesture-workspaces",
        "Swipe sideways for workspaces",
        "three finger gesture touchpad",
    ),
    e(
        "mouse",
        "gesture-overview",
        "Swipe up for Overview",
        "three finger gesture touchpad",
    ),
    e(
        "mouse",
        "gesture-desktop",
        "Swipe down to show desktop",
        "three finger gesture touchpad",
    ),
    e(
        "mouse",
        "touch-edge-swipes",
        "Edge swipes",
        "touch screen touchscreen swipe overview quick settings start",
    ),
    e(
        "keyboard",
        "layouts",
        "Keyboard layouts",
        "language tamil input typing keyboard",
    ),
    e(
        "keyboard",
        "repeat-rate",
        "Key repeat speed",
        "keyboard held key",
    ),
    e(
        "keyboard",
        "repeat-delay",
        "Delay before a key repeats",
        "keyboard held key",
    ),
    e(
        "keyboard",
        "num-lock",
        "Num Lock on at start",
        "numlock number pad keypad keyboard",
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
    e("display", "resolution", "Resolution", "screen size pixels monitor display"),
    e("display", "rate", "Refresh rate", "hertz hz smooth frequency monitor"),
    e(
        "display",
        "orientation",
        "Orientation",
        "rotate rotation portrait landscape turn transform",
    ),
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
        "hdr",
        "HDR",
        "high dynamic range hdr10 wide colours color bright video games tv",
    ),
    e(
        "display",
        "hdr-brightness",
        "SDR brightness",
        "hdr nits normal apps white",
    ),
    e(
        "display",
        "night-light",
        "Night light",
        "warm blue light eyes blue filter",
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
        "speakers headphones hdmi play through audio playback",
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
        "boot login sound startup boot",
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
        "blank idle timeout sleep timeout display",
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
        "colours",
        "theme",
        "Dark mode",
        "light theme night mode appearance",
    ),
    e(
        "colours",
        "theme-auto",
        "Dark mode by time",
        "automatic schedule sunset theme",
    ),
    e(
        "colours",
        "accent-auto",
        "Accent colour from the wallpaper",
        "automatic match picture dynamic theme",
    ),
    e(
        "colours",
        "accent",
        "Accent colour",
        "color highlight theme",
    ),
    e(
        "colours",
        "start-screen",
        "Start and shutdown screen",
        "boot animation splash background black ring",
    ),
    e(
        "background",
        "wallpaper",
        "Wallpaper",
        "background picture desktop image",
    ),
    e(
        "background",
        "wallpaper-fit",
        "Picture fit",
        "fill stretch center wallpaper",
    ),
    e(
        "taskbar",
        "taskbar-align",
        "Task bar icon position",
        "center left taskbar start",
    ),
    e(
        "taskbar",
        "taskbar-size",
        "Task bar size",
        "height icons small large taskbar",
    ),
    e(
        "taskbar",
        "taskbar-hide",
        "Hide the task bar automatically",
        "auto hide taskbar",
    ),
    e(
        "taskbar",
        "taskbar-labels",
        "Names of open apps",
        "labels taskbar",
    ),
    e(
        "taskbar",
        "taskbar-search",
        "Search on the task bar",
        "taskbar search box",
    ),
    e(
        "taskbar",
        "taskbar-weather",
        "Weather on the task bar",
        "taskbar temperature",
    ),
    e(
        "taskbar",
        "taskbar-all",
        "Task bar on every screen",
        "monitors taskbar",
    ),
    e(
        "taskbar",
        "start-recent",
        "Recent files in Start",
        "start menu history",
    ),
    e("taskbar", "tray", "Icons of running apps", "app tray system tray background icons indicator"),
    e("taskbar", "top-bar", "Top bar", "panel clock status"),
    e(
        "taskbar",
        "clock-date",
        "Date beside the clock",
        "top bar show date",
    ),
    e(
        "motion",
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
        "join",
        "Join new workspaces",
        "tile tiling share space windows",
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
        "date",
        "auto-time",
        "Set the time automatically",
        "ntp network clock sync",
    ),
    e("date", "timezone", "Time zone", "region city utc"),
    e("date", "h24", "24-hour clock", "time format am pm"),
    e(
        "language",
        "language",
        "Language",
        "locale tamil english translation",
    ),
    e(
        "language",
        "formats",
        "Formats",
        "date number currency region locale",
    ),
    e(
        "language",
        "keyboards",
        "Keyboards and input languages",
        "layout tamil typing",
    ),
    // Digital wellbeing
    e(
        "wellbeing",
        "wellbeing-on",
        "Count my time at the screen",
        "screen time usage app limits digital wellbeing health",
    ),
    e(
        "wellbeing",
        "evening",
        "Quiet and warm in the evening",
        "bedtime night light grey grayscale do not disturb wellbeing",
    ),
    e(
        "wellbeing",
        "break-eyes",
        "Look away every 20 minutes",
        "break reminder eyes rest wellbeing",
    ),
    e(
        "wellbeing",
        "break-stand",
        "Stand up every hour",
        "break reminder move rest wellbeing",
    ),
    e(
        "wellbeing",
        "limits",
        "App limits",
        "time limit per app a day block screen time wellbeing",
    ),
    e(
        "wellbeing",
        "wellbeing-keep",
        "Keep for",
        "screen time history weeks wellbeing",
    ),
    e(
        "wellbeing",
        "wellbeing-delete",
        "Delete all that was counted",
        "clear screen time history privacy wellbeing",
    ),
    // Privacy and security
    e(
        "recent",
        "recent-keep",
        "Keep recently used files and programs",
        "history recent search privacy",
    ),
    e(
        "recent",
        "recent-clear",
        "Clear recently used",
        "clear the list history delete empty recent privacy",
    ),
    e(
        "camera",
        "camera",
        "Camera",
        "webcam permission privacy apps",
    ),
    e(
        "camera",
        "microphone",
        "Microphone",
        "mic permission privacy apps recording",
    ),
    e(
        "camera",
        "location",
        "Location",
        "gps where permission privacy",
    ),
    e(
        "camera",
        "screen-share",
        "Screen sharing",
        "record capture permission privacy",
    ),
    e(
        "firewall",
        "firewall",
        "Firewall",
        "network security nftables",
    ),
    e(
        "firewall",
        "encryption",
        "Disk encryption",
        "luks encrypted security",
    ),
    e(
        "firewall",
        "secure-boot",
        "Secure Boot",
        "uefi security startup",
    ),
    // Accessibility
    e(
        "seeing",
        "text-size",
        "Text size",
        "larger font bigger letters",
    ),
    e(
        "seeing",
        "pointer-size",
        "Pointer size",
        "mouse cursor bigger",
    ),
    e(
        "seeing",
        "contrast",
        "High contrast",
        "visibility lines stronger",
    ),
    e(
        "movement",
        "less-motion",
        "Less motion",
        "animations reduce effects",
    ),
    // Accounts and sign-in
    e("account", "account-name", "Your name", "user full name account"),
    e("account", "account-password", "Password", "change sign in account"),
    e("signin", "pin", "PIN", "sign in unlock code number password windows hello and fingerprint"),
    e("signin", "finger", "Fingerprint", "sign in unlock reader biometric windows hello"),
    e("signin", "face", "Face unlock", "sign in camera infrared biometric windows hello"),
    e("signin", "face-admin", "Face unlock for administrator actions", "password window camera"),
    // Camera, microphone, location
    e("camera", "camera-allowed", "Camera on or off", "webcam privacy switch"),
    e("camera", "microphone-allowed", "Microphone on or off", "mic mute privacy switch"),
    e("camera", "location-allowed", "Location on or off", "gps privacy switch"),
    // Lock screen
    e("lock", "lock-weather", "Weather on the lock screen", "locked"),
    e("lock", "lock-music", "Music on the lock screen", "locked media controls"),
    e("lock", "lock-notices", "Notifications on the lock screen", "locked count text"),
    // Shortcuts
    e("shortcuts", "shortcut-search", "Keyboard shortcuts", "search the shortcuts keys hotkeys win super"),
    // Boot menu
    e("boot", "boot-time", "Boot menu waiting time", "grub timeout startup seconds"),
    e("boot", "boot-last", "Start the one used last", "grub default remember system"),
    e("boot", "boot-look", "Menu look", "boot menu grub theme colour plain accent"),
    e("boot", "boot-large", "Text size of the boot menu", "grub large font"),
    e("boot", "boot-older", "Older kernels in a submenu", "grub linux previous version"),
    e("boot", "boot-safe", "Safe graphics entry", "nomodeset black screen boot grub"),
    e("boot", "boot-words", "Extra kernel words", "parameters command line boot grub options"),
    e("boot", "boot-scan", "Scan for systems", "grub windows linux dual boot find"),
    e("boot", "boot-restore", "Restore the standard menu", "grub reset startup default"),
    // About
    e(
        "about",
        "computer-name",
        "Computer name",
        "hostname rename device",
    ),
    e("about", "version", "Version", "nexusos os release about this system"),
    e(
        "about",
        "hardware",
        "Hardware",
        "processor memory disk graphics model cpu ram",
    ),
    e("about", "licences", "Licences", "license open source legal"),
    e(
        "about",
        "developer",
        "Developer",
        "developer contributors github credits who made author chandirasegaran",
    ),
    e(
        "developer",
        "developer-card",
        "Chandirasegaran",
        "developer contributors github credits who made author chandirasegaran",
    ),
    e(
        "developer",
        "source",
        "Source code",
        "github nexus-os repository open source",
    ),
    e(
        "developer",
        "website",
        "Website",
        "nexusos home page online",
    ),
    e(
        "about",
        "copy-info",
        "Copy for support",
        "details system information",
    ),
    // Rows that are not on every computer
    e(
        "account",
        "account-login",
        "Sign-in name",
        "user login username",
    ),
    e(
        "account",
        "account-type",
        "Account type",
        "administrator admin standard user",
    ),
    e(
        "signin",
        "pin-at-start",
        "PIN right after start-up",
        "sign in boot restart",
    ),
    e(
        "signin",
        "pin-auto",
        "PIN opens without Enter",
        "automatic unlock auto submit",
    ),
    e(
        "hotspot",
        "hotspot-setup",
        "Hotspot name and password",
        "share internet wifi key",
    ),
    e(
        "wifi",
        "metered",
        "Metered connection",
        "data limit save mobile",
    ),
    e(
        "wifi",
        "private-address",
        "Private Wi-Fi address",
        "random mac privacy",
    ),
    e(
        "proxy",
        "proxy-server",
        "Proxy server",
        "address port http socks",
    ),
    e(
        "display",
        "main-screen",
        "Main screen",
        "primary monitor task bar taskbar which screen",
    ),
    e(
        "display",
        "identify",
        "Which screen is which",
        "identify detect number monitor",
    ),
    e(
        "background",
        "wallpaper-screen",
        "Choose for",
        "wallpaper per screen monitor",
    ),
    e(
        "background",
        "wallpaper-file",
        "Another picture",
        "wallpaper choose browse file photo",
    ),
    e(
        "printers",
        "printer-paper",
        "Paper size",
        "a4 letter printer",
    ),
    e(
        "printers",
        "printer-sides",
        "Print on",
        "both sides duplex double printer",
    ),
    e(
        "printers",
        "printer-default",
        "Default printer",
        "printing main",
    ),
    e(
        "printers",
        "printer-remove",
        "Remove this printer",
        "delete printer",
    ),
    e(
        "printers",
        "scanners",
        "Scanners",
        "scan scanner document",
    ),
    e(
        "shortcuts",
        "keys-find",
        "Find by pressing keys",
        "shortcut search keyboard",
    ),
    e(
        "shortcuts",
        "keys-new",
        "A shortcut that starts a program",
        "custom hotkey add app key",
    ),
    e(
        "shortcuts",
        "keys-reset",
        "Every shortcut as it was",
        "reset default shortcuts restore",
    ),
    e(
        "shortcuts",
        "start-key",
        "Open Start",
        "windows super win key",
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
        let page = find(e.page);
        let under = page.and_then(|p| page_name(p.category));
        let all = format!(
            "{name} {} {} {}",
            e.words,
            page.map_or("", |p| p.name).to_lowercase(),
            under.unwrap_or_default().to_lowercase()
        );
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
    fn every_page_is_in_a_category_and_old_ids_still_work() {
        for p in PAGES {
            assert!(CATEGORIES.iter().any(|c| c.id == p.category), "{}", p.id);
            assert!(CATEGORIES.iter().all(|c| c.id != p.id), "{}", p.id);
        }
        for old in [
            "network", "devices", "display", "sound", "notifications", "power",
            "personalize", "windows", "time", "privacy", "accessibility", "about",
        ] {
            assert!(find(old).is_some(), "{old}");
        }
    }

    #[test]
    fn found_by_name_and_by_other_words() {
        let first = |q: &str| search(q).first().map(|e| e.row);
        assert_eq!(first("night mode"), Some("theme"));
        assert_eq!(first("dark"), Some("theme"));
        assert_eq!(first("Night li"), Some("night-light"));
        assert_eq!(first("trackpad tap"), Some("tap"));
        for q in ["hdr", "HDR", "hd", "high dynamic range", "display hdr"] {
            assert_eq!(first(q), Some("hdr"), "{q}");
        }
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
