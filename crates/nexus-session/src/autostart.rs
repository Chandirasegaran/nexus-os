//! XDG autostart: `*.desktop` files that run when the session starts.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

const DESKTOP: &str = "NexusOS";

/// The commands to run. A file in an earlier directory hides one of the same
/// name in a later one, including to switch it off.
pub fn commands(dirs: &[PathBuf]) -> Vec<Vec<String>> {
    let mut files = BTreeMap::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "desktop") {
                files.entry(entry.file_name()).or_insert(path);
            }
        }
    }
    files
        .values()
        .filter_map(|path| std::fs::read_to_string(path).ok())
        .filter_map(|text| command(&text, in_path))
        .collect()
}

/// `$XDG_CONFIG_HOME/autostart`, then each `$XDG_CONFIG_DIRS/autostart`.
pub fn dirs(var: impl Fn(&str) -> Option<String>) -> Vec<PathBuf> {
    let set = |k: &str| var(k).filter(|v| !v.is_empty());
    let home = set("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(set("HOME")?).join(".config")));
    let system = set("XDG_CONFIG_DIRS").unwrap_or_else(|| "/etc/xdg".into());
    home.into_iter()
        .chain(
            system
                .split(':')
                .filter(|d| !d.is_empty())
                .map(PathBuf::from),
        )
        .map(|d| d.join("autostart"))
        .collect()
}

fn in_path(program: &str) -> bool {
    if program.contains('/') {
        return Path::new(program).exists();
    }
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(program).exists()))
}

/// The command of one file, or `None` if it is not for this session.
fn command(text: &str, exists: impl Fn(&str) -> bool) -> Option<Vec<String>> {
    let mut keys = BTreeMap::new();
    let mut ours = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            ours = line == "[Desktop Entry]";
        } else if ours
            && !line.starts_with('#')
            && let Some((k, v)) = line.split_once('=')
        {
            keys.insert(k.trim(), v.trim());
        }
    }
    let listed = |key: &str| keys.get(key).map(|v| v.split(';').any(|d| d == DESKTOP));
    if keys.get("Hidden") == Some(&"true")
        || keys.get("Type").is_some_and(|t| *t != "Application")
        || listed("OnlyShowIn") == Some(false)
        || listed("NotShowIn") == Some(true)
        || keys.get("TryExec").is_some_and(|p| !exists(p))
    {
        return None;
    }
    let words = split(keys.get("Exec")?);
    (!words.is_empty()).then_some(words)
}

/// Words of an `Exec` line: quotes group, field codes are dropped.
fn split(exec: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let (mut quoted, mut any) = (false, false);
    let mut chars = exec.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            '\\' => word.extend(chars.next()),
            '%' => {
                if chars.next() == Some('%') {
                    word.push('%');
                }
            }
            c if c.is_whitespace() && !quoted => {
                if any || !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
                any = false;
            }
            c => word.push(c),
        }
    }
    if any || !word.is_empty() {
        words.push(word);
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn honours_the_rules_of_the_specification() {
        let run = |body: &str| command(&format!("[Desktop Entry]\n{body}"), |p| p == "there");
        assert_eq!(
            run("Type=Application\nExec=tool --name \"two words\" %U 100%%"),
            Some(vec![
                "tool".into(),
                "--name".into(),
                "two words".into(),
                "100%".into()
            ])
        );
        assert_eq!(run("Exec=a\nHidden=true"), None);
        assert_eq!(run("Exec=a\nOnlyShowIn=GNOME;"), None);
        assert_eq!(
            run("Exec=a\nOnlyShowIn=GNOME;NexusOS;"),
            Some(vec!["a".into()])
        );
        assert_eq!(run("Exec=a\nNotShowIn=NexusOS;"), None);
        assert_eq!(run("Exec=a\nTryExec=missing"), None);
        assert_eq!(run("Name=no command"), None);
        assert_eq!(
            command("[Desktop Action x]\nExec=a", |_| true),
            None,
            "only the main group counts"
        );
    }

    #[test]
    fn user_files_hide_system_ones() {
        let dirs = dirs(|k| (k == "HOME").then(|| "/home/x".into()));
        assert_eq!(
            dirs,
            [
                PathBuf::from("/home/x/.config/autostart"),
                PathBuf::from("/etc/xdg/autostart")
            ]
        );
    }
}
