//! The Debian apps on this computer, read as a normal user.

use nexus_appd::{apt, package_name};
use nexus_launcher::parse_desktop_entry;
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Read,
    path::Path,
    process::Command,
    time::UNIX_EPOCH,
};

const MOST_DESKTOP: u64 = 1 << 20;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct App {
    /// The menu entry's name without `.desktop`.
    pub id: String,
    pub package: String,
    pub name: String,
    pub icon: String,
    pub version: String,
    pub kb: u64,
    pub installed: u64,
    /// No repository has it, so it will not update by itself.
    pub local: bool,
}

fn output(program: &str, args: &[&str]) -> String {
    Command::new(program)
        .args(args)
        .env("LC_ALL", "C.UTF-8")
        .output()
        .map_or_else(
            |_| String::new(),
            |o| String::from_utf8_lossy(&o.stdout).into_owned(),
        )
}

/// `dpkg-query -S`: "package[:arch][, package]: /path".
fn owners(text: &str) -> HashMap<String, String> {
    text.lines()
        .filter_map(|l| {
            let (pkgs, path) = l.split_once(": ")?;
            let first = pkgs.split(", ").next()?.split(':').next()?;
            package_name(first).then(|| (path.to_owned(), first.to_owned()))
        })
        .collect()
}

/// The packages in `apt-cache policy` output whose installed version no
/// repository offers.
pub fn local_only(policy: &str) -> HashSet<String> {
    let mut local = HashSet::new();
    let mut name = "";
    let mut in_installed = false;
    let mut found: Option<bool> = None;
    let mut done = |name: &str, found: Option<bool>| {
        if found == Some(false) {
            local.insert(name.split(':').next().unwrap_or(name).to_owned());
        }
    };
    for line in policy.lines() {
        if !line.starts_with(' ') {
            done(name, found);
            name = line.trim_end_matches(':');
            found = None;
            in_installed = false;
        } else if line.starts_with(" *** ") {
            in_installed = true;
            found = Some(false);
        } else if in_installed {
            // Sources are indented deeper than versions.
            if line.starts_with("        ") {
                if !line.contains("/var/lib/dpkg/status") {
                    found = Some(true);
                }
            } else {
                in_installed = false;
            }
        }
    }
    done(name, found);
    local
}

fn read_desktop(path: &Path) -> Option<nexus_launcher::DesktopEntry> {
    let f = fs::File::open(path).ok()?;
    let mut text = String::new();
    f.take(MOST_DESKTOP).read_to_string(&mut text).ok()?;
    parse_desktop_entry(&text)
}

/// NexusOS itself brings menu entries too, but it is no app to uninstall: what
/// dpkg marks as a part of the system has no row.
fn listed(p: &apt::Package) -> bool {
    !p.essential
}

/// One row for each package that has a menu entry.
pub fn apps() -> Vec<App> {
    let mut entries = Vec::new();
    for e in fs::read_dir("/usr/share/applications")
        .into_iter()
        .flatten()
        .flatten()
    {
        let path = e.path();
        if path.extension().is_some_and(|x| x == "desktop")
            && let Some(entry) = read_desktop(&path)
        {
            entries.push((path, entry));
        }
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let mut args = vec!["-S", "--"];
    args.extend(entries.iter().filter_map(|e| e.0.to_str()));
    let owners = owners(&output("/usr/bin/dpkg-query", &args));
    let have = apt::installed().unwrap_or_default();
    let mut seen = HashSet::new();
    let mut apps: Vec<App> = entries
        .into_iter()
        .filter_map(|(path, entry)| {
            let package = owners.get(path.to_str()?)?;
            let p = have.get(package).filter(|p| listed(p))?;
            seen.insert(package.clone()).then(|| App {
                id: path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                package: package.clone(),
                name: entry.name,
                icon: entry.icon,
                version: p.version.clone(),
                kb: p.kb,
                installed: installed_at(package),
                local: false,
            })
        })
        .collect();
    if !apps.is_empty() {
        let mut args = vec!["policy", "--"];
        args.extend(apps.iter().map(|a| a.package.as_str()));
        let local = local_only(&output("/usr/bin/apt-cache", &args));
        for a in &mut apps {
            a.local = local.contains(&a.package);
        }
    }
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps
}

/// When dpkg last wrote the package's file list.
fn installed_at(package: &str) -> u64 {
    ["", ":amd64"]
        .iter()
        .find_map(|arch| {
            fs::metadata(Path::new("/var/lib/dpkg/info").join(format!("{package}{arch}.list"))).ok()
        })
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_itself_is_no_app() {
        let p = |essential| apt::Package {
            essential,
            ..Default::default()
        };
        assert!(listed(&p(false)) && !listed(&p(true)));
    }

    #[test]
    fn owners_and_local() {
        let o = owners("vlc:amd64: /usr/share/applications/vlc.desktop\n");
        assert_eq!(o["/usr/share/applications/vlc.desktop"], "vlc");
        let policy = "here:\n  Installed: 1\n  Candidate: 1\n  Version table:\n *** 1 100\n        100 /var/lib/dpkg/status\nthere:\n  Installed: 2\n  Candidate: 2\n  Version table:\n *** 2 500\n        500 http://deb.debian.org/debian trixie/main amd64 Packages\n        100 /var/lib/dpkg/status\n     1 500\n        500 http://x\n";
        assert_eq!(local_only(policy), HashSet::from(["here".to_owned()]));
    }
}
