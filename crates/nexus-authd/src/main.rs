//! `nexus-authd`: keeps and checks PINs. systemd starts it as root on the first
//! connection, fenced in by its unit. Who asks is taken from the socket, never
//! from the request: a user reaches only their own account, root any.

mod store;

use nexus_auth::{
    pam::{self, Answer},
    pin::{PIN_LENGTH, REQUEST_LIMIT, Reply},
    secret::{Secret, wipe},
    wait::Wait,
};
use std::{
    collections::HashMap,
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use store::Store;

/// Connections handled at once; more are turned away.
const AT_ONCE: usize = 8;

struct Service {
    /// One check at a time, so that no two see the same count.
    store: Mutex<Store>,
    /// Wrong passwords by account.
    waits: Mutex<HashMap<u32, Wait>>,
    pam: String,
}

/// The account a request is about: the asker's own, or any for root.
fn account(peer: u32, name: &str, passwd: &str) -> Option<u32> {
    let uid = passwd.lines().find_map(|line| {
        let mut f = line.split(':');
        (f.next()? == name).then(|| f.nth(1)?.parse::<u32>().ok())?
    })?;
    (peer == 0 || peer == uid).then_some(uid)
}

/// The account `peer` may ask about with `verb`. The login screen may ask how
/// any account signs in, and the face service when its password was used.
/// Neither may do anything else.
fn asked(peer: u32, verb: &str, name: &str, passwd: &str) -> Option<u32> {
    account(peer, name, passwd).or_else(|| {
        let other = match verb {
            "offer" => "_greetd",
            "since" => "_nexus-face",
            _ => return None,
        };
        account(peer, other, passwd)
            .is_some()
            .then(|| account(0, name, passwd))
            .flatten()
    })
}

/// `passwd -l` and an account without a password: no PIN either.
fn password_locked(name: &str, shadow: &str) -> bool {
    shadow
        .lines()
        .find_map(|l| l.strip_prefix(name)?.strip_prefix(':'))
        .is_none_or(|rest| rest.starts_with(['!', '*', ':']))
}

impl Service {
    /// Check the password of `name` through PAM, slower after mistakes.
    fn password(&self, uid: u32, name: &str, password: &[u8]) -> Result<(), Reply> {
        let now = Instant::now();
        let left = self
            .waits
            .lock()
            .map_or(30, |w| w.get(&uid).map_or(0, |w| w.left(now)));
        if left > 0 {
            return Err(Reply::Wait(left));
        }
        let mut secret = Secret::default();
        let text = std::str::from_utf8(password).map_err(|_| Reply::No)?;
        if !secret.push(text) || secret.as_bytes() != password {
            return Err(Reply::No);
        }
        let me = Path::new("/proc/self/exe");
        let answer = pam::check(me, &self.pam, name, &secret, Duration::from_secs(30));
        let Ok(mut waits) = self.waits.lock() else {
            return Err(Reply::No);
        };
        let wait = waits.entry(uid).or_default();
        if matches!(answer, Answer::Yes | Answer::Expired) {
            wait.right();
            Ok(())
        } else {
            wait.wrong(Instant::now());
            Err(Reply::No)
        }
    }

    fn answer(&self, peer: u32, words: &[&[u8]]) -> Reply {
        let text = |i: usize| words.get(i).and_then(|w| std::str::from_utf8(w).ok());
        let (Some(verb), Some(name)) = (text(0), text(1)) else {
            return Reply::Denied;
        };
        let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
        let Some(uid) = asked(peer, verb, name, &passwd) else {
            return Reply::Denied;
        };
        let Ok(store) = self.store.lock() else {
            return Reply::No;
        };
        match (verb, words.get(2), words.get(3)) {
            ("status", None, None) => store.status(uid),
            // What the sign-in screens show.
            ("offer", None, None) => {
                let shadow = std::fs::read_to_string("/etc/shadow").unwrap_or_default();
                if password_locked(name, &shadow) {
                    Reply::None
                } else {
                    store.offer(uid)
                }
            }
            // For face unlock: it takes the password once after start-up, and
            // forgets failed looks only when the password was used.
            ("since", None, None) => {
                let shadow = std::fs::read_to_string("/etc/shadow").unwrap_or_default();
                match store.used_at(uid) {
                    Some(stamp) if !password_locked(name, &shadow) => Reply::Used(stamp),
                    _ => Reply::PasswordFirst,
                }
            }
            ("auto", None, None) => {
                if store.opens_by_itself(uid) {
                    Reply::Ok
                } else {
                    Reply::No
                }
            }
            // The PAM modules of the sign-in screens, which run as root.
            ("boot", None, None) => {
                if store.used_since_start(uid) {
                    Reply::Ok
                } else {
                    Reply::PasswordFirst
                }
            }
            ("check", Some(pin), None) => {
                let shadow = std::fs::read_to_string("/etc/shadow").unwrap_or_default();
                if password_locked(name, &shadow) {
                    Reply::No
                } else {
                    store.check(uid, pin)
                }
            }
            // Whether a password about to be set elsewhere is the PIN. Only for
            // long ones: a short PIN cannot be found out this way, and guessing
            // one of ten characters or more through argon2 leads nowhere. So
            // it needs no password and counts no try.
            ("same", Some(word), None) => {
                if std::str::from_utf8(word).is_ok_and(|w| w.chars().count() >= 10)
                    && store.is_pin(uid, word)
                {
                    Reply::Ok
                } else {
                    Reply::No
                }
            }
            // Everything that changes something takes the password.
            ("used" | "set" | "remove" | "at-start" | "auto", Some(password), extra) => {
                drop(store);
                if let Err(no) = self.password(uid, name, password) {
                    return no;
                }
                let Ok(store) = self.store.lock() else {
                    return Reply::No;
                };
                let done = match (verb, extra) {
                    ("used", None) => store.password_used(uid),
                    ("remove", None) => {
                        store.remove(uid);
                        Ok(())
                    }
                    ("at-start", Some(&on)) => store.allow_at_start(uid, on == b"1"),
                    ("auto", Some(&on)) => store.open_by_itself(uid, on == b"1"),
                    ("set", Some(pin)) => {
                        let good = std::str::from_utf8(pin).is_ok_and(|p| {
                            PIN_LENGTH.contains(&p.chars().count())
                                && !p.chars().any(char::is_control)
                        });
                        if !good {
                            return Reply::BadPin;
                        }
                        salt()
                            .and_then(|salt| store.set(uid, pin, &salt))
                            // Setting it takes the password, so this is one use.
                            .and_then(|()| store.password_used(uid))
                    }
                    _ => return Reply::Denied,
                };
                match done {
                    Ok(()) => Reply::Ok,
                    Err(err) => {
                        eprintln!("nexus-authd: {verb}: {err}");
                        Reply::No
                    }
                }
            }
            _ => Reply::Denied,
        }
    }

    fn serve(&self, mut stream: UnixStream) {
        let Some(peer) = peer_uid(&stream) else {
            return;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
        let mut request = vec![0u8; REQUEST_LIMIT + 1];
        let mut len = 0;
        while len < request.len() {
            match stream.read(&mut request[len..]) {
                Ok(0) => break,
                Ok(n) => len += n,
                Err(_) => return,
            }
        }
        // Each word ends with a NUL.
        let reply = match request[..len].split_last() {
            Some((0, words)) if len <= REQUEST_LIMIT => {
                let words: Vec<&[u8]> = words.split(|b| *b == 0).collect();
                self.answer(peer, &words)
            }
            _ => Reply::Denied,
        };
        wipe(&mut request);
        let _ = writeln!(stream, "{}", reply.line());
    }
}

fn peer_uid(stream: &UnixStream) -> Option<u32> {
    let mut cred = libc::ucred {
        pid: 0,
        uid: u32::MAX,
        gid: u32::MAX,
    };
    let mut len = size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: the pointer and length are those of `cred`.
    let got = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            std::ptr::from_mut(&mut cred).cast(),
            &mut len,
        )
    };
    (got == 0).then_some(cred.uid)
}

fn random<const N: usize>() -> std::io::Result<[u8; N]> {
    let mut bytes = [0u8; N];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn salt() -> std::io::Result<[u8; 16]> {
    random()
}

/// The secret that binds the hashes to this computer: kept encrypted by
/// `systemd-creds`, with the TPM where there is one.
fn pepper(state: &Path) -> Option<Vec<u8>> {
    let file = state.join("pepper.cred");
    let creds = |verb: &str, from: &str, to: &str, input: &[u8]| -> Option<Vec<u8>> {
        let mut child = Command::new("systemd-creds")
            .args([verb, "--name=nexus-pin", from, to])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .ok()?;
        child.stdin.take()?.write_all(input).ok()?;
        let out = child.wait_with_output().ok()?;
        out.status.success().then_some(out.stdout)
    };
    let name = file.to_str()?;
    if !file.exists() {
        let new = random::<32>().ok()?;
        let sealed = creds("encrypt", "-", "-", &new)?;
        store::replace(&file, &sealed).ok()?;
    }
    creds("decrypt", name, "-", &[]).filter(|p| p.len() == 32)
}

/// The socket systemd listens on for us.
fn inherited() -> Option<UnixListener> {
    let ours = std::env::var("LISTEN_PID").ok()?.parse::<u32>().ok()? == std::process::id();
    let one = std::env::var("LISTEN_FDS").ok()? == "1";
    // SAFETY: systemd hands the first socket as descriptor 3, ours alone.
    (ours && one).then(|| unsafe { UnixListener::from_raw_fd(3) })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    pam::serve_if_helper();
    nexus_auth::private_memory();
    let mut state = PathBuf::from("/var/lib/nexus-authd");
    let mut run = PathBuf::from("/run/nexus-authd");
    let mut pam_service = "nexus-authd".to_owned();
    let mut socket = None;
    // For the tests; the unit gives none.
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let value = args.next().ok_or("a value is missing")?;
        match arg.as_str() {
            "--state" => state = value.into(),
            "--run" => run = value.into(),
            "--socket" => socket = Some(PathBuf::from(value)),
            "--pam-service" => pam_service = value,
            _ => return Err(format!("unknown argument {arg}").into()),
        }
    }
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    for dir in [&state, &run] {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    }
    let listener = match socket {
        Some(path) => {
            let _ = std::fs::remove_file(&path);
            let listener = UnixListener::bind(&path)?;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o666))?;
            listener
        }
        None => inherited().ok_or("started without a socket")?,
    };
    let pepper = pepper(&state);
    if pepper.is_none() {
        eprintln!("nexus-authd: systemd-creds gives no secret; hashes are not bound to this computer");
    }
    let service = Arc::new(Service {
        store: Mutex::new(Store { state, run, pepper }),
        waits: Mutex::default(),
        pam: pam_service,
    });
    let busy = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming() {
        let Ok(stream) = stream else {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        if busy.fetch_add(1, Ordering::SeqCst) >= AT_ONCE {
            busy.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        let (service, busy) = (service.clone(), busy.clone());
        std::thread::spawn(move || {
            service.serve(stream);
            busy.fetch_sub(1, Ordering::SeqCst);
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_user_reaches_only_their_own_account() {
        let passwd = "root:x:0:0::/root:/bin/sh\nasha:x:1000:1000::/h:/bin/sh\nbala:x:1001:1001::/h:/bin/sh\n";
        assert_eq!(account(1000, "asha", passwd), Some(1000));
        assert_eq!(account(1001, "asha", passwd), None);
        assert_eq!(account(0, "asha", passwd), Some(1000));
        assert_eq!(account(1000, "root", passwd), None);
        assert_eq!(account(1000, "nobody-here", passwd), None);
    }

    #[test]
    fn the_login_screen_may_ask_how_and_nothing_more() {
        let passwd = "_greetd:x:110:110::/h:/bin/sh\nasha:x:1000:1000::/h:/bin/sh\n";
        assert_eq!(asked(110, "offer", "asha", passwd), Some(1000));
        for verb in ["status", "check", "set", "remove", "boot", "used", "at-start", "auto"] {
            assert_eq!(asked(110, verb, "asha", passwd), None, "{verb}");
        }
        assert_eq!(asked(1001, "offer", "asha", passwd), None);
        let passwd = format!("{passwd}_nexus-face:x:111:111::/h:/bin/sh\n");
        assert_eq!(asked(111, "since", "asha", &passwd), Some(1000));
        assert_eq!(asked(1001, "since", "asha", &passwd), None);
        for verb in ["offer", "check", "set", "remove", "used", "status"] {
            assert_eq!(asked(111, verb, "asha", &passwd), None, "{verb}");
        }
    }

    #[test]
    fn a_locked_password_means_no_pin() {
        let shadow = "asha:$y$abc:1::\nbala:!$y$abc:1::\nc:*:1::\nd::1::\n";
        assert!(!password_locked("asha", shadow));
        for name in ["bala", "c", "d", "gone", "ash"] {
            assert!(password_locked(name, shadow), "{name}");
        }
    }
}
