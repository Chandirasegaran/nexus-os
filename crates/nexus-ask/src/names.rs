//! What a request is called on screen: plain words instead of a path, but only
//! from places that nobody but the administrator can write to.

use std::path::Path;

const APPLICATIONS: &str = "/usr/share/applications";
const LARGEST: u64 = 256 << 10;

#[derive(Debug, PartialEq, Eq)]
pub struct Application {
    pub name: String,
    pub icon: String,
}

/// The installed application whose program is exactly this file. A program
/// outside `/usr` has none: its path is shown instead.
pub fn application(program: &str) -> Option<Application> {
    let file = program
        .strip_prefix("/usr/bin/")
        .or_else(|| program.strip_prefix("/usr/sbin/"))?;
    let entries = std::fs::read_dir(APPLICATIONS).ok()?;
    let mut paths: Vec<_> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "desktop"))
        .collect();
    // The same one every time.
    paths.sort();
    paths.iter().find_map(|p| parse(&read(p)?, program, file))
}

/// A shell or Python: what asks is a script it runs, and only the program's
/// file is certain, not which script.
pub fn runs_scripts(program: &str) -> bool {
    program.strip_prefix("/usr/bin/").is_some_and(|name| {
        matches!(name, "dash" | "bash" | "zsh" | "sh")
            || name
                .strip_prefix("python3")
                .is_some_and(|v| v.chars().all(|c| c == '.' || c.is_ascii_digit()))
    })
}

fn read(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    (meta.is_file() && meta.len() <= LARGEST)
        .then(|| std::fs::read_to_string(path).ok())
        .flatten()
}

fn parse(text: &str, program: &str, file: &str) -> Option<Application> {
    let (mut name, mut icon, mut exec) = (None, None, None);
    let main = text
        .lines()
        .map(str::trim)
        .skip_while(|l| *l != "[Desktop Entry]")
        .skip(1)
        .take_while(|l| !l.starts_with('['));
    for line in main {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key.trim() {
            "Name" => name = Some(value.trim()),
            "Icon" => icon = Some(value.trim()),
            "Exec" => exec = value.split_whitespace().next(),
            _ => {}
        }
    }
    let exec = exec?.trim_matches('"');
    let name = name.filter(|n| !n.is_empty())?;
    (exec == program || exec == file).then(|| Application {
        name: name.to_owned(),
        icon: icon.unwrap_or_default().to_owned(),
    })
}

/// polkit's sentence without the words every request starts with. The whole
/// sentence is among the details.
pub fn heading(message: &str) -> String {
    let rest = [
        "Authentication is required to ",
        "Authentication is needed to ",
    ]
    .iter()
    .find_map(|p| message.strip_prefix(p))
    .unwrap_or(message);
    let mut letters = rest.chars();
    letters.next().map_or_else(
        || "Something needs the administrator".into(),
        |first| first.to_uppercase().chain(letters).collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shell_is_called_a_script() {
        for p in ["/usr/bin/dash", "/usr/bin/zsh", "/usr/bin/python3.13", "/usr/bin/python3"] {
            assert!(runs_scripts(p), "{p}");
        }
        for p in ["/home/a/dash", "/usr/bin/dashboard", "/usr/bin/python3-config", ""] {
            assert!(!runs_scripts(p), "{p}");
        }
    }

    #[test]
    fn headings_are_short_and_never_empty() {
        assert_eq!(
            heading("Authentication is required to undo the last update"),
            "Undo the last update"
        );
        assert_eq!(heading("Bitte Passwort"), "Bitte Passwort");
        assert!(!heading("").is_empty());
        assert!(!heading("Authentication is required to ").is_empty());
    }

    #[test]
    fn only_the_program_itself_gets_the_name() {
        let file = "[Desktop Entry]\nName=Apps\nExec=nexus-apps %U\nIcon=org.nexusos.Apps\n\
                    [Desktop Action x]\nName=Other\nExec=other\n";
        let found = parse(file, "/usr/bin/nexus-apps", "nexus-apps").expect("an application");
        assert_eq!(
            (found.name.as_str(), found.icon.as_str()),
            ("Apps", "org.nexusos.Apps")
        );
        assert_eq!(parse(file, "/usr/bin/other", "other"), None);
        assert_eq!(parse("Name=x\nExec=x", "/usr/bin/x", "x"), None);
        // Not from a place where anyone can put a program.
        assert_eq!(application("/home/a/nexus-apps"), None);
        assert_eq!(application("/usr/bin/../../home/a/x"), None);
    }
}
