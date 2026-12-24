//! `polkit-agent-helper-1`, the root program of polkit that asks PAM and tells
//! polkit the answer. The password goes to it and nowhere else.
//!
//! The fingerprint reader is a second conversation for the same request, opened
//! with an empty answer (see `/etc/pam.d/polkit-1`). The first yes wins.

use nexus_auth::secret::Secret;
use std::{
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
    path::Path,
    process::{Command, Stdio},
    sync::{Arc, Mutex, mpsc},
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

/// polkit does not say what was wrong.
pub const WRONG: &str = "Wrong password";

fn failed() -> Outcome {
    Outcome::No(WRONG.into())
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

/// What the reader does, for the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Finger {
    /// It waits for a finger.
    Ready,
    Missed,
    /// polkit has been told.
    Yes,
    /// Nobody came in time: ask again while the window is open.
    Again,
    /// Three misses, no reader, or no finger enrolled.
    Over,
}

/// The helper that waits for a finger, so that it can be ended.
#[derive(Debug, Clone, Default)]
pub struct Waiting(Arc<Mutex<(bool, Option<libc::pid_t>)>>);

impl Waiting {
    /// End it and start no other. The reader is free again; where the helper
    /// may not be signalled it gives up by itself within ten seconds.
    pub fn end(&self) {
        if let Ok(mut state) = self.0.lock() {
            state.0 = true;
            if let Some(id) = state.1 {
                // SAFETY: a plain signal to our own child. The id is taken out
                // under this lock before the child is waited for.
                unsafe { libc::kill(id, libc::SIGTERM) };
            }
        }
    }
}

/// Follow the lines of a helper that asks the reader.
fn listen(input: impl Read, mut output: impl Write, mut heard: impl FnMut(Finger)) -> Finger {
    let (mut opened, mut timeout) = (false, false);
    for line in BufReader::new(input.take(16_384)).lines() {
        let Ok(line) = line else { break };
        if line == "SUCCESS" {
            return Finger::Yes;
        }
        if line == "FAILURE" {
            break;
        }
        if line.starts_with("PAM_PROMPT_ECHO_OFF") && !opened {
            opened = true;
            if output
                .write_all(b"\n")
                .and_then(|()| output.flush())
                .is_err()
            {
                break;
            }
        } else if line.starts_with("PAM_PROMPT") {
            // Not the reader: a password is wanted, which this never answers.
            return Finger::Over;
        } else if line.contains("timed out") {
            timeout = true;
        } else if line.starts_with("PAM_ERROR_MSG") {
            heard(Finger::Missed);
        } else if line.starts_with("PAM_TEXT_INFO") {
            heard(Finger::Ready);
        }
    }
    if timeout { Finger::Again } else { Finger::Over }
}

/// Wait for a finger of `user` for the request named by `cookie`.
pub fn finger(user: &str, cookie: &str, waiting: &Waiting, heard: impl FnMut(Finger)) -> Finger {
    if user.contains('\n') || cookie.contains('\n') {
        return Finger::Over;
    }
    let mut child = {
        let Ok(mut state) = waiting.0.lock() else {
            return Finger::Over;
        };
        if state.0 {
            return Finger::Over;
        }
        let child = Command::new(HELPER)
            .arg(user)
            .env_remove("WAYLAND_SOCKET")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn();
        let Ok(child) = child else {
            return Finger::Over;
        };
        state.1 = Some(child.id() as libc::pid_t);
        child
    };
    let said = match (child.stdin.take(), child.stdout.take()) {
        (Some(mut input), Some(output)) => match writeln!(input, "{cookie}") {
            Ok(()) => listen(output, input, heard),
            Err(_) => Finger::Over,
        },
        _ => Finger::Over,
    };
    if let Ok(mut state) = waiting.0.lock() {
        state.1 = None;
    }
    // One that asked for a password still waits for it.
    if said != Finger::Yes {
        let _ = child.kill();
    }
    let _ = child.wait();
    said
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
    fn the_reader_is_asked_with_an_empty_answer_only() {
        let hear = |lines: &str| {
            let (mut sent, mut heard) = (Vec::new(), Vec::new());
            let end = listen(lines.as_bytes(), &mut sent, |f| heard.push(f));
            (end, sent, heard)
        };
        let ask = "PAM_PROMPT_ECHO_OFF Password: \n";
        let place = "PAM_TEXT_INFO Place your finger on the reader\n";
        let miss = "PAM_ERROR_MSG Failed to match fingerprint\n";
        assert_eq!(
            hear(&format!("{ask}{place}{miss}{place}SUCCESS\n")),
            (
                Finger::Yes,
                b"\n".to_vec(),
                vec![Finger::Ready, Finger::Missed, Finger::Ready]
            )
        );
        // No reader: the usual password question comes. It gets no answer.
        assert_eq!(hear(&format!("{ask}{ask}SUCCESS\n")).0, Finger::Over);
        assert_eq!(hear(&format!("{ask}{ask}")).1, b"\n");
        let late = format!("{ask}{place}PAM_TEXT_INFO Verification timed out\nFAILURE\n");
        assert_eq!(hear(&late).0, Finger::Again);
        for no in ["", "FAILURE\n", "SUCCESS and more\n", "success\n"] {
            assert_eq!(hear(no).0, Finger::Over, "{no:?}");
        }
        let gone = Waiting::default();
        gone.end();
        assert_eq!(finger("a", "c", &gone, |_| {}), Finger::Over);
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
