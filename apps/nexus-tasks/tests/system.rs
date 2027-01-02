//! Readings against the system's own tools, and real processes ended.

use nexus_tasks::act::{self, Signal, Target};
use nexus_tasks::group::{self, Window};
use nexus_tasks::machine::{self, Reader};
use nexus_tasks::proc::{self, Fixed, Process, Table, parse_stat, unit_of};
use nexus_tasks::{clean, startup, units};
use std::fs;
use std::process::{Child, Command};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn out(program: &str, args: &[&str]) -> String {
    String::from_utf8(Command::new(program).args(args).output().unwrap().stdout).unwrap()
}

#[test]
fn values_agree_with_ps_and_free() {
    let child = Command::new("sleep").arg("30").spawn().unwrap();
    let mut table = Table::new();
    std::thread::sleep(Duration::from_millis(50));
    let procs = table.read();
    let p = procs.iter().find(|p| p.pid() == child.id() as i32).unwrap();
    let ps = out(
        "ps",
        &["-o", "ppid=,ni=,nlwp=,comm=", "-p", &child.id().to_string()],
    );
    let f: Vec<&str> = ps.split_whitespace().collect();
    assert_eq!(f[0].parse::<i32>().unwrap(), p.fixed.ppid);
    assert_eq!(f[1].parse::<i8>().unwrap(), p.nice);
    assert_eq!(f[2].parse::<u32>().unwrap(), p.threads);
    assert_eq!(f[3], p.fixed.name);
    assert_eq!(p.fixed.command, "sleep 30");
    // ps counts every process; we may differ by those that came and went.
    let count = out("ps", &["-e", "-o", "pid="]).lines().count();
    assert!(
        count.abs_diff(procs.len()) <= 8,
        "{count} and {}",
        procs.len()
    );
    let free = out("free", &["-b"]);
    let total: u64 = free
        .lines()
        .nth(1)
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let available: u64 = free
        .lines()
        .nth(1)
        .unwrap()
        .split_whitespace()
        .nth(6)
        .unwrap()
        .parse()
        .unwrap();
    let m = machine::parse_meminfo(&fs::read_to_string("/proc/meminfo").unwrap());
    assert_eq!(m.total, total);
    assert!(m.used.abs_diff(total - available) < total / 20);
    assert!(proc::pss(child.id() as i32).unwrap() > 0);
    drop(Kill(child));
}

struct Kill(Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn busy_processes_show_their_share() {
    let child = Kill(
        Command::new("sh")
            .args(["-c", "while :; do :; done"])
            .spawn()
            .unwrap(),
    );
    let mut table = Table::new();
    let mut reader = Reader::default();
    table.read();
    reader.read();
    std::thread::sleep(Duration::from_millis(1000));
    let procs = table.read();
    let cpu = procs
        .iter()
        .find(|p| p.pid() == child.0.id() as i32)
        .unwrap()
        .cpu;
    assert!(cpu > 40.0 && cpu < 130.0, "{cpu}");
    let m = reader.read();
    assert!(!m.cores.is_empty() && m.cpu > 0.0 && m.memory.total > 0);
}

fn sig(pid: i32, start: u64, uid: u32, signal: Signal) -> Result<(), String> {
    act::signal(&[Target { pid, start, uid }], signal)
}

#[test]
fn end_pause_kill_and_the_number_reused() {
    let start_of = |pid| nexus_admin::ops::start_of(pid).unwrap();
    let me = rustix::process::getuid().as_raw();
    let mut polite = Command::new("sleep").arg("30").spawn().unwrap();
    let (pid, start) = (polite.id() as i32, start_of(polite.id() as i32));
    assert!(
        sig(pid, start + 1, me, Signal::Kill).is_err(),
        "not that process"
    );
    assert!(act::alive(pid, start));
    sig(pid, start, me, Signal::Stop).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    let stat = parse_stat(&fs::read(format!("/proc/{pid}/stat")).unwrap()).unwrap();
    assert_eq!(stat.state, b'T');
    sig(pid, start, me, Signal::Cont).unwrap();
    sig(pid, start, me, Signal::Term).unwrap();
    polite.wait().unwrap();
    assert!(!act::alive(pid, start));
    assert!(sig(pid, start, me, Signal::Term).is_err(), "gone");
    let mut stubborn = Kill(
        Command::new("sh")
            .args(["-c", "trap '' TERM; while :; do sleep 1; done"])
            .spawn()
            .unwrap(),
    );
    std::thread::sleep(Duration::from_millis(200));
    let (pid, start) = (stubborn.0.id() as i32, start_of(stubborn.0.id() as i32));
    sig(pid, start, me, Signal::Term).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert!(act::alive(pid, start), "it ignores the request");
    act::renice(
        &[Target {
            pid,
            start,
            uid: me,
        }],
        7,
    )
    .unwrap();
    assert_eq!(
        out("ps", &["-o", "ni=", "-p", &pid.to_string()]).trim(),
        "7"
    );
    sig(pid, start, me, Signal::Kill).unwrap();
    stubborn.0.wait().unwrap();
}

#[test]
fn names_from_other_programs_are_only_shown() {
    let s = parse_stat(b"7 (a) ) \x1b[2J) S 1 7 7 0 -1 4194304 1 0 0 0 5 6 0 0 20 -5 3 0 999 0 0")
        .unwrap();
    assert_eq!(
        (s.ppid, s.ticks, s.nice, s.threads, s.start),
        (1, 11, -5, 3, 999)
    );
    assert!(!s.name.contains('\x1b'));
    assert_eq!(clean("a\u{202e}b\nc"), "a\u{FFFD}b␊c");
    assert_eq!(
        unit_of("0::/user.slice/app.slice/app-nexus-org.example.App-12.scope\n"),
        "app-nexus-org.example.App-12.scope"
    );
    assert!(parse_stat(b"junk").is_none());
}

#[test]
fn two_thousand_processes_and_ones_that_vanish() {
    let d = std::env::temp_dir().join(format!("nexus-tasks-proc-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    for i in 1..=2000 {
        let p = d.join(i.to_string());
        fs::create_dir_all(&p).unwrap();
        fs::write(
            p.join("stat"),
            format!("{i} (p{i}) S 1 1 1 0 -1 0 0 0 0 0 1 1 0 0 20 0 1 0 {i} 0 0"),
        )
        .unwrap();
        fs::write(p.join("statm"), "100 50 10 0 0 0 0").unwrap();
        fs::write(p.join("cmdline"), "x\0-y\0").unwrap();
    }
    // Some ended between the listing and the reading.
    for i in [5, 500] {
        fs::remove_file(d.join(format!("{i}/stat"))).unwrap();
    }
    fs::create_dir_all(d.join("2001")).unwrap();
    let mut table = Table::at(&d);
    let t = Instant::now();
    let first = table.read();
    let cold = t.elapsed();
    let t = Instant::now();
    let again = table.read();
    let warm = t.elapsed();
    println!("2000 processes: first {cold:?}, then {warm:?}");
    assert_eq!((first.len(), again.len()), (1998, 1998));
    let t = Instant::now();
    let groups = group::groups(
        &again,
        &[Window {
            id: 1,
            pid: 100,
            app_id: "a".into(),
        }],
    );
    println!("grouped in {:?}", t.elapsed());
    assert_eq!(groups.len(), 1998);
    assert!(warm < Duration::from_millis(500));
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn an_app_is_its_window_owner_and_what_it_started() {
    let p = |pid: i32, ppid: i32, name: &str, unit: &str| Process {
        fixed: Arc::new(Fixed {
            pid,
            ppid,
            name: name.into(),
            unit: unit.into(),
            ..Fixed::default()
        }),
        ..Process::default()
    };
    let procs = [
        p(1, 0, "systemd", ""),
        p(10, 1, "nexus-shell", ""),
        p(20, 10, "nexus-terminal", ""),
        p(21, 20, "bash", ""),
        p(22, 21, "cargo", ""),
        p(30, 1, "syncd", "app-gnome-syncd-44.scope"),
        p(40, 1, "cron", ""),
    ];
    let windows = [
        Window {
            id: 4,
            pid: 20,
            app_id: "term".into(),
        },
        Window {
            id: 5,
            pid: 10,
            app_id: "shell".into(),
        },
    ];
    let groups = group::groups(&procs, &windows);
    let term = groups.iter().find(|g| g.app == "term").unwrap();
    assert_eq!(term.members, [2, 3, 4]);
    assert_eq!(term.windows, [4]);
    assert_eq!(
        groups.iter().find(|g| g.app == "syncd").unwrap().members,
        [5]
    );
    assert_eq!(groups.len(), 5);
    assert!(group::needed("nexus-comp", 77) && group::needed("x", 1));
}

#[test]
fn autostart_is_listed_and_switched_with_the_users_own_file() {
    let d = std::env::temp_dir().join(format!("nexus-tasks-auto-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    let dirs = startup::Dirs {
        user: d.join("user"),
        system: vec![d.join("system")],
    };
    fs::create_dir_all(&dirs.system[0]).unwrap();
    fs::write(
        dirs.system[0].join("sync.desktop"),
        "[Desktop Entry]\nName=Sync\nExec=sync\n[Desktop Action x]\nName=No\n",
    )
    .unwrap();
    fs::write(
        dirs.system[0].join("other.desktop"),
        "[Desktop Entry]\nName=Other\nOnlyShowIn=KDE;\n",
    )
    .unwrap();
    fs::write(
        dirs.system[0].join("gnome.desktop"),
        "[Desktop Entry]\nName=Gnome\nOnlyShowIn=GNOME;\n",
    )
    .unwrap();
    let list = startup::autostart(&dirs);
    assert_eq!(
        (list.len(), list[0].name.as_str(), list[0].on),
        (1, "Sync", true)
    );
    startup::set_autostart(&dirs, "sync.desktop", false).unwrap();
    assert!(!startup::autostart(&dirs)[0].on);
    startup::set_autostart(&dirs, "sync.desktop", true).unwrap();
    assert!(startup::autostart(&dirs)[0].on);
    assert!(startup::set_autostart(&dirs, "../x.desktop", false).is_err());
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn service_names_and_lists() {
    assert!(units::sound("getty@tty1.service"));
    for bad in ["-H.service", "a b.service", "x.socket", "a;rm.service"] {
        assert!(!units::sound(bad), "{bad}");
    }
    let l = units::parse_list(
        r#"[{"unit":"a.service","load":"loaded","active":"active","sub":"running","description":"A"},{"unit":"b.service","load":"not-found","active":"inactive","sub":"dead","description":"b"}]"#,
    );
    assert_eq!(l.len(), 2);
    assert_eq!(l[0].state, "active");
}
