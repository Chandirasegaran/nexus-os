//! Asking the sources. Our own source is told apart from Debian's, so that
//! "not published yet" is silence, and a wrong signature or an old index is
//! said in plain words.

use super::{news, state_dir};
use crate::{
    Result,
    apt::{command, read},
    work::Work,
    write_atomic,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// The addresses of our source, in the order tried. Also read by apt.
pub const MIRRORS: &str = "/usr/share/nexusos/apt/mirrors.list";
pub const SOURCE: &str = "/etc/apt/sources.list.d/nexusos.sources";
const LISTS: &str = "/var/lib/apt/lists";

/// What our own source answered.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ours {
    #[default]
    Fine,
    /// It has no index yet (404). Nothing to say about it.
    Unpublished,
    Offline,
    BadSignature,
    Expired,
    Failed(String),
}

impl Ours {
    /// What the page says; nothing while there is nothing to say.
    pub fn words(&self) -> Option<String> {
        match self {
            Self::Fine | Self::Unpublished => None,
            Self::Offline => Some("The NexusOS update server could not be reached.".into()),
            Self::BadSignature => Some(
                "The NexusOS update list is not signed by us, so it was not used. Nothing was changed."
                    .into(),
            ),
            Self::Expired => Some(
                "The NexusOS update list is too old to trust, so it was not used.".into(),
            ),
            Self::Failed(why) => Some(why.clone()),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checked {
    /// Seconds since 1970.
    pub when: u64,
    pub ours: Ours,
    /// What went wrong with Debian's and other sources, if anything.
    pub others: Option<String>,
}

/// The last check.
pub fn last() -> Checked {
    fs::read(state_dir().join("check.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Which of apt's error lines speak of our source (every one names its
/// folder), and which of others.
pub fn classify(output: &str) -> (Ours, Option<String>) {
    let mut ours = String::new();
    let mut others: Vec<&str> = Vec::new();
    // Whether the block of an `Err:` line is ours.
    let mut block = None;
    for line in output.lines() {
        let mine = line.contains("apt-index");
        let mine = if line.starts_with("Err:") {
            block = Some(mine);
            mine
        } else if line.starts_with(' ') {
            let Some(b) = block else { continue };
            b
        } else {
            block = None;
            if !(line.starts_with("E:") || line.starts_with("W:")) {
                continue;
            }
            mine
        };
        if mine {
            ours.push_str(line);
            ours.push('\n');
        } else if line.starts_with("E:")
            || line.starts_with("W: Failed")
            || line.starts_with("W: OpenPGP")
        {
            others.push(line);
        }
    }
    let has = |words: &[&str]| words.iter().any(|w| ours.contains(w));
    let state = if has(&["OpenPGP signature verification failed", "is not signed"])
        && has(&["sqv", "gpgv", "Missing key", "signatures were invalid"])
    {
        Ours::BadSignature
    } else if has(&["is expired", "is not valid yet"]) {
        Ours::Expired
    } else if has(&["404 ", "File not found"]) {
        Ours::Unpublished
    } else if has(&[
        "Could not resolve",
        "Temporary failure",
        "Could not connect",
        "Unable to connect",
        "Network is unreachable",
        "Connection timed out",
        "Connection failed",
    ]) {
        Ours::Offline
    } else if ours.lines().any(|l| l.starts_with("E:")) {
        Ours::Failed(crate::apt::said(&ours))
    } else {
        Ours::Fine
    };
    let others = others
        .first()
        .map(|_| crate::apt::said(&others.join("\n").replace("W: ", "E: ")));
    (state, others)
}

/// The `SHA256` of `name` in a Release file.
pub fn listed_hash(release: &str, name: &str) -> Option<String> {
    let mut in_list = false;
    for line in release.lines() {
        if line == "SHA256:" {
            in_list = true;
        } else if !line.starts_with(' ') {
            in_list = false;
        } else if in_list {
            let mut words = line.split_whitespace();
            let (hash, _, file) = (words.next()?, words.next()?, words.next()?);
            if file == name {
                return (hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
                    .then(|| hash.to_owned());
            }
        }
    }
    None
}

/// The folder of the channel's index, from the source file apt reads.
fn suite(source: &str) -> Option<&str> {
    source
        .lines()
        .find_map(|l| l.strip_prefix("Suites:"))
        .map(|s| s.trim().trim_end_matches('/'))
}

/// apt's verified copy of our Release file, if it has one.
fn our_release(suite: &str) -> Option<PathBuf> {
    let end = format!("_{suite}_InRelease");
    fs::read_dir(LISTS)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().ends_with(&end))
        })
}

fn mirrors() -> Vec<String> {
    fs::read_to_string(MIRRORS)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .filter(|u| !u.starts_with('#'))
        .map(|u| u.trim_end_matches('/').to_owned())
        .collect()
}

impl Work {
    /// Fetch the package lists and the notes. `only_ours`: the cheap look in
    /// the background, which asks our source alone.
    pub fn check(&self, only_ours: bool) -> Result<Checked> {
        let _lock = self.lock()?;
        let mut args = vec![
            "-q",
            "-o",
            "DPkg::Lock::Timeout=600",
            "-o",
            "APT::Update::Error-Mode=any",
        ];
        if only_ours {
            args.extend([
                "-o",
                "Dir::Etc::SourceList=/etc/apt/sources.list.d/nexusos.sources",
                "-o",
                "Dir::Etc::SourceParts=-",
                "-o",
                "APT::Get::List-Cleanup=0",
            ]);
        }
        args.push("update");
        let source = fs::read_to_string(SOURCE).unwrap_or_default();
        let done = command("/usr/bin/apt-get").args(&args).output()?;
        // Err: lines are on stdout, E: and W: on stderr.
        let mut text = String::from_utf8_lossy(&done.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&done.stderr));
        let (mut ours, others) = if only_ours && source.is_empty() {
            (Ours::Unpublished, None)
        } else {
            classify(&text)
        };
        if ours == Ours::Fine
            && let Some(suite) = suite(&source)
            && let Some(path) = our_release(suite)
        {
            let release = fs::read_to_string(&path).unwrap_or_default();
            if release.lines().any(|l| l == "Origin: NexusOS") {
                self.fetch_news(&release, suite);
            } else {
                // Signed, but not ours to pin: leave it unused.
                let _ = fs::remove_file(path);
                ours = Ours::Failed("The NexusOS update list is not ours.".into());
            }
        }
        let checked = Checked {
            when: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
            ours,
            others: if only_ours { last().others } else { others },
        };
        write_atomic(
            &self.state.join("check.json"),
            &serde_json::to_vec(&checked).unwrap_or_default(),
        )?;
        Ok(checked)
    }

    /// The "What's new" file beside the index, taken only when it has the hash
    /// the signed Release file names.
    fn fetch_news(&self, release: &str, suite: &str) {
        let kept = self.state.join(news::OFFERED);
        let Some(hash) = listed_hash(release, news::OFFERED) else {
            let _ = fs::remove_file(kept);
            return;
        };
        if sha256(&kept).as_deref() == Some(hash.as_str()) {
            return;
        }
        let new = self.state.join("news.new");
        for base in mirrors() {
            let _ = fs::remove_file(&new);
            let url = format!("{base}/{suite}/{}", news::OFFERED);
            let Some(dest) = new.to_str() else { return };
            let got = read(
                "/usr/lib/apt/apt-helper",
                &["download-file", &url, dest, &format!("SHA256:{hash}")],
            );
            if got.is_ok() && sha256(&new).as_deref() == Some(hash.as_str()) {
                // Best-effort: without the notes the card shows the version alone.
                let _ = fs::rename(&new, &kept);
                return;
            }
        }
        let _ = fs::remove_file(new);
        let _ = fs::remove_file(kept);
    }
}

fn sha256(path: &Path) -> Option<String> {
    let out = read("/usr/bin/sha256sum", &["--", path.to_str()?]).ok()?;
    out.split_whitespace().next().map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    // What apt 3.0.4 of Debian 13 printed in a container.
    const EXPIRED: &str = "E: Release file for mirror+file:/m/apt-index/InRelease is expired (invalid since 24h). Updates for this repository will not be applied.\n";
    const BAD: &str = "Err:2 file:/tmp/srv/index apt-index/ InRelease\n  Sub-process /usr/bin/sqv returned an error code (1), error message is: Message has been manipulated\nW: OpenPGP signature verification failed: file:/tmp/srv/index apt-index/ InRelease: Sub-process /usr/bin/sqv returned an error code (1)\nE: The repository 'mirror+file:/m apt-index/ InRelease' is not signed.\n";
    const MISSING: &str = "Ign:2 http://s/apt apt-index/ InRelease\nErr:3 http://s/apt apt-index/ Release\n  404  Not Found [IP: 1.2.3.4 80]\nE: The repository 'mirror+file:/m apt-index/ Release' does not have a Release file.\n";
    const OFFLINE: &str = "Err:1 http://deb.debian.org/debian trixie InRelease\n  Temporary failure resolving 'deb.debian.org'\nErr:2 http://s/apt apt-index/ InRelease\n  Could not resolve 's'\nW: Failed to fetch http://deb.debian.org/debian/dists/trixie/InRelease  Temporary failure resolving 'deb.debian.org'\nE: Failed to fetch mirror+file:/m/apt-index/InRelease  Could not resolve 's'\n";

    #[test]
    fn our_source_is_told_apart() {
        assert_eq!(classify(EXPIRED), (Ours::Expired, None));
        assert_eq!(classify(BAD), (Ours::BadSignature, None));
        assert_eq!(classify(MISSING), (Ours::Unpublished, None));
        let (ours, others) = classify(OFFLINE);
        assert_eq!(ours, Ours::Offline);
        assert!(others.unwrap().contains("deb.debian.org"));
        assert_eq!(classify("Hit:1 http://x trixie InRelease\n"), (Ours::Fine, None));
    }

    #[test]
    fn the_hash_of_the_notes() {
        let h = "a".repeat(64);
        let r = format!("Origin: NexusOS\nSHA256:\n {h} 3 news.md\n {h} 5 Packages\n");
        assert_eq!(listed_hash(&r, "news.md"), Some(h));
        assert_eq!(listed_hash(&r, "other"), None);
        assert_eq!(listed_hash("MD5Sum:\n x 3 news.md\n", "news.md"), None);
        assert_eq!(suite("Types: deb\nSuites: apt-index-test/\n"), Some("apt-index-test"));
    }
}
