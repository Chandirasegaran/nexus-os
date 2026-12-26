//! Pure app-manager logic without any UI toolkit types.

use crate::{system, user::Home};
use chrono::TimeZone;
use nexus_appd::{
    DebInfo, Plan, apt, package_name, parse_simulation, sanitize,
    work::{Job, Work},
};
use std::{fmt, path::PathBuf, process::Command};

pub const PAGES: [&str; 3] = ["Installed", "Updates", "Store"];

/// Errors shown by the app window, each with a sentence for people.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppError {
    Launch(String),
    Io(String),
    Service(String),
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Launch(w) | Self::Io(w) | Self::Service(w) => write!(f, "{w}"),
        }
    }
}

/// Where an installed app came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Deb { package: String, local: bool },
    User { id: String, appimage: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// What Start calls it.
    pub id: String,
    pub name: String,
    pub icon: String,
    pub version: String,
    pub kb: u64,
    pub installed: u64,
    pub source: Source,
}

#[derive(Debug, Clone)]
pub struct Updates {
    pub update: Plan,
    /// Packages nothing needs any more.
    pub unused: Plan,
}

pub fn rows(home: &Home) -> Vec<Row> {
    let mut rows: Vec<Row> = system::apps()
        .into_iter()
        .map(|a| Row {
            id: a.id,
            name: a.name,
            icon: a.icon,
            version: a.version,
            kb: a.kb,
            installed: a.installed,
            source: Source::Deb {
                package: a.package,
                local: a.local,
            },
        })
        .collect();
    rows.extend(home.list().into_iter().map(|r| {
        Row {
            id: format!("nexus-app-{}", r.id),
            name: r.name.clone(),
            icon: home
                .icon(&r)
                .map_or_else(String::new, |p| p.to_string_lossy().into_owned()),
            version: r.version,
            kb: r.kb,
            installed: r.installed,
            source: Source::User {
                id: r.id,
                appimage: r.appimage,
            },
        }
    }));
    rows.sort_by_key(|r| r.name.to_lowercase());
    rows
}

pub fn updates() -> Result<Updates, String> {
    let work = Work::default();
    Ok(Updates {
        update: work
            .plan(&Job::Update(Vec::new()))
            .map_err(|e| e.to_string())?,
        unused: work.plan(&Job::CleanUp).map_err(|e| e.to_string())?,
    })
}

/// What a package file holds, read as the signed-in user: for while the
/// service is busy with something else. It cannot say whether a change is
/// allowed; the service does when its turn comes.
pub fn peek_deb(path: &std::path::Path) -> Result<DebInfo, String> {
    let path = std::fs::canonicalize(path).map_err(|e| e.to_string())?;
    let file = path.to_str().ok_or("That is not a package file.")?;
    let out = Command::new("/usr/bin/dpkg-deb")
        .args(["-f", file, "Package", "Version", "Installed-Size", "Maintainer", "Description"])
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err("This package file is broken.".into());
    }
    let control = String::from_utf8_lossy(&out.stdout).into_owned();
    let get = |key, most| {
        sanitize(apt::field(&control, key).unwrap_or_default(), most)
    };
    let package = get("Package", 128);
    if !package_name(&package) {
        return Err("This package file is broken.".into());
    }
    let simulated = Command::new("/usr/bin/apt-get")
        .args(["-s", "-q", "-o", "Debug::NoLocking=1", "install", "--allow-downgrades", "--", file])
        .env("LC_ALL", "C.UTF-8")
        .output()
        .map_or_else(
            |_| String::new(),
            |o| String::from_utf8_lossy(&o.stdout).into_owned(),
        );
    Ok(DebInfo {
        installed: apt::installed()
            .ok()
            .and_then(|have| have.get(&package).map(|p| p.version.clone())),
        version: get("Version", 128),
        kb: get("Installed-Size", 32).parse().unwrap_or(0),
        summary: get("Description", 240),
        maintainer: get("Maintainer", 160),
        package,
        known_source: true,
        plan: parse_simulation(&simulated),
        token: String::new(),
    })
}

/// "Install", "Upgrade", "Reinstall" or "Downgrade".
pub fn verb(info: &DebInfo) -> &'static str {
    match &info.installed {
        None => "Install",
        Some(old) if *old == info.version => "Reinstall",
        Some(old) => {
            let newer = Command::new("/usr/bin/dpkg")
                .args(["--compare-versions", &info.version, "gt", old])
                .status()
                .is_ok_and(|s| s.success());
            if newer { "Upgrade" } else { "Downgrade" }
        }
    }
}

pub fn filter_rows(rows: &[Row], query: &str, by_size: bool) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    let mut found: Vec<usize> = (0..rows.len())
        .filter(|&i| q.is_empty() || rows[i].name.to_lowercase().contains(&q))
        .collect();
    if by_size {
        found.sort_by_key(|&i| std::cmp::Reverse(rows[i].kb));
    }
    found
}

pub fn date(secs: u64) -> String {
    if secs == 0 {
        return String::new();
    }
    chrono::Local
        .timestamp_opt(secs.try_into().unwrap_or(0), 0)
        .single()
        .map_or_else(String::new, |t| t.format("%-d %b %Y").to_string())
}

pub fn size(kb: u64) -> String {
    match kb {
        0 => String::new(),
        k if k < 1000 => format!("{k} KB"),
        k if k < 1_000_000 => format!("{} MB", (k + 500) / 1000),
        k => format!("{:.1} GB", k as f64 / 1e6),
    }
}

pub fn names(changes: &[nexus_appd::Change]) -> String {
    let mut all: Vec<&str> = changes.iter().take(8).map(|c| c.name.as_str()).collect();
    let more = format!("{} more", changes.len().saturating_sub(8));
    if changes.len() > 8 {
        all.push(&more);
    }
    all.join(", ")
}

pub fn truncate_ellipsis(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let mut chars = text.chars();
    let kept: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        let head: String = kept.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{head}\u{2026}")
    } else {
        kept
    }
}

/// The words of an `Exec=` line, quotes and escapes undone.
pub fn words(exec: &str) -> Vec<String> {
    let text = exec.replace("\\\\", "\\").replace("%%", "%");
    let mut out = Vec::new();
    let mut word = String::new();
    let (mut quoted, mut begun) = (false, false);
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                begun = true;
            }
            '\\' if quoted => word.extend(chars.next()),
            ' ' if !quoted => {
                if begun || !word.is_empty() {
                    out.push(std::mem::take(&mut word));
                }
                begun = false;
            }
            c => word.push(c),
        }
    }
    if begun || !word.is_empty() {
        out.push(word);
    }
    out
}

pub fn launch(id: &str) -> Result<(), AppError> {
    let entry = nexus_launcher::data_dirs()
        .iter()
        .find_map(|d| {
            let text =
                std::fs::read_to_string(d.join("applications").join(format!("{id}.desktop")));
            nexus_launcher::parse_desktop_entry(&text.ok()?)
        })
        .ok_or_else(|| AppError::Launch("It has no menu entry.".into()))?;
    let mut argv = words(&nexus_launcher::strip_field_codes(&entry.exec));
    if entry.terminal {
        argv.splice(0..0, ["x-terminal-emulator".into(), "-e".into()]);
    }
    let (program, rest) = argv
        .split_first()
        .ok_or_else(|| AppError::Launch("It has nothing to start.".into()))?;
    let mut child = Command::new(program)
        .args(rest)
        .spawn()
        .map_err(|e| AppError::Launch(format!("It did not start: {e}")))?;
    std::thread::spawn(move || {
        // Best-effort wait to reap the launched child process.
        let _ = child.wait();
    });
    Ok(())
}

/// Accept a plain path or a `file://` URI from a file manager.
pub fn file_arg(raw: &str) -> PathBuf {
    let Some(rest) = raw.strip_prefix("file://") else {
        return PathBuf::from(raw);
    };
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(b) = u8::from_str_radix(hex, 16)
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    PathBuf::from(String::from_utf8_lossy(&out).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_sizes_and_names() {
        assert_eq!(size(0), "");
        assert_eq!(size(512), "512 KB");
        assert_eq!(size(48_213), "48 MB");
        assert_eq!(size(1_500_000), "1.5 GB");
        let list: Vec<nexus_appd::Change> = (0..10)
            .map(|i| nexus_appd::Change {
                name: format!("p{i}"),
                ..Default::default()
            })
            .collect();
        assert!(names(&list).ends_with(", 2 more"));
    }

    #[test]
    fn filters_and_sorts_rows() {
        let mk = |name: &str, kb| Row {
            id: name.into(),
            name: name.into(),
            icon: String::new(),
            version: "1".into(),
            kb,
            installed: 0,
            source: Source::User {
                id: name.into(),
                appimage: true,
            },
        };
        let list = vec![mk("Alpha", 10), mk("Beta Paint", 50), mk("Gamma", 30)];
        assert_eq!(filter_rows(&list, "paint", false), [1]);
        assert_eq!(filter_rows(&list, "", true), [1, 2, 0]);
    }

    #[test]
    fn exec_words_and_file_uris() {
        assert_eq!(
            words(r#""/app/my app" --arg %%f"#),
            ["/app/my app", "--arg", "%f"]
        );
        assert_eq!(
            file_arg("file:///tmp/my%20app.deb"),
            PathBuf::from("/tmp/my app.deb")
        );
        assert_eq!(truncate_ellipsis("செயலிகள்", 6), "செயலி…");
        assert_eq!(truncate_ellipsis("short", 10), "short");
    }
}
