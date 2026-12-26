//! FreeDesktop `.desktop` entry parser & fuzzy Start Menu search engine.

mod installed;

pub use installed::{app_of, data_dirs, find_icon, installed_by_apps};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopEntry {
    pub name: String,
    pub exec: String,
    pub comment: String,
    pub icon: String,
    pub categories: Vec<String>,
    pub terminal: bool,
    /// `StartupWMClass`: the app id its windows use, when not the file name.
    pub wm_class: String,
}

/// Parses a single `.desktop` file string. Returns `None` if hidden, NoDisplay, or non-Application.
pub fn parse_desktop_entry(src: &str) -> Option<DesktopEntry> {
    let mut in_section = false;
    let mut name = None;
    let mut exec = None;
    let mut comment = String::new();
    let mut icon = String::new();
    let mut entry_type = String::new();
    let mut categories = Vec::new();
    let mut terminal = false;
    let mut wm_class = String::new();
    let mut no_display = false;
    let mut hidden = false;

    for raw in src.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_section = line == "[Desktop Entry]";
            continue;
        }
        if !in_section {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        match key {
            "Name" if name.is_none() => name = Some(val.to_string()),
            "Exec" => exec = Some(strip_field_codes(val)),
            "Comment" if comment.is_empty() => comment = val.to_string(),
            "Icon" => icon = val.to_string(),
            "Type" => entry_type = val.to_string(),
            "Categories" => {
                categories = val
                    .split(';')
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| s.trim().to_string())
                    .collect();
            }
            "StartupWMClass" => wm_class = val.to_string(),
            "Terminal" => terminal = val.eq_ignore_ascii_case("true"),
            "NoDisplay" => no_display = val.eq_ignore_ascii_case("true"),
            "Hidden" => hidden = val.eq_ignore_ascii_case("true"),
            _ => {}
        }
    }

    if no_display || hidden || entry_type != "Application" {
        return None;
    }
    let name = name?.trim().to_string();
    let exec = exec?.trim().to_string();
    if name.is_empty() || exec.is_empty() {
        return None;
    }

    Some(DesktopEntry {
        name,
        exec,
        comment,
        icon,
        categories,
        terminal,
        wm_class,
    })
}

/// Removes FreeDesktop Exec field codes (`%u`, `%U`, `%f`, `%F`, `%i`, `%c`, `%k`).
pub fn strip_field_codes(exec: &str) -> String {
    exec.split_whitespace()
        .filter(|tok| {
            !matches!(
                *tok,
                "%f" | "%F"
                    | "%u"
                    | "%U"
                    | "%d"
                    | "%D"
                    | "%n"
                    | "%N"
                    | "%i"
                    | "%c"
                    | "%k"
                    | "%v"
                    | "%m"
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Scores a fuzzy query against a target string (higher is better, `None` = no match).
pub fn fuzzy_score(query: &str, target: &str) -> Option<i32> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Some(0);
    }
    let t = target.to_lowercase();
    if t == q {
        return Some(1000);
    }
    if t.starts_with(&q) {
        return Some(600 - (t.len() as i32 - q.len() as i32));
    }
    if let Some(pos) = t.find(&q) {
        return Some(400 - pos as i32 * 2);
    }

    // Subsequence match
    let mut t_chars = t.chars().enumerate();
    let mut score = 100i32;
    let mut last_idx = 0usize;
    for qc in q.chars() {
        let mut found = false;
        for (idx, tc) in t_chars.by_ref() {
            if tc == qc {
                if idx == last_idx + 1 {
                    score += 12;
                } else {
                    score -= (idx.saturating_sub(last_idx)) as i32;
                }
                last_idx = idx;
                found = true;
                break;
            }
        }
        if !found {
            return None;
        }
    }
    Some(score.max(1))
}

/// Filters and ranks desktop entries for the Start Menu.
pub fn search_entries<'a>(entries: &'a [DesktopEntry], query: &str) -> Vec<&'a DesktopEntry> {
    let mut scored: Vec<(i32, &DesktopEntry)> = entries
        .iter()
        .filter_map(|e| {
            let name_score = fuzzy_score(query, &e.name);
            let comment_score = fuzzy_score(query, &e.comment).map(|s| s / 2);
            let best = name_score.into_iter().chain(comment_score).max()?;
            Some((best, e))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
    scored.into_iter().map(|(_, e)| e).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_desktop_entry_and_strips_field_codes() {
        let raw = r#"
        # comment
        [Desktop Entry]
        Type=Application
        Name=Nexus Files
        Comment=Browse files and folders
        Exec=nexus-files %U
        Icon=files
        Categories=System;FileManager;
        "#;
        let e = parse_desktop_entry(raw).unwrap();
        assert_eq!(e.name, "Nexus Files");
        assert_eq!(e.exec, "nexus-files");
        assert_eq!(e.categories, vec!["System", "FileManager"]);
    }

    #[test]
    fn ignores_hidden_nodisplay_and_non_app() {
        assert!(parse_desktop_entry(
            "[Desktop Entry]\nType=Application\nName=X\nExec=x\nHidden=true"
        )
        .is_none());
        assert!(parse_desktop_entry(
            "[Desktop Entry]\nType=Application\nName=X\nExec=x\nNoDisplay=true"
        )
        .is_none());
        assert!(parse_desktop_entry("[Desktop Entry]\nType=Link\nName=Web\nExec=x").is_none());
        assert!(parse_desktop_entry("[Desktop Entry]\nType=Application\nName=\nExec=x").is_none());
    }

    #[test]
    fn ignores_other_sections_like_desktop_action() {
        let raw = "[Desktop Entry]\nType=Application\nName=Term\nExec=nexus-terminal\n[Desktop Action New]\nName=New Tab\nExec=nexus-terminal --tab";
        let e = parse_desktop_entry(raw).unwrap();
        assert_eq!(e.name, "Term");
        assert_eq!(e.exec, "nexus-terminal");
    }

    #[test]
    fn fuzzy_search_ranks_exact_and_prefix_first() {
        let entries = vec![
            DesktopEntry {
                name: "Task Manager".into(),
                exec: "t".into(),
                comment: "Processes".into(),
                icon: "".into(),
                categories: vec![],
                terminal: false,
                wm_class: String::new(),
            },
            DesktopEntry {
                name: "Terminal".into(),
                exec: "term".into(),
                comment: "zsh shell".into(),
                icon: "".into(),
                categories: vec![],
                terminal: true,
                wm_class: String::new(),
            },
            DesktopEntry {
                name: "Calculator".into(),
                exec: "calc".into(),
                comment: "Math".into(),
                icon: "".into(),
                categories: vec![],
                terminal: false,
                wm_class: String::new(),
            },
        ];
        let res = search_entries(&entries, "term");
        assert_eq!(res[0].name, "Terminal");
        let zsh_res = search_entries(&entries, "zsh");
        assert_eq!(zsh_res.len(), 1);
        assert_eq!(zsh_res[0].name, "Terminal");
        let fuzz = search_entries(&entries, "clctr");
        assert_eq!(fuzz[0].name, "Calculator");
        assert_eq!(fuzzy_score("", "anything"), Some(0));
        assert_eq!(fuzzy_score("xyz", "Calculator"), None);
        assert!(search_entries(&entries, "nonexistent").is_empty());
        let term = parse_desktop_entry(
            "[Desktop Entry]\nType=Application\nName=Term\nExec=zsh\nTerminal=true",
        )
        .unwrap();
        assert!(term.terminal);
    }
}
