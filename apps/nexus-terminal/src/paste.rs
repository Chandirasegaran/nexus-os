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
    fn warnings() {
        assert_eq!(warning("ls -l"), None);
        assert_eq!(warning("echo sudoku"), None);
        assert_eq!(warning("sudo apt update"), Some(Warning::Sudo));
        assert_eq!(warning("a\nb"), Some(Warning::MultiLine));
        assert_eq!(warning("ls\n"), Some(Warning::MultiLine));
        assert_eq!(warning("cd /x && sudo rm y\n"), Some(Warning::Sudo));
    }
}
