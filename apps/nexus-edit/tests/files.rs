//! Saving and loading real files: nothing changed that was not typed, and
//! never a part of a file, whatever goes wrong.

use nexus_edit::file::{self, Encoding, Eol, Unfit};
use nexus_edit::recover::{Store, Tab};
use nexus_fs::save::{How, save};
use ropey::Rope;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("nexus-edit-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn put(path: &Path, backups: &Path, text: &[u8]) -> std::io::Result<How> {
    save(path, backups, |out| out.write_all(text))
}

#[test]
fn every_encoding_and_line_end_there_and_back() {
    let d = dir("encodings");
    let text = "héllo\nதமிழ் 🙂\n\nlast";
    let latin = "héllo “q”\n\nlast";
    let mut cases = 0;
    for encoding in Encoding::ALL {
        let text = if encoding == Encoding::Windows1252 {
            latin
        } else {
            text
        };
        for eol in ["\n", "\r\n", "\r"] {
            for ending in ["", "\n"] {
                let text = format!("{text}{ending}").replace('\n', eol);
                let mut bytes = Vec::new();
                match encoding {
                    Encoding::Utf8 => bytes.extend(text.as_bytes()),
                    Encoding::Utf8Bom => {
                        bytes.extend([0xEF, 0xBB, 0xBF]);
                        bytes.extend(text.as_bytes());
                    }
                    Encoding::Utf16Le | Encoding::Utf16Be => {
                        let le = encoding == Encoding::Utf16Le;
                        for u in std::iter::once(0xFEFF).chain(text.encode_utf16()) {
                            bytes.extend(if le { u.to_le_bytes() } else { u.to_be_bytes() });
                        }
                    }
                    Encoding::Windows1252 => bytes.extend(text.chars().map(|c| match c {
                        '“' => 0x93,
                        '”' => 0x94,
                        c => c as u32 as u8,
                    })),
                }
                let f = d.join("t");
                fs::write(&f, &bytes).unwrap();
                let l = file::load(&f, None, |_| {}).unwrap();
                assert_eq!(l.encoding, encoding, "{encoding:?} {eol:?}");
                assert_eq!(l.unfit, None);
                assert!(!l.rope.to_string().contains('\r'), "{encoding:?} {eol:?}");
                let mut back = Vec::new();
                file::encode(&l.rope, l.encoding, l.eol, &mut back).unwrap();
                assert_eq!(back, bytes, "{encoding:?} {eol:?} {ending:?}");
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 30);
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn mixed_ends_bad_bytes_and_long_files_lose_nothing() {
    let d = dir("odd");
    let f = d.join("t");
    let round = |bytes: &[u8]| {
        fs::write(&f, bytes).unwrap();
        let l = file::load(&f, None, |_| {}).unwrap();
        let mut back = Vec::new();
        file::encode(&l.rope, l.encoding, l.eol, &mut back).unwrap();
        (l.eol, l.encoding, l.unfit, back == bytes)
    };
    assert_eq!(
        round(b"a\r\nb\nc\rd\r\n"),
        (Eol::Mixed, Encoding::Utf8, None, true)
    );
    assert_eq!(round(b""), (Eol::Lf, Encoding::Utf8, None, true));
    // Good UTF-8 with a bad byte: read only, and 1252 keeps every byte.
    let bad = "தமிழ்".bytes().chain([0xFF, b'\n']).collect::<Vec<_>>();
    assert_eq!(round(&bad).2, Some(Unfit::Bytes));
    let l = file::load(&f, Some(Encoding::Windows1252), |_| {}).unwrap();
    let mut back = Vec::new();
    file::encode(&l.rope, l.encoding, l.eol, &mut back).unwrap();
    assert_eq!((l.unfit, back), (None, bad));
    assert_eq!(round(b"\x00\x01binary\n").2, Some(Unfit::Binary));
    assert_eq!(round(b"\xFF\xFEa\x00b").2, Some(Unfit::Bytes), "odd byte");
    // Block borders through letters and CRLF.
    let long = "x".to_owned() + &"அ\r\n".repeat(700_000);
    let got = round(long.as_bytes());
    assert_eq!(got, (Eol::CrLf, Encoding::Utf8, None, true));
    assert!(file::cannot_write(&Rope::from_str("a க"), Encoding::Windows1252) == Some('க'));
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn links_rights_hard_links_and_shut_folders() {
    let d = dir("links");
    let back = d.join("back");
    let f = d.join("real");
    fs::write(&f, "old").unwrap();
    fs::set_permissions(&f, fs::Permissions::from_mode(0o741)).unwrap();
    let has_xattr =
        rustix::fs::setxattr(&f, "user.note", b"kept", rustix::fs::XattrFlags::empty()).is_ok();
    symlink("real", d.join("link")).unwrap();
    assert_eq!(put(&d.join("link"), &back, b"new").unwrap(), How::Swapped);
    assert!(d.join("link").symlink_metadata().unwrap().is_symlink());
    assert_eq!(fs::read(&f).unwrap(), b"new");
    assert_eq!(fs::metadata(&f).unwrap().mode() & 0o7777, 0o741);
    if has_xattr {
        let mut value = [0u8; 8];
        let n = rustix::fs::getxattr(&f, "user.note", &mut value).unwrap();
        assert_eq!(&value[..n], b"kept");
    }
    fs::hard_link(&f, d.join("second")).unwrap();
    let How::InPlace(copy) = put(&f, &back, b"both").unwrap() else {
        panic!("a file with two names is written in place");
    };
    assert_eq!(fs::read(d.join("second")).unwrap(), b"both");
    assert_eq!(fs::read(&copy).unwrap(), b"new");
    assert_eq!(fs::metadata(&copy).unwrap().mode() & 0o7777, 0o600);
    assert_eq!(put(&d.join("fresh"), &back, b"x").unwrap(), How::Swapped);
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
fn a_change_by_another_program_is_seen() {
    let d = dir("changed");
    let f = d.join("t");
    fs::write(&f, "one").unwrap();
    let stamp = file::load(&f, None, |_| {}).unwrap().stamp;
    assert!(stamp.same(&f).unwrap());
    // Touched, not changed.
    fs::write(&f, "one").unwrap();
    assert!(stamp.same(&f).unwrap());
    fs::write(&f, "two").unwrap();
    assert!(!stamp.same(&f).unwrap());
    fs::remove_file(&f).unwrap();
    assert!(stamp.same(&f).is_err());
    fs::remove_dir_all(d).unwrap();
}

/// Run one of the helper "tests" below in a process of its own.
fn child(test: &str, target: &Path) -> Command {
    let mut c = Command::new(std::env::current_exe().unwrap());
    c.args(["--exact", test, "--ignored", "--test-threads=1", "--quiet"])
        .env("NEXUS_EDIT_TARGET", target)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    c
}

const OLD: u8 = b'a';
const NEW: u8 = b'b';
const SIZE: usize = 3 << 20;

#[test]
#[ignore = "run by saving_killed_at_random_leaves_old_or_new"]
fn child_saves_for_ever() {
    let f = PathBuf::from(std::env::var_os("NEXUS_EDIT_TARGET").unwrap());
    let back = f.with_extension("back");
    let mut which = NEW;
    loop {
        let block = vec![which; 64 << 10];
        save(&f, &back, |out| {
            for _ in 0..SIZE / block.len() {
                out.write_all(&block)?;
            }
            Ok(())
        })
        .unwrap();
        which = if which == NEW { OLD } else { NEW };
    }
}

#[test]
fn saving_killed_at_random_leaves_old_or_new() {
    let d = dir("killed");
    let f = d.join("t");
    fs::write(&f, vec![OLD; SIZE]).unwrap();
    let mut seed = 0x1234_5678u64;
    for i in 0..200 {
        let mut c = child("child_saves_for_ever", &f).spawn().unwrap();
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        std::thread::sleep(std::time::Duration::from_micros(
            2000 + (seed >> 40) % 30_000,
        ));
        c.kill().unwrap();
        c.wait().unwrap();
        let got = fs::read(&f).unwrap();
        assert_eq!(got.len(), SIZE, "kill {i}");
        assert!(got.iter().all(|&b| b == got[0]), "kill {i}: a part");
        for e in fs::read_dir(&d).unwrap().flatten() {
            if e.file_name().to_string_lossy().contains("part") {
                fs::remove_file(e.path()).unwrap();
            }
        }
    }
    fs::remove_dir_all(d).unwrap();
}

#[test]
#[ignore = "run by a_full_disk_keeps_the_old_file"]
fn child_saves_too_much() {
    let f = PathBuf::from(std::env::var_os("NEXUS_EDIT_TARGET").unwrap());
    let e = put(&f, &f.with_extension("back"), &vec![NEW; 1 << 20]).unwrap_err();
    fs::write(f.with_extension("said"), format!("{:?}", e.kind())).unwrap();
}

#[test]
fn a_full_disk_keeps_the_old_file() {
    let d = dir("full");
    let f = d.join("t");
    fs::write(&f, "old").unwrap();
    let c = child("child_saves_too_much", &f);
    // A file size limit fails the write as a full disk does.
    let mut sh = Command::new("sh");
    sh.arg("-c")
        .arg("trap '' XFSZ; ulimit -f 64; exec \"$0\" \"$@\"")
        .arg(c.get_program())
        .args(c.get_args());
    sh.env("NEXUS_EDIT_TARGET", &f)
        .stdout(std::process::Stdio::null());
    assert!(sh.status().unwrap().success());
    assert_eq!(fs::read_to_string(&f).unwrap(), "old");
    assert_eq!(
        fs::read_to_string(f.with_extension("said")).unwrap(),
        "FileTooLarge"
    );
    assert_eq!(fs::read_dir(&d).unwrap().count(), 2, "no half file stays");
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn unsaved_text_comes_back() {
    let d = dir("state");
    let store = Store::new(&d);
    let tab = |id, order, unsaved| Tab {
        id,
        order,
        unsaved,
        path: Some("/x/y".into()),
        ..Tab::default()
    };
    store
        .keep(&tab(7, 1, true), Some(&Rope::from_str("typed\r\n")))
        .unwrap();
    store.keep(&tab(3, 0, false), None).unwrap();
    let got = store.restore();
    assert_eq!(got.iter().map(|t| t.0.id).collect::<Vec<_>>(), [3, 7]);
    assert_eq!(got[1].1.as_ref().unwrap().to_string(), "typed\r\n");
    assert!(got[0].1.is_none());
    for f in fs::read_dir(d.join("tabs")).unwrap().flatten() {
        assert_eq!(f.metadata().unwrap().mode() & 0o777, 0o600);
    }
    // The description lost or broken: the text still comes back.
    fs::write(d.join("tabs/7.json"), "{").unwrap();
    let got = store.restore();
    assert_eq!(got[1].1.as_ref().unwrap().to_string(), "typed\r\n");
    assert!(got[1].0.unsaved);
    store.forget(7);
    store.forget(3);
    assert!(store.restore().is_empty());
    fs::remove_dir_all(d).unwrap();
}

fn peak_mb() -> u64 {
    let s = fs::read_to_string("/proc/self/status").unwrap();
    let l = s.lines().find(|l| l.starts_with("VmHWM:")).unwrap();
    l.split_whitespace().nth(1).unwrap().parse::<u64>().unwrap() / 1024
}

/// `cargo test --release -p nexus-edit --test files -- --ignored large --nocapture`
#[test]
#[ignore = "writes 500 MB; run by hand"]
fn large_files_open_in_time() {
    let d = dir("large");
    for (mb, limit) in [(10usize, 0.3f64), (500, 3.0)] {
        let f = d.join(format!("{mb}"));
        let line = "The quick brown fox jumps over the lazy dog, தமிழ்.\n";
        let mut out = std::io::BufWriter::new(fs::File::create(&f).unwrap());
        let mut n = 0;
        while n < mb << 20 {
            out.write_all(line.as_bytes()).unwrap();
            n += line.len();
        }
        drop(out);
        let t = std::time::Instant::now();
        let mut first = None;
        let l = file::load(&f, None, |_| first = Some(t.elapsed())).unwrap();
        let secs = t.elapsed().as_secs_f64();
        println!(
            "{mb} MB: {secs:.2} s (first part {:?}), {} lines, peak {} MB",
            first,
            l.rope.len_lines(),
            peak_mb()
        );
        let t = std::time::Instant::now();
        put(&f, &d, b"").unwrap();
        save(&f, &d, |out| file::encode(&l.rope, l.encoding, l.eol, out)).unwrap();
        println!("{mb} MB saved in {:.2} s", t.elapsed().as_secs_f64());
        assert!(secs <= limit * 1.0, "{secs} over {limit}");
        fs::remove_file(f).unwrap();
    }
    fs::remove_dir_all(d).unwrap();
}
