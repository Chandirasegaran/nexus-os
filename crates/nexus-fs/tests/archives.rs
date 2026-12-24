//! Round trips through every format, and archives made to do harm.

mod common;

use common::*;
use nexus_fs::archive::{Format, ListError, can_extract, list};
use nexus_fs::{Answer, Extra, Op, Question, Report, start_with};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;

fn extract(archive: &Path, dest: &Path) -> Op {
    Op::Extract {
        archive: archive.into(),
        dest: dest.into(),
    }
}

#[test]
fn every_format_round_trips() {
    let s = Scratch::new();
    let env = s.env();
    s.file("in/work/a.txt", &"alpha ".repeat(1000));
    s.file("in/work/sub/தமிழ் 😀", "tamil");
    s.dir("in/work/empty");
    s.file("in/loose.bin", "");
    let sources = vec![s.path("in/work"), s.path("in/loose.bin")];
    let want = tree(&s.path("in"));
    for format in [Format::Zip, Format::TarZst, Format::SevenZ] {
        let packs = s.dir(&format!("packs{}", format.ending()));
        let name = format!("both{}", format.ending());
        let r = clean(
            &env,
            Op::Compress {
                sources: sources.clone(),
                dest: packs.clone(),
                name: name.clone().into(),
                format,
            },
        );
        assert_eq!(tree(&packs), std::slice::from_ref(&name));
        assert!(can_extract(OsStr::new(&name)));
        let out = s.dir(&format!("out{}", format.ending()));
        let x = clean(&env, extract(&r.made[0], &out));
        assert_eq!(x.made, [out.join("both")], "{format:?}");
        assert_eq!(tree(&out.join("both")), want, "{format:?}");
        assert_eq!(read(&out.join("both/work/a.txt")), "alpha ".repeat(1000));
        // Again: a second folder, the first untouched.
        let y = clean(&env, extract(&r.made[0], &out));
        assert_eq!(y.made, [out.join("both (2)")]);
        // Undo takes away exactly what was unpacked.
        clean(&env, Op::Undo(x.record));
        assert!(!there(&out.join("both")) && there(&out.join("both (2)")));
    }
}

#[test]
fn links_go_in_as_links() {
    let s = Scratch::new();
    let env = s.env();
    s.file("in/d/a", "a");
    symlink("a", s.path("in/d/link")).unwrap();
    for format in [Format::Zip, Format::TarZst] {
        let out = s.dir(&format!("o{}", format.ending()));
        let r = clean(
            &env,
            Op::Compress {
                sources: vec![s.path("in/d")],
                dest: out.clone(),
                name: format!("d{}", format.ending()).into(),
                format,
            },
        );
        clean(&env, extract(&r.made[0], &out));
        assert_eq!(fs::read_link(out.join("d/link")).unwrap(), Path::new("a"));
    }
}

fn tar_with(path: &Path, build: impl FnOnce(&mut tar::Builder<File>)) {
    let mut t = tar::Builder::new(File::create(path).unwrap());
    build(&mut t);
    t.finish().unwrap();
}

/// A header with any name, which the library's own calls would refuse.
fn raw(t: &mut tar::Builder<File>, name: &str, kind: tar::EntryType, link: &str, data: &[u8]) {
    let mut h = tar::Header::new_gnu();
    h.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
    h.as_old_mut().linkname[..link.len()].copy_from_slice(link.as_bytes());
    h.set_entry_type(kind);
    h.set_size(data.len() as u64);
    h.set_mode(0o4777);
    h.set_cksum();
    t.append(&h, data).unwrap();
}

#[test]
fn nothing_gets_out_of_the_folder() {
    use tar::EntryType::{Fifo, Link, Regular, Symlink};
    let s = Scratch::new();
    let env = s.env();
    let victim = s.file("victim", "safe");
    let out = s.dir("out");
    let evil = s.path("evil.tar");
    let abs = s.path("absolute").display().to_string();
    tar_with(&evil, |t| {
        raw(t, "../up", Regular, "", b"x");
        raw(t, "a/../../up2", Regular, "", b"x");
        raw(t, &abs, Regular, "", b"x");
        raw(t, "out-abs", Symlink, "/etc", b"");
        raw(t, "out-rel", Symlink, "../victim", b"");
        raw(t, "dot", Symlink, ".", b"");
        raw(t, "tricky", Symlink, "dot/..", b"");
        raw(t, "hard", Link, "../victim", b"");
        raw(t, "way", Symlink, "sub", b"");
        raw(t, "way/through", Regular, "", b"through");
        raw(t, "pipe", Fifo, "", b"");
        raw(t, "ok/suid", Regular, "", b"fine");
        raw(t, "ok/suid", Regular, "", b"twice");
    });
    let (r, _) = run_with(&env, extract(&evil, &out), |_| Answer::Skip(false));
    assert_eq!(read(&victim), "safe");
    assert!(!there(&s.path("up")) && !there(&s.path("up2")) && !there(&s.path("absolute")));
    assert_eq!(fs::read_dir(&out).unwrap().count(), 1, "{:?}", tree(&out));
    let top = out.join("evil");
    // `way` had to stay a real folder, so no link could be written through.
    assert_eq!(
        tree(&top),
        [
            "dot",
            "ok/",
            "ok/suid",
            "ok/suid (2)",
            "way/",
            "way/through"
        ]
    );
    assert_eq!(fs::read_link(top.join("dot")).unwrap(), Path::new("."));
    assert_eq!(top.join("ok/suid").metadata().unwrap().mode() & 0o7022, 0);
    assert!(r.errors.len() >= 8, "{:?}", r.errors);
}

#[test]
fn a_hostile_zip() {
    let s = Scratch::new();
    let env = s.env();
    let out = s.dir("out");
    let evil = s.path("evil.zip");
    let mut z = zip::ZipWriter::new(File::create(&evil).unwrap());
    let o = zip::write::SimpleFileOptions::default();
    for name in ["../up", "/abs", "good.txt"] {
        z.start_file(name, o).unwrap();
        z.write_all(b"data").unwrap();
    }
    z.add_symlink("l", "../../x", o).unwrap();
    z.finish().unwrap();
    let (r, _) = run_with(&env, extract(&evil, &out), |_| Answer::Skip(false));
    assert_eq!(tree(&out), ["good.txt"]);
    assert!(!there(&s.path("up")));
    assert!(!r.errors.is_empty());
}

#[test]
fn a_bomb_is_asked_about() {
    let s = Scratch::new();
    let mut env = s.env();
    env.unpack_ask_over = 1 << 20;
    let bomb = s.path("zeros.gz");
    let mut gz =
        flate2::write::GzEncoder::new(File::create(&bomb).unwrap(), flate2::Compression::best());
    for _ in 0..16 {
        gz.write_all(&vec![0; 1 << 20]).unwrap();
    }
    gz.finish().unwrap();
    let out = s.dir("out");
    let (r, asked) = run_with(&env, extract(&bomb, &out), |_| Answer::Cancel);
    assert!(matches!(asked[0], Question::TooBig { .. }));
    assert!(r.cancelled);
    assert_eq!(tree(&out), Vec::<String>::new());
    let (r, _) = run_with(&env, extract(&bomb, &out), |_| Answer::Continue);
    assert_eq!(fs::metadata(&r.made[0]).unwrap().len(), 16 << 20);
}

#[test]
fn a_broken_or_cut_archive_leaves_nothing() {
    let s = Scratch::new();
    let env = s.env();
    s.file("in/a", &"a".repeat(100_000));
    s.file("in/b", &"b".repeat(100_000));
    let out = s.dir("out");
    for format in [Format::Zip, Format::TarZst, Format::SevenZ] {
        let r = clean(
            &env,
            Op::Compress {
                sources: vec![s.path("in")],
                dest: s.0.clone(),
                name: format!("c{}", format.ending()).into(),
                format,
            },
        );
        let whole = fs::read(&r.made[0]).unwrap();
        for keep in [0, 10, whole.len() / 2, whole.len() - 10] {
            fs::write(&r.made[0], &whole[..keep]).unwrap();
            let (x, _) = run_with(&env, extract(&r.made[0], &out), |_| Answer::Skip(false));
            // Either it fails and leaves nothing, or all of it is there.
            if x.made.is_empty() {
                assert_eq!(tree(&out), Vec::<String>::new(), "{format:?} cut at {keep}");
            } else {
                assert_eq!(
                    read(&x.made[0].join("b")),
                    "b".repeat(100_000),
                    "{format:?} {keep}"
                );
                fs::remove_dir_all(&x.made[0]).unwrap();
            }
        }
    }
}

#[test]
fn a_zip_with_a_password() {
    let s = Scratch::new();
    let env = s.env();
    let p = s.path("secret.zip");
    let mut z = zip::ZipWriter::new(File::create(&p).unwrap());
    let o =
        zip::write::SimpleFileOptions::default().with_aes_encryption(zip::AesMode::Aes256, "pass");
    z.start_file("s.txt", o).unwrap();
    z.write_all(b"secret").unwrap();
    z.finish().unwrap();
    let out = s.dir("out");
    let mut tries = ["nope", "pass"].into_iter();
    let (r, asked) = run_with(&env, extract(&p, &out), |_| {
        Answer::Password(tries.next().unwrap().into())
    });
    assert!(matches!(asked[1], Question::Password { wrong: true, .. }));
    assert_eq!(read(&r.made[0]), "secret");
    let (r, _) = run_with(&env, extract(&p, &out), |_| Answer::Cancel);
    assert!(r.cancelled);
    assert_eq!(tree(&out), ["s.txt"]);
}

/// Run a job that must ask nothing.
fn run_quiet(env: &nexus_fs::Env, op: Op, extra: Extra) -> Report {
    let (tx, rx) = mpsc::channel();
    start_with(env.clone(), op, extra, move |e| {
        if let nexus_fs::Event::Ask(q, _) = &e {
            panic!("asked {q:?}");
        }
        if let nexus_fs::Event::Done(r) = e {
            let _ = tx.send(r);
        }
    });
    rx.recv().unwrap()
}

#[test]
fn listing_and_unpacking_a_part() {
    let s = Scratch::new();
    let env = s.env();
    s.file("in/work/a.txt", "a");
    s.file("in/work/sub/b.txt", "bb");
    s.file("in/c.txt", "ccc");
    let stop = AtomicBool::new(false);
    for format in [Format::Zip, Format::TarZst, Format::SevenZ] {
        let packs = s.dir(&format!("p{}", format.ending()));
        let password = (format != Format::TarZst).then(|| "open sesame".to_owned());
        let r = run_quiet(
            &env,
            Op::Compress {
                sources: vec![s.path("in/work"), s.path("in/c.txt")],
                dest: packs,
                name: format!("x{}", format.ending()).into(),
                format,
            },
            Extra {
                password: password.clone(),
                ..Extra::default()
            },
        );
        assert!(r.errors.is_empty(), "{format:?} {:?}", r.errors);
        let archive = &r.made[0];
        if format == Format::SevenZ {
            assert_eq!(
                list(archive, None, &stop).unwrap_err(),
                ListError::Password { wrong: false }
            );
            assert_eq!(
                list(archive, Some("no"), &stop).unwrap_err(),
                ListError::Password { wrong: true }
            );
        }
        let all = list(archive, password.as_deref(), &stop).unwrap();
        assert_eq!(all.locked, password.is_some(), "{format:?}");
        let mut names: Vec<_> = all.items.iter().map(|i| i.path.clone()).collect();
        names.sort();
        let want = ["c.txt", "work", "work/a.txt", "work/sub", "work/sub/b.txt"];
        assert_eq!(names, want.map(std::path::PathBuf::from), "{format:?}");
        let out = s.dir(&format!("o{}", format.ending()));
        let r = run_quiet(
            &env,
            extract(archive, &out),
            Extra {
                only: Some(["work/sub".into()].into()),
                password,
                ..Extra::default()
            },
        );
        assert!(r.errors.is_empty(), "{format:?} {:?}", r.errors);
        assert_eq!(
            tree(&out),
            ["work/", "work/sub/", "work/sub/b.txt"],
            "{format:?}"
        );
    }
}

fn crc(data: &[u8]) -> u32 {
    let mut c = flate2::Crc::new();
    c.update(data);
    c.sum()
}

/// A RAR 5 archive with its files stored as they are (all lengths below 128).
/// `plain` says "a file" in the mode, as RAR does; without it bsdtar gives up.
fn rar(files: &[(&str, &[u8])], plain: bool) -> Vec<u8> {
    fn block(out: &mut Vec<u8>, header: &[u8]) {
        let mut sized = vec![header.len() as u8];
        sized.extend_from_slice(header);
        out.extend_from_slice(&crc(&sized).to_le_bytes());
        out.extend(sized);
    }
    let mut out = b"Rar!\x1a\x07\x01\x00".to_vec();
    block(&mut out, &[1, 0, 0]);
    for (name, data) in files {
        // File header with data: flags, size, attributes, CRC, method, system.
        let mut h = vec![2, 2, data.len() as u8, 4, data.len() as u8];
        h.extend_from_slice(if plain { &[0xa4, 0x83, 0x02] } else { &[0xa4, 0x03] });
        h.extend_from_slice(&crc(data).to_le_bytes());
        h.extend([0, 1, name.len() as u8]);
        h.extend_from_slice(name.as_bytes());
        block(&mut out, &h);
        out.extend_from_slice(data);
    }
    block(&mut out, &[5, 0, 0]);
    out
}

#[test]
fn rar_is_read_in_the_sandbox() {
    // Containers without user namespaces cannot run the sandbox.
    let can = std::process::Command::new("bwrap")
        .args([
            "--unshare-all",
            "--ro-bind",
            "/",
            "/",
            "bsdtar",
            "--version",
        ])
        .output()
        .is_ok_and(|o| o.status.success());
    if !can {
        eprintln!("SKIP: no sandbox or no bsdtar here");
        return;
    }
    let s = Scratch::new();
    let env = s.env();
    let archive = s.path("r.rar");
    let files: [(&str, &[u8]); 3] = [
        ("a.txt", b"alpha"),
        ("sub dir/b c.txt", b"bee"),
        ("../evil", b"no"),
    ];
    for plain in [true, false] {
        fs::write(&archive, rar(&files, plain)).unwrap();
        let all = list(&archive, None, &AtomicBool::new(false)).unwrap();
        assert_eq!((all.items.len(), all.refused), (2, 1), "{plain}");
        assert_eq!(all.items[1].path, std::path::Path::new("sub dir/b c.txt"));
        assert_eq!(all.items[1].size, 3);
        let out = s.dir(&format!("out{plain}"));
        let r = run_quiet(&env, extract(&archive, &out), Extra::default());
        assert_eq!(read(&out.join("r/a.txt")), "alpha", "{:?}", tree(&out));
        assert_eq!(read(&out.join("r/sub dir/b c.txt")), "bee");
        assert!(!there(&s.path("evil")) && !there(&out.join("evil")));
        // The second helper keeps such a file, but inside the folder.
        assert_eq!(r.errors.len(), usize::from(plain), "{:?}", r.errors);
    }
}
