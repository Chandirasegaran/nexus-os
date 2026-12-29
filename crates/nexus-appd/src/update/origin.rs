//! Where a waiting version comes from, as apt reports it: the `release` line of
//! each source in `apt-cache policy`, and the version table of each package.
//! Never guessed from a package's name. It decides what is marked "Security"
//! and what may install by itself.

use crate::{apt::read, package_name};
use std::collections::HashMap;

/// What a source is, of those that matter here.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Kind {
    /// Debian's security archive.
    pub security: bool,
    /// The switch "Install updates by themselves" covers it: security, Debian
    /// backports (our kernel and firmware) and Mozilla (Firefox).
    pub by_itself: bool,
}

/// `apt-cache policy` without names: each source by the words that name it in
/// a version table.
pub fn sources(text: &str) -> HashMap<String, Kind> {
    let mut all: HashMap<String, Kind> = HashMap::new();
    let mut now = None;
    for line in text.lines() {
        let words = line.trim();
        if let Some(release) = words.strip_prefix("release ") {
            let Some(kind) = now.as_ref().and_then(|s: &String| all.get_mut(s)) else {
                continue;
            };
            let is = |want: &str| release.split(',').any(|f| f == want);
            let backports = is("o=Debian Backports")
                && release
                    .split(',')
                    .any(|f| f.starts_with("n=") && f.ends_with("-backports"));
            kind.security |= is("o=Debian") && is("l=Debian-Security");
            kind.by_itself |= kind.security || backports;
        } else if let Some(host) = words.strip_prefix("origin ") {
            if let Some(kind) = now.as_ref().and_then(|s| all.get_mut(s)) {
                kind.by_itself |= host == "packages.mozilla.org";
            }
        } else if let Some((priority, source)) = words.split_once(' ')
            && priority.parse::<i32>().is_ok()
        {
            all.entry(source.to_owned()).or_default();
            now = Some(source.to_owned());
        }
    }
    all
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub version: String,
    pub sources: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Package {
    pub installed: String,
    pub candidate: String,
    /// As apt lists them: newest first.
    pub table: Vec<Version>,
}

impl Package {
    /// The versions apt would move to: from the candidate down to the one
    /// installed. What is above the candidate is kept off by a pin.
    fn waiting(&self) -> impl Iterator<Item = &Version> {
        self.table
            .iter()
            .skip_while(|v| v.version != self.candidate)
            .take_while(|v| v.version != self.installed)
    }

    fn kinds<'a>(
        sources: &'a HashMap<String, Kind>,
        v: &'a Version,
    ) -> impl Iterator<Item = Kind> + 'a {
        v.sources.iter().filter_map(|s| sources.get(s).copied())
    }

    /// Whether a security fix waits, even below a newer ordinary version.
    pub fn security(&self, sources: &HashMap<String, Kind>) -> bool {
        self.waiting()
            .any(|v| Self::kinds(sources, v).any(|k| k.security))
    }

    /// The newest waiting version the switch covers.
    pub fn by_itself(&self, sources: &HashMap<String, Kind>) -> Option<&str> {
        self.waiting()
            .find(|v| Self::kinds(sources, v).any(|k| k.by_itself))
            .map(|v| v.version.as_str())
    }

    /// Whether `version` itself is from a source the switch covers.
    pub fn covered(&self, version: &str, sources: &HashMap<String, Kind>) -> bool {
        self.table
            .iter()
            .filter(|v| v.version == version)
            .any(|v| Self::kinds(sources, v).any(|k| k.by_itself))
    }
}

/// `apt-cache policy NAME...`, by the names it prints.
pub fn packages(text: &str) -> HashMap<String, Package> {
    let mut all: HashMap<String, Package> = HashMap::new();
    let mut name = String::new();
    let mut in_table = false;
    for line in text.lines() {
        if !line.starts_with(' ') {
            name = line.trim_end_matches(':').to_owned();
            in_table = false;
            continue;
        }
        let package = all.entry(name.clone()).or_default();
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["Installed:", v] => (*v).clone_into(&mut package.installed),
            ["Candidate:", v] => (*v).clone_into(&mut package.candidate),
            ["Version", "table:"] => in_table = true,
            // `***` marks the one installed.
            ["***", version, _] => package.table.push(Version {
                version: (*version).to_owned(),
                sources: Vec::new(),
            }),
            [first, rest @ ..] if in_table => {
                // A source's line is indented by eight, a version's by five.
                if line.starts_with("        ") && first.parse::<i32>().is_ok() {
                    if let Some(v) = package.table.last_mut() {
                        v.sources.push(rest.join(" "));
                    }
                } else if rest.len() == 1 {
                    package.table.push(Version {
                        version: (*first).to_owned(),
                        sources: Vec::new(),
                    });
                }
            }
            _ => {}
        }
    }
    all
}

/// `name` or `name:arch`, and nothing apt would read as anything else.
pub fn plain(name: &str) -> bool {
    let (base, arch) = name.split_once(':').unwrap_or((name, "any"));
    package_name(base) && !arch.is_empty() && arch.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// What apt knows of `names`. Empty when it cannot be asked.
pub fn ask<'a>(
    names: impl Iterator<Item = &'a str>,
) -> crate::Result<(HashMap<String, Kind>, HashMap<String, Package>)> {
    let names: Vec<&str> = names.filter(|n| plain(n)).collect();
    if names.is_empty() {
        return Ok(Default::default());
    }
    let sources = sources(&read("/usr/bin/apt-cache", &["policy"])?);
    let mut args = vec!["policy", "--"];
    args.extend(&names);
    let packages = packages(&read("/usr/bin/apt-cache", &args)?);
    Ok((sources, packages))
}

#[cfg(test)]
mod tests {
    use super::*;

    // As apt 3.0 of Debian 13 prints them.
    const SOURCES: &str = "Package files:
 100 /var/lib/dpkg/status
     release a=now
 100 http://deb.debian.org/debian trixie-backports/main amd64 Packages
     release o=Debian Backports,a=stable-backports,n=trixie-backports,l=Debian Backports,c=main,b=amd64
     origin deb.debian.org
 500 http://security.debian.org/debian-security trixie-security/main amd64 Packages
     release v=13,o=Debian,a=stable-security,n=trixie-security,l=Debian-Security,c=main,b=amd64
     origin security.debian.org
 500 http://deb.debian.org/debian trixie/main amd64 Packages
     release v=13.1,o=Debian,a=stable,n=trixie,l=Debian,c=main,b=amd64
     origin deb.debian.org
1000 https://packages.mozilla.org/apt mozilla/main amd64 Packages
     release o=namespaces/moz-fx-productdelivery-pr-38b5,a=mozilla,n=mozilla,c=main,b=amd64
     origin packages.mozilla.org
Pinned packages:
     firefox -> 1 with priority 1000
";

    const PACKAGES: &str = "openssl:
  Installed: 3.5.1-1
  Candidate: 3.5.4-1~deb13u1
  Version table:
     3.5.4-1~deb13u1 500
        500 http://deb.debian.org/debian trixie/main amd64 Packages
     3.5.1-1+deb13u1 500
        500 http://security.debian.org/debian-security trixie-security/main amd64 Packages
 *** 3.5.1-1 100
        100 /var/lib/dpkg/status
     3.4.0-1 500
        500 http://security.debian.org/debian-security trixie-security/main amd64 Packages
vlc:
  Installed: 3.0.21-1
  Candidate: 3.0.21-2
  Version table:
     3.0.22-1~bpo13+1 100
        100 http://deb.debian.org/debian trixie-backports/main amd64 Packages
     3.0.21-2 500
        500 http://deb.debian.org/debian trixie/main amd64 Packages
 *** 3.0.21-1 100
        100 /var/lib/dpkg/status
linux-image-6.12.9-amd64:
  Installed: (none)
  Candidate: 6.12.9-1~bpo13+1
  Version table:
     6.12.9-1~bpo13+1 600
        100 http://deb.debian.org/debian trixie-backports/main amd64 Packages
";

    #[test]
    fn the_sources_as_apt_describes_them() {
        let s = sources(SOURCES);
        let of = |part: &str| *s.iter().find(|x| x.0.contains(part)).unwrap().1;
        assert_eq!(
            (of("-security").security, of("-security").by_itself),
            (true, true)
        );
        assert_eq!(
            (of("backports").security, of("backports").by_itself),
            (false, true)
        );
        assert_eq!(
            (of("mozilla").security, of("mozilla").by_itself),
            (false, true)
        );
        assert_eq!(of("trixie/main"), Kind::default());
    }

    #[test]
    fn a_security_fix_is_seen_below_a_newer_version() {
        let (s, p) = (sources(SOURCES), packages(PACKAGES));
        // The point release is newer; the security fix below it is what may
        // install by itself. The old one below the installed one is not.
        assert!(p["openssl"].security(&s));
        assert_eq!(p["openssl"].by_itself(&s), Some("3.5.1-1+deb13u1"));
        // Above the candidate: a pin keeps it off.
        assert!(!p["vlc"].security(&s));
        assert_eq!(p["vlc"].by_itself(&s), None);
        // A new kernel that a fix brings along.
        let k = &p["linux-image-6.12.9-amd64"];
        assert!(k.covered("6.12.9-1~bpo13+1", &s) && !k.covered("6.12.0-1", &s));
    }

    #[test]
    fn names_for_apt() {
        assert!(plain("openssl") && plain("libc6:i386"));
        for bad in ["-o", "a b", "x:", "x:..", "../x", "a=1"] {
            assert!(!plain(bad), "{bad}");
        }
    }
}
