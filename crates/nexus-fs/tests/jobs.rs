//! Copy, move, clashes, errors, trash, undo and rename on real folders.

mod common;

use common::*;
use nexus_fs::{Answer, Event, Op, Question, start, trash};
use std::ffi::OsString;
use std::fs::{self, File};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, UNIX_EPOCH};

fn copy(sources: &[PathBuf], dest: &Path) -> Op {
    Op::Copy {
        sources: sources.to_vec(),
        dest: dest.into(),
    }
}

fn mv(sources: &[PathBuf], dest: &Path) -> Op {
    Op::Move {
        sources: sources.to_vec(),
        dest: dest.into(),
    }
}

/// A small tree with the things that are easy to get wrong.
fn sample(s: &Scratch) -> PathBuf {
    let top = s.dir("in/work");
    let a = s.file("in/work/a.txt", "alpha");
    s.file("in/work/sub/b.txt", "beta");
    s.file("in/work/தமிழ் 😀.odt", "tamil");
    s.file("in/work/two\nlines", "newline");
    fs::write(top.join(OsString::from_vec(b"bad\xff".to_vec())), "bytes").unwrap();
    s.dir("in/work/empty");
    symlink("a.txt", top.join("link")).unwrap();
    symlink("..", top.join("sub/loop")).unwrap();
    symlink("nowhere", top.join("broken")).unwrap();
    fs::set_permissions(&a, fs::Permissions::from_mode(0o750)).unwrap();
    File::options()
        .write(true)
        .open(&a)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(1_000_000))
        .unwrap();
    top
}

fn check_sample(at: &Path, want: &[String]) {
    assert_eq!(tree(at), want);
    assert_eq!(read(&at.join("a.txt")), "alpha");
    assert_eq!(read(&at.join("sub/b.txt")), "beta");
    assert_eq!(fs::read_link(at.join("sub/loop")).unwrap(), Path::new(".."));
    assert_eq!(
        fs::read_link(at.join("broken")).unwrap(),
        Path::new("nowhere")
    );
    let m = at.join("a.txt").metadata().unwrap();
    assert_eq!((m.mode() & 0o777, m.mtime()), (0o750, 1_000_000));
}

#[test]
fn copy_keeps_everything_and_leaves_nothing_partial() {
    for other in [false, true] {
        let s = Scratch::new();
        let o = if other {
            Scratch::other()
        } else {
            Scratch::new()
        };
        let top = sample(&s);
        let want = tree(&top);
        let env = s.env();
        let report = clean(&env, copy(std::slice::from_ref(&top), &o.0));
        assert_eq!(report.made, [o.path("work")]);
        check_sample(&o.path("work"), &want);
        assert_eq!(tree(&top), want);
        assert_eq!(fs::read_dir(&o.0).unwrap().count(), 1);
    }
}

#[test]
fn move_on_the_same_disk_and_across_disks() {
    for other in [false, true] {
        let s = Scratch::new();
        let o = if other {
            Scratch::other()
        } else {
            Scratch::new()
        };
        let top = sample(&s);
        let want = tree(&top);
        let env = s.env();
        let report = clean(&env, mv(std::slice::from_ref(&top), &o.0));
        check_sample(&o.path("work"), &want);
        assert!(!there(&top));
        // And back again with undo, then once more with redo.
        let undone = clean(&env, Op::Undo(report.record));
        check_sample(&top, &want);
        assert!(!there(&o.path("work")));
        clean(&env, Op::Undo(undone.record));
        check_sample(&o.path("work"), &want);
        assert!(!there(&top));
    }
}

#[test]
fn a_folder_cannot_go_into_itself() {
    let s = Scratch::new();
    let top = sample(&s);
    let env = s.env();
    symlink(&top, s.path("way-in")).unwrap();
    for dest in [top.clone(), top.join("sub"), s.path("way-in").join("sub")] {
        for op in [
            copy(std::slice::from_ref(&top), &dest),
            mv(std::slice::from_ref(&top), &dest),
        ] {
            let (report, _) = run_with(&env, op, |_| Answer::Skip(false));
            assert_eq!(report.errors.len(), 1, "{dest:?}");
        }
    }
    assert!(!there(&top.join("sub/work")));
}

#[test]
fn copy_in_place_gets_a_second_name_and_move_in_place_does_nothing() {
    let s = Scratch::new();
    let f = s.file("a.txt", "x");
    let env = s.env();
    let report = clean(&env, copy(std::slice::from_ref(&f), &s.0));
    assert_eq!(report.made, [s.path("a (2).txt")]);
    let report = clean(&env, mv(std::slice::from_ref(&f), &s.0));
    assert!(report.record.is_empty());
    assert_eq!(read(&f), "x");
}

#[test]
fn clashes() {
    for other in [false, true] {
        let s = Scratch::new();
        let o = if other {
            Scratch::other()
        } else {
            Scratch::new()
        };
        let env = s.env();
        let new = s.file("in/a.txt", "new");
        let old = o.file("a.txt", "old");

        // Skip.
        let (r, asked) = run_with(&env, mv(std::slice::from_ref(&new), &o.0), |_| {
            Answer::Skip(false)
        });
        assert!(
            matches!(&asked[0], Question::Clash { can_replace: true, source, dest }
            if source.size == 3 && dest.path == old)
        );
        assert!(r.record.is_empty());
        assert_eq!((read(&new), read(&old)), ("new".into(), "old".into()));

        // Keep both.
        let (r, _) = run_with(&env, copy(std::slice::from_ref(&new), &o.0), |_| {
            Answer::KeepBoth(false)
        });
        assert_eq!(r.made, [o.path("a (2).txt")]);
        assert_eq!(read(&old), "old");

        // Replace: the old one is in the trash, and undo brings it back.
        let (r, _) = run_with(&env, copy(std::slice::from_ref(&new), &o.0), |_| {
            Answer::Replace(false)
        });
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert_eq!(read(&old), "new");
        // /dev/shm is a disk of its own: its trash is at its top, which the
        // test cannot always make.
        let mut all = env.clone();
        all.disk_trashes = true;
        let kept = trash::list(&all).iter().any(|t| t.orig == old);
        if !other {
            assert!(kept, "the replaced file is kept");
        }
        if kept {
            let u = clean(&env, Op::Undo(r.record));
            assert_eq!(read(&old), "old");
            clean(&env, Op::Undo(u.record));
            assert_eq!(read(&old), "new");
        }
    }
}

#[test]
fn a_file_and_a_folder_never_replace_each_other() {
    let s = Scratch::new();
    let env = s.env();
    let f = s.file("in/thing", "file");
    s.file("out/thing/inner", "keep");
    let (r, asked) = run_with(&env, mv(std::slice::from_ref(&f), &s.path("out")), |_| {
        Answer::Replace(true)
    });
    assert!(matches!(
        asked[0],
        Question::Clash {
            can_replace: false,
            ..
        }
    ));
    assert!(r.record.is_empty());
    assert_eq!(read(&s.path("out/thing/inner")), "keep");
    assert_eq!(read(&f), "file");
}

#[test]
fn folders_merge_and_skipped_files_stay_behind() {
    for other in [false, true] {
        let s = Scratch::new();
        let o = if other {
            Scratch::other()
        } else {
            Scratch::new()
        };
        let env = s.env();
        let src = s.dir("in/d");
        s.file("in/d/same", "new");
        s.file("in/d/only-src", "1");
        s.file("out/d/same", "old");
        s.file("out/d/only-dest", "2");
        let dest = if other { o.dir("out") } else { s.path("out") };
        if other {
            o.file("out/d/same", "old");
            o.file("out/d/only-dest", "2");
        }
        let (r, asked) = run_with(&env, mv(std::slice::from_ref(&src), &dest), |q| match q {
            Question::Clash { source, .. } if source.dir => Answer::Replace(true),
            _ => Answer::Skip(true),
        });
        assert_eq!(asked.len(), 2);
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert_eq!(tree(&dest.join("d")), ["only-dest", "only-src", "same"]);
        assert_eq!(read(&dest.join("d/same")), "old");
        assert_eq!(tree(&src), ["same"]);
        clean(&env, Op::Undo(r.record));
        assert_eq!(tree(&src), ["only-src", "same"]);
        assert_eq!(tree(&dest.join("d")), ["only-dest", "same"]);
    }
}

#[test]
fn special_files_are_refused_and_the_rest_arrives() {
    let s = Scratch::new();
    let o = Scratch::other();
    let env = s.env();
    let dir = s.dir("in/d");
    s.file("in/d/a", "1");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(dir.join("pipe"))
            .status()
            .unwrap()
            .success()
    );
    let (r, asked) = run_with(&env, mv(std::slice::from_ref(&dir), &o.0), |_| {
        Answer::Skip(false)
    });
    assert!(matches!(&asked[0], Question::Error { what, .. } if what.contains("Pipes")));
    assert_eq!(read(&o.path("d/a")), "1");
    // The pipe stays, so its folder stays; what was copied is gone.
    assert_eq!(tree(&dir), ["pipe"]);
    assert!(!r.errors.is_empty());
}

#[test]
fn a_source_that_is_gone_and_a_name_that_is_too_long() {
    let s = Scratch::new();
    let env = s.env();
    let (r, _) = run_with(&env, copy(&[s.path("ghost")], &s.0), |_| {
        Answer::Skip(false)
    });
    assert_eq!(
        r.errors,
        [(s.path("ghost"), "It is no longer there".to_owned())]
    );
    let f = s.file("f", "x");
    let long = OsString::from("x".repeat(300));
    let (r, _) = run_with(&env, Op::Rename(vec![(f.clone(), long)]), |_| {
        Answer::Skip(false)
    });
    assert_eq!(r.errors.len(), 1);
    assert_eq!(read(&f), "x");
    // A name of the longest length still copies: the partial name is shorter.
    let long = s.file(&"y".repeat(255), "y");
    let out = s.dir("out");
    clean(&env, copy(std::slice::from_ref(&long), &out));
    assert_eq!(read(&out.join(long.file_name().unwrap())), "y");
}

/// Needs a tiny file system: `--tmpfs /small:size=2m` and NEXUS_FS_SMALL=/small.
#[test]
fn a_full_disk_leaves_nothing_behind() {
    let Some(small) = std::env::var_os("NEXUS_FS_SMALL") else {
        eprintln!("skipped: NEXUS_FS_SMALL is not set");
        return;
    };
    let small = Scratch::under(Path::new(&small));
    let s = Scratch::new();
    let env = s.env();
    let big = s.path("big");
    fs::write(&big, vec![7u8; 4 << 20]).unwrap();
    let dir = s.dir("d");
    fs::write(dir.join("big"), vec![7u8; 4 << 20]).unwrap();
    for op in [
        copy(std::slice::from_ref(&big), &small.0),
        mv(std::slice::from_ref(&big), &small.0),
    ] {
        // First the warning, then "go on anyway" runs into the wall.
        let (r, asked) = run_with(&env, op, |q| match q {
            Question::NoSpace { .. } => Answer::Continue,
            _ => Answer::Skip(false),
        });
        assert!(matches!(asked[0], Question::NoSpace { .. }));
        assert!(
            r.errors.iter().any(|e| e.1 == "The disk is full"),
            "{:?}",
            r.errors
        );
        assert_eq!(tree(&small.0), Vec::<String>::new());
        assert_eq!(fs::metadata(&big).unwrap().len(), 4 << 20);
    }
    let (_, _) = run_with(
        &env,
        mv(std::slice::from_ref(&dir), &small.0),
        |q| match q {
            Question::NoSpace { .. } => Answer::Continue,
            _ => Answer::Skip(false),
        },
    );
    assert_eq!(fs::metadata(dir.join("big")).unwrap().len(), 4 << 20);
    assert!(tree(&small.0).iter().all(|p| !p.contains("big")));
}

/// Root may do anything, so this needs an ordinary user.
#[test]
fn no_rights() {
    if rustix::process::getuid().is_root() {
        eprintln!("skipped: running as root");
        return;
    }
    let s = Scratch::new();
    let o = Scratch::other();
    let env = s.env();
    let secret = s.file("in/d/secret", "s");
    s.file("in/d/open", "o");
    fs::set_permissions(&secret, fs::Permissions::from_mode(0o000)).unwrap();
    let (r, _) = run_with(&env, mv(&[s.path("in/d")], &o.0), |_| Answer::Skip(false));
    assert!(
        r.errors.iter().any(|e| e.1.contains("permission")),
        "{:?}",
        r.errors
    );
    assert_eq!(read(&o.path("d/open")), "o");
    assert!(there(&secret));

    // A source folder that may not be changed: copied, and the original kept.
    let locked = s.dir("locked");
    let f = s.file("locked/f", "f");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).unwrap();
    let (r, _) = run_with(&env, mv(std::slice::from_ref(&f), &o.0), |_| {
        Answer::Skip(false)
    });
    assert!(r.errors[0].1.contains("original stays"), "{:?}", r.errors);
    assert_eq!((read(&f), read(&o.path("f"))), ("f".into(), "f".into()));

    // A read-only target.
    fs::set_permissions(o.dir("ro"), fs::Permissions::from_mode(0o500)).unwrap();
    let (r, _) = run_with(&env, mv(&[s.path("in/d/open")], &o.path("ro")), |_| {
        Answer::Skip(false)
    });
    assert!(r.record.is_empty());
}

#[test]
fn retry_tries_again() {
    let s = Scratch::new();
    let env = s.env();
    let src = s.path("late");
    let out = s.dir("out");
    let (r, _) = run_with(&env, copy(std::slice::from_ref(&src), &out), |_| {
        fs::write(&src, "now").unwrap();
        Answer::Retry
    });
    assert!(r.errors.is_empty());
    assert_eq!(read(&out.join("late")), "now");
}

#[test]
fn pause_waits_and_cancel_leaves_no_half_file() {
    let s = Scratch::new();
    let o = Scratch::other();
    let env = s.env();
    let dir = s.dir("d");
    for i in 0..3 {
        fs::write(dir.join(format!("{i}")), vec![i; 8 << 20]).unwrap();
    }
    for moving in [false, true] {
        let op = if moving {
            mv(std::slice::from_ref(&dir), &o.0)
        } else {
            copy(std::slice::from_ref(&dir), &o.0)
        };
        let (tx, rx) = mpsc::channel();
        let ctl = start(env.clone(), op, move |e| {
            let _ = tx.send(e);
        });
        ctl.pause(true);
        // Paused at the latest before the next piece: it does not finish.
        let done = |e: &Event| matches!(e, Event::Done(_));
        let mut finished = false;
        while let Ok(e) = rx.recv_timeout(Duration::from_millis(300)) {
            finished |= done(&e);
        }
        if !finished {
            ctl.cancel();
            let report = loop {
                if let Event::Done(r) = rx.recv_timeout(Duration::from_secs(10)).unwrap() {
                    break r;
                }
            };
            assert!(report.cancelled);
            assert_eq!(tree(&o.0), Vec::<String>::new());
        }
        assert_eq!(tree(&dir), ["0", "1", "2"]);
    }
}

#[test]
fn cancel_at_a_question_changes_nothing() {
    let s = Scratch::new();
    let env = s.env();
    let f = s.file("in/a", "new");
    s.file("out/a", "old");
    let (r, _) = run_with(&env, mv(std::slice::from_ref(&f), &s.path("out")), |_| {
        Answer::Cancel
    });
    assert!(r.cancelled);
    assert_eq!(
        (read(&f), read(&s.path("out/a"))),
        ("new".into(), "old".into())
    );
}

#[test]
fn trash_restore_and_empty() {
    let s = Scratch::new();
    let env = s.env();
    let f = s.file("docs/100% & more\nx.txt", "1");
    let d = s.dir("docs/folder");
    s.file("docs/folder/in", "2");
    let ro = s.dir("docs/ro");
    fs::set_permissions(&ro, fs::Permissions::from_mode(0o500)).unwrap();
    let r = clean(&env, Op::Trash(vec![f.clone(), d.clone()]));
    let list = trash::list(&env);
    assert_eq!(list.len(), 2);
    assert!(!there(&f) && !there(&d));
    let info = read(&list.iter().find(|t| t.orig == f).unwrap().info);
    assert!(
        info.starts_with("[Trash Info]\nPath=/") && info.contains("100%25%20%26%20more%0Ax.txt"),
        "{info}"
    );
    // The system's own tool reads it.
    if let Ok(out) = std::process::Command::new("gio")
        .args(["trash", "--list"])
        .env("XDG_DATA_HOME", &env.data_home)
        .output()
        && out.status.success()
        && !out.stdout.is_empty()
    {
        assert!(String::from_utf8_lossy(&out.stdout).contains("folder"));
    }
    let u = clean(&env, Op::Undo(r.record));
    assert_eq!((read(&f), read(&d.join("in"))), ("1".into(), "2".into()));
    assert!(trash::is_empty(&env));
    let again = clean(&env, Op::Undo(u.record));
    assert_eq!(trash::list(&env).len(), 2);

    // Restore into a folder that has a file of the name now.
    s.file("docs/100% & more\nx.txt", "other");
    let item = trash::list(&env).into_iter().find(|t| t.orig == f).unwrap();
    let (rr, _) = run_with(&env, Op::Restore(vec![item]), |_| Answer::KeepBoth(false));
    assert_eq!(read(&f), "other");
    assert_eq!(read(&rr.made[0]), "1");
    drop(again);

    clean(&env, Op::Trash(vec![ro]));
    clean(&env, Op::EmptyTrash);
    assert!(trash::is_empty(&env) && trash::list(&env).is_empty());
}

#[test]
fn trash_takes_equal_names_and_refuses_itself() {
    let s = Scratch::new();
    let env = s.env();
    for i in 0..3 {
        let f = s.file("a.txt", &i.to_string());
        clean(&env, Op::Trash(vec![f]));
    }
    assert_eq!(trash::list(&env).len(), 3);
    for bad in [
        env.home.clone(),
        env.data_home.join("Trash"),
        env.data_home.join("Trash/files"),
    ] {
        let (r, _) = run_with(&env, Op::Trash(vec![bad.clone()]), |_| Answer::Skip(false));
        assert_eq!(r.errors.len(), 1, "{bad:?}");
        assert!(there(&bad));
    }
}

#[test]
fn delete_for_good_does_not_follow_links() {
    let s = Scratch::new();
    let env = s.env();
    s.file("keep/precious", "p");
    let d = s.dir("d");
    s.file("d/sub/x", "x");
    symlink(s.path("keep"), d.join("sub/away")).unwrap();
    symlink(s.path("keep"), s.path("top-link")).unwrap();
    clean(&env, Op::Delete(vec![d.clone(), s.path("top-link")]));
    assert!(!there(&d) && !there(&s.path("top-link")));
    assert_eq!(read(&s.path("keep/precious")), "p");
}

#[test]
fn undo_leaves_what_was_changed() {
    let s = Scratch::new();
    let env = s.env();
    let f = s.file("in/a", "1");
    let out = s.dir("out");
    let copied = clean(&env, copy(std::slice::from_ref(&f), &out));
    fs::write(out.join("a"), "edited since").unwrap();
    let (r, _) = run_with(&env, Op::Undo(copied.record), |_| Answer::Skip(false));
    assert!(r.errors[0].1.contains("changed since"));
    assert_eq!(read(&out.join("a")), "edited since");

    let made = clean(
        &env,
        Op::NewFolder {
            dir: s.0.clone(),
            name: "New folder".into(),
        },
    );
    s.file("New folder/work", "w");
    let (r, _) = run_with(&env, Op::Undo(made.record), |_| Answer::Skip(false));
    assert_eq!(r.errors.len(), 1);
    assert_eq!(read(&s.path("New folder/work")), "w");

    let moved = clean(&env, mv(std::slice::from_ref(&f), &s.dir("third")));
    s.file("in/a", "someone else's");
    let (r, _) = run_with(&env, Op::Undo(moved.record), |_| Answer::Skip(false));
    assert_eq!(r.errors.len(), 1);
    assert_eq!(read(&f), "someone else's");
    assert_eq!(read(&s.path("third/a")), "1");
}

#[test]
fn rename_one_many_swapped_and_never_over() {
    let s = Scratch::new();
    let env = s.env();
    let (a, b) = (s.file("a", "A"), s.file("b", "B"));
    let swap = clean(
        &env,
        Op::Rename(vec![(a.clone(), "b".into()), (b.clone(), "a".into())]),
    );
    assert_eq!((read(&a), read(&b)), ("B".into(), "A".into()));
    clean(&env, Op::Undo(swap.record));
    assert_eq!((read(&a), read(&b)), ("A".into(), "B".into()));
    let (r, _) = run_with(&env, Op::Rename(vec![(a.clone(), "b".into())]), |_| {
        Answer::Skip(false)
    });
    assert_eq!(r.errors.len(), 1);
    assert_eq!((read(&a), read(&b)), ("A".into(), "B".into()));
    let c = clean(&env, Op::Rename(vec![(a.clone(), "c".into())]));
    assert_eq!(read(&s.path("c")), "A");
    clean(&env, Op::Undo(c.record));
    assert_eq!(read(&a), "A");
}

#[test]
fn new_things_and_links() {
    let s = Scratch::new();
    let env = s.env();
    let t = s.file("templates/Text.txt", "hello");
    let dir = s.dir("d");
    let new = |template: Option<PathBuf>| Op::NewFile {
        dir: dir.clone(),
        name: "Text.txt".into(),
        template,
    };
    clean(&env, new(Some(t.clone())));
    let r = clean(&env, new(None));
    assert_eq!(tree(&dir), ["Text (2).txt", "Text.txt"]);
    assert_eq!(read(&dir.join("Text.txt")), "hello");
    clean(&env, Op::Undo(r.record));
    assert_eq!(tree(&dir), ["Text.txt"]);
    clean(
        &env,
        Op::Link {
            targets: vec![t.clone()],
            dir: dir.clone(),
        },
    );
    assert_eq!(fs::read_link(dir.join("Text (2).txt")).unwrap(), t);
}

#[test]
fn jobs_for_one_disk_take_turns() {
    let s = Scratch::new();
    let env = s.env();
    let f = s.file("a", "x");
    let out = s.dir("out");
    s.file("out/a", "old");
    let (tx, rx) = mpsc::channel();
    let _first = start(
        env.clone(),
        copy(std::slice::from_ref(&f), &out),
        move |e| {
            let _ = tx.send(e);
        },
    );
    // The first one stands at its question.
    let reply = loop {
        if let Event::Ask(_, reply) = rx.recv_timeout(Duration::from_secs(5)).unwrap() {
            break reply;
        }
    };
    let (tx2, rx2) = mpsc::channel();
    let second = s.dir("out2");
    let _second = start(
        env.clone(),
        copy(std::slice::from_ref(&f), &second),
        move |e| {
            let _ = tx2.send(e);
        },
    );
    assert!(matches!(
        rx2.recv_timeout(Duration::from_secs(5)).unwrap(),
        Event::Waiting
    ));
    assert!(rx2.recv_timeout(Duration::from_millis(200)).is_err());
    reply.send(Answer::Skip(false)).unwrap();
    loop {
        if let Event::Done(_) = rx2.recv_timeout(Duration::from_secs(5)).unwrap() {
            break;
        }
    }
    assert_eq!(read(&second.join("a")), "x");
}
