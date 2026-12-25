//! What happens to text on its way from the clipboard to the program.

/// Why a paste needs a yes first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Warning {
    /// More than one line: each would run at once in a plain shell.
    MultiLine,
    /// Asks for administrator rights.
    Sudo,
}

/// Remove control characters (keeping tab and newline) and turn every line
/// ending into the carriage return that Enter sends.
pub fn sanitize(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|&c| c == '\n' || c == '\t' || !c.is_control())
        .collect()
}

pub fn warning(text: &str) -> Option<Warning> {
    let text = sanitize(text);
    let sudo = text.lines().any(|l| {
        l.split(|c: char| c.is_whitespace() || ";&|()".contains(c))
            .any(|w| matches!(w, "sudo" | "doas" | "pkexec" | "su"))
    });
    if sudo && text.contains('\n') {
        Some(Warning::Sudo)
    } else if text.contains('\n') {
        Some(Warning::MultiLine)
    } else if sudo {
        Some(Warning::Sudo)
    } else {
        None
    }
}

/// The bytes to write. With bracketed paste the program knows this is pasted
/// text and will not run it line by line.
pub fn encode(text: &str, bracketed: bool) -> Vec<u8> {
    let text = sanitize(text);
    if bracketed {
        // No escape survives `sanitize`, so the closing mark cannot be forged.
        format!("\x1b[200~{text}\x1b[201~").into_bytes()
    } else {
        text.replace('\n', "\r").into_bytes()
    }
}

/// Files or links dropped on the terminal, as words for the shell. Nothing in a
/// name can end the quotes, and a line break in it cannot run anything.
pub fn dropped(uris: &[u8]) -> String {
    let mut out = String::new();
    for line in uris.split(|&b| b == b'\n' || b == b'\r' || b == 0) {
        if line.is_empty() || line.starts_with(b"#") {
            continue;
        }
        let word = match line.strip_prefix(b"file://") {
            Some(rest) => {
                let rest = rest.strip_prefix(b"localhost").unwrap_or(rest);
                if rest.first() != Some(&b'/') {
                    continue;
                }
                let path: Vec<u8> = percent_encoding::percent_decode(rest).collect();
                String::from_utf8_lossy(&path).into_owned()
            }
            None => String::from_utf8_lossy(line).into_owned(),
        };
        out.push_str(&quoted(&word));
    }
    out
}

/// One word for the shell, with a space after it.
pub fn quoted(word: &str) -> String {
    let word: String = word
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    format!("'{}' ", word.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_are_stripped_and_brackets_cannot_be_escaped() {
        let evil = "ls\x1b[201~\x03rm -rf /\x1b[200~\u{9b}";
        assert_eq!(sanitize(evil), "ls[201~rm -rf /[200~");
        let sent = encode(evil, true);
        assert_eq!(sent.iter().filter(|&&b| b == 0x1b).count(), 2);
        assert_eq!(encode("a\r\nb", false), b"a\rb");
    }

    #[test]
    fn dropped_files_become_quoted_words() {
        let list = b"# note\r\nfile:///home/a/My%20file.txt\r\nfile://localhost/b\r\nfile://other/c\r\n";
        assert_eq!(dropped(list), "'/home/a/My file.txt' '/b' ");
        assert_eq!(dropped(b"file:///it%27s%3B%20rm"), r"'/it'\''s; rm' ");
        assert_eq!(dropped(b"file:///a%0Arm%20-rf%1b%00"), "'/a rm -rf  ' ");
        assert_eq!(dropped(b"https://example.org/?a=1&b=2"), "'https://example.org/?a=1&b=2' ");
        assert_eq!(dropped(b""), "");
    }

    #[test]
    fn warnings() {
        assert_eq!(warning("ls -l"), None);
        assert_eq!(warning("echo sudoku"), None);
        assert_eq!(warning("sudo apt update"), Some(Warning::Sudo));
        assert_eq!(warning("a\nb"), Some(Warning::MultiLine));
        assert_eq!(warning("ls\n"), Some(Warning::MultiLine));
        assert_eq!(warning("cd /x && sudo rm y\n"), Some(Warning::Sudo));
    }
}
