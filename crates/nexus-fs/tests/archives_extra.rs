//! Tests for split volumes, modify ops, overwrite modes, zip repair,
//! comments, filters, checksums, conversion, and harmful archives.

mod common;

use common::*;
use nexus_fs::archive::{
    EditOp, Format, Overwrite, PackOptions, Par2Action, can_extract, checksums_of_entry,
    checksums_of_file, glob_match, is_writable, list, modify, passes_filters, read_zip_comment,
    repair_zip,
};
use nexus_fs::{Answer, Extra, Op, Question, Report, start_with};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;

/// Whether `tool` can run in bubblewrap here; a container forbids that, an
/// installed system must not (tools/iso/archive_test.py).
fn sandbox(tool: &str) -> bool {
    let can = std::process::Command::new("bwrap")
        .args(["--unshare-all", "--ro-bind", "/", "/", "which", tool])
        .output()
        .is_ok_and(|o| o.status.success());
    assert!(can || std::env::var_os("NEXUS_NEED_SANDBOX").is_none(), "{tool} cannot run");
    if !can {
        eprintln!("SKIP: no sandbox or {tool} here");
    }
    can
}

#[test]
fn a_disc_image_through_the_sandbox() {
    if !sandbox("bsdtar") {
        return;
    }
    let s = Scratch::new();
    let env = s.env();
    s.file("in/sub/two.txt", "two");
    let iso = s.path("disc.iso");
    let made = std::process::Command::new("bsdtar")
        .args(["--format", "iso9660", "-cf"])
        .arg(&iso)
        .arg("-C")
        .arg(s.path(""))
        .arg("in")
        .status()
        .unwrap();
    assert!(made.success());
    let out = s.dir("out");
    let op = Op::Extract {
        archive: iso.clone(),
        dest: out.clone(),
    };
    let r = run_extra(&env, op, Extra::default());
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(read(&out.join("in/sub/two.txt")), "two");
    let listed = list(&iso, None, &AtomicBool::new(false)).unwrap();
    assert!(listed.items.iter().any(|i| i.path.ends_with("two.txt")));
}

fn run_extra(env: &nexus_fs::Env, op: Op, extra: Extra) -> Report {
    let (tx, rx) = mpsc::channel();
    start_with(env.clone(), op, extra, move |e| {
        if let nexus_fs::Event::Ask(q, _) = &e {
            panic!("unexpected question {q:?}");
        }
        if let nexus_fs::Event::Done(r) = e {
            let _ = tx.send(r);
        }
    });
    rx.recv().unwrap()
}

fn run_extra_with(
    env: &nexus_fs::Env,
    op: Op,
    extra: Extra,
    mut answer: impl FnMut(&Question) -> Answer,
) -> (Report, Vec<Question>) {
    let (tx, rx) = mpsc::channel();
    let ctl = start_with(env.clone(), op, extra, move |e| {
        let _ = tx.send(e);
    });
    let mut asked = Vec::new();
    loop {
        match rx.recv().unwrap() {
            nexus_fs::Event::Ask(q, reply) => {
                let a = answer(&q);
                asked.push(q);
                if a == Answer::Cancel {
                    ctl.cancel();
                }
                let _ = reply.send(a);
            }
            nexus_fs::Event::Done(r) => return (r, asked),
            _ => {}
        }
    }
}

#[test]
fn format_detection_and_filters() {
    for name in [
        "a.zip",
        "a.7z",
        "a.rar",
        "a.part1.rar",
        "a.tar.gz",
        "a.tar.xz",
        "a.tar.zst",
        "a.tar.bz2",
        "a.iso",
        "a.deb",
        "a.rpm",
        "a.cab",
        "a.lzh",
        "a.arj",
        "a.zip.001",
    ] {
        assert!(can_extract(OsStr::new(name)), "{name}");
    }
    assert!(is_writable(OsStr::new("a.zip")));
    assert!(is_writable(OsStr::new("a.7z")));
    assert!(is_writable(OsStr::new("a.tar.zst")));
    assert!(!is_writable(OsStr::new("a.rar")));
    assert!(!is_writable(OsStr::new("a.iso")));
    assert!(!is_writable(OsStr::new("a.zip.001")));

    assert!(glob_match("*.rs", "main.rs"));
    assert!(!glob_match("*.rs", "main.txt"));
    assert!(passes_filters(
        Path::new("src/main.rs"),
        &["*.rs".into()],
        &["target".into()]
    ));
    assert!(!passes_filters(
        Path::new("target/debug/app"),
        &[],
        &["target".into()]
    ));
}

#[test]
fn split_volumes_round_trip() {
    let s = Scratch::new();
    let env = s.env();
    // Numbers without a pattern, so that packing leaves enough for volumes.
    let mut n = 1u64;
    let mut big = String::new();
    for _ in 0..1500 {
        n = n.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        big.push_str(&format!("{n:x}"));
    }
    s.file("in/big.txt", &big);
    s.file("in/sub/two.txt", "two");
    // A 7z in volumes is read by 7-Zip in the sandbox.
    let formats: &[Format] = if sandbox("7z") {
        &[Format::Zip, Format::TarZst, Format::SevenZ]
    } else {
        &[Format::Zip, Format::TarZst]
    };
    for &format in formats {
        let out_packs = s.dir(&format!("sp{}", format.ending()));
        let r = run_extra(
            &env,
            Op::Compress {
                sources: vec![s.path("in")],
                dest: out_packs.clone(),
                name: format!("vol{}", format.ending()).into(),
                format,
            },
            Extra {
                pack: PackOptions {
                    split_bytes: Some(2048),
                    ..PackOptions::default()
                },
                ..Extra::default()
            },
        );
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert!(
            r.made.len() >= 2,
            "expected multiple split volumes: {:?}",
            r.made
        );
        let first_vol = &r.made[0];
        assert!(first_vol.to_string_lossy().ends_with(".001"));
        let listed = list(first_vol, None, &AtomicBool::new(false)).unwrap();
        assert_eq!(listed.volumes, r.made.len());
        let extracted = s.dir(&format!("un{}", format.ending()));
        let x = run_extra(
            &env,
            Op::Extract {
                archive: first_vol.clone(),
                dest: extracted.clone(),
            },
            Extra::default(),
        );
        assert!(x.errors.is_empty(), "{:?}", x.errors);
        assert_eq!(read(&extracted.join("in/sub/two.txt")), "two");
        assert_eq!(read(&extracted.join("in/big.txt")), big);
    }
}

#[test]
fn modify_entries_and_zip_comment() {
    let s = Scratch::new();
    let env = s.env();
    s.file("src/keep.txt", "keep");
    s.file("src/drop.txt", "drop");
    s.file("extra.txt", "added");
    let archive = s.path("edit.zip");
    let r = run_extra(
        &env,
        Op::Compress {
            sources: vec![s.path("src/keep.txt"), s.path("src/drop.txt")],
            dest: s.0.clone(),
            name: "edit.zip".into(),
            format: Format::Zip,
        },
        Extra {
            pack: PackOptions {
                comment: Some("initial comment".into()),
                ..PackOptions::default()
            },
            ..Extra::default()
        },
    );
    assert!(r.errors.is_empty());
    assert_eq!(
        read_zip_comment(&archive).unwrap().as_deref(),
        Some("initial comment")
    );

    let stop = AtomicBool::new(false);
    modify(
        &archive,
        None,
        EditOp::NewFolder {
            path: "docs".into(),
        },
        &stop,
    )
    .unwrap();
    modify(
        &archive,
        None,
        EditOp::Add {
            sources: vec![s.path("extra.txt")],
            target_dir: "docs".into(),
        },
        &stop,
    )
    .unwrap();
    modify(
        &archive,
        None,
        EditOp::Rename {
            from: "keep.txt".into(),
            to: "kept.txt".into(),
        },
        &stop,
    )
    .unwrap();
    modify(
        &archive,
        None,
        EditOp::Delete {
            entries: vec!["drop.txt".into()],
        },
        &stop,
    )
    .unwrap();
    modify(&archive, None, EditOp::SetComment("updated".into()), &stop).unwrap();

    let listed = list(&archive, None, &stop).unwrap();
    let names: Vec<String> = listed
        .items
        .iter()
        .map(|i| i.path.to_string_lossy().into_owned())
        .collect();
    assert!(names.contains(&"kept.txt".to_owned()));
    assert!(names.contains(&"docs/extra.txt".to_owned()));
    assert!(!names.contains(&"drop.txt".to_owned()));
    assert_eq!(listed.comment.as_deref(), Some("updated"));
}

#[test]
fn overwrite_policies_behave_properly() {
    let s = Scratch::new();
    let env = s.env();
    let src = s.file("hello.txt", "new content");
    let packs = s.dir("packs");
    let r = run_extra(
        &env,
        Op::Compress {
            sources: vec![src],
            dest: packs,
            name: "ow.zip".into(),
            format: Format::Zip,
        },
        Extra::default(),
    );
    let archive = r.made[0].clone();
    let out = s.dir("out");
    let target = out.join("hello.txt");

    // Overwrite::All replaces existing content.
    fs::write(&target, "old").unwrap();
    run_extra(
        &env,
        Op::Extract {
            archive: archive.clone(),
            dest: out.clone(),
        },
        Extra {
            overwrite: Overwrite::All,
            ..Extra::default()
        },
    );
    assert_eq!(read(&target), "new content");

    // Overwrite::Ask lets the user skip.
    fs::write(&target, "keep me").unwrap();
    let (_, asked) = run_extra_with(
        &env,
        Op::Extract {
            archive: archive.clone(),
            dest: out.clone(),
        },
        Extra {
            overwrite: Overwrite::Ask,
            ..Extra::default()
        },
        |q| {
            assert!(matches!(q, Question::Clash { .. }));
            Answer::Skip(false)
        },
    );
    assert_eq!(asked.len(), 1);
    assert_eq!(read(&target), "keep me");

    // Overwrite::Newer keeps destination when destination is far in the future.
    let future = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(4_000_000_000);
    File::options()
        .write(true)
        .open(&target)
        .unwrap()
        .set_modified(future)
        .unwrap();
    run_extra(
        &env,
        Op::Extract { archive, dest: out },
        Extra {
            overwrite: Overwrite::Newer,
            ..Extra::default()
        },
    );
    assert_eq!(read(&target), "keep me");
}

#[test]
fn repair_damaged_zip_and_reject_traversal() {
    let s = Scratch::new();
    let broken = s.path("broken.zip");
    let raw_zip = s.path("good.zip");
    {
        let mut z = zip::ZipWriter::new(File::create(&raw_zip).unwrap());
        let o = zip::write::SimpleFileOptions::default();
        z.start_file("ok.txt", o).unwrap();
        z.write_all(b"safe body").unwrap();
        z.start_file("../evil.txt", o).unwrap();
        z.write_all(b"bad").unwrap();
        z.finish().unwrap();
    }
    // Truncate central directory & EOCD and prepend junk bytes.
    let full = fs::read(&raw_zip).unwrap();
    let cut = full.len() / 2 + 12;
    let mut damaged = b"GARBAGE".to_vec();
    damaged.extend_from_slice(&full[..cut.min(full.len())]);
    fs::write(&broken, damaged).unwrap();

    let out = s.dir("repaired");
    let rep = repair_zip(&broken, &out).unwrap();
    assert_eq!(rep.recovered, 1);
    assert_eq!(rep.skipped, 1);
    let listed = list(&rep.output, None, &AtomicBool::new(false)).unwrap();
    assert_eq!(listed.items.len(), 1);
    assert_eq!(listed.items[0].path, Path::new("ok.txt"));
}

#[test]
fn checksums_and_convert_and_test_archive() {
    let s = Scratch::new();
    let env = s.env();
    let f = s.file("abc.txt", "abc");
    let sums = checksums_of_file(&f).unwrap();
    assert_eq!(sums.crc32, "352441c2");
    assert_eq!(sums.md5, "900150983cd24fb0d6963f7d28e17f72");
    assert_eq!(
        sums.sha256,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert!(sums.matches(&sums.sha256.to_uppercase()));

    let packs = s.dir("packs");
    let r = run_extra(
        &env,
        Op::Compress {
            sources: vec![f],
            dest: packs.clone(),
            name: "abc.zip".into(),
            format: Format::Zip,
        },
        Extra::default(),
    );
    let zip_path = &r.made[0];
    let entry_sums = checksums_of_entry(zip_path, Path::new("abc.txt"), None).unwrap();
    assert_eq!(entry_sums.sha256, sums.sha256);

    let test_rep = run_extra(
        &env,
        Op::TestArchive {
            archive: zip_path.clone(),
        },
        Extra::default(),
    );
    assert!(test_rep.errors.is_empty());
    assert!(test_rep.note.unwrap().contains("1 files"));

    let conv_rep = run_extra(
        &env,
        Op::Convert {
            archive: zip_path.clone(),
            dest: packs,
            name: "abc.tar.zst".into(),
            format: Format::TarZst,
        },
        Extra::default(),
    );
    assert!(conv_rep.errors.is_empty());
    let listed = list(&conv_rep.made[0], None, &AtomicBool::new(false)).unwrap();
    assert_eq!(listed.items[0].path, Path::new("abc.txt"));
}

#[test]
fn harmful_backslash_zip_and_setuid_dropped() {
    let s = Scratch::new();
    let env = s.env();
    let evil = s.path("win_evil.zip");
    {
        let mut z = zip::ZipWriter::new(File::create(&evil).unwrap());
        let o = zip::write::SimpleFileOptions::default().unix_permissions(0o4777);
        z.start_file("..\\outside.txt", o).unwrap();
        z.write_all(b"no").unwrap();
        z.start_file("safe.txt", o).unwrap();
        z.write_all(b"yes").unwrap();
        z.finish().unwrap();
    }
    let out = s.dir("out");
    let (r, _) = run_extra_with(
        &env,
        Op::Extract {
            archive: evil,
            dest: out.clone(),
        },
        Extra::default(),
        |_| Answer::Skip(false),
    );
    assert!(!there(&s.path("outside.txt")));
    assert_eq!(read(&out.join("safe.txt")), "yes");
    let mode = out
        .join("safe.txt")
        .metadata()
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o7022, 0);
    assert!(!r.errors.is_empty());
}

#[test]
fn par2_recovery_when_sandbox_available() {
    if !sandbox("par2") {
        return;
    }
    let s = Scratch::new();
    let env = s.env();
    let data = s.file("payload.bin", &"data-block-".repeat(200));
    let dir = s.dir("p");
    let z = run_extra(
        &env,
        Op::Compress {
            sources: vec![data],
            dest: dir,
            name: "p.zip".into(),
            format: Format::Zip,
        },
        Extra::default(),
    );
    let archive = z.made[0].clone();
    let made = run_extra(
        &env,
        Op::Par2 {
            path: archive.clone(),
            action: Par2Action::Create(10),
        },
        Extra::default(),
    );
    assert!(!made.made.is_empty());
    let ver = run_extra(
        &env,
        Op::Par2 {
            path: archive,
            action: Par2Action::Verify,
        },
        Extra::default(),
    );
    assert!(ver.errors.is_empty());
}
