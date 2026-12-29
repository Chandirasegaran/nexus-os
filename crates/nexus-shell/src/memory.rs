//! What the shell says when memory is almost full. When that is, and everything
//! about the programs, is `nexus-memory`; `docs/low-memory.md`.

use crate::ext::{self, Ext};
use nexus_memory::{Files, Usage, Watcher};

/// The notices' ids. Below those of the shell's other messages.
pub const WARNING_NOTE: u32 = u32::MAX / 2 - 1;

pub const PAUSED_NOTE: u32 = u32::MAX / 2 - 2;

pub const PAUSED_TITLE: &str = "Memory is full";
pub const WARNING_TITLE: &str = "Memory is almost full";
/// Apps below this are not worth naming.
const WORTH: u64 = 100 << 20;
/// A name is a name, not a place to write a letter.
const LONGEST: usize = 40;

/// Start looking. Without it everything else still works.
pub fn watch() -> Option<Watcher> {
    Watcher::start(Files::from_env(), |event| ext::send(Ext::Memory(event)))
        .inspect_err(|err| eprintln!("nexus-shell: no warning when memory runs out: {err}"))
        .ok()
}

/// Without control and direction characters, and short.
pub fn clean(name: &str) -> String {
    let kept: String = name
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}' | '\u{fffd}')
        })
        .collect();
    let kept = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    let kept = match kept.char_indices().nth(LONGEST) {
        Some((end, _)) => format!("{}…", kept[..end].trim_end()),
        None => kept,
    };
    if kept.is_empty() {
        "A program".into()
    } else {
        kept
    }
}

fn size(bytes: u64) -> String {
    if bytes >= 1000 << 20 {
        format!("{:.1} GB", bytes as f64 / f64::from(1 << 30))
    } else {
        format!("{} MB", bytes >> 20)
    }
}

/// The text of the warning: the two that take the most, and what to do.
pub fn warning(usage: &[Usage], name: impl Fn(&str) -> String) -> String {
    let named: Vec<String> = usage
        .iter()
        .filter(|u| u.bytes >= WORTH)
        .take(2)
        .map(|u| (clean(&name(&u.app_id)), size(u.bytes)))
        .enumerate()
        .map(|(i, (name, size))| {
            if i == 0 {
                format!("{name} uses {size}")
            } else {
                format!("{name} {size}")
            }
        })
        .collect();
    let advice = "Save your work and close what you do not need.";
    if named.is_empty() {
        advice.into()
    } else {
        format!("{}. {advice}", named.join(", "))
    }
}

/// The question about a paused program: `app` whose window it is, `command`
/// when it is something running in a terminal.
pub fn paused(app: &str, command: Option<&str>) -> String {
    let what = match command {
        Some(command) => format!("{} in {app}", clean(command)),
        None => app.to_owned(),
    };
    format!("{what} is paused, because memory is full. Nothing in it is lost.")
}

/// The buttons under it. A command in a terminal has no window of its own to
/// close: there the person chooses what else to close, or lets it go on.
pub fn answers(command: bool) -> Vec<(String, String)> {
    let second = if command {
        ("choose", "Choose what to close")
    } else {
        ("close", "Close")
    };
    [("continue", "Continue"), second]
        .map(|(key, label)| (key.to_owned(), label.to_owned()))
        .to_vec()
}

/// The text after the kernel ended a program.
pub fn ended(name: Option<&str>) -> String {
    let what = name.unwrap_or("A program, or a part of one,");
    format!("{what} was closed by the system, because memory ran out.")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(app_id: &str, mb: u64) -> Usage {
        Usage {
            app_id: app_id.into(),
            bytes: mb << 20,
        }
    }

    #[test]
    fn the_warning_names_who_takes_the_most() {
        let name = |id: &str| {
            if id == "ff" {
                "Firefox".into()
            } else {
                id.to_owned()
            }
        };
        assert_eq!(
            warning(
                &[usage("ff", 3174), usage("Photos", 1229), usage("Mail", 900)],
                name
            ),
            "Firefox uses 3.1 GB, Photos 1.2 GB. Save your work and close what you do not need."
        );
        assert_eq!(
            warning(&[usage("ff", 700), usage("tiny", 20)], name),
            "Firefox uses 700 MB. Save your work and close what you do not need."
        );
        assert_eq!(
            warning(&[], name),
            "Save your work and close what you do not need."
        );
    }

    #[test]
    fn the_words_about_a_paused_program() {
        assert_eq!(
            paused("Firefox", None),
            "Firefox is paused, because memory is full. Nothing in it is lost."
        );
        assert_eq!(
            paused("Terminal", Some("python3")),
            "python3 in Terminal is paused, because memory is full. Nothing in it is lost."
        );
        assert_eq!(
            ended(Some("Firefox")),
            "Firefox was closed by the system, because memory ran out."
        );
    }

    #[test]
    fn a_name_cannot_say_more_than_a_name() {
        let long = clean("x\u{202e}\u{7}evil  name that goes on and on and on and on");
        assert_eq!(long, "xevil name that goes on and on and on an…");
        assert_eq!(clean(&"é".repeat(100)).chars().count(), LONGEST + 1);
        assert_eq!(clean("\u{200b} "), "A program");
    }
}
