//! The helper's checks. Owner checks use whoever runs the test.

use nexus_admin::{Signal, ops};
use sha2::{Digest, Sha256};
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::PathBuf;
use std::process::Command;

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("nexus-admin-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d.canonicalize().unwrap()
}

fn sum(b: &[u8]) -> Vec<u8> {
    Sha256::digest(b).to_vec()
}

#[test]
fn writes_only_the_file_that_was_read() {
    let d = dir("write");
    let f = d.join("fstab");
    let me = rustix::process::geteuid().as_raw();
    let back = d.join("back");
    fs::write(&f, "old\n").unwrap();
    fs::set_permissions(&f, fs::Permissions::from_mode(0o640)).unwrap();
    ops::write(&f, &sum(b"old\n"), b"new\n", me, &back).unwrap();
    assert_eq!(fs::read(&f).unwrap(), b"new\n");
    assert_eq!(fs::metadata(&f).unwrap().mode() & 0o7777, 0o640);
    // Changed since it was read.
    assert!(ops::write(&f, &sum(b"old\n"), b"bad", me, &back).is_err());
    // A link, a linked folder, dots, another's file.
    symlink(&f, d.join("link")).unwrap();
    assert!(ops::write(&d.join("link"), &sum(b"new\n"), b"bad", me, &back).is_err());
    symlink(&d, d.join("via")).unwrap();
    assert!(ops::write(&d.join("via/fstab"), &sum(b"new\n"), b"bad", me, &back).is_err());
    assert!(ops::write(&d.join("../x/fstab"), &sum(b"new\n"), b"bad", me, &back).is_err());
    assert!(ops::write(&d, &sum(b""), b"bad", me, &back).is_err());
    assert!(ops::write(&f, &sum(b"new\n"), b"bad", me + 1, &back).is_err());
    assert_eq!(fs::read(&f).unwrap(), b"new\n");
    // Two names: written in place, both see it, a copy is kept.
    fs::hard_link(&f, d.join("second")).unwrap();
    fs::set_permissions(&d, fs::Permissions::from_mode(0o755)).unwrap();
    ops::write(&f, &sum(b"new\n"), b"both\n", me, &back).unwrap();
    assert_eq!(fs::read(d.join("second")).unwrap(), b"both\n");
    assert_eq!(fs::read_dir(&back).unwrap().count(), 1);
    assert_eq!(
        fs::read_dir(&d)
            .unwrap()
            .filter(|e| e
                .as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains("part"))
            .count(),
        0
    );
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn signals_only_the_process_that_was_seen() {
    let mut child = Command::new("sleep").arg("60").spawn().unwrap();
    let pid = child.id() as i32;
    let start = ops::start_of(pid).unwrap();
    assert!(
        ops::signal(pid, start + 1, Signal::Kill).is_err(),
        "reused number"
    );
    assert!(ops::signal(1, 0, Signal::Kill).is_err());
    assert!(ops::renice(pid, start, 40).is_err());
    ops::renice(pid, start, 5).unwrap();
    assert!(child.try_wait().unwrap().is_none());
    ops::signal(pid, start, Signal::Kill).unwrap();
    child.wait().unwrap();
    assert!(ops::signal(pid, start, Signal::Kill).is_err(), "gone");
}
