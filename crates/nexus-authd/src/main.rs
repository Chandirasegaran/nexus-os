//! `nexus-authd`: keeps and checks PINs. systemd starts it as root on the first
//! connection, fenced in by its unit. Who asks is taken from the socket, never
//! from the request: a user reaches only their own account, root any.

mod keyring;
mod store;

use keyring::Memory;
use nexus_auth::{
    face,
    pam::{self, Answer},
    pin::{self, PIN_LENGTH, REQUEST_LIMIT, Reply},
    secret::{Secret, wipe},
    wait::Wait,
};
use std::{
    collections::{HashMap, HashSet},
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use store::Store;

/// Connections handled at once; more are turned away.
const AT_ONCE: usize = 8;
/// The most of them one account may hold, so that no program of one user keeps
/// everybody else from their PIN.
const AT_ONCE_EACH: usize = 4;
/// Places that only root gets, which signs people in: however many accounts ask.
const FOR_ROOT: usize = 2;
/// A request that is not all here by then is dropped.
const SENDING: Duration = Duration::from_secs(3);
/// To check that a password held is still the account's. Short, because a
/// sign-in waits for it.
const STILL: Duration = Duration::from_secs(8);

type Check = Box<dyn Fn(&str, &Secret, Duration) -> Answer + Send + Sync>;

struct Service {
    /// One check at a time, so that no two see the same count.
    store: Mutex<Store>,
    /// Wrong passwords by account.
    waits: Mutex<HashMap<u32, Wait>>,
    /// Accounts whose password PAM is being asked about.
    checking: Mutex<HashSet<u32>>,
    /// Ask PAM whether this is the password of that name.
    pam: Check,
    keys: Memory,
    face: PathBuf,
    passwd: PathBuf,
    shadow: PathBuf,
}

/// What is done once the answer is sent, so that nobody waits for it.
enum After {
    Nothing,
    /// An account without a PIN: keep the password if it has a face.
    Face { uid: u32, name: String, password: Secret },
}

/// The places for connections: who holds how many.
#[derive(Default)]
struct Places(Mutex<HashMap<u32, usize>>);

impl Places {
    fn take(&self, uid: u32) -> bool {
        let Ok(mut held) = self.0.lock() else {
            return false;
        };
        let all: usize = held.values().sum();
        let others = all - held.get(&0).copied().unwrap_or(0);
        let own = held.get(&uid).copied().unwrap_or(0);
        if all >= AT_ONCE
            || (uid != 0 && (own >= AT_ONCE_EACH || others >= AT_ONCE - FOR_ROOT))
        {
            return false;
        }
        held.insert(uid, own + 1);
        true
    }

    fn give_back(&self, uid: u32) {
        if let Ok(mut held) = self.0.lock()
            && let Some(own) = held.get_mut(&uid)
        {
            *own = own.saturating_sub(1);
        }
    }
}

/// Marks an account as being checked, until dropped.
struct Checking<'a>(&'a Mutex<HashSet<u32>>, u32);

impl<'a> Checking<'a> {
    fn start(all: &'a Mutex<HashSet<u32>>, uid: u32) -> Option<Self> {
        all.lock().ok()?.insert(uid).then(|| Self(all, uid))
    }
}

impl Drop for Checking<'_> {
    fn drop(&mut self) {
        if let Ok(mut all) = self.0.lock() {
            all.remove(&self.1);
        }
    }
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
    fn password(&self, uid: u32, name: &str, password: &[u8]) -> Result<Secret, Reply> {
        // One try at a time for an account: tries side by side would all pass
        // before the first wrong one set a wait.
        let Some(_only) = Checking::start(&self.checking, uid) else {
            return Err(Reply::Wait(1));
        };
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
        let answer = (self.pam)(name, &secret, Duration::from_secs(30));
        let Ok(mut waits) = self.waits.lock() else {
            return Err(Reply::No);
        };
        let wait = waits.entry(uid).or_default();
        if matches!(answer, Answer::Yes | Answer::Expired) {
            wait.right();
            Ok(secret)
        } else {
            wait.wrong(Instant::now());
            Err(Reply::No)
        }
    }

    fn locked(&self, name: &str) -> bool {
        password_locked(name, &std::fs::read_to_string(&self.shadow).unwrap_or_default())
    }

    /// Whether `password` is still the account's; `None` if PAM took too long
    /// to say. Not through [`Service::password`]: this is no try of anybody's,
    /// and must not make the person wait.
    fn still(&self, name: &str, password: &Secret) -> Option<bool> {
        let start = Instant::now();
        let yes = matches!((self.pam)(name, password, STILL), Answer::Yes | Answer::Expired);
        (yes || start.elapsed() < STILL).then_some(yes)
    }

    /// Forget the passwords of accounts that are gone.
    fn prune(&self, passwd: &str) {
        // An unreadable list is not an empty one.
        if passwd.is_empty() {
            return;
        }
        self.keys.prune(|uid, name| account(0, name, passwd) == Some(uid));
    }

    /// The password for the keyring, for the PAM module of the login screen.
    /// Only root asks, and only after PAM let somebody in by face or PIN; this
    /// decides about the keyring alone.
    fn keyring(&self, peer: u32, words: &[&[u8]]) -> Result<Secret, Reply> {
        if peer != 0 {
            return Err(Reply::Denied);
        }
        let (name, pin) = match words {
            [_, name] => (name, None),
            [_, name, pin] => (name, Some(*pin)),
            _ => return Err(Reply::Denied),
        };
        let name = std::str::from_utf8(name).map_err(|_| Reply::Denied)?;
        let passwd = std::fs::read_to_string(&self.passwd).unwrap_or_default();
        let uid = account(0, name, &passwd).ok_or(Reply::Denied)?;
        let held = {
            let store = self.store.lock().map_err(|_| Reply::No)?;
            self.prune(&passwd);
            if store.blocked(uid) {
                self.keys.forget(uid);
                return Err(Reply::No);
            }
            if self.locked(name) || pin.is_some_and(|pin| !store.is_pin(uid, pin)) {
                return Err(Reply::No);
            }
            self.keys.get(uid, name)
        };
        let password = held.ok_or(Reply::No)?;
        match self.still(name, &password) {
            Some(true) => Ok(password),
            Some(false) => {
                self.keys.forget(uid);
                Err(Reply::No)
            }
            None => Err(Reply::No),
        }
    }

    fn after(&self, after: After) {
        match after {
            After::Nothing => {}
            // Asked with no lock held: nexus-faced asks us in turn.
            After::Face { uid, name, password } => {
                if face::status(&self.face, &name).enrolled {
                    self.keys.keep(uid, &name, &password);
                } else {
                    self.keys.forget(uid);
                }
            }
        }
    }

    fn answer(&self, peer: u32, words: &[&[u8]]) -> (Reply, After) {
        let mut after = After::Nothing;
        let reply = self.reply(peer, words, &mut after);
        (reply, after)
    }

    fn reply(&self, peer: u32, words: &[&[u8]], after: &mut After) -> Reply {
        let text = |i: usize| words.get(i).and_then(|w| std::str::from_utf8(w).ok());
        let (Some(verb), Some(name)) = (text(0), text(1)) else {
            return Reply::Denied;
        };
        let passwd = std::fs::read_to_string(&self.passwd).unwrap_or_default();
        let Some(uid) = asked(peer, verb, name, &passwd) else {
            return Reply::Denied;
        };
        let Ok(store) = self.store.lock() else {
            return Reply::No;
        };
        self.prune(&passwd);
        match (verb, words.get(2), words.get(3)) {
            ("status", None, None) => store.status(uid),
            // What the sign-in screens show.
            ("offer", None, None) => {
                if self.locked(name) {
                    Reply::None
                } else {
                    store.offer(uid)
                }
            }
            // For face unlock: it takes the password once after start-up, and
            // forgets failed looks only when the password was used.
            ("since", None, None) => {
                match store.used_at(uid) {
                    Some(stamp) if !self.locked(name) => Reply::Used(stamp),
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
                if self.locked(name) {
                    return Reply::No;
                }
                let reply = store.check(uid, pin);
                if reply == Reply::Blocked {
                    self.keys.forget(uid);
                }
                reply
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
                let password = match self.password(uid, name, password) {
                    Ok(password) => password,
                    Err(no) => return no,
                };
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
                    Ok(()) => {
                        if verb == "remove" {
                            self.keys.forget(uid);
                        } else if store.has_pin(uid) {
                            self.keys.keep(uid, name, &password);
                        } else {
                            *after = After::Face { uid, name: name.to_owned(), password };
                        }
                        Reply::Ok
                    }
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
        // The read timeout is for one read: a byte now and then would pass it.
        let start = Instant::now();
        while len < request.len() {
            if start.elapsed() > SENDING {
                return;
            }
            match stream.read(&mut request[len..]) {
                Ok(0) => break,
                Ok(n) => len += n,
                Err(_) => return,
            }
        }
        // Each word ends with a NUL.
        let (reply, after) = match request[..len].split_last() {
            Some((0, words)) if len <= REQUEST_LIMIT => {
                let words: Vec<&[u8]> = words.split(|b| *b == 0).collect();
                if words[0] == b"keyring" {
                    let answer = self.keyring(peer, &words);
                    wipe(&mut request);
                    let _ = match answer {
                        // As it is, from its locked place to the socket.
                        Ok(password) => {
                            let length = password.as_bytes().len();
                            writeln!(stream, "{}{length}", pin::PASSWORD)
                                .and_then(|()| stream.write_all(password.as_bytes()))
                        }
                        Err(reply) => writeln!(stream, "{}", reply.line()),
                    };
                    return;
                }
                self.answer(peer, &words)
            }
            _ => (Reply::Denied, After::Nothing),
        };
        wipe(&mut request);
        let _ = writeln!(stream, "{}", reply.line());
        let _ = stream.shutdown(std::net::Shutdown::Both);
        self.after(after);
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
    let mut face = PathBuf::from(face::SOCKET);
    // For the tests; the unit gives none.
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let value = args.next().ok_or("a value is missing")?;
        match arg.as_str() {
            "--state" => state = value.into(),
            "--run" => run = value.into(),
            "--socket" => socket = Some(PathBuf::from(value)),
            "--pam-service" => pam_service = value,
            "--face-socket" => face = value.into(),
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
        checking: Mutex::default(),
        pam: Box::new(move |name, password, limit| {
            let me = Path::new("/proc/self/exe");
            pam::check(me, &pam_service, name, password, limit)
        }),
        keys: Memory::default(),
        face,
        passwd: "/etc/passwd".into(),
        shadow: "/etc/shadow".into(),
    });
    let places = Arc::new(Places::default());
    for stream in listener.incoming() {
        let Ok(stream) = stream else {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        let Some(peer) = peer_uid(&stream) else {
            continue;
        };
        if !places.take(peer) {
            continue;
        }
        let (service, places) = (service.clone(), places.clone());
        std::thread::spawn(move || {
            service.serve(stream);
            places.give_back(peer);
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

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

    const NOBODY: u32 = 4_000_000;

    /// A service over throw-away files, with a PAM that knows one password.
    fn service(name: &str) -> (Service, Arc<Mutex<String>>) {
        let dir = std::env::temp_dir().join(format!("nexus-authd-verbs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("run")).unwrap();
        let passwd = dir.join("passwd");
        std::fs::write(
            &passwd,
            "asha:x:1000:1000::/h:/bin/sh\nbala:x:1001:1001::/h:/bin/sh\n\
             _greetd:x:110:110::/h:/bin/sh\n_nexus-face:x:111:111::/h:/bin/sh\n",
        )
        .unwrap();
        let shadow = dir.join("shadow");
        std::fs::write(&shadow, "asha:$y$one:1::\nbala:$y$two:1::\n").unwrap();
        let password = Arc::new(Mutex::new("a test value".to_owned()));
        let right = password.clone();
        let service = Service {
            store: Mutex::new(Store { state: dir.clone(), run: dir.join("run"), pepper: None }),
            waits: Mutex::default(),
            checking: Mutex::default(),
            pam: Box::new(move |_, secret, _| {
                if secret.as_str() == *right.lock().unwrap() {
                    Answer::Yes
                } else {
                    Answer::No
                }
            }),
            keys: Memory::default(),
            face: dir.join("no-face.sock"),
            passwd,
            shadow,
        };
        (service, password)
    }

    fn ask(s: &Service, peer: u32, words: &[&str]) -> Reply {
        let words: Vec<&[u8]> = words.iter().map(|w| w.as_bytes()).collect();
        let (reply, after) = s.answer(peer, &words);
        s.after(after);
        reply
    }

    fn keyring(s: &Service, peer: u32, words: &[&str]) -> Result<String, Reply> {
        let words: Vec<&[u8]> = words.iter().map(|w| w.as_bytes()).collect();
        s.keyring(peer, &words).map(|p| p.as_str().to_owned())
    }

    #[test]
    fn only_root_is_given_the_password() {
        let (s, _) = service("root");
        assert_eq!(keyring(&s, 0, &["keyring", "asha"]), Err(Reply::No), "nothing held yet");
        assert_eq!(ask(&s, 1000, &["set", "asha", "a test value", "2468"]), Reply::Ok);
        for peer in [1000, 1001, 110, 111, NOBODY] {
            assert_eq!(keyring(&s, peer, &["keyring", "asha"]), Err(Reply::Denied), "{peer}");
            assert_eq!(keyring(&s, peer, &["keyring", "asha", "2468"]), Err(Reply::Denied));
        }
        assert_eq!(keyring(&s, 0, &["keyring", "nobody-here"]), Err(Reply::Denied));
        assert_eq!(keyring(&s, 0, &["keyring", "asha"]), Ok("a test value".into()));
        assert_eq!(keyring(&s, 0, &["keyring", "asha", "2468"]), Ok("a test value".into()));
        assert_eq!(keyring(&s, 0, &["keyring", "asha", "1111"]), Err(Reply::No), "a wrong PIN");
        assert_eq!(keyring(&s, 0, &["keyring", "bala"]), Err(Reply::No), "another account");
        // It is never an answer of the ordinary kind.
        assert_eq!(ask(&s, 0, &["keyring", "asha"]), Reply::Denied);
    }

    #[test]
    fn a_wrong_password_keeps_nothing() {
        let (s, _) = service("wrong");
        assert_eq!(ask(&s, 1000, &["set", "asha", "not it", "2468"]), Reply::No);
        assert_eq!(keyring(&s, 0, &["keyring", "asha"]), Err(Reply::No));
    }

    #[test]
    fn without_a_pin_or_a_face_nothing_is_kept() {
        let (s, _) = service("neither");
        assert_eq!(ask(&s, 0, &["used", "asha", "a test value"]), Reply::Ok);
        assert_eq!(keyring(&s, 0, &["keyring", "asha"]), Err(Reply::No));
    }

    #[test]
    fn what_is_held_is_dropped() {
        let (s, password) = service("dropped");
        let held = || keyring(&s, 0, &["keyring", "asha"]).is_ok();
        let set = |word: &str| {
            assert_eq!(ask(&s, 1000, &["set", "asha", word, "2468"]), Reply::Ok);
            assert!(held());
        };
        set("a test value");
        assert_eq!(ask(&s, 1000, &["remove", "asha", "a test value"]), Reply::Ok);
        assert!(!held(), "PIN removed");
        set("a test value");
        for _ in 0..5 {
            ask(&s, 1000, &["check", "asha", "0000"]);
        }
        assert!(!held(), "five wrong");
        // Still not after the count is forgiven, until the password comes again.
        s.store.lock().unwrap().password_used(1000).unwrap();
        assert!(!held(), "it was forgotten, not only refused");
        set("a test value");
        *password.lock().unwrap() = "another".into();
        assert!(!held(), "password changed");
        *password.lock().unwrap() = "a test value".into();
        assert!(!held(), "and forgotten");
        // Held, but not given while the account is locked.
        set("a test value");
        std::fs::write(&s.shadow, "asha:!$y$one:1::\n").unwrap();
        assert!(!held(), "locked");
        std::fs::write(&s.shadow, "asha:$y$one:1::\n").unwrap();
        assert!(held());
        std::fs::write(&s.passwd, "bala:x:1001:1001::/h:/bin/sh\n").unwrap();
        assert_eq!(ask(&s, 0, &["status", "bala"]), Reply::None);
        std::fs::write(&s.passwd, "asha:x:1000:1000::/h:/bin/sh\n").unwrap();
        assert!(!held(), "the account was gone");
    }

    #[test]
    fn a_locked_password_means_no_pin() {
        let shadow = "asha:$y$abc:1::\nbala:!$y$abc:1::\nc:*:1::\nd::1::\n";
        assert!(!password_locked("asha", shadow));
        for name in ["bala", "c", "d", "gone", "ash"] {
            assert!(password_locked(name, shadow), "{name}");
        }
    }

    #[test]
    fn a_request_sent_slowly_does_not_keep_its_place() {
        let (service, _) = service("slow");
        let (mut theirs, ours) = UnixStream::pair().unwrap();
        let sender = std::thread::spawn(move || {
            for _ in 0..30 {
                if theirs.write_all(b"x").is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(300));
            }
        });
        let start = Instant::now();
        service.serve(ours);
        assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
        sender.join().unwrap();
    }

    #[test]
    fn root_always_finds_a_place() {
        let places = Places::default();
        for uid in 1000..1000 + AT_ONCE as u32 {
            for _ in 0..AT_ONCE {
                places.take(uid);
            }
        }
        assert!(places.take(0) && places.take(0));
        assert!(!places.take(0));
    }

    #[test]
    fn one_account_cannot_take_every_place() {
        let places = Places::default();
        let one = (0..AT_ONCE).filter(|_| places.take(1000)).count();
        assert_eq!(one, AT_ONCE_EACH);
        assert!(places.take(1001) && places.take(0));
        places.give_back(1000);
        assert!(places.take(1000));
        let root = (0..AT_ONCE * 2).filter(|_| places.take(0)).count();
        assert_eq!(root, AT_ONCE - AT_ONCE_EACH - 2);
    }

    #[test]
    fn two_tries_at_once_ask_pam_only_once() {
        let (mut service, _) = service("at-once");
        let asked = Arc::new(AtomicUsize::new(0));
        let count = asked.clone();
        service.pam = Box::new(move |_, _, _| {
            count.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(500));
            Answer::No
        });
        let both = std::sync::Barrier::new(2);
        let replies: Vec<Option<Reply>> = std::thread::scope(|scope| {
            let guess = || {
                both.wait();
                service.password(1000, "asha", b"a guess").err()
            };
            [scope.spawn(guess), scope.spawn(guess)].map(|t| t.join().unwrap()).into()
        });
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        assert!(replies.contains(&Some(Reply::Wait(1))), "{replies:?}");
    }

    #[test]
    fn a_try_that_broke_off_does_not_block_the_next() {
        let (mut service, _) = service("broke-off");
        service.pam = Box::new(|_, _, _| panic!("PAM broke"));
        let first = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            service.password(1000, "asha", b"a guess").map(drop)
        }));
        assert!(first.is_err());
        // An early return: not text, so PAM is never asked.
        assert_eq!(service.password(1000, "asha", &[0xff]).err(), Some(Reply::No));
        service.pam = Box::new(|_, _, _| Answer::Yes);
        assert!(service.password(1000, "asha", b"a guess").is_ok());
    }
}
