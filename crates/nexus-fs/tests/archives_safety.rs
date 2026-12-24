//! Harmful archives in every format that can be made here, and changes that
//! must never damage the archive they start from.

mod common;

use common::*;
use nexus_fs::archive::{EditOp, Format, Overwrite, PackOptions, list, modify};
use nexus_fs::{Answer, Extra, Op, Report, start_with};
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;

/// Run a job, answering every question with `answer`.
fn job(env: &nexus_fs::Env, op: Op, extra: Extra, answer: Answer) -> Report {
    let (tx, rx) = mpsc::channel();
    let ctl = start_with(env.clone(), op, extra, move |e| {
        let _ = tx.send(e);
    });
    loop {
        match rx.recv().unwrap() {
            nexus_fs::Event::Ask(_, reply) => {
                if answer == Answer::Cancel {
                    ctl.cancel();
                }
                let _ = reply.send(answer.clone());
            }
            nexus_fs::Event::Done(r) => return r,
            _ => {}
        }
    }
}

fn unpack(env: &nexus_fs::Env, archive: &Path, dest: &Path) -> Report {
    let op = Op::Extract {
        archive: archive.into(),
        dest: dest.into(),
    };
    job(env, op, Extra::default(), Answer::Skip(false))
}

fn pack(
    env: &nexus_fs::Env,
    sources: Vec<PathBuf>,
    dest: &Path,
    name: &str,
    format: Format,
) -> PathBuf {
    let op = Op::Compress {
        sources,
        dest: dest.into(),
        name: name.into(),
        format,
    };
    clean(env, op).made[0].clone()
}

fn entry(t: &mut tar::Builder<Vec<u8>>, name: &str, kind: tar::EntryType, link: &str, data: &[u8]) {
    let mut h = tar::Header::new_gnu();
    h.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
    h.as_old_mut().linkname[..link.len()].copy_from_slice(link.as_bytes());
    h.set_entry_type(kind);
    h.set_size(data.len() as u64);
    h.set_mode(0o4755);
    h.set_uid(0);
    h.set_gid(0);
    h.set_mtime(1_600_000_000);
    h.set_cksum();
    t.append(&h, data).unwrap();
}

fn harmful_tar() -> Vec<u8> {
    use tar::EntryType::{Block, Char, Regular, Symlink};
    let mut t = tar::Builder::new(Vec::new());
    entry(&mut t, "../up", Regular, "", b"x");
    entry(&mut t, "/nexus-absolute", Regular, "", b"x");
    entry(&mut t, "d/away", Symlink, "../../victim", b"");
    entry(&mut t, "d/disk", Block, "", b"");
    entry(&mut t, "d/tty", Char, "", b"");
    entry(&mut t, "d/good", Regular, "", b"good");
    t.into_inner().unwrap()
}

#[test]
fn harmful_tars_of_every_packing() {
    let s = Scratch::new();
    let env = s.env();
    let raw = harmful_tar();
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gz.write_all(&raw).unwrap();
    let mut bz = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::fast());
    bz.write_all(&raw).unwrap();
    let mut xz = lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::default()).unwrap();
    xz.write_all(&raw).unwrap();
    let packed = [
        ("h.tar", raw.clone()),
        ("h.tar.gz", gz.finish().unwrap()),
        ("h.tar.bz2", bz.finish().unwrap()),
        ("h.tar.xz", xz.finish().unwrap()),
        ("h.tar.zst", zstd::encode_all(raw.as_slice(), 1).unwrap()),
    ];
    for (name, bytes) in packed {
        let archive = s.path(name);
        fs::write(&archive, bytes).unwrap();
        let out = s.dir(&format!("out-{name}"));
        let r = unpack(&env, &archive, &out);
        assert_eq!(tree(&out), ["d/", "d/good"], "{name}");
        assert_eq!(fs::metadata(out.join("d/good")).unwrap().mode() & 0o7000, 0);
        assert!(!there(&s.path("up")) && !there(Path::new("/nexus-absolute")));
        assert!(r.errors.len() >= 5, "{name}: {:?}", r.errors);
    }
}

#[test]
fn a_hostile_7z() {
    use sevenz_rust2::{ArchiveEntry, ArchiveWriter};
    let s = Scratch::new();
    let env = s.env();
    let evil = s.path("evil.7z");
    let mut z = ArchiveWriter::new(File::create(&evil).unwrap()).unwrap();
    for name in ["../up", "/nexus-absolute", "a/../../up2", "good.txt"] {
        z.push_archive_entry(ArchiveEntry::new_file(name), Some(&b"data"[..]))
            .unwrap();
    }
    z.finish().unwrap();
    let out = s.dir("out");
    let r = unpack(&env, &evil, &out);
    assert_eq!(tree(&out), ["good.txt"]);
    assert!(!there(&s.path("up")) && !there(&s.path("up2")));
    assert!(!r.errors.is_empty());
    // Changing it would lose the refused names, so it is left alone.
    let before = fs::read(&evil).unwrap();
    let edit = EditOp::Delete {
        entries: vec!["good.txt".into()],
    };
    assert!(modify(&evil, None, edit, &AtomicBool::new(false)).is_err());
    assert_eq!(fs::read(&evil).unwrap(), before);
}

#[test]
fn a_link_cannot_leave_the_one_folder() {
    let s = Scratch::new();
    let env = s.env();
    let out = s.dir("out");
    s.file("out/private", "mine");
    let evil = s.path("one.tar");
    let mut t = tar::Builder::new(Vec::new());
    entry(&mut t, "d/peek", tar::EntryType::Symlink, "../private", b"");
    fs::write(&evil, t.into_inner().unwrap()).unwrap();
    let r = unpack(&env, &evil, &out);
    // Refused, or kept in the archive's own folder: never beside `private`.
    assert!(!there(&out.join("d")), "{:?}", tree(&out));
    assert!(!out.join("one/d/peek").exists(), "{:?}", r.errors);
}

#[test]
fn a_refused_link_does_not_lift_the_folder() {
    let s = Scratch::new();
    let env = s.env();
    let out = s.dir("out");
    s.file("out/private", "mine");
    let evil = s.path("two.tar");
    let mut t = tar::Builder::new(Vec::new());
    entry(&mut t, "d/peek", tar::EntryType::Symlink, "../private", b"");
    entry(&mut t, "d/file", tar::EntryType::Regular, "", b"x");
    // Refused, but it made a second top when the first link was judged.
    entry(&mut t, "x", tar::EntryType::Symlink, "/etc", b"");
    fs::write(&evil, t.into_inner().unwrap()).unwrap();
    let r = unpack(&env, &evil, &out);
    // The stem folder stays, so the link points at nothing of the user's.
    assert_eq!(r.made, [out.join("two")], "{:?}", r.errors);
    assert!(!there(&out.join("d")));
    assert!(!out.join("two/d/peek").exists());
}

#[test]
fn looking_for_a_file_follows_no_links() {
    let s = Scratch::new();
    let env = s.env();
    s.file("in/d/sub/wanted", "found");
    symlink(".", s.path("in/d/a")).unwrap();
    symlink(".", s.path("in/d/b")).unwrap();
    let archive = pack(&env, vec![s.path("in/d")], &s.0, "w.tar.zst", Format::TarZst);
    let to = s.path("got");
    nexus_fs::archive::extract_one_to(&archive, Path::new("d/sub/wanted"), &to, None).unwrap();
    assert_eq!(read(&to), "found");
}

#[test]
fn a_cut_tar_leaves_nothing() {
    let s = Scratch::new();
    let env = s.env();
    let mut t = tar::Builder::new(Vec::new());
    entry(&mut t, "big", tar::EntryType::Regular, "", &[7; 100_000]);
    let mut bytes = t.into_inner().unwrap();
    bytes.truncate(50_000);
    let archive = s.path("cut.tar");
    fs::write(&archive, bytes).unwrap();
    let out = s.dir("out");
    let r = unpack(&env, &archive, &out);
    assert!(r.made.is_empty());
    assert_eq!(tree(&out), Vec::<String>::new());
}

#[test]
fn a_bomb_in_7z_and_zip_is_asked_about() {
    let s = Scratch::new();
    let mut env = s.env();
    env.unpack_ask_over = 1 << 20;
    let zeros = s.path("zeros");
    fs::write(&zeros, vec![0; 16 << 20]).unwrap();
    for format in [Format::Zip, Format::SevenZ] {
        let name = format!("bomb{}", format.ending());
        let bomb = pack(&env, vec![zeros.clone()], &s.0, &name, format);
        let out = s.dir(&format!("out{}", format.ending()));
        let op = Op::Extract {
            archive: bomb,
            dest: out.clone(),
        };
        let r = job(&env, op, Extra::default(), Answer::Cancel);
        assert!(r.cancelled, "{format:?}");
        assert_eq!(tree(&out), Vec::<String>::new());
    }
}

#[test]
fn a_file_never_takes_the_place_of_a_folder() {
    let s = Scratch::new();
    let env = s.env();
    s.file("in/thing", "file");
    let archive = pack(&env, vec![s.path("in/thing")], &s.0, "t.zip", Format::Zip);
    let out = s.dir("out");
    s.file("out/thing/precious", "keep");
    let extra = Extra {
        overwrite: Overwrite::All,
        ..Extra::default()
    };
    let op = Op::Extract {
        archive,
        dest: out.clone(),
    };
    job(&env, op, extra, Answer::Cancel);
    assert_eq!(read(&out.join("thing/precious")), "keep");
    assert_eq!(read(&out.join("thing (2)")), "file");
}

#[test]
fn changing_a_tar_keeps_links_rights_and_times() {
    let s = Scratch::new();
    let env = s.env();
    s.file("in/d/run", "#!/bin/sh\n");
    s.file("in/d/gone", "gone");
    fs::set_permissions(s.path("in/d/run"), fs::Permissions::from_mode(0o750)).unwrap();
    symlink("run", s.path("in/d/link")).unwrap();
    let when = fs::metadata(s.path("in/d/run")).unwrap().mtime();
    for format in [Format::TarGz, Format::TarZst] {
        let name = format!("t{}", format.ending());
        let archive = pack(&env, vec![s.path("in/d")], &s.0, &name, format);
        let edit = EditOp::Delete {
            entries: vec!["d/gone".into()],
        };
        modify(&archive, None, edit, &AtomicBool::new(false)).unwrap();
        let out = s.dir(&format!("out{}", format.ending()));
        unpack(&env, &archive, &out);
        assert_eq!(tree(&out.join("d")), ["link", "run"]);
        assert_eq!(fs::read_link(out.join("d/link")).unwrap(), Path::new("run"));
        let m = fs::metadata(out.join("d/run")).unwrap();
        assert_eq!((m.mode() & 0o777, m.mtime()), (0o750, when));
    }
}

#[test]
fn a_change_that_fails_leaves_the_archive_as_it_was() {
    let s = Scratch::new();
    let env = s.env();
    s.file("in/a", "a");
    s.file("in/b", "b");
    for format in [Format::Zip, Format::TarZst, Format::SevenZ] {
        let name = format!("f{}", format.ending());
        let sources = vec![s.path("in/a"), s.path("in/b")];
        let archive = pack(&env, sources, &s.dir(&name), &name, format);
        let before = fs::read(&archive).unwrap();
        for edit in [
            EditOp::Rename {
                from: "a".into(),
                to: "b".into(),
            },
            EditOp::Rename {
                from: "a".into(),
                to: "../a".into(),
            },
            EditOp::NewFolder {
                path: "/nexus-absolute".into(),
            },
            EditOp::Delete {
                entries: vec!["none".into()],
            },
        ] {
            assert!(
                modify(&archive, None, edit, &AtomicBool::new(false)).is_err(),
                "{name}"
            );
        }
        assert_eq!(fs::read(&archive).unwrap(), before, "{name}");
        // Nothing half made is left beside it.
        assert_eq!(tree(&s.path(&name)), std::slice::from_ref(&name));
    }
}

#[test]
fn adding_again_replaces() {
    let s = Scratch::new();
    let env = s.env();
    s.file("in/a", "old");
    s.file("new/a", "new");
    for format in [Format::Zip, Format::TarZst, Format::SevenZ] {
        let name = format!("r{}", format.ending());
        let archive = pack(&env, vec![s.path("in/a")], &s.0, &name, format);
        let edit = EditOp::Add {
            sources: vec![s.path("new/a")],
            target_dir: PathBuf::new(),
        };
        modify(&archive, None, edit, &AtomicBool::new(false)).unwrap();
        let out = s.dir(&format!("out{}", format.ending()));
        unpack(&env, &archive, &out);
        assert_eq!(read(&out.join("a")), "new", "{format:?}");
    }
}

#[test]
fn a_locked_archive_stays_locked() {
    let s = Scratch::new();
    let env = s.env();
    s.file("in/a", "secret");
    s.file("in/b", "more");
    for format in [Format::Zip, Format::SevenZ] {
        let name = format!("l{}", format.ending());
        let op = Op::Compress {
            sources: vec![s.path("in/a")],
            dest: s.0.clone(),
            name: name.clone().into(),
            format,
        };
        let extra = Extra {
            password: Some("word".into()),
            pack: PackOptions {
                hide_names: false,
                ..PackOptions::default()
            },
            ..Extra::default()
        };
        let archive = job(&env, op, extra, Answer::Cancel).made[0].clone();
        let before = fs::read(&archive).unwrap();
        let add = || EditOp::Add {
            sources: vec![s.path("in/b")],
            target_dir: PathBuf::new(),
        };
        let stop = AtomicBool::new(false);
        assert!(modify(&archive, None, add(), &stop).is_err(), "{format:?}");
        assert!(
            modify(&archive, Some("wrong"), add(), &stop).is_err(),
            "{format:?}"
        );
        assert_eq!(fs::read(&archive).unwrap(), before);
        modify(&archive, Some("word"), add(), &stop).unwrap();
        let listed = list(&archive, Some("word"), &stop).unwrap();
        assert!(listed.locked && listed.items.len() == 2, "{format:?}");
    }
}

#[test]
fn split_sets_never_mix() {
    let s = Scratch::new();
    let env = s.env();
    s.file("in/a", &"0123456789".repeat(1000));
    s.file("out/p.zip.002", "someone else's");
    let out = s.path("out");
    let op = Op::Compress {
        sources: vec![s.path("in/a")],
        dest: out.clone(),
        name: "p.zip".into(),
        format: Format::Zip,
    };
    let extra = Extra {
        pack: PackOptions {
            level: 0,
            split_bytes: Some(4096),
            ..PackOptions::default()
        },
        ..Extra::default()
    };
    let r = job(&env, op, extra, Answer::Cancel);
    assert_eq!(r.made[0], out.join("p (2).zip.001"), "{:?}", r.errors);
    assert_eq!(read(&out.join("p.zip.002")), "someone else's");
}
