//! The extra start-up file: a tiny uncompressed "newc" cpio archive that GRUB
//! loads in front of the initramfs. It carries the colours and the times of
//! the last start, and nothing else.

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

fn entry(out: &mut Vec<u8>, ino: u32, name: &str, mode: u32, data: &[u8]) {
    let fields = [
        ino,
        mode,
        0,
        0,
        1,
        0,
        data.len() as u32,
        0,
        0,
        0,
        0,
        name.len() as u32 + 1,
        0,
    ];
    out.extend_from_slice(b"070701");
    for f in fields {
        out.extend_from_slice(format!("{f:08X}").as_bytes());
    }
    out.extend_from_slice(name.as_bytes());
    out.push(0);
    out.resize(out.len().next_multiple_of(4), 0);
    out.extend_from_slice(data);
    out.resize(out.len().next_multiple_of(4), 0);
}

pub fn cpio(conf: &str, times: Option<&str>) -> Vec<u8> {
    let mut out = Vec::new();
    entry(&mut out, 1, "etc", 0o040_755, b"");
    entry(&mut out, 2, "etc/nexus", 0o040_755, b"");
    entry(
        &mut out,
        3,
        "etc/nexus/splash.conf",
        0o100_644,
        conf.as_bytes(),
    );
    if let Some(times) = times {
        entry(
            &mut out,
            4,
            "etc/nexus/splash-times",
            0o100_644,
            times.as_bytes(),
        );
    }
    entry(&mut out, 0, "TRAILER!!!", 0, b"");
    out.resize(out.len().next_multiple_of(512), 0);
    out
}

/// Writes a new file next to `path` and renames it over the old one, so that
/// there is always a whole file at `path`.
pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let temp = dir.join(format!(".{name}.{}.new", std::process::id()));
    let _ = fs::remove_file(&temp);
    let result = (|| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o644)
            .open(&temp)?;
        file.set_permissions(fs::Permissions::from_mode(0o644))?;
        file.write_all(data)?;
        file.sync_all()?;
        fs::rename(&temp, path)?;
        fs::File::open(dir)?.sync_all()
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_has_the_files_and_a_trailer() {
        let a = cpio("accent=#F4C430\n", Some("basic 10\n"));
        assert_eq!(a.len() % 512, 0);
        assert!(a.len() <= 1024);
        assert!(a.starts_with(b"070701"));
        for needle in ["etc/nexus/splash.conf\0", "splash-times\0", "TRAILER!!!\0"] {
            assert!(
                a.windows(needle.len()).any(|w| w == needle.as_bytes()),
                "{needle}"
            );
        }
    }
}
