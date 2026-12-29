//! What opens the keyring after a sign-in without the password: the password,
//! held in memory while the service runs. Never written anywhere.

use nexus_auth::secret::Secret;
use std::{collections::HashMap, sync::Mutex};

/// The passwords held, one for each account. Never written anywhere.
#[derive(Default)]
pub struct Memory(Mutex<HashMap<u32, (String, Secret)>>);

/// A copy in a locked place of its own.
fn copy(secret: &Secret) -> Option<Secret> {
    let mut new = Secret::default();
    (new.push(secret.as_str()) && new.as_bytes() == secret.as_bytes()).then_some(new)
}

impl Memory {
    pub fn keep(&self, uid: u32, name: &str, password: &Secret) {
        if let (Ok(mut held), Some(password)) = (self.0.lock(), copy(password)) {
            held.insert(uid, (name.to_owned(), password));
        }
    }

    pub fn get(&self, uid: u32, name: &str) -> Option<Secret> {
        let held = self.0.lock().ok()?;
        let (of, password) = held.get(&uid)?;
        (of == name).then(|| copy(password))?
    }

    pub fn forget(&self, uid: u32) {
        if let Ok(mut held) = self.0.lock() {
            held.remove(&uid);
        }
    }

    /// Forget accounts that are gone.
    pub fn prune(&self, there: impl Fn(u32, &str) -> bool) {
        if let Ok(mut held) = self.0.lock() {
            held.retain(|&uid, (name, _)| there(uid, name));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_password_for_each_account_and_only_under_its_name() {
        let memory = Memory::default();
        let mut password = Secret::default();
        password.push("a test value");
        memory.keep(1000, "asha", &password);
        assert_eq!(memory.get(1000, "asha").unwrap().as_str(), "a test value");
        assert!(memory.get(1000, "bala").is_none());
        assert!(memory.get(1001, "asha").is_none());
        // The number now belongs to somebody else.
        memory.prune(|uid, name| (uid, name) == (1000, "new"));
        assert!(memory.get(1000, "asha").is_none());
    }
}
