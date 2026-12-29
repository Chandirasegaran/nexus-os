//! The engine with the real restic. Without restic these say SKIP and test
//! nothing. Those marked `ignored` need root in a throwaway place, for loop
//! disks and another user:
//! `cargo test -p nexus-backup --test engine -- --ignored`

use nexus_backup::{
    Backup, Ran, Secrets, Where, Why, adopt, check,
    config::{self, Env, Keep, Kind, Plan},
    existing, run, running, setup, stop,
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    fs,
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, PermissionsExt, symlink},
    },
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Default)]
struct Ring(RefCell<HashMap<String, String>>);

impl Secrets for Ring {
    fn get(&self, repo: &str) -> Option<String> {
        self.0.borrow().get(repo).cloned()
    }
    fn set(&self, repo: &str, password: &str) -> Result<(), String> {
        self.0.borrow_mut().insert(repo.into(), password.into());
        Ok(())
    }
}

/// A computer of its own in a folder that goes again.
struct Pc {
    root: PathBuf,
    env: Env,
    ring: Ring,
}

impl Drop for Pc {
    fn drop(&mut self) {
        for m in ["disk/mnt", "disk"] {
            let at = self.root.join(m);
            let _ = Command::new("umount").arg("-l").arg(at).output();
        }
        let _ = Command::new("chmod")
            .args(["-R", "u+rwX"])
            .arg(&self.root)
            .status();
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn pc(name: &str) -> Option<Pc> {
    if Command::new("restic").arg("version").output().is_err() {
        eprintln!("SKIP {name}: restic is not installed, nothing was tested");
        return None;
    }
    let root = PathBuf::from(format!("/tmp/nxbk-t-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let home = root.join("home");
    for d in ["home/Documents", "away"] {
        fs::create_dir_all(root.join(d)).unwrap();
    }
    let env = Env {
        config: home.join(".config/nexus"),
        state: home.join(".local/state/nexus"),
        cache: home.join(".cache/nexus-backup"),
        runtime: root.join("run"),
        restic: "restic".into(),
        by_uuid: root.join("by-uuid"),
        mountinfo: "/proc/self/mountinfo".into(),
        computer: "test-pc".into(),
        hostname: fs::read_to_string("/proc/sys/kernel/hostname")
            .unwrap()
            .trim()
            .into(),
        home,
    };
    Some(Pc {
        root,
        env,
        ring: Ring::default(),
    })
}

impl Pc {
    fn docs(&self) -> PathBuf {
        self.env.home.join("Documents")
    }
    fn folder(&self) -> Where {
        Where::Folder {
            path: self.root.join("away"),
            same_disk: true,
        }
    }
    fn set_up(&self, password: Option<&str>) -> config::Config {
        setup(&self.env, &self.ring, &self.folder(), password).unwrap()
    }
    fn change(&self, f: impl FnOnce(&mut config::Config)) {
        let mut c = config::load(&self.env).unwrap();
        f(&mut c);
        config::save(&self.env, &c).unwrap();
    }
    fn back_up(&self) -> Result<Ran, config::Problem> {
        run(&self.env, &self.ring, Why::Asked, &mut |_| {})
    }
    /// A restic that writes down how it was started, then is restic.
    fn watched_restic(&mut self, before: &str) -> PathBuf {
        let log = self.root.join("restic.log");
        let script = self.root.join("restic-watched");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\n{{ echo \"ARGS $*\"; env; }} >>'{}'\n{before}\nexec restic \"$@\"\n",
                log.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        self.env.restic = script;
        log
    }
    fn latest(&self) -> Vec<nexus_backup::Snapshot> {
        Backup::open(&self.env, &self.ring)
            .unwrap()
            .snapshots()
            .unwrap()
    }
    fn restore_all(&self, which: usize, to: Option<&Path>) -> nexus_backup::Report {
        let backup = Backup::open(&self.env, &self.ring).unwrap();
        let all = backup.snapshots().unwrap();
        backup
            .restore(&all[which], &all[which].paths, to, &mut |_| {})
            .unwrap()
    }
}

/// Everything about a tree that must come back: kind, mode, time, contents.
fn tree(root: &Path) -> BTreeMap<Vec<u8>, (u32, i64, i64, Vec<u8>)> {
    fn walk(root: &Path, at: &Path, out: &mut BTreeMap<Vec<u8>, (u32, i64, i64, Vec<u8>)>) {
        for e in fs::read_dir(at).unwrap() {
            let path = e.unwrap().path();
            let m = fs::symlink_metadata(&path).unwrap();
            let body = if m.is_symlink() {
                fs::read_link(&path)
                    .unwrap()
                    .as_os_str()
                    .as_bytes()
                    .to_vec()
            } else if m.is_file() {
                fs::read(&path).unwrap()
            } else {
                Vec::new()
            };
            let (s, ns) = if m.is_symlink() {
                (0, 0)
            } else {
                (m.mtime(), m.mtime_nsec())
            };
            let name = path
                .strip_prefix(root)
                .unwrap()
                .as_os_str()
                .as_bytes()
                .to_vec();
            out.insert(name, (m.mode(), s, ns, body));
            if m.is_dir() {
                walk(root, &path, out);
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn same_tree(a: &Path, b: &Path) {
    let (a, b) = (tree(a), tree(b));
    let names = |t: &BTreeMap<Vec<u8>, _>| {
        t.keys()
            .map(|k| String::from_utf8_lossy(k).into_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&a), names(&b));
    for (name, was) in &a {
        let is = &b[name];
        let name = String::from_utf8_lossy(name);
        assert_eq!(
            (was.0, was.1, was.2),
            (is.0, is.1, is.2),
            "mode and time of {name}"
        );
        assert!(was.3 == is.3, "contents of {name}");
    }
}

fn awkward_files(docs: &Path) {
    let w = |name: &str, body: &[u8]| fs::write(docs.join(name), body).unwrap();
    fs::create_dir_all(docs.join("Sub folder/deeper")).unwrap();
    w("a letter with spaces.txt", b"hello");
    w("two\nlines", b"newline in the name");
    w(
        "\u{ba4}\u{bae}\u{bbf}\u{bb4}\u{bcd}.txt",
        "\u{bb5}\u{ba3}\u{b95}\u{bcd}\u{b95}\u{bae}\u{bcd}".as_bytes(),
    );
    w("-rf", b"dash");
    w("star*[1]?.txt", b"glob");
    w("empty", b"");
    w("Sub folder/deeper/script.sh", b"#!/bin/sh\n");
    w("Sub folder/private", b"secret words");
    fs::set_permissions(
        docs.join("Sub folder/deeper/script.sh"),
        fs::Permissions::from_mode(0o750),
    )
    .unwrap();
    fs::set_permissions(
        docs.join("Sub folder/private"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    fs::File::create(docs.join("large sparse"))
        .unwrap()
        .set_len(200 << 20)
        .unwrap();
    fs::create_dir(docs.join("read only")).unwrap();
    w("read only/inside", b"x");
    fs::set_permissions(docs.join("read only"), fs::Permissions::from_mode(0o555)).unwrap();
    symlink("a letter with spaces.txt", docs.join("link")).unwrap();
    symlink("/nowhere/at/all", docs.join("broken link")).unwrap();
}

#[test]
fn what_comes_back_is_what_was_there() {
    let Some(pc) = pc("roundtrip") else { return };
    awkward_files(&pc.docs());
    let before = tree(&pc.docs());
    pc.set_up(Some("correct horse"));
    assert_eq!(pc.back_up().unwrap(), Ran::Made);
    assert_eq!(config::state(&pc.env).skipped, 0);
    assert!(
        tree(&pc.docs()) == before,
        "the originals were changed by the backup"
    );

    // Into a folder of choice.
    let to = pc.root.join("back");
    fs::create_dir(&to).unwrap();
    let report = pc.restore_all(0, Some(&to));
    assert_eq!((report.failed, report.renamed), (0, 0), "{report:?}");
    same_tree(&pc.docs(), &to.join("Documents"));
    let sparse = fs::metadata(to.join("Documents/large sparse")).unwrap();
    assert!(
        sparse.blocks() * 512 < 20 << 20,
        "the sparse file takes {} blocks",
        sparse.blocks()
    );

    // One file and one folder, picked from the list.
    let backup = Backup::open(&pc.env, &pc.ring).unwrap();
    let all = backup.snapshots().unwrap();
    let docs = fs::canonicalize(pc.docs()).unwrap();
    let names: Vec<_> = backup
        .browse(&all[0], Some(&docs))
        .unwrap()
        .into_iter()
        .map(|e| e.path)
        .collect();
    assert_eq!(
        names.len(),
        fs::read_dir(&docs).unwrap().count(),
        "{names:?}"
    );
    let some = [
        docs.join("star*[1]?.txt"),
        docs.join("Sub folder"),
        docs.join("two\nlines"),
    ];
    let part = pc.root.join("part");
    fs::create_dir(&part).unwrap();
    let report = backup
        .restore(&all[0], &some, Some(&part), &mut |_| {})
        .unwrap();
    assert_eq!((report.restored, report.failed), (4, 0), "{report:?}");
    assert_eq!(fs::read_dir(&part).unwrap().count(), 3);
    same_tree(&docs.join("Sub folder"), &part.join("Sub folder"));

    // Back to where they were, after some were lost.
    fs::remove_file(docs.join("two\nlines")).unwrap();
    fs::remove_dir_all(docs.join("Sub folder")).unwrap();
    let report = pc.restore_all(0, None);
    assert_eq!(
        (report.restored, report.renamed, report.failed),
        (3, 0, 0),
        "{report:?}"
    );
    let now = tree(&docs);
    assert_eq!(now.len(), before.len(), "nothing extra was left behind");
    for (name, was) in &before {
        assert!(
            now[name].3 == was.3 && now[name].0 == was.0,
            "{}",
            String::from_utf8_lossy(name)
        );
    }
}

#[test]
fn a_changed_file_keeps_both_versions_and_nothing_is_written_over() {
    let Some(pc) = pc("versions") else { return };
    let file = pc.docs().join("notes.txt");
    fs::write(&file, "first").unwrap();
    pc.set_up(None);
    pc.back_up().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    fs::write(&file, "second, longer").unwrap();
    pc.back_up().unwrap();
    assert_eq!(pc.latest().len(), 2);
    for (which, words) in [(1, "first"), (0, "second, longer")] {
        let to = pc.root.join(format!("v{which}"));
        fs::create_dir(&to).unwrap();
        pc.restore_all(which, Some(&to));
        assert_eq!(
            fs::read_to_string(to.join("Documents/notes.txt")).unwrap(),
            words
        );
    }
    // To where it was, with a different file there now.
    fs::write(&file, "third, the newest").unwrap();
    let report = pc.restore_all(1, None);
    assert_eq!((report.restored, report.renamed), (0, 1), "{report:?}");
    assert_eq!(fs::read_to_string(&file).unwrap(), "third, the newest");
    let names: Vec<String> = fs::read_dir(pc.docs())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n != "notes.txt")
        .collect();
    assert_eq!(names.len(), 1, "{names:?}");
    assert!(names[0].starts_with("notes (from 2"), "{names:?}");
    assert_eq!(
        fs::read_to_string(pc.docs().join(&names[0])).unwrap(),
        "first"
    );
    // Again: it is there already, so nothing more.
    let report = pc.restore_all(1, None);
    assert_eq!((report.renamed, report.same), (0, 1), "{report:?}");
    assert_eq!(fs::read_dir(pc.docs()).unwrap().count(), 2);
}

#[test]
fn keeping_all_never_forgets_and_a_time_does() {
    let Some(mut pc) = pc("keep") else { return };
    fs::write(pc.docs().join("a"), "1").unwrap();
    let log = pc.watched_restic("");
    pc.set_up(None);
    assert_eq!(config::load(&pc.env).unwrap().keep, Keep::All);
    for i in 0..3 {
        fs::write(pc.docs().join("a"), format!("{i}{i}")).unwrap();
        pc.back_up().unwrap();
    }
    let calls = |log: &Path| -> Vec<String> {
        fs::read_to_string(log)
            .unwrap()
            .lines()
            .filter(|l| l.starts_with("ARGS"))
            .map(str::to_owned)
            .collect()
    };
    for line in calls(&log) {
        assert!(
            !line.contains(" forget") && !line.contains("prune"),
            "{line}"
        );
    }
    assert_eq!(pc.latest().len(), 3);
    pc.change(|c| c.keep = Keep::Month);
    pc.back_up().unwrap();
    let id = config::load(&pc.env).unwrap().id;
    let forget: Vec<String> = calls(&log)
        .into_iter()
        .filter(|l| l.contains(" forget "))
        .collect();
    assert_eq!(forget.len(), 1);
    assert!(
        forget[0].contains(&format!("--host test-pc --tag nexusos,pc-{id}")),
        "{}",
        forget[0]
    );
    assert!(forget[0].contains("--keep-last 1"));
    // All of the last day stays.
    assert_eq!(pc.latest().len(), 4);
}

#[test]
fn the_password_is_in_no_argument_environment_or_file() {
    let Some(mut pc) = pc("secret") else { return };
    let secret = "zebra-7731-umbrella";
    fs::write(pc.docs().join("a"), "1").unwrap();
    // Each restic waits, so that the processes can be looked at.
    let log = pc.watched_restic("sleep 0.3");
    let watch = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let over = watch.clone();
    let looking = std::thread::spawn(move || {
        let mut seen = 0;
        while !over.load(std::sync::atomic::Ordering::Relaxed) {
            for p in fs::read_dir("/proc").unwrap().flatten() {
                for what in ["cmdline", "environ"] {
                    let bytes = fs::read(p.path().join(what)).unwrap_or_default();
                    let text = String::from_utf8_lossy(&bytes);
                    assert!(
                        !text.contains("zebra-7731"),
                        "the password is in {}/{what}",
                        p.path().display()
                    );
                    seen += usize::from(what == "cmdline" && text.contains("restic-watched"));
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        seen
    });
    pc.set_up(Some(secret));
    pc.back_up().unwrap();
    watch.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(looking.join().unwrap() > 0, "no restic was seen running");
    assert!(!fs::read_to_string(&log).unwrap().contains(secret));
    let found = Command::new("grep")
        .args(["-rlF", secret])
        .arg(&pc.root)
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&found.stdout),
        "",
        "the password is in a file"
    );
    // And it is really asked for.
    let repo = config::load(&pc.env).unwrap().repo;
    pc.ring.set(&repo, "wrong").unwrap();
    assert_eq!(pc.back_up().unwrap_err().kind, Kind::Password);
    assert_eq!(config::state(&pc.env).problem.unwrap().kind, Kind::Password);
    pc.ring.0.borrow_mut().clear();
    assert_eq!(pc.back_up().unwrap_err().kind, Kind::NoPassword);
}

#[test]
fn another_computer_uses_a_backup_that_is_there() {
    let (Some(old), Some(mut new)) = (pc("old"), pc("new")) else {
        return;
    };
    fs::write(old.docs().join("from the old one"), "kept").unwrap();
    old.set_up(Some("pw of old"));
    old.back_up().unwrap();
    new.env.computer = "new-pc".into();
    let disk = old.root.join("away");
    let found = existing(&disk);
    assert_eq!(found, [disk.join("NexusOS Backup/test-pc")]);
    let choice = Where::Folder {
        path: disk.clone(),
        same_disk: true,
    };
    let wrong = adopt(&new.env, &new.ring, &choice, &found[0], Some("guess"));
    assert_eq!(wrong.unwrap_err().kind, Kind::Password);
    assert_eq!(
        adopt(&new.env, &new.ring, &choice, &found[0], None)
            .unwrap_err()
            .kind,
        Kind::Password
    );
    assert!(config::load(&new.env).is_none());
    let files = || {
        Command::new("find")
            .arg(&disk)
            .args(["-type", "f"])
            .output()
            .unwrap()
            .stdout
    };
    let before = files();
    let config = adopt(&new.env, &new.ring, &choice, &found[0], Some("pw of old")).unwrap();
    assert_eq!(config.plan, Plan::Manual);
    assert_eq!(
        run(&new.env, &new.ring, Why::Timer, &mut |_| {}).unwrap(),
        Ran::NotDue
    );
    assert_eq!(files(), before, "using a backup wrote into it");
    let to = new.root.join("back");
    fs::create_dir(&to).unwrap();
    new.restore_all(0, Some(&to));
    assert_eq!(
        fs::read_to_string(to.join("Documents/from the old one")).unwrap(),
        "kept"
    );
    // The old home folder is the home folder of now.
    let backup = Backup::open(&new.env, &new.ring).unwrap();
    let mut version = backup.snapshots().unwrap().remove(0);
    version.user = "ana".into();
    assert_eq!(
        backup.home_of(&version, Path::new("/home/ana/Documents/x")),
        new.env.home.join("Documents/x")
    );
    assert_eq!(
        backup.home_of(&version, Path::new("/srv/x")),
        Path::new("/srv/x")
    );
    assert!(
        backup
            .restore(&version, &[PathBuf::from("/a/../etc")], None, &mut |_| {})
            .is_err()
    );
}

#[test]
fn a_backup_that_is_gone_is_not_made_again_and_the_same_disk_is_refused() {
    let Some(pc) = pc("gone") else { return };
    fs::write(pc.docs().join("a"), "1").unwrap();
    let choice = Where::Folder {
        path: pc.root.join("away"),
        same_disk: false,
    };
    let refused = setup(&pc.env, &pc.ring, &choice, None).unwrap_err();
    assert_eq!(refused.kind, Kind::SameDisk);
    assert_eq!(fs::read_dir(pc.root.join("away")).unwrap().count(), 0);
    // A folder with other files is left alone.
    let other = pc.root.join("away/NexusOS Backup/test-pc");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("holiday.jpg"), "mine").unwrap();
    pc.set_up(None);
    assert_eq!(fs::read_dir(&other).unwrap().count(), 1);
    assert_eq!(fs::read_to_string(other.join("holiday.jpg")).unwrap(), "mine");
    assert!(
        pc.root
            .join("away/NexusOS Backup/test-pc 2/config")
            .is_file()
    );
    pc.back_up().unwrap();
    fs::rename(pc.root.join("away"), pc.root.join("elsewhere")).unwrap();
    fs::create_dir(pc.root.join("away")).unwrap();
    let e = pc.back_up().unwrap_err();
    assert!(matches!(e.kind, Kind::Away | Kind::Gone), "{e:?}");
    assert_eq!(
        fs::read_dir(pc.root.join("away")).unwrap().count(),
        0,
        "something was written"
    );
}

#[test]
fn a_damaged_backup_is_said() {
    let Some(pc) = pc("damaged") else { return };
    fs::write(
        pc.docs().join("a"),
        "some contents that are stored".repeat(1000),
    )
    .unwrap();
    pc.set_up(None);
    pc.back_up().unwrap();
    check(&pc.env, &pc.ring).unwrap();
    assert!(!config::state(&pc.env).damaged);
    let data = pc.root.join("away/NexusOS Backup/test-pc/data");
    let packs = Command::new("find")
        .arg(&data)
        .args(["-type", "f"])
        .output()
        .unwrap();
    for pack in String::from_utf8(packs.stdout).unwrap().lines() {
        fs::set_permissions(pack, fs::Permissions::from_mode(0o600)).unwrap();
        let mut bytes = fs::read(pack).unwrap();
        let mid = bytes.len() / 2;
        bytes[mid] ^= 0xff;
        fs::write(pack, bytes).unwrap();
    }
    assert!(check(&pc.env, &pc.ring).is_err());
    assert!(config::state(&pc.env).damaged);
}

/// Random bytes, which restic cannot make small.
fn random(path: &Path, mib: usize) {
    use std::io::Read;
    let mut bytes = vec![0; mib << 20];
    fs::File::open("/dev/urandom")
        .unwrap()
        .read_exact(&mut bytes)
        .unwrap();
    fs::write(path, bytes).unwrap();
}

/// Wait until `restic backup` runs, holds its lock and has begun to write.
fn backup_at_work(env: &Env, locks: &Path) -> Option<u32> {
    for _ in 0..4000 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        let locked = fs::read_dir(locks).is_ok_and(|d| d.count() > 0);
        if locked && let Some(s) = running(env).filter(|s| s.pid > 0) {
            let cmd = fs::read(format!("/proc/{}/cmdline", s.pid)).unwrap_or_default();
            if String::from_utf8_lossy(&cmd).contains("\0backup\0") {
                std::thread::sleep(std::time::Duration::from_millis(400));
                return Some(s.pid);
            }
        }
    }
    None
}

#[test]
fn a_run_that_is_killed_leaves_the_older_versions() {
    let Some(pc) = pc("killed") else { return };
    fs::write(pc.docs().join("a"), "older").unwrap();
    pc.set_up(Some("pw"));
    pc.back_up().unwrap();
    random(&pc.docs().join("large"), 150);
    let env = pc.env.clone();
    let repo = pc.root.join("away/NexusOS Backup/test-pc");
    let locks = repo.join("locks");
    // As a cable or the power would: no time to tidy up.
    let killer = std::thread::spawn(move || {
        let Some(pid) = backup_at_work(&env, &locks) else {
            return false;
        };
        let _ = Command::new("kill").args(["-9", &pid.to_string()]).status();
        true
    });
    let done = pc.back_up();
    assert!(killer.join().unwrap(), "restic was not caught");
    assert_eq!(done.unwrap_err().kind, Kind::Stopped);
    assert!(
        fs::read_dir(repo.join("locks")).unwrap().count() > 0,
        "no lock was left to test"
    );
    assert!(running(&pc.env).is_none());
    assert_eq!(pc.latest().len(), 1);
    check(&pc.env, &pc.ring).unwrap();
    assert!(!config::state(&pc.env).damaged);
    let to = pc.root.join("back");
    fs::create_dir(&to).unwrap();
    pc.restore_all(0, Some(&to));
    assert_eq!(fs::read_to_string(to.join("Documents/a")).unwrap(), "older");
    pc.change(|c| c.keep = Keep::Year);
    pc.back_up().unwrap();
    assert_eq!(pc.latest().len(), 2);
}

#[test]
fn stopping_and_one_run_at_a_time() {
    let Some(mut pc) = pc("stop") else { return };
    fs::write(pc.docs().join("a"), "1").unwrap();
    pc.set_up(None);
    pc.back_up().unwrap();
    pc.watched_restic("case \"$*\" in *' backup '*) exec sleep 30;; esac");
    let env = pc.env.clone();
    let other = std::thread::spawn(move || {
        let ring = Ring::default();
        for _ in 0..500 {
            if let Some(s) = running(&env).filter(|s| s.pid > 0) {
                let cmd = fs::read(format!("/proc/{}/cmdline", s.pid)).unwrap_or_default();
                if String::from_utf8_lossy(&cmd).starts_with("sleep") {
                    let busy = run(&env, &ring, Why::Asked, &mut |_| {}).unwrap_err().kind;
                    stop(&env);
                    return Some(busy);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        None
    });
    let done = pc.back_up().unwrap_err();
    assert_eq!(done.kind, Kind::Stopped);
    assert_eq!(other.join().unwrap(), Some(Kind::Busy));
    assert_eq!(pc.latest().len(), 1);
}

#[test]
fn stop_before_restic_copies_anything() {
    let Some(mut pc) = pc("early") else { return };
    fs::write(pc.docs().join("a"), "1").unwrap();
    pc.set_up(None);
    // Held while the backup is still being looked at.
    pc.watched_restic("case \"$*\" in *' cat config '*) sleep 1;; esac");
    let env = pc.env.clone();
    let stopper = std::thread::spawn(move || {
        for _ in 0..500 {
            if running(&env).is_some() {
                stop(&env);
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        false
    });
    let done = pc.back_up();
    assert!(stopper.join().unwrap());
    assert_eq!(done.unwrap_err().kind, Kind::Stopped);
    assert!(pc.latest().is_empty());
    // The next one is not stopped by it.
    assert_eq!(pc.back_up().unwrap(), Ran::Made);
}

// --- with disks of their own: root, ignored ----------------------------------

fn sh(script: &str, root: &Path) {
    let ok = Command::new("sh")
        .args(["-ec", script])
        .current_dir(root)
        .status()
        .unwrap();
    assert!(ok.success(), "{script}");
}

/// An ext4 disk in memory, known by a UUID, mounted at `disk/mnt`.
fn loop_disk(pc: &mut Pc, mib: u32) -> Where {
    sh(
        &format!(
            "mkdir -p disk by-uuid && mount -t tmpfs -o size=280m nxbk disk && mkdir disk/mnt && \
             truncate -s {mib}M disk/img && mkfs.ext4 -q -m 0 disk/img && mount -o loop disk/img disk/mnt"
        ),
        &pc.root,
    );
    sh(
        "ln -s $(findmnt -n -o SOURCE disk/mnt) by-uuid/1111-test",
        &pc.root,
    );
    Where::Disk {
        uuid: "1111-test".into(),
        name: "Stick".into(),
    }
}

/// Shrink the loop device under the mount.
fn sizelimit(root: &Path, bytes: u64) {
    let script = "import fcntl,struct,sys\n\
f=open(sys.argv[1],'rb')\n\
b=bytearray(232)\n\
fcntl.ioctl(f,0x4C05,b)\n\
struct.pack_into('<Q',b,32,int(sys.argv[2]))\n\
fcntl.ioctl(f,0x4C04,bytes(b))";
    let device = fs::read_link(root.join("by-uuid/1111-test")).unwrap();
    let ok = Command::new("python3")
        .args(["-I", "-c", script])
        .arg(device)
        .arg(bytes.to_string())
        .status()
        .unwrap();
    assert!(ok.success(), "the loop device was not changed");
}

#[test]
#[ignore = "needs root and loop devices"]
fn a_disk_that_is_not_there_gets_nothing_and_is_found_elsewhere() {
    let Some(mut pc) = pc("absent") else { return };
    fs::write(pc.docs().join("a"), "1").unwrap();
    let disk = loop_disk(&mut pc, 100);
    setup(&pc.env, &pc.ring, &disk, None).unwrap();
    pc.back_up().unwrap();
    let mnt = pc.root.join("disk/mnt");
    // Mounted somewhere else, it is still found.
    sh(
        "mkdir 'disk/other place' && mount --move disk/mnt 'disk/other place' 2>/dev/null || { umount disk/mnt && mount -o loop disk/img 'disk/other place' && rm by-uuid/1111-test && ln -s $(findmnt -n -o SOURCE 'disk/other place') by-uuid/1111-test; }",
        &pc.root,
    );
    pc.back_up().unwrap();
    assert_eq!(pc.latest().len(), 2);
    assert_eq!(fs::read_dir(&mnt).unwrap().count(), 0);
    sh(
        "umount 'disk/other place' && rm by-uuid/1111-test",
        &pc.root,
    );
    assert_eq!(pc.back_up().unwrap_err().kind, Kind::Away);
    assert_eq!(
        run(&pc.env, &pc.ring, Why::Timer, &mut |_| {}).unwrap(),
        Ran::NotDue
    );
    assert_eq!(
        fs::read_dir(&mnt).unwrap().count(),
        0,
        "written into the empty mount folder"
    );
    assert_eq!(
        fs::read_dir(pc.root.join("disk/other place"))
            .unwrap()
            .count(),
        0
    );
}

#[test]
#[ignore = "needs root and loop devices"]
fn a_disk_pulled_during_a_run() {
    let Some(mut pc) = pc("pulled") else { return };
    fs::write(pc.docs().join("a"), "older").unwrap();
    let disk = loop_disk(&mut pc, 250);
    setup(&pc.env, &pc.ring, &disk, None).unwrap();
    pc.back_up().unwrap();
    random(&pc.docs().join("large"), 100);
    let env = pc.env.clone();
    let root = pc.root.clone();
    let locks = pc.root.join("disk/mnt/NexusOS Backup/test-pc/locks");
    let puller = std::thread::spawn(move || {
        let Some(pid) = backup_at_work(&env, &locks) else {
            return false;
        };
        // The device stops answering: every read and write past its first
        // block fails, and what was not yet written is lost.
        sizelimit(&root, 4096);
        std::thread::sleep(std::time::Duration::from_millis(500));
        sh("umount -l disk/mnt", &root);
        let _ = Command::new("kill").args(["-9", &pid.to_string()]).status();
        true
    });
    let done = pc.back_up();
    assert!(puller.join().unwrap(), "not caught while running");
    assert!(done.is_err(), "{done:?}");
    eprintln!("after the pull: {done:?}");
    assert_eq!(fs::read_dir(pc.root.join("disk/mnt")).unwrap().count(), 0);
    // Plugged in again: the old device went with the mount.
    sh(
        "sleep 1; mount -o loop disk/img disk/mnt; ln -sfn $(findmnt -n -o SOURCE disk/mnt) by-uuid/1111-test",
        &pc.root,
    );
    assert_eq!(pc.latest().len(), 1);
    check(&pc.env, &pc.ring).unwrap();
    let to = pc.root.join("back");
    fs::create_dir(&to).unwrap();
    pc.restore_all(0, Some(&to));
    assert_eq!(fs::read_to_string(to.join("Documents/a")).unwrap(), "older");
    pc.back_up().unwrap();
    assert_eq!(pc.latest().len(), 2);
}

/// The mount goes and restic carries on: nothing may appear on the disk that
/// holds the empty mount folder.
#[test]
#[ignore = "needs root and loop devices"]
fn nothing_is_written_into_the_mount_folder_after_the_disk_has_gone() {
    let Some(mut pc) = pc("under") else { return };
    fs::write(pc.docs().join("a"), "older").unwrap();
    let disk = loop_disk(&mut pc, 250);
    setup(&pc.env, &pc.ring, &disk, None).unwrap();
    pc.back_up().unwrap();
    random(&pc.docs().join("large"), 100);
    let env = pc.env.clone();
    let root = pc.root.clone();
    let locks = pc.root.join("disk/mnt/NexusOS Backup/test-pc/locks");
    let puller = std::thread::spawn(move || {
        for _ in 0..2000 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            if running(&env).is_some_and(|s| s.pid > 0) {
                if backup_at_work(&env, &locks).is_none() {
                    break;
                }
                sh("umount -l disk/mnt", &root);
                return true;
            }
        }
        false
    });
    let done = pc.back_up();
    assert!(puller.join().unwrap(), "not caught while running");
    eprintln!("after the mount went: {done:?}");
    assert_eq!(fs::read_dir(pc.root.join("disk/mnt")).unwrap().count(), 0);
}

#[test]
#[ignore = "needs root and loop devices"]
fn a_full_disk_is_said_and_the_older_versions_stay() {
    let Some(mut pc) = pc("full") else { return };
    fs::write(pc.docs().join("a"), "older").unwrap();
    let disk = loop_disk(&mut pc, 60);
    setup(&pc.env, &pc.ring, &disk, Some("pw")).unwrap();
    // Also with a short time to keep: a failed run removes nothing.
    pc.change(|c| c.keep = Keep::Month);
    pc.back_up().unwrap();
    random(&pc.docs().join("large"), 90);
    let before = tree(&pc.docs());
    let e = pc.back_up().unwrap_err();
    assert_eq!(e.kind, Kind::Full, "{e:?}");
    assert!(e.words.contains("full") && e.words.contains("Nothing was removed"));
    assert!(tree(&pc.docs()) == before, "the originals were changed");
    assert_eq!(pc.latest().len(), 1);
    let to = pc.root.join("back");
    fs::create_dir(&to).unwrap();
    pc.restore_all(0, Some(&to));
    assert_eq!(fs::read_to_string(to.join("Documents/a")).unwrap(), "older");
    assert!(tree(&pc.docs()) == before);
    // With room again, it works again.
    fs::remove_file(pc.docs().join("large")).unwrap();
    random(&pc.docs().join("small"), 1);
    let again = pc.back_up();
    eprintln!("after the full disk, a small backup: {again:?}");
}

#[test]
#[ignore = "needs root and loop devices"]
fn restoring_onto_a_full_disk_overwrites_nothing() {
    let Some(mut pc) = pc("restorefull") else {
        return;
    };
    random(&pc.docs().join("large"), 40);
    pc.set_up(None);
    pc.back_up().unwrap();
    loop_disk(&mut pc, 20);
    let to = pc.root.join("disk/mnt");
    fs::write(to.join("mine"), "untouched").unwrap();
    let backup = Backup::open(&pc.env, &pc.ring).unwrap();
    let all = backup.snapshots().unwrap();
    let e = backup
        .restore(&all[0], &all[0].paths, Some(&to), &mut |_| {})
        .unwrap_err();
    assert_eq!(e.kind, Kind::Full, "{e:?}");
    assert_eq!(fs::read_to_string(to.join("mine")).unwrap(), "untouched");
    let left: Vec<_> = fs::read_dir(&to)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left.len(), 2, "only lost+found and mine: {left:?}");
}

#[test]
#[ignore = "needs root, to be another user"]
fn files_that_cannot_be_read_are_counted() {
    let Some(pc) = pc("unread") else { return };
    fs::write(pc.docs().join("fine"), "1").unwrap();
    fs::write(pc.docs().join("locked away"), "2").unwrap();
    pc.set_up(None);
    fs::set_permissions(
        pc.docs().join("locked away"),
        fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    sh("chown -R 4299:4299 . ", &pc.root);
    // The program itself, as an ordinary person.
    fs::copy(
        env!("CARGO_BIN_EXE_nexus-backup"),
        pc.root.join("nexus-backup"),
    )
    .unwrap();
    let done = Command::new("setpriv")
        .args(["--reuid=4299", "--regid=4299", "--clear-groups"])
        .arg(pc.root.join("nexus-backup"))
        .arg("run")
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("HOME", &pc.env.home)
        .env("XDG_RUNTIME_DIR", &pc.env.runtime)
        .output()
        .unwrap();
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stderr)
    );
    let state = config::state(&pc.env);
    assert_eq!(state.skipped, 1, "{state:?}");
    assert!(state.skipped_names[0].ends_with("locked away"), "{state:?}");
    assert!(state.last_ok > 0);
}
