//! NexusOS Terminal engine (`zsh` by default, fast scrollback, history & tab completion).

pub const DEFAULT_SHELL: &str = "/usr/bin/zsh";

/// Generates a lightweight, fast `.zshrc` tuned for NexusOS (no bloated plugin framework).
pub fn default_zshrc() -> &'static str {
    r#"# NexusOS default zsh configuration (fast & minimal)
export SHELL="/usr/bin/zsh"
export EDITOR="nexus-notes"
HISTFILE="$HOME/.zsh_history"
HISTSIZE=10000
SAVEHIST=10000
setopt HIST_IGNORE_DUPS SHARE_HISTORY AUTO_CD CORRECT

PROMPT='%F{cyan}%n@nexus%f:%F{blue}%~%f%# '
alias ll='ls -lah --color=auto'
alias grep='grep --color=auto'
alias files='nexus-files'
alias calc='nexus-calc'

autoload -Uz compinit && compinit -C
[[ -r /usr/share/zsh-autosuggestions/zsh-autosuggestions.zsh ]] && source /usr/share/zsh-autosuggestions/zsh-autosuggestions.zsh
[[ -r /usr/share/zsh-syntax-highlighting/zsh-syntax-highlighting.zsh ]] && source /usr/share/zsh-syntax-highlighting/zsh-syntax-highlighting.zsh
"#
}

#[derive(Debug, Clone)]
pub struct TerminalBuffer {
    pub shell: String,
    pub max_scrollback: usize,
    pub lines: Vec<String>,
    pub history: Vec<String>,
    hist_cursor: Option<usize>,
}

impl Default for TerminalBuffer {
    fn default() -> Self {
        Self {
            shell: DEFAULT_SHELL.into(),
            max_scrollback: 5000,
            lines: Vec::new(),
            history: Vec::new(),
            hist_cursor: None,
        }
    }
}

impl TerminalBuffer {
    pub fn push_line(&mut self, line: impl Into<String>) {
        self.lines.push(line.into());
        if self.lines.len() > self.max_scrollback {
            let overflow = self.lines.len() - self.max_scrollback;
            self.lines.drain(0..overflow);
        }
    }

    pub fn record_command(&mut self, cmd: &str) {
        let trimmed = cmd.trim();
        if trimmed.is_empty() {
            return;
        }
        if self.history.last().map(String::as_str) != Some(trimmed) {
            self.history.push(trimmed.to_string());
        }
        self.hist_cursor = None;
    }

    pub fn history_prev(&mut self) -> Option<&str> {
        if self.history.is_empty() {
            return None;
        }
        let idx = match self.hist_cursor {
            None => self.history.len() - 1,
            Some(i) => i.saturating_sub(1),
        };
        self.hist_cursor = Some(idx);
        self.history.get(idx).map(String::as_str)
    }

    pub fn history_next(&mut self) -> Option<&str> {
        let idx = self.hist_cursor?;
        if idx + 1 >= self.history.len() {
            self.hist_cursor = None;
            return None;
        }
        self.hist_cursor = Some(idx + 1);
        self.history.get(idx + 1).map(String::as_str)
    }

    pub fn clear(&mut self) {
        self.lines.clear();
    }
}

/// Returns candidate completions matching `prefix` from a list of commands/paths.
pub fn complete_prefix<'a>(prefix: &str, candidates: &'a [&str]) -> Vec<&'a str> {
    let mut hits: Vec<&str> = candidates
        .iter()
        .copied()
        .filter(|c| c.starts_with(prefix))
        .collect();
    hits.sort_unstable();
    hits
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)] // reads better step by step
mod tests {
    use super::*;

    #[test]
    fn default_shell_is_zsh_and_config_is_clean() {
        let tb = TerminalBuffer::default();
        assert_eq!(tb.shell, "/usr/bin/zsh");
        let rc = default_zshrc();
        assert!(rc.contains("HIST_IGNORE_DUPS"));
        assert!(rc.contains("zsh-autosuggestions"));
        assert!(rc.contains("zsh-syntax-highlighting"));
    }

    #[test]
    fn scrollback_caps_and_history_dedups() {
        let mut tb = TerminalBuffer::default();
        tb.max_scrollback = 3;
        for i in 0..6 {
            tb.push_line(format!("line {i}"));
        }
        assert_eq!(tb.lines, vec!["line 3", "line 4", "line 5"]);

        tb.record_command("ls");
        tb.record_command("ls"); // duplicate skipped
        tb.record_command("cd /tmp");
        assert_eq!(tb.history.len(), 2);
        assert_eq!(tb.history_prev(), Some("cd /tmp"));
        assert_eq!(tb.history_prev(), Some("ls"));
        assert_eq!(tb.history_next(), Some("cd /tmp"));
        assert_eq!(tb.history_next(), None);
    }

    #[test]
    fn tab_completion_filters_and_sorts() {
        let cmds = ["cargo", "cat", "cd", "clear", "ls"];
        assert_eq!(complete_prefix("ca", &cmds), vec!["cargo", "cat"]);
        assert!(complete_prefix("zz", &cmds).is_empty());
        assert_eq!(complete_prefix("", &cmds).len(), 5);
    }

    #[test]
    fn empty_history_and_clear_edge_cases() {
        let mut tb = TerminalBuffer::default();
        assert_eq!(tb.history_prev(), None);
        assert_eq!(tb.history_next(), None);
        tb.record_command("   \t  ");
        assert!(tb.history.is_empty());
        tb.push_line("hello");
        tb.clear();
        assert!(tb.lines.is_empty());
    }
}
