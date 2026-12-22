//! NexusOS App & Package Manager (`nexus-apps`).
//! Windows Control Panel ("Programs & Features") style manager for `.deb`, `.AppImage`, and `.tar.*` apps.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppFormat {
    Deb,
    AppImage,
    Tarball,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledApp {
    pub id: String,
    pub name: String,
    pub version: String,
    pub size_kb: u64,
    pub format: AppFormat,
    pub location: String,
    pub summary: String,
}

/// Strict Debian package name validator (prevents command injection).
pub fn is_valid_deb_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.'))
}

/// Tar-slip protection: rejects absolute paths, `..` traversal, and null bytes in archive entries.
pub fn is_safe_archive_entry(entry: &str) -> bool {
    if entry.is_empty() || entry.starts_with('/') || entry.starts_with('\\') || entry.contains('\0') {
        return false;
    }
    !entry.split(['/', '\\']).any(|seg| seg == "..")
}

/// Parses lines formatted by `dpkg-query -W -f='${Package}\t${Version}\t${Installed-Size}\t${binary:Summary}\n'`.
pub fn parse_dpkg_query(output: &str) -> Vec<InstalledApp> {
    let mut out = Vec::new();
    for line in output.lines() {
        let mut cols = line.splitn(4, '\t');
        let Some(pkg) = cols.next().map(str::trim).filter(|s| is_valid_deb_name(s)) else {
            continue;
        };
        let version = cols.next().map(str::trim).unwrap_or("0").to_string();
        let size_kb = cols.next().and_then(|s| s.trim().parse::<u64>().ok()).unwrap_or(0);
        let summary = cols.next().map(str::trim).unwrap_or("").to_string();
        out.push(InstalledApp {
            id: pkg.to_string(),
            name: pkg.to_string(),
            version,
            size_kb,
            format: AppFormat::Deb,
            location: "apt / dpkg".to_string(),
            summary,
        });
    }
    out
}

/// Builds a safe uninstall argv (never runs through a shell!).
pub fn uninstall_command(app: &InstalledApp) -> Result<Vec<String>, &'static str> {
    match app.format {
        AppFormat::Deb => {
            if !is_valid_deb_name(&app.id) {
                return Err("invalid debian package name");
            }
            Ok(vec!["apt".into(), "remove".into(), "-y".into(), app.id.clone()])
        }
        AppFormat::AppImage => {
            if !app.location.starts_with('/')
                || !app.location.ends_with(".AppImage")
                || app.location.contains('\0')
                || app.location.split('/').any(|seg| seg == "..")
            {
                return Err("invalid AppImage path");
            }
            Ok(vec!["rm".into(), "-f".into(), "--".into(), app.location.clone()])
        }
        AppFormat::Tarball => {
            if app.location.contains('\0')
                || app.location.ends_with('/')
                || app.location.split('/').any(|seg| seg == "..")
            {
                return Err("unsafe tarball app path");
            }
            let allowed = if let Some(rest) = app.location.strip_prefix("/opt/") {
                !rest.is_empty() && !rest.starts_with('/')
            } else if let Some(rest) = app.location.strip_prefix("/home/") {
                let mut parts = rest.split('/').filter(|s| !s.is_empty());
                parts.next().is_some() && parts.next().is_some()
            } else {
                false
            };
            if !allowed {
                return Err("refusing to remove tarball app outside /home/<user>/<app> or /opt/<app>");
            }
            Ok(vec!["rm".into(), "-rf".into(), "--".into(), app.location.clone()])
        }
    }
}

pub fn filter_and_sort<'a>(
    apps: &'a [InstalledApp],
    query: &str,
    format: Option<AppFormat>,
    sort_by_size: bool,
) -> Vec<&'a InstalledApp> {
    let q = query.trim().to_lowercase();
    let mut list: Vec<&InstalledApp> = apps
        .iter()
        .filter(|a| format.is_none_or(|f| a.format == f))
        .filter(|a| {
            q.is_empty()
                || a.name.to_lowercase().contains(&q)
                || a.summary.to_lowercase().contains(&q)
        })
        .collect();
    if sort_by_size {
        list.sort_by(|a, b| b.size_kb.cmp(&a.size_kb).then_with(|| a.name.cmp(&b.name)));
    } else {
        list.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_real_dpkg_query_lines() {
        let sample = "zsh\t5.9-6\t2400\tshell with lots of features\nlabwc\t0.8.0\t1200\tWayland compositor\nBAD;CMD\t1.0\t10\tevil\n";
        let apps = parse_dpkg_query(sample);
        assert_eq!(apps.len(), 2);
        assert_eq!(apps[0].name, "zsh");
        assert_eq!(apps[0].size_kb, 2400);
        assert_eq!(apps[1].format, AppFormat::Deb);
    }

    #[test]
    fn security_tar_slip_and_uninstall_guards() {
        assert!(!is_safe_archive_entry(""));
        assert!(!is_safe_archive_entry("/etc/passwd"));
        assert!(!is_safe_archive_entry("\\windows\\system32"));
        assert!(!is_safe_archive_entry("../../evil.sh"));
        assert!(!is_safe_archive_entry("sub\\..\\evil.sh"));
        assert!(!is_safe_archive_entry("ok\0bad"));
        assert!(is_safe_archive_entry("myapp-1.0/bin/myapp"));

        assert!(!is_valid_deb_name(""));
        assert!(!is_valid_deb_name(&"a".repeat(129)));
        assert!(!is_valid_deb_name("UpperCase"));
        assert!(!is_valid_deb_name("-leading-dash"));
        assert!(!is_valid_deb_name("zsh;rm -rf /"));
        assert!(!is_valid_deb_name("../pkg"));
        assert!(is_valid_deb_name("libgtk-4-1"));

        for dangerous in ["/usr/bin", "/home/", "/home/alice", "/home/alice/", "/opt/", "/opt/../etc", "/opt/app\0bad"] {
            let bad_tar = InstalledApp {
                id: "x".into(), name: "x".into(), version: "1".into(), size_kb: 1,
                format: AppFormat::Tarball, location: dangerous.into(), summary: "".into(),
            };
            assert!(uninstall_command(&bad_tar).is_err(), "expected error for {dangerous:?}");
        }

        let good_tar = InstalledApp {
            id: "cobalt".into(), name: "Cobalt".into(), version: "1".into(), size_kb: 100,
            format: AppFormat::Tarball, location: "/home/alice/apps/cobalt".into(), summary: "".into(),
        };
        assert_eq!(uninstall_command(&good_tar).unwrap(), vec!["rm", "-rf", "--", "/home/alice/apps/cobalt"]);

        let opt_tar = InstalledApp {
            id: "cobalt".into(), name: "Cobalt".into(), version: "1".into(), size_kb: 100,
            format: AppFormat::Tarball, location: "/opt/cobalt".into(), summary: "".into(),
        };
        assert_eq!(uninstall_command(&opt_tar).unwrap(), vec!["rm", "-rf", "--", "/opt/cobalt"]);

        for bad_img in ["rel.AppImage", "/home/u/../evil.AppImage", "/home/u/not_app", "/home/u/a\0.AppImage"] {
            let app = InstalledApp {
                id: "a".into(), name: "a".into(), version: "1".into(), size_kb: 1,
                format: AppFormat::AppImage, location: bad_img.into(), summary: "".into(),
            };
            assert!(uninstall_command(&app).is_err(), "expected error for {bad_img:?}");
        }
        let good_img = InstalledApp {
            id: "bravo".into(), name: "Bravo".into(), version: "1".into(), size_kb: 1,
            format: AppFormat::AppImage, location: "/home/u/Bravo.AppImage".into(), summary: "".into(),
        };
        assert_eq!(uninstall_command(&good_img).unwrap(), vec!["rm", "-f", "--", "/home/u/Bravo.AppImage"]);

        let good_deb = InstalledApp {
            id: "zsh".into(), name: "zsh".into(), version: "5.9".into(), size_kb: 2400,
            format: AppFormat::Deb, location: "apt".into(), summary: "".into(),
        };
        assert_eq!(uninstall_command(&good_deb).unwrap(), vec!["apt", "remove", "-y", "zsh"]);

        let bad_deb = InstalledApp {
            id: "bad;id".into(), name: "bad".into(), version: "1".into(), size_kb: 1,
            format: AppFormat::Deb, location: "apt".into(), summary: "".into(),
        };
        assert!(uninstall_command(&bad_deb).is_err());
    }

    #[test]
    fn dpkg_query_edge_cases() {
        let sample = "\n   \nvalidpkg\t1.0\tnotanumber\tmy summary\nonlyname\n";
        let apps = parse_dpkg_query(sample);
        assert_eq!(apps.len(), 2);
        assert_eq!(apps[0].size_kb, 0);
        assert_eq!(apps[0].summary, "my summary");
        assert_eq!(apps[1].version, "0");
    }

    #[test]
    fn filters_by_format_query_and_sorts_by_size() {
        let apps = vec![
            InstalledApp { id: "a".into(), name: "Alpha".into(), version: "1".into(), size_kb: 500, format: AppFormat::Deb, location: "".into(), summary: "editor".into() },
            InstalledApp { id: "b".into(), name: "Bravo".into(), version: "2".into(), size_kb: 9000, format: AppFormat::AppImage, location: "/home/u/Bravo.AppImage".into(), summary: "music".into() },
            InstalledApp { id: "c".into(), name: "Cobalt".into(), version: "3".into(), size_kb: 3000, format: AppFormat::Tarball, location: "/opt/cobalt".into(), summary: "dev tool".into() },
        ];
        assert_eq!(filter_and_sort(&apps, "", None, true)[0].name, "Bravo");
        assert_eq!(filter_and_sort(&apps, "", Some(AppFormat::AppImage), false).len(), 1);
        assert_eq!(filter_and_sort(&apps, "dev", None, false)[0].name, "Cobalt");
        assert_eq!(filter_and_sort(&apps, "", None, false)[0].name, "Alpha");
    }
}
