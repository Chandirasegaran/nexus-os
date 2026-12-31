//! Making a point, "updating", going back and forward, and a power cut after
//! every step, on a made-up system. Needs root and a folder on a file system of
//! its own: tools/dev/restore-fs.sh makes ext4, xfs and btrfs and runs this.
//! Every path is below that folder.

use nexus_restore::{Error, Holds, Root, boot, flip, flip::Outcome, make};
use std::{
    collections::BTreeMap,
    fs,
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, PermissionsExt, chown, symlink},
    },
    path::{Path, PathBuf},
    process::Command,
};

const OLD: &str = "6.12.1-amd64";
const NEW: &str = "6.12.9-amd64";

fn base() -> PathBuf {
    let dir = PathBuf::from(std::env::var_os("NEXUS_RESTORE_DIR").expect("tools/dev/restore-fs.sh"));
    assert!(dir.parent().is_some() && dir != Path::new("/"));
    dir
}

fn put(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn mode(root: &Path, rel: &str, mode: u32) {
    fs::set_permissions(root.join(rel), fs::Permissions::from_mode(mode)).unwrap();
}

fn status(version: &str) -> String {
    format!("Package: nexusos\nStatus: install ok installed\nVersion: {version}\n")
}

/// What dpkg does with a new version of a file: the old one loses its setuid
/// bits, the new one is written beside it and renamed over it.
fn replace(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    let old = fs::metadata(&p).map_or(0o644, |m| m.mode() & 0o7777);
    if old & 0o7000 != 0 {
        mode(root, rel, 0o600);
    }
    let tmp = root.join(format!("{rel}.dpkg-new"));
    fs::write(&tmp, text).unwrap();
    fs::set_permissions(&tmp, fs::Permissions::from_mode(old)).unwrap();
    fs::rename(tmp, p).unwrap();
}

/// A small NexusOS 0.1.1.
fn system(name: &str) -> (PathBuf, Root) {
    let r = base().join(name);
    let _ = fs::remove_dir_all(&r);
    fs::create_dir_all(&r).unwrap();
    for (link, to) in [("bin", "usr/bin"), ("sbin", "usr/sbin"), ("lib", "usr/lib")] {
        symlink(to, r.join(link)).unwrap();
    }
    put(&r, "usr/bin/prog", "prog 1");
    mode(&r, "usr/bin/prog", 0o755);
    fs::hard_link(r.join("usr/bin/prog"), r.join("usr/bin/prog-too")).unwrap();
    put(&r, "usr/bin/sudo", "sudo 1");
    mode(&r, "usr/bin/sudo", 0o4755);
    symlink("prog", r.join("usr/bin/link")).unwrap();
    put(&r, "usr/sbin/tool", "tool 1");
    put(&r, "usr/lib/os-release", "ID=nexusos\nVERSION_ID=0.1.1\n");
    put(&r, &format!("usr/lib/modules/{OLD}/a.ko"), "module of the old kernel");
    put(&r, "usr/share/doc/a/README", "read me");
    put(&r, "usr/share/cache/icons.cache", "cache 1");
    put(&r, "usr/local/bin/mine", "a program the person built");
    put(
        &r,
        "etc/passwd",
        "root:x:0:0::/root:/bin/sh\nasha:x:1000:1000::/home/asha:/bin/sh\n",
    );
    put(&r, "etc/shadow", "root:*:1::::::\nasha:old:1::::::\n");
    mode(&r, "etc/shadow", 0o640);
    chown(r.join("etc/shadow"), Some(0), Some(42)).unwrap();
    put(&r, "etc/group", "root:x:0:\n");
    put(&r, "etc/fstab", "UUID=1 / ext4 defaults 0 1\n");
    put(&r, "etc/program.conf", "setting of 0.1.1\n");
    put(&r, "etc/nexus/boot.json", "{}");
    put(&r, "etc/ssh/ssh_host_key", "key 1");
    put(&r, "etc/NetworkManager/system-connections/home", "wifi 1");
    symlink("/usr/share/zoneinfo/Asia/Kolkata", r.join("etc/localtime")).unwrap();
    put(&r, "var/lib/dpkg/status", &status("0.1.1"));
    put(
        &r,
        "var/lib/dpkg/info/nexusos.list",
        "/usr/bin/prog\n/usr/bin/prog-too\n/bin/sudo\n/usr/bin/link\n/usr/sbin/tool\n/usr/lib/os-release\n/usr/share/doc/a/README\n",
    );
    put(&r, "var/lib/nexusos/enabled-units", "a.service\n");
    put(&r, "var/lib/apt/extended_states", "Package: x\n");
    put(&r, "var/lib/other/data", "a service's own data");
    put(&r, "boot/grub/grub.cfg", "menu");
    put(&r, &format!("boot/vmlinuz-{OLD}"), "old kernel");
    put(&r, &format!("boot/initrd.img-{OLD}"), "old start-up file");
    put(&r, "home/asha/letter", "Dear diary");
    chown(r.join("home/asha/letter"), Some(1000), Some(1000)).unwrap();
    put(&r, "opt/app/file", "from elsewhere");
    // An attribute, as a file capability would be.
    for (file, value) in [("usr/sbin/tool", "kept"), ("etc/program.conf", "too")] {
        rustix::fs::setxattr(
            r.join(file),
            "user.nexus",
            value.as_bytes(),
            rustix::fs::XattrFlags::empty(),
        )
        .unwrap();
    }
    let root = Root::new(&r).unwrap();
    (r, root)
}

/// NexusOS 0.1.2, with a newer kernel, and what people did since.
fn update(r: &Path) {
    replace(r, "usr/bin/prog", "prog 2, longer");
    replace(r, "usr/bin/sudo", "sudo 2");
    fs::remove_file(r.join("usr/sbin/tool")).unwrap();
    put(r, "usr/sbin/newtool", "new");
    // What scripts write in place: their own files, never packaged ones.
    fs::write(r.join("usr/lib/os-release"), "ID=nexusos\nVERSION_ID=0.1.2\n").unwrap();
    fs::write(r.join("usr/share/cache/icons.cache"), "cache 2").unwrap();
    fs::write(r.join("usr/share/doc/a/README"), "read me too").unwrap();
    put(r, &format!("usr/lib/modules/{NEW}/a.ko"), "module of the new kernel");
    put(r, &format!("boot/vmlinuz-{NEW}"), "new kernel");
    put(r, &format!("boot/initrd.img-{NEW}"), "new start-up file");
    put(
        r,
        &format!("boot/initrd.img-{OLD}"),
        "old kernel's start-up file, made again",
    );
    replace(r, "var/lib/dpkg/status", &status("0.1.2"));
    replace(r, "etc/program.conf", "setting of 0.1.2\n");
    put(r, "etc/newthing.conf", "came with 0.1.2");
    put(r, "var/lib/nexusos/enabled-units", "a.service\nb.service\n");
    put(r, "var/lib/other/data", "a newer service's data");
    // The person, afterwards.
    put(
        r,
        "etc/passwd",
        "root:x:0:0::/root:/bin/sh\nasha:x:1000:1000::/home/asha:/bin/sh\nravi:x:1001:1001::/home/ravi:/bin/sh\n",
    );
    fs::write(
        r.join("etc/shadow"),
        "root:*:1::::::\nasha:new:2::::::\nravi:r:2::::::\n",
    )
    .unwrap();
    put(r, "etc/NetworkManager/system-connections/office", "wifi 2");
    put(r, "home/ravi/notes", "made after the update");
    put(r, "home/asha/letter", "Dear diary, today");
    put(r, "usr/local/bin/later", "built after the update");
}

#[derive(Debug, PartialEq, Clone)]
struct Entry {
    mode: u32,
    uid: u32,
    gid: u32,
    content: Vec<u8>,
    attr: Vec<u8>,
}

type Picture = BTreeMap<String, Entry>;

/// Everything outside our own two folders.
fn walk(base: &Path, dir: &Path, out: &mut Picture) {
    for e in fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        let rel = p.strip_prefix(base).unwrap().to_string_lossy().into_owned();
        if rel == "var/lib/nexus" || rel == "boot/nexus-restore" {
            continue;
        }
        let m = fs::symlink_metadata(&p).unwrap();
        let content = if m.is_file() {
            fs::read(&p).unwrap()
        } else if m.is_symlink() {
            fs::read_link(&p).unwrap().as_os_str().as_bytes().to_vec()
        } else {
            Vec::new()
        };
        let mut buf = [0u8; 64];
        let attr = rustix::fs::lgetxattr(&p, "user.nexus", &mut buf[..])
            .map_or(Vec::new(), |n| buf[..n].to_vec());
        out.insert(
            rel,
            Entry {
                mode: m.mode(),
                uid: m.uid(),
                gid: m.gid(),
                content,
                attr,
            },
        );
        if m.is_dir() {
            walk(base, &p, out);
        }
    }
}

fn picture(r: &Path) -> Picture {
    let mut out = BTreeMap::new();
    walk(r, r, &mut out);
    out
}

fn assert_same(got: &Picture, want: &Picture, what: &str) {
    for k in got.keys().chain(want.keys()) {
        assert_eq!(got.get(k), want.get(k), "{what}: {k}");
    }
}

/// What a system that went back must look like: the old system, with what
/// stays as it is now, and nothing of the person's touched.
fn expected_back(before: &Picture, after: &Picture) -> Picture {
    let system = |k: &str| {
        [
            "usr",
            "etc",
            "var/lib/dpkg",
            "var/lib/nexusos",
            "var/lib/apt/extended_states",
        ]
        .iter()
        .any(|p| Path::new(k).starts_with(p))
    };
    let stays = |k: &str| {
        !system(k)
            || [
                "usr/local",
                "etc/passwd",
                "etc/shadow",
                "etc/group",
                "etc/fstab",
                "etc/localtime",
                "etc/nexus",
                "etc/NetworkManager/system-connections",
                "etc/ssh/ssh_host_key",
            ]
            .iter()
            .any(|p| Path::new(k).starts_with(p))
    };
    let pick = |from: &Picture, keep: bool| -> Picture {
        from.iter()
            .filter(|e| stays(e.0) == keep)
            .map(|e| (e.0.clone(), e.1.clone()))
            .collect()
    };
    let mut want = pick(before, false);
    want.extend(pick(after, true));
    // /boot is put right at the first start.
    for k in [format!("boot/vmlinuz-{OLD}"), format!("boot/initrd.img-{OLD}")] {
        want.insert(k.clone(), before[&k].clone());
    }
    want.remove(&format!("boot/vmlinuz-{NEW}"));
    want.remove(&format!("boot/initrd.img-{NEW}"));
    // A packaged document written over where it lies: with a hard link it is
    // the same file in the point, and nothing runs from it.
    if !reflinks() {
        let readme = "usr/share/doc/a/README";
        want.insert(readme.into(), after[readme].clone());
    }
    want
}

/// Whether the file system under test shares blocks instead of files.
fn reflinks() -> bool {
    let a = base().join("reflink-probe");
    fs::write(&a, "a").unwrap();
    let from = fs::File::open(&a).unwrap();
    let to = fs::File::create(base().join("reflink-probe-2")).unwrap();
    rustix::fs::ioctl_ficlone(&to, &from).is_ok()
}

fn without_boot(p: &Picture) -> Picture {
    p.iter()
        .filter(|e| !e.0.starts_with("boot/"))
        .map(|e| (e.0.clone(), e.1.clone()))
        .collect()
}

fn quiet(_: u32, _: &str) {}

fn go(root: &Root, asked: Option<u32>) -> Result<Outcome, Error> {
    flip::boot(root, asked, &mut quiet, &mut || Ok(()))
}

fn settle(root: &Root, running: &str) -> Option<boot::Settled> {
    let s = boot::settle(root, running, &mut || Ok(())).unwrap();
    if s.is_some() {
        boot::done(root).unwrap();
    }
    s
}

/// A step that fails after `cut` others, as a power cut would stop all.
fn cut_after(cut: u32) -> impl FnMut() -> Result<(), Error> {
    let mut steps = 0;
    move || {
        if steps == cut {
            return Err(Error::Io("cut".into()));
        }
        steps += 1;
        Ok(())
    }
}

#[test]
#[ignore = "needs root and a file system of its own: tools/dev/restore-fs.sh"]
fn back_and_forward() {
    let (r, root) = system("whole");
    let before = picture(&r);
    let m = make::make(&root, OLD, 1_798_502_400, &mut quiet).unwrap();
    assert_eq!(
        (m.id, m.version.as_str(), m.holds),
        (1, "0.1.1", Holds::Before)
    );
    assert_same(&picture(&r), &before, "making a point changes nothing");
    assert_eq!(fs::metadata(root.store()).unwrap().mode() & 0o777, 0o700);
    assert_eq!(
        fs::read_to_string(root.boot_point(1).join("title")).unwrap(),
        "Go back to NexusOS 0.1.1 (29 December)\n6.12.1-amd64\n"
    );
    flip::verify(&root, 1, &mut quiet).unwrap();

    update(&r);
    let after = picture(&r);
    // dpkg's way of replacing files leaves the point whole.
    flip::verify(&root, 1, &mut quiet).unwrap();

    assert_eq!(go(&root, Some(1)).unwrap(), Outcome::Back);
    let s = settle(&root, OLD).unwrap();
    assert_eq!(
        (s.back, s.now.as_str(), s.left.as_str(), s.restart),
        (true, "0.1.1", "0.1.2", false)
    );
    assert_same(&picture(&r), &expected_back(&before, &after), "gone back");
    // Choosing the entry again changes nothing.
    assert_eq!(go(&root, Some(1)).unwrap(), Outcome::Nothing);
    assert!(!root.boot_point(1).join("title").exists());
    assert!(root.offered_back().is_empty());

    let back = picture(&r);
    flip::request(&root, 1, false).unwrap();
    assert_eq!(go(&root, None).unwrap(), Outcome::Forward);
    // Started with a kernel that this system has no modules for.
    let s = settle(&root, "9.9-gone").unwrap();
    assert_eq!(
        (s.back, s.now.as_str(), s.restart),
        (false, "0.1.2", true)
    );
    let forward = picture(&r);
    assert_same(&without_boot(&forward), &without_boot(&after), "gone forward");
    for f in [
        format!("boot/vmlinuz-{NEW}"),
        format!("boot/initrd.img-{NEW}"),
        format!("boot/initrd.img-{OLD}"),
    ] {
        assert_eq!(forward.get(&f), after.get(&f), "{f}");
    }
    assert!(root.boot_point(1).join("title").exists());

    // And back once more.
    assert_eq!(go(&root, Some(1)).unwrap(), Outcome::Back);
    settle(&root, OLD).unwrap();
    assert_same(&picture(&r), &back, "gone back twice");

    root.remove(1).unwrap();
    assert!(root.points().is_empty() && !root.boot_point(1).exists());
    assert_same(&picture(&r), &back, "removing a point changes nothing");
}

#[test]
#[ignore = "needs root and a file system of its own: tools/dev/restore-fs.sh"]
fn what_was_changed_in_place_is_found() {
    let (r, root) = system("inplace");
    let reflink = reflinks();
    make::make(&root, OLD, 0, &mut quiet).unwrap();
    // A file that dpkg installed, written over where it lies.
    fs::write(r.join("usr/bin/prog"), "PROG 1").unwrap();
    let got = flip::verify(&root, 1, &mut quiet);
    eprintln!("reflinks: {reflink}");
    if reflink {
        got.unwrap();
        return;
    }
    let why = got.unwrap_err().to_string();
    assert!(
        why.contains("usr/bin/") && why.contains("was changed"),
        "{why}"
    );
    // Never back to a broken mix.
    update(&r);
    let after = picture(&r);
    assert!(matches!(go(&root, Some(1)), Err(Error::Unusable(_))));
    assert!(!flip::pending(&root));
    assert_same(&picture(&r), &after, "refused, so untouched");
    assert!(root.store().join(flip::FAILED).exists());
}

#[test]
#[ignore = "needs root and a file system of its own: tools/dev/restore-fs.sh"]
fn a_power_cut_after_every_step() {
    for by_request in [true, false] {
        let mut cut = 0;
        loop {
            let (r, root) = system("cut");
            let before = picture(&r);
            make::make(&root, OLD, 0, &mut quiet).unwrap();
            update(&r);
            let after = picture(&r);
            if by_request {
                flip::request(&root, 1, true).unwrap();
            }
            let done = flip::boot(
                &root,
                (!by_request).then_some(1),
                &mut quiet,
                &mut cut_after(cut),
            );
            // Every folder is there, whatever happened.
            // (/usr/local may be empty between the first two exchanges.)
            for rel in [
                "usr/bin/prog",
                "usr/local",
                "etc/passwd",
                "var/lib/dpkg/status",
            ] {
                assert!(r.join(rel).exists(), "cut {cut}: {rel}");
            }
            if done.is_ok() {
                break;
            }
            let store = root.store();
            let began = flip::pending(&root)
                || store.join(flip::REQUEST).exists()
                || store.join(flip::WENT).exists();
            // The next start takes the normal entry.
            go(&root, None).unwrap();
            if began {
                settle(&root, OLD).unwrap();
                assert_same(
                    &picture(&r),
                    &expected_back(&before, &after),
                    &format!("cut {cut}"),
                );
            } else {
                assert_same(&picture(&r), &after, &format!("cut {cut}: nothing begun"));
                // And it can still be done.
                assert_eq!(go(&root, Some(1)).unwrap(), Outcome::Back);
                settle(&root, OLD).unwrap();
                assert_same(
                    &picture(&r),
                    &expected_back(&before, &after),
                    &format!("again {cut}"),
                );
            }
            cut += 1;
        }
        eprintln!("going back: {cut} places to cut (request: {by_request})");
        assert!(cut > 15);
    }
}

#[test]
#[ignore = "needs root and a file system of its own: tools/dev/restore-fs.sh"]
fn a_power_cut_at_the_first_start_and_going_forward() {
    for back in [true, false] {
        let mut cut = 0;
        loop {
            let (r, root) = system("settle");
            let before = picture(&r);
            make::make(&root, OLD, 0, &mut quiet).unwrap();
            update(&r);
            let after = picture(&r);
            go(&root, Some(1)).unwrap();
            if !back {
                settle(&root, OLD).unwrap();
                flip::request(&root, 1, false).unwrap();
                go(&root, None).unwrap();
            }
            let done = boot::settle(&root, OLD, &mut cut_after(cut));
            settle(&root, OLD).unwrap();
            let got = picture(&r);
            if back {
                assert_same(&got, &expected_back(&before, &after), &format!("cut {cut}"));
            } else {
                assert_same(
                    &without_boot(&got),
                    &without_boot(&after),
                    &format!("cut {cut}"),
                );
                for f in [format!("boot/vmlinuz-{NEW}"), format!("boot/initrd.img-{OLD}")] {
                    assert_eq!(got.get(&f), after.get(&f), "cut {cut}: {f}");
                }
            }
            // The other way still works afterwards.
            flip::verify(&root, 1, &mut quiet).unwrap();
            if done.is_ok() {
                break;
            }
            cut += 1;
        }
        eprintln!("first start: {cut} places to cut (back: {back})");
        assert!(cut > 4);
    }
}

#[test]
#[ignore = "needs root and a file system of its own: tools/dev/restore-fs.sh"]
fn refusals() {
    let (r, root) = system("refuse");
    fs::remove_file(r.join("sbin")).unwrap();
    fs::create_dir(r.join("sbin")).unwrap();
    assert!(matches!(
        make::make(&root, OLD, 0, &mut quiet),
        Err(Error::Layout(_))
    ));
    fs::remove_dir(r.join("sbin")).unwrap();
    symlink("usr/sbin", r.join("sbin")).unwrap();

    for at in ["usr/share", "etc/ssh", "var/lib/dpkg"] {
        let target = r.join(at);
        let mount = Command::new("mount")
            .args(["-t", "tmpfs", "-o", "size=1m", "none"])
            .arg(&target)
            .status()
            .unwrap();
        assert!(mount.success());
        let got = make::make(&root, OLD, 0, &mut quiet);
        assert!(Command::new("umount").arg(&target).status().unwrap().success());
        assert!(
            matches!(&got, Err(Error::Layout(w)) if w.contains(at.split('/').next().unwrap())),
            "{at}: {got:?}"
        );
    }
    assert!(
        matches!(make::make(&root, "9.9", 0, &mut quiet), Err(Error::Layout(_))),
        "no such kernel"
    );
    assert!(make::make(&root, "../x", 0, &mut quiet).is_err());
    assert!(root.points().is_empty());

    make::make(&root, OLD, 0, &mut quiet).unwrap();
    make::make(&root, OLD, 0, &mut quiet).unwrap();
    assert!(matches!(
        make::make(&root, OLD, 0, &mut quiet),
        Err(Error::Full)
    ));
    assert!(matches!(root.remove(7), Err(Error::NoSuchPoint)));
    assert!(flip::request(&root, 7, true).is_err());
    // Not gone back to: there is nothing to go forward to.
    flip::request(&root, 1, false).unwrap();
    assert_eq!(go(&root, None).unwrap(), Outcome::Nothing);
    // Gone back to the older one: the newer is not "before" any more.
    update(&r);
    assert_eq!(go(&root, Some(1)).unwrap(), Outcome::Back);
    settle(&root, OLD).unwrap();
    assert!(flip::request(&root, 2, true).is_err());
    assert!(matches!(go(&root, Some(2)), Err(Error::Refused(_))));
    // A half-made point goes without asking, the others stay.
    fs::create_dir_all(root.point(9)).unwrap();
    root.drop_unfinished().unwrap();
    assert!(!root.point(9).exists() && root.points().len() == 2);
}

#[test]
#[ignore = "needs root and a file system of its own: tools/dev/restore-fs.sh"]
fn zz_too_little_room_is_said_before_anything_is_written() {
    let (r, root) = system("full");
    let have = nexus_restore::free(&r);
    let filler = r.join("opt/filler");
    let f = fs::File::create(&filler).unwrap();
    rustix::fs::fallocate(
        &f,
        rustix::fs::FallocateFlags::empty(),
        0,
        have.saturating_sub(100 << 20),
    )
    .unwrap();
    let disk = fs::File::open(&r).unwrap();
    rustix::fs::syncfs(&disk).unwrap();
    let got = make::make(&root, OLD, 0, &mut quiet);
    fs::remove_file(filler).unwrap();
    rustix::fs::syncfs(&disk).unwrap();
    assert!(matches!(got, Err(Error::NoSpace { .. })), "{got:?}");
    assert!(root.points().is_empty() && !root.point(1).exists());
}

fn menu(root: &Root) -> Vec<u32> {
    root.points()
        .iter()
        .filter(|m| root.boot_point(m.id).join("title").exists())
        .map(|m| m.id)
        .collect()
}

#[test]
#[ignore = "needs root and a file system of its own: tools/dev/restore-fs.sh"]
fn the_menu_and_the_page_offer_the_same_points() {
    // A point made after going back is a way back like any other.
    let (r, root) = system("offered");
    make::make(&root, OLD, 0, &mut quiet).unwrap();
    update(&r);
    go(&root, Some(1)).unwrap();
    settle(&root, OLD).unwrap();
    make::make(&root, OLD, 0, &mut quiet).unwrap();
    let offered = |root: &Root| root.offered_back().iter().map(|m| m.id).collect::<Vec<_>>();
    assert_eq!(offered(&root), [2]);
    assert_eq!(menu(&root), [2]);
    flip::request(&root, 2, true).unwrap();

    // Going back past a newer point takes it off the menu; forward again, on.
    let (r, root) = system("passed");
    make::make(&root, OLD, 0, &mut quiet).unwrap();
    make::make(&root, OLD, 0, &mut quiet).unwrap();
    assert_eq!(menu(&root), [1, 2]);
    update(&r);
    go(&root, Some(1)).unwrap();
    settle(&root, OLD).unwrap();
    assert_eq!(offered(&root), [0u32; 0]);
    assert_eq!(menu(&root), [0u32; 0]);
    assert!(flip::request(&root, 2, true).is_err());
    flip::request(&root, 1, false).unwrap();
    go(&root, None).unwrap();
    settle(&root, OLD).unwrap();
    assert_eq!(offered(&root), [1, 2]);
    assert_eq!(menu(&root), [1, 2]);
    root.remove(2).unwrap();
    assert_eq!(menu(&root), [1]);
}

#[test]
#[ignore = "needs root and a file system of its own: tools/dev/restore-fs.sh"]
fn a_start_with_the_newer_kernel_after_going_back_gets_its_modules() {
    // The normal entry starts the new kernel; the old system never had it.
    let (r, root) = system("lend");
    make::make(&root, OLD, 0, &mut quiet).unwrap();
    update(&r);
    assert!(!flip::lend_modules(&root, NEW).unwrap(), "nothing was done yet");
    go(&root, Some(1)).unwrap();
    let module = r.join(format!("usr/lib/modules/{NEW}/a.ko"));
    assert!(!module.exists());
    assert!(flip::lend_modules(&root, NEW).unwrap());
    assert_eq!(fs::read_to_string(&module).unwrap(), "module of the new kernel");
    assert!(!flip::lend_modules(&root, NEW).unwrap(), "once is enough");
    // Lent modules do not make it a kernel of this system: it starts again,
    // and /boot loses the newer kernel.
    let s = settle(&root, NEW).unwrap();
    assert!(s.restart);
    assert!(!r.join(format!("boot/vmlinuz-{NEW}")).exists());
    flip::return_modules(&root, NEW).unwrap();
    assert!(module.exists(), "not from under the running kernel");
    flip::return_modules(&root, OLD).unwrap();
    assert!(!module.parent().unwrap().exists());
    assert!(r.join(format!("usr/lib/modules/{OLD}/a.ko")).exists());
    // The newer system, put away, still has them.
    assert!(root.point(1).join(format!("tree/usr/lib/modules/{NEW}/a.ko")).exists());
    flip::verify(&root, 1, &mut quiet).unwrap();
}
