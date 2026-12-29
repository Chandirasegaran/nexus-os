//! One root-only file per account: how many wrong PINs in a row, and the hash.

use argon2::{
    Algorithm, Argon2, Params, Version,
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
};
use nexus_auth::pin::Reply;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

/// Wrong PINs in a row that switch it off.
pub const TRIES: u32 = 5;

pub struct Store {
    /// Root-only, kept over restarts.
    pub state: PathBuf,
    /// Root-only, emptied when the computer starts.
    pub run: PathBuf,
    /// A secret bound to this computer, mixed into every hash, so that a copy
    /// of the files alone cannot be searched. None where it cannot be made.
    pub pepper: Option<Vec<u8>>,
}

struct Record {
    fails: u32,
    peppered: bool,
    hash: String,
    /// Characters in the PIN. None for one set before this was kept.
    length: Option<usize>,
}

/// Replace `path` so that a power cut leaves the old file or the new one.
pub fn replace(path: &Path, text: &[u8]) -> io::Result<()> {
    let new = path.with_extension("new");
    let _ = fs::remove_file(&new);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&new)?;
    file.write_all(text)?;
    file.sync_all()?;
    fs::rename(&new, path)?;
    File::open(path.parent().unwrap_or(Path::new(".")))?.sync_all()
}

impl Store {
    fn record(&self, uid: u32) -> PathBuf {
        self.state.join(uid.to_string())
    }

    fn at_start_file(&self, uid: u32) -> PathBuf {
        self.state.join(format!("{uid}.start"))
    }

    /// There when the PIN is not to open by itself.
    fn enter_file(&self, uid: u32) -> PathBuf {
        self.state.join(format!("{uid}.enter"))
    }

    pub fn has_pin(&self, uid: u32) -> bool {
        self.read(uid).is_some()
    }

    /// Switched off by wrong tries.
    pub fn blocked(&self, uid: u32) -> bool {
        self.read(uid).is_some_and(|r| r.fails >= TRIES)
    }

    fn used_file(&self, uid: u32) -> PathBuf {
        self.run.join(uid.to_string())
    }

    fn read(&self, uid: u32) -> Option<Record> {
        let text = fs::read_to_string(self.record(uid)).ok()?;
        let mut lines = text.lines();
        Some(Record {
            fails: lines.next()?.parse().ok()?,
            peppered: lines.next()? == "p",
            hash: lines.next()?.to_owned(),
            length: lines.next().and_then(|l| l.parse().ok()),
        })
    }

    fn write(&self, uid: u32, r: &Record) -> io::Result<()> {
        let kind = if r.peppered { "p" } else { "-" };
        let mut text = format!("{}\n{kind}\n{}\n", r.fails, r.hash);
        if let Some(length) = r.length {
            text = format!("{text}{length}\n");
        }
        replace(&self.record(uid), text.as_bytes())
    }

    fn hasher(&self, peppered: bool) -> Option<Argon2<'_>> {
        match (peppered, &self.pepper) {
            (false, _) => Some(Argon2::default()),
            (true, Some(pepper)) => Argon2::new_with_secret(
                pepper,
                Algorithm::Argon2id,
                Version::V0x13,
                Params::default(),
            )
            .ok(),
            (true, None) => None,
        }
    }

    pub fn set(&self, uid: u32, pin: &[u8], salt: &[u8; 16]) -> io::Result<()> {
        let peppered = self.pepper.is_some();
        let failed = || io::Error::other("cannot hash the PIN");
        let salt = SaltString::encode_b64(salt).map_err(|_| failed())?;
        let hash = self
            .hasher(peppered)
            .ok_or_else(failed)?
            .hash_password(pin, &salt)
            .map_err(|_| failed())?
            .to_string();
        let length = characters(pin);
        self.write(uid, &Record { fails: 0, peppered, hash, length })
    }

    pub fn remove(&self, uid: u32) {
        let _ = fs::remove_file(self.record(uid));
        let _ = fs::remove_file(self.at_start_file(uid));
        let _ = fs::remove_file(self.enter_file(uid));
    }

    pub fn status(&self, uid: u32) -> Reply {
        let at_start = self.at_start_file(uid).exists();
        match self.read(uid) {
            None => Reply::None,
            Some(r) if r.fails >= TRIES => Reply::Off { at_start },
            Some(_) => Reply::Set { at_start },
        }
    }

    /// Whether the PIN can be used now.
    pub fn offer(&self, uid: u32) -> Reply {
        match self.status(uid) {
            Reply::Set { .. } if self.used_since_start(uid) => {
                let length = self.read(uid).and_then(|r| r.length);
                // With the switch off the length is told to nobody.
                match length.filter(|_| self.opens_by_itself(uid)) {
                    Some(length) => Reply::Ready(length),
                    None => Reply::Ok,
                }
            }
            Reply::Set { .. } => Reply::PasswordFirst,
            other => other,
        }
    }

    pub fn allow_at_start(&self, uid: u32, on: bool) -> io::Result<()> {
        mark(&self.at_start_file(uid), on)
    }

    /// Whether the PIN is tried with its last character. On unless switched off.
    pub fn opens_by_itself(&self, uid: u32) -> bool {
        !self.enter_file(uid).exists()
    }

    pub fn open_by_itself(&self, uid: u32, on: bool) -> io::Result<()> {
        mark(&self.enter_file(uid), !on)
    }

    /// The password was just right: the wrong PINs are forgiven.
    pub fn password_used(&self, uid: u32) -> io::Result<()> {
        replace(&self.used_file(uid), b"")?;
        match self.read(uid) {
            Some(mut r) if r.fails > 0 => {
                r.fails = 0;
                self.write(uid, &r)
            }
            _ => Ok(()),
        }
    }

    /// Whether another way than the password may sign this account in yet.
    /// When the password was last used since the start, to the nanosecond. A
    /// PIN allowed at start-up does not count here.
    pub fn used_at(&self, uid: u32) -> Option<u64> {
        let at = fs::metadata(self.used_file(uid)).ok()?.modified().ok()?;
        u64::try_from(at.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos()).ok()
    }

    pub fn used_since_start(&self, uid: u32) -> bool {
        self.used_file(uid).exists() || self.at_start_file(uid).exists()
    }

    /// Whether `word` is the PIN, without counting a try; see the `same` verb.
    pub fn is_pin(&self, uid: u32, word: &[u8]) -> bool {
        self.read(uid).is_some_and(|r| {
            self.hasher(r.peppered).is_some_and(|hasher| {
                PasswordHash::new(&r.hash).is_ok_and(|h| hasher.verify_password(word, &h).is_ok())
            })
        })
    }

    pub fn check(&self, uid: u32, pin: &[u8]) -> Reply {
        let Some(mut r) = self.read(uid) else {
            return Reply::None;
        };
        if r.fails >= TRIES {
            return Reply::Blocked;
        }
        if !self.used_since_start(uid) {
            return Reply::PasswordFirst;
        }
        // Counted on disk before the check: cutting the power or ending this
        // program between the two gives no free try.
        r.fails += 1;
        if self.write(uid, &r).is_err() {
            return Reply::No;
        }
        let right = self.hasher(r.peppered).is_some_and(|hasher| {
            PasswordHash::new(&r.hash).is_ok_and(|h| hasher.verify_password(pin, &h).is_ok())
        });
        if right {
            r.fails = 0;
            r.length = characters(pin);
            // Failing to write leaves the try counted, which is safe.
            let _ = self.write(uid, &r);
            Reply::Ok
        } else if r.fails >= TRIES {
            Reply::Blocked
        } else {
            Reply::No
        }
    }
}

/// Make or remove an empty file that says yes by being there.
fn mark(path: &Path, there: bool) -> io::Result<()> {
    if there {
        return replace(path, b"");
    }
    match fs::remove_file(path) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

fn characters(pin: &[u8]) -> Option<usize> {
    std::str::from_utf8(pin).ok().map(|p| p.chars().count())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switched_off_the_length_is_not_told() {
        let s = store("enter", None);
        s.set(1000, b"2468", &[7; 16]).unwrap();
        s.password_used(1000).unwrap();
        assert_eq!(s.offer(1000), Reply::Ready(4));
        s.open_by_itself(1000, false).unwrap();
        assert_eq!(s.offer(1000), Reply::Ok);
        assert_eq!(s.check(1000, b"2468"), Reply::Ok);
        assert_eq!(s.offer(1000), Reply::Ok);
        s.open_by_itself(1000, true).unwrap();
        assert_eq!(s.offer(1000), Reply::Ready(4));
        // A new PIN after removal starts with it on again.
        s.open_by_itself(1000, false).unwrap();
        s.remove(1000);
        assert!(s.opens_by_itself(1000));
    }

    fn store(name: &str, pepper: Option<&[u8]>) -> Store {
        let dir = std::env::temp_dir().join(format!("nexus-authd-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("run")).unwrap();
        Store {
            state: dir.clone(),
            run: dir.join("run"),
            pepper: pepper.map(<[u8]>::to_vec),
        }
    }

    #[test]
    fn a_long_pin_is_recognised_without_using_up_tries() {
        let s = store("same", None);
        s.set(1000, b"a long pin 1", &[7; 16]).unwrap();
        for _ in 0..20 {
            assert!(!s.is_pin(1000, b"something else"));
        }
        assert!(s.is_pin(1000, b"a long pin 1"));
        assert_eq!(s.status(1000), Reply::Set { at_start: false });
        assert!(!s.is_pin(1001, b"a long pin 1"));
    }

    #[test]
    fn five_wrong_pins_switch_it_off_until_the_password_is_used() {
        let s = store("tries", Some(b"a secret of this computer"));
        s.set(1000, b"2468", &[7; 16]).unwrap();
        // Not before the password was used since the start.
        assert_eq!(s.offer(1000), Reply::PasswordFirst);
        assert_eq!(s.check(1000, b"2468"), Reply::PasswordFirst);
        s.password_used(1000).unwrap();
        assert_eq!(s.check(1000, b"2468"), Reply::Ok);
        for _ in 0..4 {
            assert_eq!(s.check(1000, b"1111"), Reply::No);
        }
        assert_eq!(s.check(1000, b"1111"), Reply::Blocked);
        assert_eq!(s.check(1000, b"2468"), Reply::Blocked);
        assert_eq!(s.status(1000), Reply::Off { at_start: false });
        assert_eq!(s.offer(1000), Reply::Off { at_start: false });
        assert_eq!(s.offer(1001), Reply::None);
        s.password_used(1000).unwrap();
        assert_eq!(s.check(1000, b"2468"), Reply::Ok);
        assert_eq!(s.check(1001, b"2468"), Reply::None);
    }

    #[test]
    fn the_count_is_on_disk_and_the_pin_is_not() {
        let s = store("disk", None);
        s.set(1000, b"975310", &[1; 16]).unwrap();
        s.password_used(1000).unwrap();
        s.check(1000, b"000000");
        let text = fs::read_to_string(s.state.join("1000")).unwrap();
        assert!(text.starts_with("1\n-\n$argon2id$") && !text.contains("975310"), "{text}");
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(s.state.join("1000")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        // As after a restart of the service: the count goes on.
        let again = Store { state: s.state.clone(), run: s.run.clone(), pepper: None };
        for _ in 0..4 {
            again.check(1000, b"000000");
        }
        assert_eq!(again.check(1000, b"975310"), Reply::Blocked);
    }

    #[test]
    fn a_hash_bound_to_the_computer_is_useless_without_it() {
        let s = store("pepper", Some(b"here"));
        s.set(1000, b"2468", &[3; 16]).unwrap();
        s.password_used(1000).unwrap();
        let elsewhere = Store { state: s.state.clone(), run: s.run.clone(), pepper: None };
        assert_eq!(elsewhere.check(1000, b"2468"), Reply::No);
        assert_eq!(s.check(1000, b"2468"), Reply::Ok);
    }
}
