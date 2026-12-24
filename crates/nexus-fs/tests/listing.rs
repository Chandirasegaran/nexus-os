//! Reading and watching folders.

mod common;

use common::*;
use nexus_fs::watch::watch;
use nexus_fs::{Kind, SortBy, list, sort};
use std::fs;
use std::os::unix::fs::symlink;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[test]
fn kinds_and_order() {
    let s = Scratch::new();
    s.file("b10.txt", "0123456789");
    s.file("b9.TXT", "1");
    s.file(".hidden", "");
    s.dir("zdir");
    symlink("zdir", s.path("to-dir")).unwrap();
    symlink("nowhere", s.path("broken")).unwrap();
    let mut all = Vec::new();
    list(&s.0, &AtomicBool::new(false), |b| all.extend(b)).unwrap();
    sort(&mut all, SortBy::Name, false);
    let names = |v: &[nexus_fs::Entry]| {
        v.iter()
            .map(|e| e.name.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        names(&all),
        ["to-dir", "zdir", ".hidden", "b9.TXT", "b10.txt", "broken"]
    );
    let by = |n: &str| all.iter().find(|e| e.name == n).unwrap();
    assert!(by("to-dir").link && by("to-dir").kind == Kind::Folder);
    assert!(by("broken").kind == Kind::Other);
    assert!(by(".hidden").hidden() && by("b9.TXT").ending() == "txt");
    sort(&mut all, SortBy::Size, true);
    assert_eq!(names(&all)[..3], ["zdir", "to-dir", "b10.txt"]);
}

#[test]
fn a_hundred_thousand_files() {
    let s = Scratch::under(std::path::Path::new("/dev/shm"));
    let dir = s.dir("many");
    for i in 0..100_000 {
        fs::File::create(dir.join(format!("file {i}.txt"))).unwrap();
    }
    let began = Instant::now();
    let mut first = None;
    let mut all = Vec::new();
    list(&dir, &AtomicBool::new(false), |b| {
        first.get_or_insert(began.elapsed());
        all.extend(b);
    })
    .unwrap();
    let read = began.elapsed();
    sort(&mut all, SortBy::Name, false);
    let sorted = began.elapsed();
    println!("100,000 files: first rows {first:?}, all {read:?}, sorted {sorted:?}");
    assert_eq!(all.len(), 100_000);
    assert!(first.unwrap() < Duration::from_millis(300));
    assert!(sorted < Duration::from_secs(3));
}

#[test]
fn changes_from_outside_are_reported() {
    let s = Scratch::new();
    let dir = s.dir("w");
    let (tx, rx) = mpsc::channel();
    let watcher = watch(&dir, move |c| {
        let _ = tx.send(c);
    })
    .unwrap();
    let next = || rx.recv_timeout(Duration::from_secs(5)).unwrap();
    s.file("w/new", "x");
    assert!(next().names.contains(std::ffi::OsStr::new("new")));
    fs::rename(dir.join("new"), dir.join("renamed")).unwrap();
    assert_eq!(next().names.len(), 2);
    fs::remove_file(dir.join("renamed")).unwrap();
    assert!(next().names.contains(std::ffi::OsStr::new("renamed")));
    fs::remove_dir(&dir).unwrap();
    assert!(next().gone);
    drop(watcher);
}
