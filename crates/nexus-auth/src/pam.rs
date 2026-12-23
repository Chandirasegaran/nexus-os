//! PAM, in a child process: a module that hangs or crashes costs that child,
//! not the screen. The program that asks starts itself again with
//! [`HELPER_FLAG`], sends the password down a pipe and reads one line back.
//! Only the exact success line with a clean exit counts as yes.

use crate::secret::Secret;
use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
    sync::mpsc,
    time::Duration,
};

pub const HELPER_FLAG: &str = "--pam-helper";
const YES: &str = "NEXUS-PAM YES\n";
const EXPIRED: &str = "NEXUS-PAM EXPIRED\n";
const NO: &str = "NEXUS-PAM NO\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Yes,
    /// The password is right but has to be changed.
    Expired,
    No,
}

/// Ask PAM, through `program` run as the helper for `service`.
pub fn check(
    program: &Path,
    service: &str,
    user: &str,
    password: &Secret,
    limit: Duration,
) -> Answer {
    let mut command = Command::new(program);
    command.args([HELPER_FLAG, service, user]);
    ask(command, password.as_bytes(), limit)
}

fn ask(mut command: Command, password: &[u8], limit: Duration) -> Answer {
    let child = command
        .env_remove("WAYLAND_SOCKET")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn();
    let Ok(mut child) = child else {
        return Answer::No;
    };
    if let Some(mut stdin) = child.stdin.take() {
        // A child that does not read gets nothing; its answer decides.
        let _ = stdin.write_all(password);
    }
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Answer::No;
    };
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        let ok = stdout.take(64).read_to_string(&mut text).is_ok();
        let _ = send.send(ok.then_some(text));
    });
    let text = receive.recv_timeout(limit).ok().flatten();
    if text.is_none() {
        let _ = child.kill();
    }
    // End of output is not the end of the child: give it a moment, no more.
    let mut status = None;
    for _ in 0..200 {
        match child.try_wait() {
            Ok(Some(s)) => {
                status = Some(s);
                break;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => break,
        }
    }
    if status.is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    if !status.is_some_and(|s| s.success()) {
        return Answer::No;
    }
    match text.as_deref() {
        Some(YES) => Answer::Yes,
        Some(EXPIRED) => Answer::Expired,
        _ => Answer::No,
    }
}

/// If this process was started as the helper, do that and exit. Call first
/// thing in `main`.
pub fn serve_if_helper() {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some(HELPER_FLAG) {
        return;
    }
    crate::private_memory();
    let (Some(service), Some(user)) = (args.next(), args.next()) else {
        std::process::exit(2);
    };
    let mut password = Secret::default();
    // Read straight into the locked buffer, past std's own buffering.
    // SAFETY: the pointer and length are those of the slice.
    let complete = password
        .read_from(|buf| unsafe { libc::read(0, buf.as_mut_ptr().cast(), buf.len()) });
    let answer = if complete {
        authenticate(&service, &user, &password)
    } else {
        Answer::No
    };
    drop(password);
    print!(
        "{}",
        match answer {
            Answer::Yes => YES,
            Answer::Expired => EXPIRED,
            Answer::No => NO,
        }
    );
    let _ = std::io::stdout().flush();
    std::process::exit(0);
}

#[repr(C)]
struct Message {
    style: c_int,
    text: *const c_char,
}

#[repr(C)]
struct Response {
    text: *mut c_char,
    code: c_int,
}

#[repr(C)]
struct Conversation {
    call: extern "C" fn(c_int, *mut *const Message, *mut *mut Response, *mut c_void) -> c_int,
    data: *mut c_void,
}

const SUCCESS: c_int = 0;
const BUF_ERR: c_int = 5;
const NEW_AUTHTOK_REQD: c_int = 12;
const CONV_ERR: c_int = 19;
const PROMPT_ECHO_OFF: c_int = 1;
const ERROR_MSG: c_int = 3;
const TEXT_INFO: c_int = 4;
const DISALLOW_NULL_AUTHTOK: c_int = 1;

#[link(name = "pam")]
unsafe extern "C" {
    fn pam_start(
        service: *const c_char,
        user: *const c_char,
        conversation: *const Conversation,
        handle: *mut *mut c_void,
    ) -> c_int;
    fn pam_authenticate(handle: *mut c_void, flags: c_int) -> c_int;
    fn pam_acct_mgmt(handle: *mut c_void, flags: c_int) -> c_int;
    fn pam_end(handle: *mut c_void, status: c_int) -> c_int;
}

/// Answers the hidden prompt with the password, and nothing else.
extern "C" fn converse(
    count: c_int,
    messages: *mut *const Message,
    responses: *mut *mut Response,
    data: *mut c_void,
) -> c_int {
    if !(1..=32).contains(&count) {
        return CONV_ERR;
    }
    let count = count as usize;
    // SAFETY: PAM passes `count` messages; the replies are allocated with
    // calloc because PAM frees them; `data` is the `Secret` of `authenticate`.
    unsafe {
        let replies = libc::calloc(count, size_of::<Response>()).cast::<Response>();
        if replies.is_null() {
            return BUF_ERR;
        }
        let password = &*data.cast::<Secret>();
        for i in 0..count {
            match (**messages.add(i)).style {
                PROMPT_ECHO_OFF => {
                    let bytes = password.as_bytes();
                    let copy = libc::calloc(bytes.len() + 1, 1).cast::<u8>();
                    if copy.is_null() {
                        return BUF_ERR;
                    }
                    std::ptr::copy_nonoverlapping(bytes.as_ptr(), copy, bytes.len());
                    (*replies.add(i)).text = copy.cast();
                }
                ERROR_MSG | TEXT_INFO => {}
                // Anything else wants something a password box cannot give.
                _ => return CONV_ERR,
            }
        }
        *responses = replies;
    }
    SUCCESS
}

fn authenticate(service: &str, user: &str, password: &Secret) -> Answer {
    let (Ok(service), Ok(user)) = (CString::new(service), CString::new(user)) else {
        return Answer::No;
    };
    // A NUL would silently shorten the password.
    if password.is_empty() || password.as_bytes().contains(&0) {
        return Answer::No;
    }
    let conversation = Conversation {
        call: converse,
        data: std::ptr::from_ref(password).cast_mut().cast(),
    };
    let mut handle = std::ptr::null_mut();
    // SAFETY: the strings and the conversation outlive the handle.
    unsafe {
        let start = pam_start(
            CStr::as_ptr(&service),
            CStr::as_ptr(&user),
            &conversation,
            &mut handle,
        );
        if start != SUCCESS || handle.is_null() {
            return Answer::No;
        }
        let mut status = pam_authenticate(handle, DISALLOW_NULL_AUTHTOK);
        let mut answer = Answer::No;
        if status == SUCCESS {
            status = pam_acct_mgmt(handle, DISALLOW_NULL_AUTHTOK);
            answer = match status {
                SUCCESS => Answer::Yes,
                NEW_AUTHTOK_REQD => Answer::Expired,
                _ => Answer::No,
            };
        }
        pam_end(handle, status);
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake(script: &str, limit_ms: u64) -> Answer {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        ask(command, b"secret", Duration::from_millis(limit_ms))
    }

    #[test]
    fn only_the_exact_line_and_a_clean_exit_mean_yes() {
        assert_eq!(fake("cat >/dev/null; echo 'NEXUS-PAM YES'", 2000), Answer::Yes);
        assert_eq!(fake("echo 'NEXUS-PAM EXPIRED'", 2000), Answer::Expired);
        for no in [
            "exit 0",
            "cat",
            "echo 'NEXUS-PAM NO'",
            "echo 'NEXUS-PAM YES'; exit 1",
            "echo 'NEXUS-PAM YES'; kill -SEGV $$",
            "echo 'NEXUS-PAM YES and more'",
            "printf 'NEXUS-PAM YES'",
            "echo junk; echo 'NEXUS-PAM YES'",
            "head -c 100000 /dev/urandom",
        ] {
            assert_eq!(fake(no, 2000), Answer::No, "{no}");
        }
    }

    #[test]
    fn a_hung_helper_is_a_no() {
        assert_eq!(fake("echo 'NEXUS-PAM YES'; exec sleep 30", 300), Answer::No);
        assert_eq!(fake("exec sleep 30", 300), Answer::No);
        assert_eq!(fake("echo 'NEXUS-PAM YES'; exec 1>&-; exec sleep 30", 300), Answer::No);
    }
}
