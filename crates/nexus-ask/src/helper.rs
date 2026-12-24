//! `polkit-agent-helper-1`, the root program of polkit that asks PAM and tells
//! polkit the answer. The password goes to it and nowhere else.

use nexus_auth::secret::Secret;
use std::{
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
    path::Path,
    process::{Command, Stdio},
    sync::mpsc,
    time::Duration,
};

const HELPER: &str = "/usr/lib/polkit-1/polkit-agent-helper-1";
/// Where newer polkit offers the helper without a setuid program.
const SOCKET: &str = "/run/polkit/agent-helper.socket";
const LIMIT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// polkit has been told.
    Yes,
    No(String),
}

fn failed() -> Outcome {
    Outcome::No("Wrong password".into())
}

/// Follow the helper's lines, answering its first hidden prompt.
pub fn converse(input: impl Read, mut output: impl Write, password: &Secret) -> Outcome {
    let mut said = None;
    let mut answered = false;
    for line in BufReader::new(input.take(16_384)).lines() {
        let Ok(line) = line else { break };
        if line == "SUCCESS" {
            return Outcome::Yes;
        }
        if line == "FAILURE" {
            return said.map_or_else(failed, Outcome::No);
        }
        if line.starts_with("PAM_PROMPT_ECHO_OFF") && !answered {
            answered = true;
            let sent = output
                .write_all(password.as_bytes())
                .and_then(|()| output.write_all(b"\n"))
                .and_then(|()| output.flush());
            if sent.is_err() {
                break;
            }
        } else if line.starts_with("PAM_PROMPT") {
            // A second question: not something one password box can answer.
            return Outcome::No("This account needs more than a password here".into());
        } else if let Some(text) = line.strip_prefix("PAM_ERROR_MSG ") {
            said = Some(text.replace("\\n", " "));
        }
    }
    failed()
}

/// Check `password` for `user` against the request named by `cookie`.
pub fn run(user: &str, cookie: &str, password: &Secret) -> Outcome {
    if password.is_empty() || user.contains('\n') || cookie.contains('\n') {
        return failed();
    }
    if Path::new(SOCKET).exists() {
        let Ok(mut stream) = UnixStream::connect(SOCKET) else {
            return failed();
        };
        let _ = stream.set_read_timeout(Some(LIMIT));
        if write!(stream, "{user}\n{cookie}\n").is_err() {
            return failed();
        }
        let Ok(writer) = stream.try_clone() else {
            return failed();
        };
        return converse(stream, writer, password);
    }
    let child = Command::new(HELPER)
        .arg(user)
        .env_remove("WAYLAND_SOCKET")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn();
    let Ok(mut child) = child else {
        return Outcome::No("The password cannot be checked on this computer".into());
    };
    let (Some(mut input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        return failed();
    };
    // A helper that hangs is ended.
    let id = child.id() as libc::pid_t;
    let (done, finished) = mpsc::channel::<()>();
    let watchdog = std::thread::spawn(move || {
        if finished.recv_timeout(LIMIT) == Err(mpsc::RecvTimeoutError::Timeout) {
            // SAFETY: a plain signal to our own child, not yet waited for.
            unsafe { libc::kill(id, libc::SIGKILL) };
        }
    });
    let outcome = if writeln!(input, "{cookie}").is_ok() {
        converse(output, input, password)
    } else {
        failed()
    };
    drop(done);
    let _ = watchdog.join();
    let _ = child.wait();
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(lines: &str) -> (Outcome, Vec<u8>) {
        let mut password = Secret::default();
        password.push("pw");
        let mut sent = Vec::new();
        (converse(lines.as_bytes(), &mut sent, &password), sent)
    }

    #[test]
    fn only_success_counts() {
        assert_eq!(
            with("PAM_PROMPT_ECHO_OFF Password: \nSUCCESS\n"),
            (Outcome::Yes, b"pw\n".to_vec())
        );
        for no in [
            "",
            "FAILURE\n",
            "success\n",
            "SUCCESS and more\n",
            "rubbish\n",
        ] {
            assert!(matches!(with(no).0, Outcome::No(_)), "{no:?}");
        }
        let (outcome, sent) = with("PAM_PROMPT_ECHO_OFF a\nPAM_PROMPT_ECHO_OFF b\nSUCCESS\n");
        assert!(matches!(outcome, Outcome::No(_)));
        assert_eq!(sent, b"pw\n", "sent once");
        assert_eq!(
            with("PAM_ERROR_MSG Account locked\nFAILURE\n").0,
            Outcome::No("Account locked".into())
        );
    }
}
