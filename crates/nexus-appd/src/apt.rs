//! Running `apt-get`, `dpkg-query` and `dpkg-deb` with clean environments
//! and bounded output, never through a shell.

use crate::{Error, Result};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read},
    path::Path,
    process::{Command, Stdio},
};

/// Upper bound on captured stdout/stderr from package tools.
const MOST_OUTPUT: u64 = 16 << 20;

const APT: &[&str] = &[
    "-y",
    "-q",
    "-o",
    "DPkg::Lock::Timeout=600",
    "-o",
    "Dpkg::Options::=--force-confdef",
    "-o",
    "Dpkg::Options::=--force-confold",
    "-o",
    "APT::Status-Fd=1",
];

#[derive(Debug, Clone, Default)]
pub struct Package {
    pub version: String,
    pub kb: u64,
    /// Essential, required or protected by dpkg's own marks.
    pub essential: bool,
}

pub fn command(program: &str) -> Command {
    let mut c = Command::new(program);
    c.env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .env("LANG", "C.UTF-8")
        .env("LC_ALL", "C.UTF-8")
        .env("HOME", "/root")
        .env("DEBIAN_FRONTEND", "noninteractive")
        .env("APT_LISTCHANGES_FRONTEND", "none")
        .stdin(Stdio::null());
    c
}

fn read_bounded(mut reader: impl Read) -> String {
    let mut buf = Vec::new();
    // Best-effort read of bounded diagnostic/query output.
    let _ = reader.by_ref().take(MOST_OUTPUT).read_to_end(&mut buf);
    // The rest is thrown away, so that the program is not left waiting on a
    // full pipe; an error here only means it has gone.
    let _ = std::io::copy(&mut reader, &mut std::io::sink());
    String::from_utf8_lossy(&buf).into_owned()
}

/// The output of a program that reads only.
pub fn read(program: &str, args: &[&str]) -> Result<String> {
    let mut child = command(program)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| Error::Command {
            program: program.to_owned(),
            detail: format!("{program}: {e}"),
        })?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let err_thread = std::thread::spawn(move || stderr.map(read_bounded).unwrap_or_default());
    let out = stdout.map(read_bounded).unwrap_or_default();
    let status = child.wait()?;
    let err = err_thread.join().unwrap_or_default();
    if status.success() {
        Ok(out)
    } else {
        Err(Error::Command {
            program: program.to_owned(),
            detail: said(&err),
        })
    }
}

/// apt's and dpkg's own words for what went wrong.
pub fn said(err: &str) -> String {
    let lines: Vec<&str> = err.lines().filter(|l| !l.trim().is_empty()).collect();
    let errors: Vec<&str> = lines
        .iter()
        .filter_map(|l| {
            l.strip_prefix("E: ")
                .or_else(|| l.strip_prefix("dpkg: error"))
        })
        .map(|l| l.trim_start_matches(':').trim())
        .collect();
    let text = if errors.is_empty() {
        lines.last().copied().unwrap_or("It failed.").to_owned()
    } else {
        errors.into_iter().take(3).collect::<Vec<_>>().join(" ")
    };
    crate::sanitize(&text, 400)
}

/// Run apt-get, passing on how far it is.
pub fn apt(args: &[String], cwd: Option<&Path>, progress: &mut dyn FnMut(u32, &str)) -> Result<()> {
    let mut c = command("/usr/bin/apt-get");
    c.args(APT)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(d) = cwd {
        c.current_dir(d);
    }
    let mut child = c.spawn().map_err(|e| Error::Command {
        program: "apt-get".into(),
        detail: format!("apt-get: {e}"),
    })?;
    let err = child
        .stderr
        .take()
        .ok_or_else(|| Error::Message("no pipe".into()))?;
    let errors = std::thread::spawn(move || read_bounded(err));
    if let Some(out) = child.stdout.take() {
        for line in BufReader::new(out)
            .split(b'\n')
            .map_while(std::result::Result::ok)
        {
            if let Some((percent, words)) = status_line(&String::from_utf8_lossy(&line)) {
                progress(percent, &words);
            }
        }
    }
    let status = child.wait()?;
    let errors = errors.join().unwrap_or_default();
    if status.success() {
        Ok(())
    } else {
        Err(Error::Command {
            program: "apt-get".into(),
            detail: said(&errors),
        })
    }
}

/// `pmstatus:name:percent:words` and `dlstatus:n:percent:words`.
pub fn status_line(line: &str) -> Option<(u32, String)> {
    let mut parts = line.splitn(4, ':');
    let kind = parts.next()?;
    if kind != "pmstatus" && kind != "dlstatus" {
        return None;
    }
    let (_, percent, words) = (parts.next()?, parts.next()?, parts.next()?);
    let percent: f32 = percent.trim().parse().ok()?;
    Some((
        percent.clamp(0.0, 100.0) as u32,
        crate::sanitize(words, 200),
    ))
}

/// What is installed, by name.
pub fn installed() -> Result<HashMap<String, Package>> {
    let text = read(
        "/usr/bin/dpkg-query",
        &[
            "-W",
            "-f=${db:Status-Status}\t${Package}\t${Version}\t${Installed-Size}\t${Essential}\t${Priority}\t${Protected}\n",
        ],
    )?;
    Ok(listed(&text))
}

fn listed(text: &str) -> HashMap<String, Package> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            (f.len() == 7 && f[0] == "installed").then(|| {
                (
                    f[1].to_owned(),
                    Package {
                        version: f[2].to_owned(),
                        kb: f[3].parse().unwrap_or(0),
                        essential: f[4] == "yes" || f[5] == "required" || f[6] == "yes",
                    },
                )
            })
        })
        .collect()
}

pub fn field<'a>(control: &'a str, key: &str) -> Option<&'a str> {
    control
        .lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))
        .map(str::trim)
}

/// Bytes free for root where `path` is (or will be).
pub fn free(path: &Path) -> u64 {
    let at = path
        .ancestors()
        .find(|p| p.exists())
        .unwrap_or(Path::new("/"));
    rustix::fs::statvfs(at).map_or(0, |s| s.f_bavail * s.f_frsize)
}

pub fn needs_restart(name: &str) -> bool {
    let name = crate::base_name(name);
    name.starts_with("linux-image")
        || name.starts_with("nexus")
        || ["libc6", "systemd", "dbus"].contains(&name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_marks_of_dpkg() {
        let have = listed(
            "installed\tnexusos\t0.1.1\t432\t\toptional\tyes\n\
             installed\tbash\t5\t1\tyes\trequired\t\n\
             installed\tvlc\t3\t204\t\toptional\t\n\
             config-files\tgone\t1\t1\t\toptional\t\n",
        );
        assert!(have["nexusos"].essential && have["bash"].essential);
        assert!(!have["vlc"].essential && !have.contains_key("gone"));
    }

    #[test]
    fn apt_status() {
        assert_eq!(
            status_line("pmstatus:vlc:42.8571:Unpacking vlc (amd64)"),
            Some((42, "Unpacking vlc (amd64)".into()))
        );
        assert_eq!(status_line("Get:1 http://x"), None);
    }

    #[test]
    fn errors_are_apts_own_words() {
        assert_eq!(
            said("W: x\nE: Unable to locate package y\n"),
            "Unable to locate package y"
        );
        assert_eq!(said("boom\n"), "boom");
    }

    #[test]
    fn restart_and_control_fields() {
        assert!(needs_restart("linux-image-6.12-amd64"));
        assert!(needs_restart("libc6:amd64"));
        assert!(!needs_restart("vlc"));
        assert_eq!(
            field("Package: demo\nVersion: 1.0\n", "Version"),
            Some("1.0")
        );
    }
}
