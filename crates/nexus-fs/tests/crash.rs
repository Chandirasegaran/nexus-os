//! The program is killed at random moments while it moves and replaces files.
//! Afterwards every file is complete at its old place or at its new one.

mod common;

use common::*;
use nexus_fs::{Answer, Event, Op, start};
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const NAMES: [(&str, usize); 6] = [
    ("big", 3 << 20),
    ("mid", 700 << 10),
    ("small", 100),
    ("sub/deep", 1 << 20),
    ("sub/empty", 0),
    ("clash", 2 << 20),
];

fn data(name: &str, len: usize) -> Vec<u8> {
    let seed = name
        .bytes()
        .fold(7u8, |a, b| a.wrapping_mul(31).wrapping_add(b));
    (0..len)
        .map(|i| seed.wrapping_add((i / 251) as u8).wrapping_add(i as u8))
        .collect()
}

/// The child: move until killed.
#[test]
fn worker() {
    let Ok(dirs) = std::env::var("NEXUS_FS_CRASH") else {
        return;
    };
    let (from, to) = dirs.split_once('\u{1f}').unwrap();
    let s = Scratch::new();
    let env = s.env();
    let sources = fs::read_dir(from)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    let (tx, rx) = mpsc::channel();
    start(
        env,
        Op::Move {
            sources,
            dest: to.into(),
        },
        move |e| {
            let _ = tx.send(e);
        },
    );
    println!("go");
    loop {
        match rx.recv().unwrap() {
            Event::Ask(_, reply) => reply.send(Answer::Replace(true)).unwrap(),
            Event::Done(_) => break,
            _ => {}
        }
    }
    println!("done");
    std::mem::forget(s);
}

fn complete(path: &Path, name: &str, len: usize) -> bool {
    fs::read(path).is_ok_and(|d| d == data(name, len))
}

fn round(kill_after: Duration, other: bool) -> bool {
    let s = Scratch::new();
    let o = if other {
        Scratch::other()
    } else {
        Scratch::new()
    };
    let (from, to) = (s.dir("from"), o.dir("to"));
    for (name, len) in NAMES {
        let p = from.join(name);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, data(name, len)).unwrap();
    }
    let old = b"the old clash".to_vec();
    fs::write(to.join("clash"), &old).unwrap();

    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["worker", "--exact", "--nocapture", "--test-threads=1"])
        .env(
            "NEXUS_FS_CRASH",
            format!("{}\u{1f}{}", from.display(), to.display()),
        )
        .env("TMPDIR", &s.0)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = std::io::BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    while !line.contains("go") {
        line.clear();
        assert!(std::io::BufRead::read_line(&mut out, &mut line).unwrap() > 0);
    }
    let began = Instant::now();
    while began.elapsed() < kill_after && child.try_wait().unwrap().is_none() {
        std::thread::yield_now();
    }
    let finished = child.try_wait().unwrap().is_some();
    let _ = child.kill();
    let _ = child.wait();

    for (name, len) in NAMES {
        let (a, b) = (from.join(name), to.join(name));
        assert!(
            complete(&a, name, len) || complete(&b, name, len),
            "{name} is lost after {kill_after:?}"
        );
        // Under the real name there is only ever a whole file.
        if there(&b) {
            let whole =
                complete(&b, name, len) || (name == "clash" && fs::read(&b).unwrap() == old);
            assert!(whole, "{name} is half there after {kill_after:?}");
        }
    }
    // The replaced file is never gone either.
    let kept = fs::read(to.join("clash")).is_ok_and(|d| d == old) || in_any_trash(&s, &o, &old);
    if !other {
        assert!(kept, "the old file is lost after {kill_after:?}");
    }
    finished
}

fn in_any_trash(s: &Scratch, o: &Scratch, old: &[u8]) -> bool {
    [s.path("home/data"), o.path("home/data")]
        .iter()
        .flat_map(|d| {
            // The child makes its own home below its TMPDIR.
            let mut found = vec![d.clone()];
            for e in fs::read_dir(&s.0).into_iter().flatten().flatten() {
                found.push(e.path().join("home/data"));
            }
            found
        })
        .any(|data| {
            fs::read_dir(data.join("Trash/files"))
                .into_iter()
                .flatten()
                .flatten()
                .any(|e| fs::read(e.path()).is_ok_and(|d| d == old))
        })
}

#[test]
fn killed_200_times() {
    let rounds: u32 = std::env::var("NEXUS_FS_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(200);
    // A cheap random: the point is many different moments.
    let mut seed = u64::from(std::process::id()) | 1;
    let mut longest = [Duration::from_millis(40); 2];
    let mut finished = 0;
    for i in 0..rounds {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let other = i % 4 != 0;
        let slot = usize::from(other);
        let wait = longest[slot].mul_f64((seed % 1000) as f64 / 1000.0);
        if round(wait, other) {
            finished += 1;
            longest[slot] = longest[slot].mul_f64(0.9).max(Duration::from_millis(1));
        } else if finished * 10 < i {
            longest[slot] = longest[slot].mul_f64(1.05).min(Duration::from_millis(200));
        }
    }
    println!(
        "killed {} of {rounds} runs before the end",
        rounds - finished
    );
    assert!(finished < rounds * 3 / 4, "most runs ended before the kill");
}
