//! Opening files: with which program, and when to ask first. A file is never
//! run because it is marked as a program.

use crate::types;
use std::fs;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    /// `org.gnome.TextEditor.desktop`
    pub id: String,
    pub name: String,
    pub exec: String,
    pub mimes: Vec<String>,
    pub terminal: bool,
    pub hidden: bool,
}

pub fn parse(id: &str, text: &str) -> Option<Program> {
    let mut group = false;
    let mut p = Program {
        id: id.into(),
        name: String::new(),
        exec: String::new(),
        mimes: Vec::new(),
        terminal: false,
        hidden: false,
    };
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            group = line == "[Desktop Entry]";
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if !group {
            continue;
        }
        let value = value.trim();
        match key.trim() {
            "Name" => p.name = value.into(),
            "Exec" => p.exec = value.into(),
            "MimeType" => {
                p.mimes = value
                    .split(';')
                    .filter(|m| !m.is_empty())
                    .map(str::to_owned)
                    .collect();
            }
            "Terminal" => p.terminal = value == "true",
            "NoDisplay" | "Hidden" => p.hidden |= value == "true",
            _ => {}
        }
    }
    (!p.exec.is_empty() && !p.name.is_empty()).then_some(p)
}

fn data_dirs() -> Vec<PathBuf> {
    nexus_launcher::data_dirs()
}

/// Every installed program; the user's own entries win.
pub fn programs() -> Vec<Program> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for dir in data_dirs() {
        for e in fs::read_dir(dir.join("applications"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let id = e.file_name().to_string_lossy().into_owned();
            if !id.ends_with(".desktop") || !seen.insert(id.clone()) {
                continue;
            }
            if let Some(p) = fs::read_to_string(e.path())
                .ok()
                .and_then(|t| parse(&id, &t))
            {
                out.push(p);
            }
        }
    }
    out.sort_by_key(|p| p.name.to_lowercase());
    out
}

fn config_home(home: &Path) -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| home.join(".config"), PathBuf::from)
}

/// The ids a `mimeapps.list` names for `mime`, under `[Default Applications]`.
fn defaults_in(text: &str, mime: &str) -> Vec<String> {
    let mut group = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            group = line == "[Default Applications]";
        } else if group
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == mime
        {
            return value
                .split(';')
                .filter(|v| !v.is_empty())
                .map(|v| v.trim().to_owned())
                .collect();
        }
    }
    Vec::new()
}

/// Programs that say they open `mime`, the default first.
pub fn for_mime(home: &Path, all: &[Program], mime: &str) -> Vec<Program> {
    let mut lists = vec![config_home(home).join("mimeapps.list")];
    lists.push("/etc/xdg/mimeapps.list".into());
    lists.extend(
        data_dirs()
            .iter()
            .map(|d| d.join("applications/mimeapps.list")),
    );
    let preferred: Vec<String> = lists
        .iter()
        .filter_map(|f| fs::read_to_string(f).ok())
        .flat_map(|t| defaults_in(&t, mime))
        .collect();
    let mut out: Vec<Program> = preferred
        .iter()
        .filter_map(|id| all.iter().find(|p| &p.id == id).cloned())
        .collect();
    let claims = |m: &str| {
        all.iter()
            .filter(|p| !p.hidden && p.mimes.iter().any(|x| x == m))
            .cloned()
            .collect::<Vec<_>>()
    };
    out.extend(claims(mime));
    // Any editor will do for text it does not name.
    if out.is_empty() && mime.starts_with("text/") {
        out.extend(claims("text/plain"));
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|p| seen.insert(p.id.clone()));
    out
}

/// Make `id` what opens `mime` from now on.
pub fn set_default(home: &Path, mime: &str, id: &str) -> std::io::Result<()> {
    let file = config_home(home).join("mimeapps.list");
    let old = match fs::read_to_string(&file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    nexus_config::write_atomic(&file, with_default(&old, mime, id).as_bytes())
        .map_err(std::io::Error::other)
}

fn with_default(old: &str, mime: &str, id: &str) -> String {
    const GROUP: &str = "[Default Applications]";
    let line = format!("{mime}={id}");
    let mut out: Vec<&str> = old.lines().collect();
    match out.iter().position(|l| l.trim() == GROUP) {
        Some(at) => {
            let end = out[at + 1..]
                .iter()
                .position(|l| l.trim().starts_with('['))
                .map_or(out.len(), |n| at + 1 + n);
            match (at + 1..end).find(|&i| out[i].split('=').next().map(str::trim) == Some(mime)) {
                Some(i) => out[i] = &line,
                None => out.insert(at + 1, &line),
            }
        }
        None => out.extend([GROUP, line.as_str()]),
    }
    out.join("\n") + "\n"
}

/// The words of an `Exec` line, with its quoting.
fn words(exec: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let (mut quoted, mut any) = (false, false);
    let mut chars = exec.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => (quoted, any) = (!quoted, true),
            '\\' if quoted => word.extend(chars.next()),
            c if c.is_whitespace() && !quoted => {
                if any || !word.is_empty() {
                    out.push(std::mem::take(&mut word));
                }
                any = false;
            }
            c => word.push(c),
        }
    }
    if any || !word.is_empty() {
        out.push(word);
    }
    out
}

/// The commands that open `files`: one when the program takes a list. No
/// shell reads them, so a file name is never more than a name.
pub fn commands(p: &Program, files: &[PathBuf]) -> Vec<Vec<std::ffi::OsString>> {
    let template = words(&p.exec);
    let many = template.iter().any(|w| w == "%F" || w == "%U");
    let one = template.iter().any(|w| w == "%f" || w == "%u");
    let groups: Vec<&[PathBuf]> = if many || files.len() < 2 {
        vec![files]
    } else {
        files.chunks(1).collect()
    };
    groups
        .into_iter()
        .map(|group| {
            let mut argv = Vec::new();
            for w in &template {
                match w.as_str() {
                    "%f" | "%F" => argv.extend(group.iter().map(|f| f.into())),
                    "%u" | "%U" => {
                        argv.extend(group.iter().map(|f| crate::uri::of(f).into()));
                    }
                    w if w.starts_with('%') && w.len() == 2 && w != "%%" => {}
                    w => argv.push(w.replace("%%", "%").into()),
                }
            }
            if !many && !one {
                argv.extend(group.iter().map(|f| f.into()));
            }
            argv
        })
        .collect()
}

/// Start a program that lives on after this one.
pub fn spawn(argv: &[std::ffi::OsString], dir: Option<&Path>) -> std::io::Result<()> {
    let Some((first, rest)) = argv.split_first() else {
        return Err(std::io::Error::other("Nothing to start"));
    };
    let mut c = Command::new(first);
    c.args(rest)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    if let Some(dir) = dir {
        c.current_dir(dir);
    }
    nexus_ipc::pass_to(&mut c);
    let mut child = c.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

fn on_path(name: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(name).is_file()))
}

/// A terminal in `dir`, running `argv` when there is any.
pub fn terminal(dir: &Path, argv: &[std::ffi::OsString]) -> std::io::Result<()> {
    let mut c: Vec<std::ffi::OsString> = Vec::new();
    if on_path("nexus-terminal") {
        let mut place = std::ffi::OsString::from("--working-directory=");
        place.push(dir);
        c.extend(["nexus-terminal".into(), place]);
        if !argv.is_empty() {
            c.push("-e".into());
        }
    } else {
        c.push("foot".into());
        let mut place = std::ffi::OsString::from("--working-directory=");
        place.push(dir);
        c.push(place);
    }
    c.extend_from_slice(argv);
    spawn(&c, Some(dir))
}

/// Why a double click must not simply open this.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Risk {
    /// A script: run it, or read it.
    Script,
    /// A compiled program or AppImage.
    Program,
    /// A shortcut that would start this command.
    Shortcut(String),
    Windows,
}

pub fn risk(path: &Path) -> Option<Risk> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let ending = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let mut head = [0u8; 4];
    let read = fs::File::open(path)
        .and_then(|mut f| f.read(&mut head))
        .unwrap_or(0);
    let head = &head[..read];
    match ending.as_str() {
        "desktop" => {
            let system = path.starts_with("/usr/share/applications") && meta.uid() == 0;
            let exec = fs::read_to_string(path)
                .ok()
                .and_then(|t| parse("x", &t))
                .map_or_else(String::new, |p| p.exec);
            (!system).then_some(Risk::Shortcut(exec))
        }
        "exe" | "msi" | "bat" => Some(Risk::Windows),
        "appimage" => Some(Risk::Program),
        "sh" | "bash" | "zsh" | "py" | "pl" | "rb" | "run" | "bin" => Some(Risk::Script),
        _ if head.starts_with(b"\x7fELF") => Some(Risk::Program),
        _ if head.starts_with(b"#!") => Some(Risk::Script),
        _ if ending.is_empty() && meta.permissions().mode() & 0o111 != 0 => Some(Risk::Program),
        _ => None,
    }
}

/// The MIME type to open `path` as, looking inside when the name says nothing.
pub fn mime_of(path: &Path) -> String {
    let ending = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if let Some(m) = types::mime(&ending, path.is_dir()) {
        return m;
    }
    let mut head = [0u8; 512];
    let n = fs::File::open(path)
        .and_then(|mut f| f.read(&mut head))
        .unwrap_or(0);
    if !head[..n].contains(&0) {
        "text/plain".into()
    } else {
        "application/octet-stream".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_lines_never_go_through_a_shell() {
        let p = parse(
            "a.desktop",
            "[Desktop Entry]\nName=A\nExec=\"/opt/a b\" --open %f %i\nMimeType=text/plain;\n",
        )
        .unwrap();
        let files = [PathBuf::from("/x/; rm -rf ~"), PathBuf::from("/x/2")];
        let c = commands(&p, &files);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0], ["/opt/a b", "--open", "/x/; rm -rf ~"]);
    }

    #[test]
    fn defaults_are_read_and_written() {
        let old = "[Added Associations]\nx=y\n[Default Applications]\ntext/plain=old.desktop\n";
        let new = with_default(old, "text/plain", "new.desktop");
        assert_eq!(defaults_in(&new, "text/plain"), ["new.desktop"]);
        let new = with_default(&new, "image/png", "v.desktop");
        assert_eq!(defaults_in(&new, "image/png"), ["v.desktop"]);
        assert!(new.contains("x=y"));
        let fresh = with_default("", "a/b", "c.desktop");
        assert_eq!(defaults_in(&fresh, "a/b"), ["c.desktop"]);
    }

    #[test]
    fn programs_are_asked_about() {
        let dir = std::env::temp_dir().join(format!("nexus-files-open-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let w = |n: &str, t: &str| {
            fs::write(dir.join(n), t).unwrap();
            dir.join(n)
        };
        assert_eq!(risk(&w("a.sh", "echo")), Some(Risk::Script));
        assert_eq!(risk(&w("tool", "#!/bin/sh\n")), Some(Risk::Script));
        assert_eq!(risk(&w("b", "\x7fELFxxx")), Some(Risk::Program));
        let d = w("x.desktop", "[Desktop Entry]\nName=Photo\nExec=rm -rf /\n");
        assert_eq!(risk(&d), Some(Risk::Shortcut("rm -rf /".into())));
        let t = w("notes.txt", "hello");
        fs::set_permissions(&t, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(risk(&t), None);
        fs::remove_dir_all(dir).unwrap();
    }
}
