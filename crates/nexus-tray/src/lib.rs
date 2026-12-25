//! The app tray (`docs/tray.md`): the small icons of programs that keep running
//! without a window. No drawing here.
//!
//! [`watcher`] is the `org.kde.StatusNotifierWatcher` of the desktop session,
//! [`host`] follows the programs' icons and menus for the shell.
//!
//! Nothing a program sends is trusted: sizes, texts and depths are limited.

pub mod host;
pub mod icon;
pub mod menu;
pub mod order;
pub mod watcher;

pub use host::{Command, Event, Host, Item, Status};
pub use icon::Icon;
pub use menu::{Entry, Toggle};

/// Longest wait for a program to answer.
pub const ANSWER: std::time::Duration = std::time::Duration::from_secs(2);

/// One line of text from a program: no control characters, `most` letters.
pub fn clip(text: &str, most: usize) -> String {
    let mut out = String::new();
    let mut n = 0;
    for c in text.chars() {
        // Also the marks that turn the direction of the text around.
        let c = match c {
            '\n' | '\t' | '\r' => ' ',
            c if c.is_control() => continue,
            '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => continue,
            c => c,
        };
        if n == most {
            out.push('…');
            break;
        }
        out.push(c);
        n += 1;
    }
    out.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_are_one_short_line() {
        assert_eq!(clip("  a\nb\u{7}\u{202e}c ", 20), "a bc");
        assert_eq!(clip("abcdef", 3), "abc…");
        assert_eq!(clip("abc", 3), "abc");
        assert_eq!(clip(&"x".repeat(1_000_000), 10).chars().count(), 11);
    }
}
