//! Flat SVG icons drawn as in the desktop prototype, embedded via `include_bytes!`.
//! Total bundle size is ~12 KB for zero-I/O startup in `nexus-greeter`, `nexus-taskbar`, and `nexus-files`.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconId {
    // Apps
    Start,
    Apps,
    Files,
    Settings,
    Terminal,
    Notes,
    Sysmon,
    Calculator,
    Editor,
    Trash,
    Photos,
    Music,
    Calendar,
    Clock,
    Weather,
    // Files & Folders
    Folder,
    FolderDocuments,
    FolderDownloads,
    FolderMusic,
    FolderPictures,
    FolderVideos,
    FolderDesktop,
    FolderPublic,
    FolderTemplates,
    FolderHome,
    Doc,
    Code,
    Image,
    Archive,
    Media,
    // System Tray
    Wifi,
    Volume,
    Battery,
    Bluetooth,
    Search,
    TaskView,
    Widgets,
    Lock,
    Restart,
    Power,
}

impl IconId {
    pub const ALL: &'static [IconId] = &[
        Self::Start,
        Self::Apps,
        Self::Files,
        Self::Settings,
        Self::Terminal,
        Self::Notes,
        Self::Sysmon,
        Self::Calculator,
        Self::Editor,
        Self::Trash,
        Self::Photos,
        Self::Music,
        Self::Calendar,
        Self::Clock,
        Self::Weather,
        Self::Folder,
        Self::FolderDocuments,
        Self::FolderDownloads,
        Self::FolderMusic,
        Self::FolderPictures,
        Self::FolderVideos,
        Self::FolderDesktop,
        Self::FolderPublic,
        Self::FolderTemplates,
        Self::FolderHome,
        Self::Doc,
        Self::Code,
        Self::Image,
        Self::Archive,
        Self::Media,
        Self::Wifi,
        Self::Volume,
        Self::Battery,
        Self::Bluetooth,
        Self::Search,
        Self::TaskView,
        Self::Widgets,
        Self::Lock,
        Self::Restart,
        Self::Power,
    ];

    /// Our own drawing for a program we know by its app id or icon name.
    pub fn for_app(name: &str) -> Option<Self> {
        Some(match name {
            "org.nexusos.Apps" | "nexus-apps" => Self::Apps,
            "org.nexusos.Files" | "nexus-files" | "system-file-manager" => Self::Files,
            "nexus-notes" => Self::Notes,
            "org.nexusos.TextEditor"
            | "nexus-edit"
            | "nexus-editor"
            | "accessories-text-editor" => Self::Editor,
            "org.nexusos.Settings" | "nexus-settings" | "preferences-system" => Self::Settings,
            "foot"
            | "footclient"
            | "foot-server"
            | "org.nexusos.Terminal"
            | "nexus-terminal"
            | "utilities-terminal" => Self::Terminal,
            "org.nexusos.Calculator"
            | "nexus-calculator"
            | "nexus-calc"
            | "accessories-calculator" => Self::Calculator,
            "org.nexusos.Photos" | "nexus-photos" => Self::Photos,
            "org.nexusos.Music" | "nexus-music" => Self::Music,
            "org.nexusos.Calendar" | "nexus-calendar" => Self::Calendar,
            "org.nexusos.Clock" | "nexus-clock" => Self::Clock,
            "nexus-weather" => Self::Weather,
            "org.nexusos.TaskManager" | "nexus-tasks" | "nexus-monitor" => Self::Sysmon,
            "user-trash" => Self::Trash,
            _ => return None,
        })
    }

    /// The drawing for the light or the dark theme. Apps have both; the rest,
    /// and Start, are the same in either.
    pub const fn svg_for(self, dark: bool) -> &'static [u8] {
        if !dark {
            return self.svg_bytes();
        }
        match self {
            Self::Apps => include_bytes!("../../../assets/icons/apps-dark/app-manager.svg"),
            Self::Files => include_bytes!("../../../assets/icons/apps-dark/files.svg"),
            Self::Settings => include_bytes!("../../../assets/icons/apps-dark/settings.svg"),
            Self::Terminal => include_bytes!("../../../assets/icons/apps-dark/terminal.svg"),
            Self::Notes => include_bytes!("../../../assets/icons/apps-dark/notes.svg"),
            Self::Sysmon => include_bytes!("../../../assets/icons/apps-dark/sysmon.svg"),
            Self::Calculator => include_bytes!("../../../assets/icons/apps-dark/calculator.svg"),
            Self::Editor => include_bytes!("../../../assets/icons/apps-dark/editor.svg"),
            Self::Trash => include_bytes!("../../../assets/icons/apps-dark/trash.svg"),
            Self::Photos => include_bytes!("../../../assets/icons/apps-dark/photos.svg"),
            Self::Music => include_bytes!("../../../assets/icons/apps-dark/music.svg"),
            Self::Calendar => include_bytes!("../../../assets/icons/apps-dark/calendar.svg"),
            Self::Clock => include_bytes!("../../../assets/icons/apps-dark/clock.svg"),
            Self::Weather => include_bytes!("../../../assets/icons/apps-dark/weather.svg"),
            _ => self.svg_bytes(),
        }
    }

    /// Returns the raw UTF-8 SVG bytes for this icon (zero heap allocation).
    pub const fn svg_bytes(self) -> &'static [u8] {
        match self {
            Self::Start => include_bytes!("../../../assets/icons/apps/start.svg"),
            Self::Apps => include_bytes!("../../../assets/icons/apps/app-manager.svg"),
            Self::Files => include_bytes!("../../../assets/icons/apps/files.svg"),
            Self::Settings => include_bytes!("../../../assets/icons/apps/settings.svg"),
            Self::Terminal => include_bytes!("../../../assets/icons/apps/terminal.svg"),
            Self::Notes => include_bytes!("../../../assets/icons/apps/notes.svg"),
            Self::Sysmon => include_bytes!("../../../assets/icons/apps/sysmon.svg"),
            Self::Calculator => include_bytes!("../../../assets/icons/apps/calculator.svg"),
            Self::Editor => include_bytes!("../../../assets/icons/apps/editor.svg"),
            Self::Trash => include_bytes!("../../../assets/icons/apps/trash.svg"),
            Self::Photos => include_bytes!("../../../assets/icons/apps/photos.svg"),
            Self::Music => include_bytes!("../../../assets/icons/apps/music.svg"),
            Self::Calendar => include_bytes!("../../../assets/icons/apps/calendar.svg"),
            Self::Clock => include_bytes!("../../../assets/icons/apps/clock.svg"),
            Self::Weather => include_bytes!("../../../assets/icons/apps/weather.svg"),
            Self::Folder => include_bytes!("../../../assets/icons/files/folder.svg"),
            Self::FolderDocuments => {
                include_bytes!("../../../assets/icons/files/folder-documents.svg")
            }
            Self::FolderDownloads => {
                include_bytes!("../../../assets/icons/files/folder-downloads.svg")
            }
            Self::FolderMusic => {
                include_bytes!("../../../assets/icons/files/folder-music.svg")
            }
            Self::FolderPictures => {
                include_bytes!("../../../assets/icons/files/folder-pictures.svg")
            }
            Self::FolderVideos => {
                include_bytes!("../../../assets/icons/files/folder-videos.svg")
            }
            Self::FolderDesktop => {
                include_bytes!("../../../assets/icons/files/folder-desktop.svg")
            }
            Self::FolderPublic => {
                include_bytes!("../../../assets/icons/files/folder-public.svg")
            }
            Self::FolderTemplates => {
                include_bytes!("../../../assets/icons/files/folder-templates.svg")
            }
            Self::FolderHome => {
                include_bytes!("../../../assets/icons/files/folder-home.svg")
            }
            Self::Doc => include_bytes!("../../../assets/icons/files/doc.svg"),
            Self::Code => include_bytes!("../../../assets/icons/files/code.svg"),
            Self::Image => include_bytes!("../../../assets/icons/files/image.svg"),
            Self::Archive => include_bytes!("../../../assets/icons/files/archive.svg"),
            Self::Media => include_bytes!("../../../assets/icons/files/media.svg"),
            Self::Wifi => include_bytes!("../../../assets/icons/system/wifi.svg"),
            Self::Volume => include_bytes!("../../../assets/icons/system/volume.svg"),
            Self::Battery => include_bytes!("../../../assets/icons/system/battery.svg"),
            Self::Bluetooth => include_bytes!("../../../assets/icons/system/bluetooth.svg"),
            Self::Search => include_bytes!("../../../assets/icons/system/search.svg"),
            Self::TaskView => include_bytes!("../../../assets/icons/system/taskview.svg"),
            Self::Widgets => include_bytes!("../../../assets/icons/system/widgets.svg"),
            Self::Lock => include_bytes!("../../../assets/icons/system/lock.svg"),
            Self::Restart => include_bytes!("../../../assets/icons/system/restart.svg"),
            Self::Power => include_bytes!("../../../assets/icons/system/power.svg"),
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Apps => "app-manager",
            Self::Files => "files",
            Self::Settings => "settings",
            Self::Terminal => "terminal",
            Self::Notes => "notes",
            Self::Editor => "editor",
            Self::Sysmon => "sysmon",
            Self::Calculator => "calculator",
            Self::Trash => "trash",
            Self::Photos => "photos",
            Self::Music => "music",
            Self::Calendar => "calendar",
            Self::Clock => "clock",
            Self::Weather => "weather",
            Self::Folder => "folder",
            Self::FolderDocuments => "folder-documents",
            Self::FolderDownloads => "folder-downloads",
            Self::FolderMusic => "folder-music",
            Self::FolderPictures => "folder-pictures",
            Self::FolderVideos => "folder-videos",
            Self::FolderDesktop => "folder-desktop",
            Self::FolderPublic => "folder-public",
            Self::FolderTemplates => "folder-templates",
            Self::FolderHome => "folder-home",
            Self::Doc => "doc",
            Self::Code => "code",
            Self::Image => "image",
            Self::Archive => "archive",
            Self::Media => "media",
            Self::Wifi => "wifi",
            Self::Volume => "volume",
            Self::Battery => "battery",
            Self::Bluetooth => "bluetooth",
            Self::Search => "search",
            Self::TaskView => "taskview",
            Self::Widgets => "widgets",
            Self::Lock => "lock",
            Self::Restart => "restart",
            Self::Power => "power",
        }
    }

    pub fn total_bundle_bytes() -> usize {
        Self::ALL.iter().map(|i| i.svg_bytes().len()).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_icons_are_valid_lightweight_svgs() {
        assert_eq!(IconId::ALL.len(), 40);
        for icon in IconId::ALL {
            let text = std::str::from_utf8(icon.svg_bytes()).expect("valid utf-8 SVG");
            assert!(
                text.starts_with("<svg"),
                "{} missing <svg root",
                icon.name()
            );
            assert!(
                text.trim_end().ends_with("</svg>"),
                "{} missing </svg>",
                icon.name()
            );
            assert!(
                text.len() < 1500,
                "{} too heavy ({} B)",
                icon.name(),
                text.len()
            );
        }
        let total = IconId::total_bundle_bytes();
        assert!(
            total > 0 && total < 20_000,
            "unexpected icon bundle size: {total} B"
        );
    }
}
