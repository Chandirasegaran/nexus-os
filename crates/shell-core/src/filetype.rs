//! What a file is: the words for it and its picture. The one table every view
//! of files uses (Files, the file chooser, search, the archive window).
//!
//! The name decides, helped by the system's shared MIME list. Where the name
//! says nothing, or says one thing and the first bytes say clearly another,
//! the bytes decide (see [`sniff`]).

use crate::icons::IconId;
use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileType {
    pub words: String,
    pub icon: IconId,
}

/// Picture, words, endings, MIME types.
type Row = (IconId, &'static str, &'static str, &'static str);

#[rustfmt::skip]
const TABLE: &[Row] = {
    use IconId as I;
    &[
    (I::Package, "Software package", "deb udeb", "application/vnd.debian.binary-package application/x-deb"),
    (I::Package, "RPM software package", "rpm", "application/x-rpm"),
    (I::Archive, "Zip archive", "zip", "application/zip"),
    (I::Archive, "Java archive", "jar", "application/java-archive application/x-java-archive"),
    (I::Tarball, "Tar archive", "tar", "application/x-tar"),
    (I::Tarball, "Compressed tar archive", "tar.gz tar.xz tar.zst tar.bz2 tar.lz4 tar.lzma tgz txz tbz2 tzst", "application/x-compressed-tar application/x-xz-compressed-tar application/x-zstd-compressed-tar application/x-bzip-compressed-tar application/x-bzip2-compressed-tar"),
    (I::Tarball, "Compressed file", "gz bz2 xz zst lz4 lzma", "application/gzip application/x-bzip2 application/x-xz application/zstd"),
    (I::Packed, "7z archive", "7z", "application/x-7z-compressed"),
    (I::Packed, "RAR archive", "rar", "application/vnd.rar application/x-rar"),
    (I::Packed, "Archive", "cab cpio lzh arj", "application/vnd.ms-cab-compressed application/x-cpio"),
    (I::Program, "AppImage program", "appimage", "application/vnd.appimage application/x-iso9660-appimage"),
    (I::Program, "Program", "bin run", "application/x-executable application/x-pie-executable application/x-sharedlib"),
    (I::Program, "Flatpak package", "flatpak flatpakref snap", "application/vnd.flatpak application/vnd.flatpak.ref"),
    (I::WinProgram, "Windows program", "exe com scr", "application/x-ms-dos-executable application/x-msdownload application/x-msdos-program application/vnd.microsoft.portable-executable"),
    (I::WinProgram, "Windows installer", "msi", "application/x-msi application/x-ole-storage"),
    (I::Apk, "Android package", "apk", "application/vnd.android.package-archive"),
    (I::Disc, "Disc image", "iso img", "application/vnd.efi.iso application/vnd.efi.img application/x-cd-image application/x-raw-disk-image"),
    (I::VDisk, "Virtual disk", "qcow2 qcow vdi vmdk vhd vhdx ova", "application/x-qemu-disk application/x-virtualbox-vdi application/x-vmdk application/x-vhd-disk application/x-vhdx-disk application/x-virtualbox-ova"),
    (I::Pdf, "PDF document", "pdf", "application/pdf"),
    (I::Doc, "Text", "txt text", "text/plain"),
    (I::Markdown, "Markdown document", "md markdown", "text/markdown"),
    (I::Document, "Word document", "doc docx", "application/msword application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
    (I::Document, "Text document", "odt rtf ott pages abw", "application/vnd.oasis.opendocument.text application/rtf"),
    (I::Spreadsheet, "Excel spreadsheet", "xls xlsx xlsm", "application/vnd.ms-excel application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"),
    (I::Spreadsheet, "Spreadsheet", "ods ots", "application/vnd.oasis.opendocument.spreadsheet"),
    (I::Spreadsheet, "CSV table", "csv tsv", "text/csv text/tab-separated-values"),
    (I::Slides, "Presentation", "ppt pptx odp otp ppsx pps", "application/vnd.ms-powerpoint application/vnd.openxmlformats-officedocument.presentationml.presentation application/vnd.oasis.opendocument.presentation"),
    (I::Ebook, "E-book", "epub mobi azw3 fb2 cbz cbr djvu", "application/epub+zip application/x-mobipocket-ebook application/x-fictionbook+xml application/vnd.comicbook+zip image/vnd.djvu"),
    (I::Image, "JPEG picture", "jpg jpeg jpe jfif", "image/jpeg"),
    (I::Image, "PNG picture", "png", "image/png"),
    (I::Image, "GIF picture", "gif", "image/gif"),
    (I::Image, "WebP picture", "webp", "image/webp"),
    (I::Image, "BMP picture", "bmp", "image/bmp"),
    (I::Image, "TIFF picture", "tif tiff", "image/tiff"),
    (I::Image, "HEIC picture", "heic heif", "image/heif image/heic"),
    (I::Image, "AVIF picture", "avif", "image/avif"),
    (I::Image, "Picture", "ico xcf psd kra jxl icns tga ppm pgm pbm", "image/vnd.microsoft.icon image/x-xcf image/vnd.adobe.photoshop image/jxl"),
    (I::Drawing, "SVG drawing", "svg svgz", "image/svg+xml image/svg+xml-compressed"),
    (I::Drawing, "Drawing", "odg ai eps ps vsd", "application/vnd.oasis.opendocument.graphics application/postscript image/x-eps"),
    (I::Raw, "Camera raw picture", "cr2 cr3 crw nef nrw arw srf sr2 dng raf orf rw2 pef srw x3f 3fr erf kdc mrw iiq", "image/x-dcraw image/x-canon-cr2 image/x-canon-cr3 image/x-nikon-nef image/x-sony-arw image/x-adobe-dng image/x-fuji-raf"),
    (I::Music, "Sound", "mp3 ogg oga flac wav m4a opus aac wma aiff aif mka mid midi amr ape wv m4b", "audio/mpeg audio/ogg audio/flac audio/x-wav audio/mp4 audio/aac audio/midi"),
    (I::Playlist, "Playlist", "m3u m3u8 pls xspf wpl", "audio/x-mpegurl application/vnd.apple.mpegurl audio/x-scpls application/xspf+xml"),
    (I::Video, "Video", "mp4 mkv webm avi mov m4v mpg mpeg wmv flv 3gp ogv mts m2ts vob", "video/mp4 video/x-matroska video/webm video/quicktime video/mpeg video/x-msvideo"),
    (I::Subtitles, "Subtitles", "srt ass ssa vtt sub", "application/x-subrip text/x-ssa text/vtt"),
    (I::Font, "Font", "ttf otf ttc woff woff2 pfb pcf bdf", "font/ttf font/otf font/collection font/woff font/woff2 application/x-font-ttf"),
    (I::Script, "Script", "sh bash zsh fish py pl rb lua ps1 bat cmd awk", "application/x-shellscript text/x-python text/x-python3 application/x-perl application/x-ruby text/x-lua"),
    (I::Code, "Source code", "rs c h cpp hpp cc cxx hh java js mjs ts jsx tsx go cs swift kt php css scss sql asm s zig dart vala qml cmake mk patch diff", "text/rust text/x-csrc text/x-chdr text/x-c++src text/x-java text/javascript application/javascript text/css text/x-patch"),
    (I::Web, "Web page", "html htm xhtml mht mhtml", "text/html application/xhtml+xml"),
    (I::Data, "Data file", "json xml yaml yml toml plist ndjson", "application/json application/xml application/yaml application/toml text/xml"),
    (I::Config, "Settings file", "conf ini cfg config env properties service socket timer mount list rules", "text/x-systemd-unit"),
    (I::Database, "Database", "sqlite sqlite3 db db3 mdb accdb", "application/vnd.sqlite3 application/x-sqlite3"),
    (I::Log, "Log", "log journal", "text/x-log"),
    (I::Key, "Key or certificate", "pem crt cer der csr key pfx p12 gpg pgp asc pub kdbx sig", "application/pgp-keys application/pgp-encrypted application/pgp-signature application/x-x509-ca-cert application/pkcs12 application/x-keepass2"),
    (I::Torrent, "Torrent", "torrent", "application/x-bittorrent"),
    (I::CalendarFile, "Calendar", "ics vcs", "text/calendar"),
    (I::Contact, "Contact", "vcf vcard", "text/vcard text/x-vcard"),
    (I::Mail, "E-mail", "eml msg mbox", "message/rfc822 application/mbox application/vnd.ms-outlook"),
    (I::Shortcut, "Shortcut", "desktop lnk url webloc", "application/x-desktop application/x-ms-shortcut"),
    (I::Checksum, "Checksum", "md5 sha1 sha256 sha512 sha256sum sha512sum md5sum b2sum sfv", "text/x-checksum"),
    (I::Backup, "Backup", "bak old orig backup", "application/x-trash"),
    (I::Model, "3D model", "stl obj 3mf gltf glb fbx ply step stp blend dae", "model/stl model/obj model/3mf model/gltf+json model/gltf-binary application/x-blender"),
    ]
};

/// Whole names that have no telling ending.
const NAMES: &[(&str, IconId, &str)] = &[
    ("makefile", IconId::Code, "Source code"),
    ("dockerfile", IconId::Code, "Source code"),
    ("readme", IconId::Doc, "Text"),
    ("license", IconId::Doc, "Text"),
    ("copying", IconId::Doc, "Text"),
    ("sha256sums", IconId::Checksum, "Checksum"),
    ("sha512sums", IconId::Checksum, "Checksum"),
    ("md5sums", IconId::Checksum, "Checksum"),
    ("id_rsa", IconId::Key, "Key or certificate"),
    ("id_ed25519", IconId::Key, "Key or certificate"),
    ("authorized_keys", IconId::Key, "Key or certificate"),
    (".bashrc", IconId::Config, "Settings file"),
    (".profile", IconId::Config, "Settings file"),
    (".zshrc", IconId::Config, "Settings file"),
    (".gitconfig", IconId::Config, "Settings file"),
    (".gitignore", IconId::Config, "Settings file"),
];

fn by_ending() -> &'static HashMap<&'static str, &'static Row> {
    static MAP: OnceLock<HashMap<&'static str, &'static Row>> = OnceLock::new();
    MAP.get_or_init(|| {
        TABLE
            .iter()
            .flat_map(|r| r.2.split(' ').map(move |e| (e, r)))
            .collect()
    })
}

fn by_mime(mime: &str) -> Option<&'static Row> {
    static MAP: OnceLock<HashMap<&'static str, &'static Row>> = OnceLock::new();
    MAP.get_or_init(|| {
        TABLE
            .iter()
            .flat_map(|r| r.3.split(' ').map(move |m| (m, r)))
            .collect()
    })
    .get(mime)
    .copied()
}

/// shared-mime-info's list of endings.
fn globs() -> &'static HashMap<String, String> {
    static GLOBS: OnceLock<HashMap<String, String>> = OnceLock::new();
    GLOBS.get_or_init(|| {
        let text = std::fs::read_to_string("/usr/share/mime/globs2").unwrap_or_default();
        let mut map = HashMap::new();
        // Heaviest first in the file: the first one stays.
        for line in text.lines().filter(|l| !l.starts_with('#')) {
            let mut f = line.split(':').skip(1);
            if let (Some(mime), Some(glob)) = (f.next(), f.next())
                && let Some(end) = glob.strip_prefix("*.")
            {
                map.entry(end.to_lowercase())
                    .or_insert_with(|| mime.to_owned());
            }
        }
        map
    })
}

/// The endings of a name, the longest first: `a.tar.gz` gives `tar.gz`, `gz`.
/// The dot that hides a file is not an ending.
fn endings(lower: &str) -> impl Iterator<Item = &str> {
    let skip = usize::from(lower.starts_with('.'));
    lower[skip..]
        .match_indices('.')
        .map(move |(at, _)| &lower[skip + at + 1..])
}

/// The MIME type a name stands for; `None` when its ending says nothing.
pub fn mime_of_name(name: &str) -> Option<String> {
    let lower = name.to_lowercase();
    endings(&lower)
        .find_map(|e| {
            globs()
                .get(e)
                .cloned()
                .or_else(|| Some(by_ending().get(e)?.3.split(' ').next()?.to_owned()))
        })
}

fn typed(icon: IconId, words: &str) -> FileType {
    FileType {
        words: words.to_owned(),
        icon,
    }
}

fn of_mime(mime: &str) -> Option<FileType> {
    if let Some(r) = by_mime(mime) {
        return Some(typed(r.0, r.1));
    }
    let (class, _) = mime.split_once('/')?;
    Some(match class {
        "image" => typed(IconId::Image, "Picture"),
        "audio" => typed(IconId::Music, "Sound"),
        "video" => typed(IconId::Video, "Video"),
        "font" => typed(IconId::Font, "Font"),
        "model" => typed(IconId::Model, "3D model"),
        "text" => typed(IconId::Doc, "Text"),
        _ => return None,
    })
}

/// What the name alone says, or `None`.
fn known(name: &str) -> Option<FileType> {
    let lower = name.to_lowercase();
    if let Some(n) = NAMES.iter().find(|n| n.0 == lower) {
        return Some(typed(n.1, n.2));
    }
    if lower.len() > 1 && lower.ends_with('~') {
        return Some(typed(IconId::Backup, "Backup"));
    }
    for ending in endings(&lower) {
        if let Some(r) = by_ending().get(ending) {
            return Some(typed(r.0, r.1));
        }
        if let Some(t) = globs().get(ending).and_then(|m| of_mime(m)) {
            return Some(t);
        }
    }
    None
}

/// What a file of this name is. Folders are not asked here.
pub fn of_name(name: &str) -> FileType {
    known(name).unwrap_or_else(|| {
        let lower = name.to_lowercase();
        match endings(&lower).last() {
            Some(e) if !e.is_empty() && e.len() <= 12 => FileType {
                words: format!("{} file", e.to_uppercase()),
                icon: IconId::Unknown,
            },
            _ => typed(IconId::Unknown, "File"),
        }
    })
}

/// The MIME type the first bytes of a file show, for common types only.
pub fn sniff(head: &[u8]) -> Option<&'static str> {
    let at = |from: usize, what: &[u8]| head.get(from..).is_some_and(|h| h.starts_with(what));
    Some(match head {
        _ if at(0, b"\x89PNG\r\n\x1a\n") => "image/png",
        _ if at(0, b"\xff\xd8\xff") => "image/jpeg",
        _ if at(0, b"GIF87a") || at(0, b"GIF89a") => "image/gif",
        _ if at(0, b"RIFF") && at(8, b"WEBP") => "image/webp",
        _ if at(0, b"RIFF") && at(8, b"WAVE") => "audio/x-wav",
        _ if at(0, b"RIFF") && at(8, b"AVI ") => "video/x-msvideo",
        _ if at(0, b"%PDF-") => "application/pdf",
        _ if at(0, b"!<arch>\ndebian-binary") => "application/vnd.debian.binary-package",
        _ if at(0, b"\xed\xab\xee\xdb") => "application/x-rpm",
        _ if at(0, b"PK\x03\x04") => "application/zip",
        _ if at(0, b"\x1f\x8b") => "application/gzip",
        _ if at(0, b"\xfd7zXZ\0") => "application/x-xz",
        _ if at(0, b"\x28\xb5\x2f\xfd") => "application/zstd",
        _ if at(0, b"7z\xbc\xaf\x27\x1c") => "application/x-7z-compressed",
        _ if at(0, b"Rar!\x1a\x07") => "application/vnd.rar",
        _ if at(257, b"ustar") => "application/x-tar",
        _ if at(0, b"\x7fELF") => "application/x-executable",
        _ if at(0, b"MZ") => "application/x-ms-dos-executable",
        _ if at(0, b"#!") => "application/x-shellscript",
        _ if at(0, b"OggS") => "audio/ogg",
        _ if at(0, b"fLaC") => "audio/flac",
        _ if at(0, b"ID3") => "audio/mpeg",
        _ if at(4, b"ftypheic") || at(4, b"ftypheix") || at(4, b"ftypmif1") => "image/heif",
        _ if at(4, b"ftypavif") => "image/avif",
        _ if at(4, b"ftypM4A") => "audio/mp4",
        _ if at(4, b"ftyp") => "video/mp4",
        _ if at(0, b"\x1a\x45\xdf\xa3") => "video/x-matroska",
        _ if at(0, b"SQLite format 3\0") => "application/vnd.sqlite3",
        _ if at(0, b"<?xml") => "application/xml",
        _ if at(0, b"-----BEGIN ") => "application/x-x509-ca-cert",
        _ if !head.is_empty() && is_text(head) => "text/plain",
        _ => return None,
    })
}

/// No zero bytes and readable UTF-8, perhaps cut in the middle of a letter.
pub fn is_text(head: &[u8]) -> bool {
    !head.contains(&0)
        && match std::str::from_utf8(head) {
            Ok(_) => true,
            Err(e) => e.error_len().is_none(),
        }
}

/// What a file is, by its name, its size and its first bytes (empty when they
/// were not read).
pub fn of_file(name: &str, size: u64, head: &[u8]) -> FileType {
    let named = known(name);
    let found = sniff(head);
    match named {
        None if size == 0 => typed(IconId::Empty, "Empty file"),
        None => found.and_then(of_mime).unwrap_or_else(|| of_name(name)),
        // A clear picture or PDF under the name of another kind of thing.
        Some(t) => match found {
            Some(m @ ("image/png" | "image/jpeg" | "image/gif" | "application/pdf"))
                if matches!(
                    t.icon,
                    IconId::Doc
                        | IconId::Image
                        | IconId::Pdf
                        | IconId::Music
                        | IconId::Video
                        | IconId::Archive
                ) && !of_mime(m).is_some_and(|f| f.icon == t.icon) =>
            {
                of_mime(m).unwrap_or(t)
            }
            _ => t,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endings_and_names_give_pictures_and_words() {
        use IconId as I;
        #[rustfmt::skip]
        let cases: &[(&str, I, &str)] = &[
            ("a.deb", I::Package, "Software package"), ("a.rpm", I::Package, "RPM software package"),
            ("a.ZIP", I::Archive, "Zip archive"), ("a.tar", I::Tarball, "Tar archive"),
            ("my.photos.tar.gz", I::Tarball, "Compressed tar archive"), ("a.tar.zst", I::Tarball, "Compressed tar archive"),
            ("a.gz", I::Tarball, "Compressed file"), ("a.7z", I::Packed, "7z archive"), ("a.rar", I::Packed, "RAR archive"),
            ("Editor-1.2.AppImage", I::Program, "AppImage program"), ("setup.exe", I::WinProgram, "Windows program"),
            ("setup.msi", I::WinProgram, "Windows installer"), ("app.apk", I::Apk, "Android package"),
            ("debian.iso", I::Disc, "Disc image"), ("disk.img", I::Disc, "Disc image"), ("vm.qcow2", I::VDisk, "Virtual disk"),
            ("vm.vdi", I::VDisk, "Virtual disk"), ("vm.vmdk", I::VDisk, "Virtual disk"),
            ("a.pdf", I::Pdf, "PDF document"), ("a.txt", I::Doc, "Text"), ("a.md", I::Markdown, "Markdown document"),
            ("a.docx", I::Document, "Word document"), ("a.odt", I::Document, "Text document"),
            ("a.xlsx", I::Spreadsheet, "Excel spreadsheet"), ("a.ods", I::Spreadsheet, "Spreadsheet"), ("a.csv", I::Spreadsheet, "CSV table"),
            ("a.odp", I::Slides, "Presentation"), ("a.epub", I::Ebook, "E-book"), ("a.jpeg", I::Image, "JPEG picture"),
            ("a.heic", I::Image, "HEIC picture"), ("a.avif", I::Image, "AVIF picture"), ("a.svg", I::Drawing, "SVG drawing"),
            ("a.CR2", I::Raw, "Camera raw picture"), ("a.nef", I::Raw, "Camera raw picture"), ("a.flac", I::Music, "Sound"),
            ("a.m3u", I::Playlist, "Playlist"), ("a.mkv", I::Video, "Video"), ("a.srt", I::Subtitles, "Subtitles"),
            ("a.ttf", I::Font, "Font"), ("a.sh", I::Script, "Script"), ("a.py", I::Script, "Script"),
            ("a.rs", I::Code, "Source code"), ("a.html", I::Web, "Web page"), ("a.json", I::Data, "Data file"),
            ("a.yml", I::Data, "Data file"), ("a.toml", I::Data, "Data file"), ("a.conf", I::Config, "Settings file"),
            ("a.ini", I::Config, "Settings file"), ("a.sqlite", I::Database, "Database"), ("a.db", I::Database, "Database"),
            ("a.log", I::Log, "Log"), ("a.pem", I::Key, "Key or certificate"), ("a.crt", I::Key, "Key or certificate"),
            ("a.gpg", I::Key, "Key or certificate"), ("a.torrent", I::Torrent, "Torrent"), ("a.ics", I::CalendarFile, "Calendar"),
            ("a.vcf", I::Contact, "Contact"), ("a.eml", I::Mail, "E-mail"), ("a.desktop", I::Shortcut, "Shortcut"),
            ("a.sha256", I::Checksum, "Checksum"), ("SHA256SUMS", I::Checksum, "Checksum"), ("notes.txt~", I::Backup, "Backup"),
            ("a.bak", I::Backup, "Backup"), ("a.stl", I::Model, "3D model"), ("a.qzx", I::Unknown, "QZX file"),
            ("noending", I::Unknown, "File"), (".bashrc", I::Config, "Settings file"), ("Makefile", I::Code, "Source code"),
            (".zip", I::Unknown, "File"),
        ];
        for (name, icon, words) in cases {
            let t = of_name(name);
            assert_eq!((t.icon, t.words.as_str()), (*icon, *words), "{name}");
        }
    }

    #[test]
    fn the_first_bytes_help_where_the_name_does_not() {
        let png = b"\x89PNG\r\n\x1a\n\0\0";
        assert_eq!(of_file("photo", 10, png).icon, IconId::Image);
        assert_eq!(of_file("photo.txt", 10, png).icon, IconId::Image);
        assert_eq!(of_file("scan.jpg", 10, b"%PDF-1.7").icon, IconId::Pdf);
        // A zip inside is how many documents are made.
        assert_eq!(of_file("a.docx", 10, b"PK\x03\x04").icon, IconId::Document);
        assert_eq!(of_file("a.apk", 10, b"PK\x03\x04").icon, IconId::Apk);
        assert_eq!(of_file("tool", 10, b"\x7fELF\x02").icon, IconId::Program);
        assert_eq!(of_file("run", 10, b"#!/bin/sh\n").icon, IconId::Script);
        assert_eq!(of_file("notes", 10, b"hello\n").icon, IconId::Doc);
        assert_eq!(of_file("blob", 10, b"\0\x01\x02").icon, IconId::Unknown);
        assert_eq!(of_file("nothing", 0, b"").icon, IconId::Empty);
        assert_eq!(of_file("empty.txt", 0, b"").icon, IconId::Doc);
    }

    #[test]
    fn every_ending_is_in_one_row_only() {
        let mut seen = std::collections::HashSet::new();
        for row in TABLE {
            for e in row.2.split(' ') {
                assert!(seen.insert(e), "{e} twice");
            }
        }
    }
}
