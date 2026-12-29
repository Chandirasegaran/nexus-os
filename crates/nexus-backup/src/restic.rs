//! Running `restic` and reading what it says. The password goes to it on its
//! standard input, and nowhere else.

use crate::config::{Env, Kind, Problem};
use std::{
    ffi::OsStr,
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Command, Stdio},
};

/// Lines of errors kept for saying what happened.
const KEPT: usize = 100;

#[derive(Clone)]
pub struct Repo<'a> {
    pub env: &'a Env,
    pub dir: PathBuf,
    /// `None`: a backup without a password.
    pub password: Option<String>,
    /// When this file appears, the person has said "Stop".
    pub stop: Option<PathBuf>,
}

impl Drop for Repo<'_> {
    fn drop(&mut self) {
        if let Some(p) = &mut self.password {
            crate::wipe(p);
        }
    }
}

/// How one run of restic ended.
#[derive(Debug, Default)]
pub struct Ended {
    /// `None`: ended by a signal.
    pub code: Option<i32>,
    errors: Vec<String>,
    /// Files restic said it could not read, and the first of them.
    pub unread: u64,
    pub unread_names: Vec<String>,
}

impl Ended {
    pub fn ok(&self) -> bool {
        self.code == Some(0)
    }

    pub fn said(&self, words: &str) -> bool {
        self.errors.iter().any(|e| e.to_lowercase().contains(words))
    }

    fn take(&mut self, line: &str) {
        let json: Option<serde_json::Value> = serde_json::from_str(line).ok();
        if let Some(v) = &json
            && v["message_type"] == "error"
        {
            self.unread += 1;
            if let Some(item) = v["item"].as_str()
                && self.unread_names.len() < 5
            {
                self.unread_names.push(crate::clean(item));
            }
        }
        if self.errors.len() == KEPT {
            self.errors.remove(0);
        }
        self.errors.push(line.to_owned());
    }

    /// What it means that this run did not work.
    pub fn problem(&self) -> Problem {
        let kind = match self.code {
            Some(10) => Kind::Gone,
            Some(11) => Kind::Busy,
            Some(12) => Kind::Password,
            Some(130) | None => Kind::Stopped,
            _ if self.said("no space left") || self.said("quota exceeded") => Kind::Full,
            _ if self.said("input/output error") => Kind::Disk,
            _ if self.said("permission denied") || self.said("read-only file system") => {
                Kind::NotAllowed
            }
            _ => Kind::Other,
        };
        if kind != Kind::Other {
            return Problem::new(kind);
        }
        let why = self
            .errors
            .iter()
            .rev()
            .find(|e| e.contains("Fatal"))
            .or(self.errors.last());
        match why {
            Some(why) => Problem::with(
                kind,
                format!(
                    "The backup did not work: {}",
                    crate::clean(why).chars().take(200).collect::<String>()
                ),
            ),
            None => Problem::new(kind),
        }
    }
}

impl<'a> Repo<'a> {
    pub fn new(env: &'a Env, dir: PathBuf, password: Option<String>) -> Self {
        Self {
            env,
            dir,
            password,
            stop: None,
        }
    }

    fn command(&self) -> Command {
        let mut c = Command::new(&self.env.restic);
        // Nothing of the person's own restic settings reaches ours.
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("RESTIC_") {
                c.env_remove(name);
            }
        }
        // From inside the backup's folder: when the disk goes, restic cannot
        // make the folders again in the empty place where it was mounted.
        c.current_dir(&self.dir)
            .env("RESTIC_PROGRESS_FPS", "1")
            .arg("--repo")
            .arg(".")
            .arg("--cache-dir")
            .arg(&self.env.cache);
        if self.password.is_none() {
            c.arg("--insecure-no-password");
        }
        c
    }

    /// Run it. `line` gets each line of what it prints; `started` its number.
    pub fn run<I, S>(
        &self,
        args: I,
        started: impl FnOnce(u32),
        mut line: impl FnMut(&str),
    ) -> Result<Ended, Problem>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let stopped = || self.stop.as_deref().is_some_and(std::path::Path::exists);
        if stopped() {
            return Err(Problem::new(Kind::Stopped));
        }
        let mut child = self
            .command()
            .args(args)
            .stdin(if self.password.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| match e.kind() {
                // The program, or the folder to run it in.
                std::io::ErrorKind::NotFound if self.dir.is_dir() => Problem::new(Kind::NoProgram),
                std::io::ErrorKind::NotFound => Problem::new(Kind::Away),
                _ => Problem::with(Kind::Other, format!("restic did not start: {e}")),
            })?;
        started(child.id());
        // Asked for while it was starting: whoever asked could not know it yet.
        if stopped()
            && let Some(pid) = rustix::process::Pid::from_raw(child.id() as i32)
        {
            let _ = rustix::process::kill_process(pid, rustix::process::Signal::TERM);
        }
        if let (Some(password), Some(mut input)) = (&self.password, child.stdin.take()) {
            // It may have ended already; its own words say why.
            let _ = input
                .write_all(password.as_bytes())
                .and_then(|()| input.write_all(b"\n"));
        }
        let errors = child.stderr.take().map(|e| {
            std::thread::spawn(move || {
                let mut ended = Ended::default();
                for line in BufReader::new(e).split(b'\n').map_while(Result::ok) {
                    ended.take(&String::from_utf8_lossy(&line));
                }
                ended
            })
        });
        if let Some(out) = child.stdout.take() {
            for bytes in BufReader::new(out).split(b'\n').map_while(Result::ok) {
                line(&String::from_utf8_lossy(&bytes));
            }
        }
        let status = child
            .wait()
            .map_err(|e| Problem::with(Kind::Other, e.to_string()))?;
        let mut ended = errors.and_then(|t| t.join().ok()).unwrap_or_default();
        ended.code = status.code();
        Ok(ended)
    }

    /// Run it and give back what it printed; an error when it did not end well.
    pub fn ask<I, S>(&self, args: I) -> Result<String, Problem>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let mut out = String::new();
        let ended = self.run(
            args,
            |_| {},
            |l| {
                out.push_str(l);
                out.push('\n');
            },
        )?;
        if ended.ok() {
            Ok(out)
        } else {
            Err(ended.problem())
        }
    }

    /// The repository's own id; also the test of the password.
    pub fn id(&self) -> Result<String, Problem> {
        let out = self.ask(["cat", "config", "--no-lock"])?;
        serde_json::from_str::<serde_json::Value>(&out)
            .ok()
            .and_then(|v| v["id"].as_str().map(str::to_owned))
            .ok_or_else(|| Problem::new(Kind::Other))
    }
}
