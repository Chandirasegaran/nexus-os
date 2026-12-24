#![allow(dead_code)]
use nexus_fs::{Answer, Env, Event, Op, Question, Report, start};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::Duration;

/// A folder of our own, removed afterwards.
pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn under(base: &Path) -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = base.join(format!(
            "nexus-fs-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Scratch(fs::canonicalize(dir).unwrap())
    }

    pub fn new() -> Self {
        Self::under(&std::env::temp_dir())
    }

    /// On another file system than [`Scratch::new`].
    pub fn other() -> Self {
        use std::os::unix::fs::MetadataExt;
        let other = Self::under(Path::new("/dev/shm"));
        assert_ne!(
            fs::metadata(&other.0).unwrap().dev(),
            fs::metadata(std::env::temp_dir()).unwrap().dev(),
            "/dev/shm and the temporary folder must be different disks"
        );
        other
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }

    pub fn file(&self, rel: &str, text: &str) -> PathBuf {
        let p = self.path(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, text).unwrap();
        p
    }

    pub fn dir(&self, rel: &str) -> PathBuf {
        let p = self.path(rel);
        fs::create_dir_all(&p).unwrap();
        p
    }

    pub fn env(&self) -> Env {
        let mut env = Env::from_system();
        env.home = self.dir("home");
        env.data_home = self.dir("home/data");
        // Other tests use the same disks.
        env.disk_trashes = false;
        env
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::process::Command::new("chmod")
            .args(["-R", "u+rwX"])
            .arg(&self.0)
            .status();
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn read(p: &Path) -> String {
    fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

pub fn there(p: &Path) -> bool {
    p.symlink_metadata().is_ok()
}

/// Every name below `dir`, sorted, folders ending in `/`.
pub fn tree(dir: &Path) -> Vec<String> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
        for e in fs::read_dir(dir).unwrap() {
            let e = e.unwrap();
            let mut rel = e.path().strip_prefix(base).unwrap().display().to_string();
            if e.file_type().unwrap().is_dir() {
                rel.push('/');
                out.push(rel);
                walk(base, &e.path(), out);
            } else {
                out.push(rel);
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

/// Run a job, answering its questions with `answer`.
pub fn run_with(
    env: &Env,
    op: Op,
    mut answer: impl FnMut(&Question) -> Answer,
) -> (Report, Vec<Question>) {
    let (tx, rx) = mpsc::channel();
    let ctl = start(env.clone(), op, move |e| {
        let _ = tx.send(e);
    });
    let mut asked = Vec::new();
    loop {
        match rx
            .recv_timeout(Duration::from_secs(30))
            .expect("the job hangs")
        {
            Event::Ask(q, reply) => {
                let a = answer(&q);
                asked.push(q);
                assert!(asked.len() < 200, "asks for ever: {:?}", asked.last());
                if a == Answer::Cancel {
                    ctl.cancel();
                }
                let _ = reply.send(a);
            }
            Event::Done(report) => return (report, asked),
            _ => {}
        }
    }
}

/// Run a job that must not ask anything.
pub fn run(env: &Env, op: Op) -> Report {
    let (report, asked) = run_with(env, op, |q| panic!("unexpected question {q:?}"));
    assert!(asked.is_empty());
    report
}

pub fn clean(env: &Env, op: Op) -> Report {
    let report = run(env, op);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    report
}
