//! A password in one fixed place: never moved, never copied by growing, locked
//! out of swap where the system allows it, and wiped.

/// Longest password a field takes.
pub const LIMIT: usize = 512;

/// A page of its own for each: `munlock` unlocks whole pages, so dropping one
/// secret would otherwise let a neighbour that is still kept reach swap.
#[repr(C, align(4096))]
struct Page([u8; LIMIT]);

pub struct Secret {
    bytes: Box<Page>,
    len: usize,
}

impl Default for Secret {
    fn default() -> Self {
        let bytes = Box::new(Page([0u8; LIMIT]));
        // SAFETY: the pointer and length are those of the box, which does not
        // move. Failing (a low limit) only means it may reach swap.
        unsafe { libc::mlock(bytes.0.as_ptr().cast(), LIMIT) };
        Self { bytes, len: 0 }
    }
}

impl Secret {
    /// Add typed text. All of it or, if it does not fit, none. Control
    /// characters are not part of a password typed into a field.
    pub fn push(&mut self, text: &str) -> bool {
        let wanted: usize = typed(text).map(char::len_utf8).sum();
        if self.len + wanted > LIMIT {
            return false;
        }
        for c in typed(text) {
            self.len += c.encode_utf8(&mut self.bytes.0[self.len..]).len();
        }
        true
    }

    /// The same, marked as a PIN ([`crate::pin::MARK`]). No PIN is near the
    /// limit; a text that is stays as it is, and is then no PIN.
    pub fn as_pin(mut self) -> Self {
        if self.len < LIMIT {
            self.bytes.0.copy_within(0..self.len, 1);
            self.bytes.0[0] = crate::pin::MARK;
            self.len += 1;
        }
        self
    }

    /// What tells `pam_nexus_face` to look: its mark alone ([`crate::face::MARK`]).
    pub fn face() -> Self {
        let mut s = Self::default();
        s.bytes.0[0] = crate::face::MARK;
        s.len = 1;
        s
    }

    /// Remove the last character.
    pub fn pop(&mut self) {
        let Some(mut at) = self.len.checked_sub(1) else {
            return;
        };
        // Back to the first byte of the character.
        while at > 0 && self.bytes.0[at] & 0xC0 == 0x80 {
            at -= 1;
        }
        wipe(&mut self.bytes.0[at..self.len]);
        self.len = at;
    }

    pub fn clear(&mut self) {
        wipe(&mut self.bytes.0[..]);
        self.len = 0;
    }

    /// Fill from a byte source such as a pipe. `false` if there was too much.
    pub fn read_from(&mut self, mut read: impl FnMut(&mut [u8]) -> isize) -> bool {
        self.clear();
        loop {
            if self.len == LIMIT {
                let mut extra = [0u8; 1];
                return read(&mut extra) == 0;
            }
            match read(&mut self.bytes.0[self.len..]) {
                0 => return true,
                n if n < 0 => return false,
                n => self.len += n as usize,
            }
        }
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes.0[..self.len]
    }

    pub fn as_str(&self) -> &str {
        std::str::from_utf8(self.as_bytes()).unwrap_or_default()
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// How many characters, for the dots.
    pub fn chars(&self) -> usize {
        self.as_str().chars().count()
    }
}

fn typed(text: &str) -> impl Iterator<Item = char> {
    text.chars().filter(|c| !c.is_control())
}

/// Zeroes that the compiler may not remove.
pub fn wipe(bytes: &mut [u8]) {
    for b in bytes {
        // SAFETY: a valid, aligned byte of the slice.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.clear();
        // SAFETY: the same memory as was locked.
        unsafe { libc::munlock(self.bytes.0.as_ptr().cast(), LIMIT) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_characters_come_and_go_and_are_wiped() {
        let mut s = Secret::default();
        assert!(s.push("aதமிழ்\r\n"));
        assert_eq!(s.as_str(), "aதமிழ்");
        s.pop();
        assert_eq!(s.as_str(), "aதமிழ");
        s.clear();
        s.pop();
        assert!(s.is_empty() && s.bytes.0.iter().all(|b| *b == 0));
    }

    #[test]
    fn no_two_secrets_share_a_page() {
        let (a, b) = (Secret::default(), Secret::default());
        let page = |s: &Secret| s.bytes.0.as_ptr() as usize / 4096;
        assert_ne!(page(&a), page(&b));
    }

    #[test]
    fn the_limit_is_512_bytes_and_nothing_is_cut() {
        let mut s = Secret::default();
        assert!(s.push(&"x".repeat(511)));
        assert!(!s.push("é"));
        assert_eq!(s.as_bytes().len(), 511);
        assert!(s.push("y"));
        assert!(!s.push("z"));
        let mut source: &[u8] = &[b'a'; 513];
        let mut t = Secret::default();
        assert!(!t.read_from(|buf| std::io::Read::read(&mut source, buf).unwrap() as isize));
    }
}
