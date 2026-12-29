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
    Downloads,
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
    Document,
    Markdown,
    Spreadsheet,
    Pdf,
    Slides,
    Ebook,
    Drawing,
    Raw,
    Song,
    Playlist,
    Video,
    Subtitles,
    Font,
    Tarball,
    Packed,
    Package,
    Apk,
    Program,
    WinProgram,
    Disc,
    VDisk,
    Script,
    Web,
    Data,
    Config,
    Database,
    Log,
    Key,
    Checksum,
    Torrent,
    CalendarFile,
    Contact,
    Mail,
    Shortcut,
    Link,
    Backup,
    Model,
    Unknown,
    Empty,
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
        Self::Downloads,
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
        Self::Document,
        Self::Markdown,
        Self::Spreadsheet,
        Self::Pdf,
        Self::Slides,
        Self::Ebook,
        Self::Drawing,
        Self::Raw,
        Self::Song,
        Self::Playlist,
        Self::Video,
        Self::Subtitles,
        Self::Font,
        Self::Tarball,
        Self::Packed,
        Self::Package,
        Self::Apk,
        Self::Program,
        Self::WinProgram,
        Self::Disc,
        Self::VDisk,
        Self::Script,
        Self::Web,
        Self::Data,
        Self::Config,
        Self::Database,
        Self::Log,
        Self::Key,
        Self::Checksum,
        Self::Torrent,
        Self::CalendarFile,
        Self::Contact,
        Self::Mail,
        Self::Shortcut,
        Self::Link,
        Self::Backup,
        Self::Model,
        Self::Unknown,
        Self::Empty,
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

    /// The pictures for kinds of files; no two look alike.
    pub const FILE_TYPES: &'static [IconId] = &[
        Self::Doc,
        Self::Code,
        Self::Image,
        Self::Archive,
        Self::Document,
        Self::Markdown,
        Self::Spreadsheet,
        Self::Pdf,
        Self::Slides,
        Self::Ebook,
        Self::Drawing,
        Self::Raw,
        Self::Song,
        Self::Playlist,
        Self::Video,
        Self::Subtitles,
        Self::Font,
        Self::Tarball,
        Self::Packed,
        Self::Package,
        Self::Apk,
        Self::Program,
        Self::WinProgram,
        Self::Disc,
        Self::VDisk,
        Self::Script,
        Self::Web,
        Self::Data,
        Self::Config,
        Self::Database,
        Self::Log,
        Self::Key,
        Self::Checksum,
        Self::Torrent,
        Self::CalendarFile,
        Self::Contact,
        Self::Mail,
        Self::Shortcut,
        Self::Link,
        Self::Backup,
        Self::Model,
        Self::Unknown,
        Self::Empty,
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
            "org.nexusos.Get" | "nexus-get" => Self::Downloads,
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
            Self::Downloads => include_bytes!("../../../assets/icons/apps-dark/downloads.svg"),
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
            Self::Downloads => include_bytes!("../../../assets/icons/apps/downloads.svg"),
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
            Self::Document => include_bytes!("../../../assets/icons/files/document.svg"),
            Self::Markdown => include_bytes!("../../../assets/icons/files/markdown.svg"),
            Self::Spreadsheet => include_bytes!("../../../assets/icons/files/spreadsheet.svg"),
            Self::Pdf => include_bytes!("../../../assets/icons/files/pdf.svg"),
            Self::Slides => include_bytes!("../../../assets/icons/files/slides.svg"),
            Self::Ebook => include_bytes!("../../../assets/icons/files/ebook.svg"),
            Self::Drawing => include_bytes!("../../../assets/icons/files/drawing.svg"),
            Self::Raw => include_bytes!("../../../assets/icons/files/raw.svg"),
            Self::Song => include_bytes!("../../../assets/icons/files/music.svg"),
            Self::Playlist => include_bytes!("../../../assets/icons/files/playlist.svg"),
            Self::Video => include_bytes!("../../../assets/icons/files/video.svg"),
            Self::Subtitles => include_bytes!("../../../assets/icons/files/subtitles.svg"),
            Self::Font => include_bytes!("../../../assets/icons/files/font.svg"),
            Self::Tarball => include_bytes!("../../../assets/icons/files/tarball.svg"),
            Self::Packed => include_bytes!("../../../assets/icons/files/packed.svg"),
            Self::Package => include_bytes!("../../../assets/icons/files/package.svg"),
            Self::Apk => include_bytes!("../../../assets/icons/files/apk.svg"),
            Self::Program => include_bytes!("../../../assets/icons/files/program.svg"),
            Self::WinProgram => include_bytes!("../../../assets/icons/files/winprogram.svg"),
            Self::Disc => include_bytes!("../../../assets/icons/files/disc.svg"),
            Self::VDisk => include_bytes!("../../../assets/icons/files/vdisk.svg"),
            Self::Script => include_bytes!("../../../assets/icons/files/script.svg"),
            Self::Web => include_bytes!("../../../assets/icons/files/web.svg"),
            Self::Data => include_bytes!("../../../assets/icons/files/data.svg"),
            Self::Config => include_bytes!("../../../assets/icons/files/settings.svg"),
            Self::Database => include_bytes!("../../../assets/icons/files/database.svg"),
            Self::Log => include_bytes!("../../../assets/icons/files/log.svg"),
            Self::Key => include_bytes!("../../../assets/icons/files/key.svg"),
            Self::Checksum => include_bytes!("../../../assets/icons/files/checksum.svg"),
            Self::Torrent => include_bytes!("../../../assets/icons/files/torrent.svg"),
            Self::CalendarFile => include_bytes!("../../../assets/icons/files/calendar.svg"),
            Self::Contact => include_bytes!("../../../assets/icons/files/contact.svg"),
            Self::Mail => include_bytes!("../../../assets/icons/files/mail.svg"),
            Self::Shortcut => include_bytes!("../../../assets/icons/files/shortcut.svg"),
            Self::Link => include_bytes!("../../../assets/icons/files/link.svg"),
            Self::Backup => include_bytes!("../../../assets/icons/files/backup.svg"),
            Self::Model => include_bytes!("../../../assets/icons/files/model.svg"),
            Self::Unknown => include_bytes!("../../../assets/icons/files/unknown.svg"),
            Self::Empty => include_bytes!("../../../assets/icons/files/empty.svg"),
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
            Self::Downloads => "downloads",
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
            Self::Document => "file-document",
            Self::Markdown => "file-markdown",
            Self::Spreadsheet => "file-spreadsheet",
            Self::Pdf => "file-pdf",
            Self::Slides => "file-slides",
            Self::Ebook => "file-ebook",
            Self::Drawing => "file-drawing",
            Self::Raw => "file-raw",
            Self::Song => "file-music",
            Self::Playlist => "file-playlist",
            Self::Video => "file-video",
            Self::Subtitles => "file-subtitles",
            Self::Font => "file-font",
            Self::Tarball => "file-tarball",
            Self::Packed => "file-packed",
            Self::Package => "file-package",
            Self::Apk => "file-apk",
            Self::Program => "file-program",
            Self::WinProgram => "file-winprogram",
            Self::Disc => "file-disc",
            Self::VDisk => "file-vdisk",
            Self::Script => "file-script",
            Self::Web => "file-web",
            Self::Data => "file-data",
            Self::Config => "file-settings",
            Self::Database => "file-database",
            Self::Log => "file-log",
            Self::Key => "file-key",
            Self::Checksum => "file-checksum",
            Self::Torrent => "file-torrent",
            Self::CalendarFile => "file-calendar",
            Self::Contact => "file-contact",
            Self::Mail => "file-mail",
            Self::Shortcut => "file-shortcut",
            Self::Link => "file-link",
            Self::Backup => "file-backup",
            Self::Model => "file-model",
            Self::Unknown => "file-unknown",
            Self::Empty => "file-empty",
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
        assert_eq!(IconId::ALL.len(), 79);
        let drawn: std::collections::HashSet<_> = IconId::FILE_TYPES
            .iter()
            .map(|i| i.svg_bytes())
            .collect();
        assert_eq!(drawn.len(), IconId::FILE_TYPES.len(), "two kinds, one picture");
        let names: std::collections::HashSet<_> = IconId::ALL.iter().map(|i| i.name()).collect();
        assert_eq!(names.len(), IconId::ALL.len());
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
            total > 0 && total < 50_000,
            "unexpected icon bundle size: {total} B"
        );
    }
}
