//! Keyboard focus over a flat list of controls.

use iced::keyboard::{Key, Modifiers, key::Named};

/// Which of `len` controls has the keyboard, if any.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Ring {
    pub at: Option<usize>,
}

/// What a key meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Moved,
    Activate(usize),
    Cancel,
    Ignored,
}

impl Ring {
    pub const fn first() -> Self {
        Self { at: Some(0) }
    }

    pub fn is(&self, i: usize) -> bool {
        self.at == Some(i)
    }

    /// Move by `step`, wrapping.
    pub fn step(&mut self, step: isize, len: usize) {
        if len == 0 {
            self.at = None;
            return;
        }
        let len = len as isize;
        let at = match self.at {
            Some(i) => (i as isize + step).rem_euclid(len),
            None if step > 0 => 0,
            None => len - 1,
        };
        self.at = Some(at as usize);
    }

    /// `columns` is how far Up and Down jump in a grid; 1 for a list.
    pub fn key(&mut self, key: &Key, modifiers: Modifiers, len: usize, columns: usize) -> Act {
        let Key::Named(named) = key else {
            return Act::Ignored;
        };
        let step = match named {
            Named::Tab if modifiers.shift() => -1,
            Named::Tab => 1,
            Named::ArrowDown => columns as isize,
            Named::ArrowUp => -(columns as isize),
            Named::ArrowRight => 1,
            Named::ArrowLeft => -1,
            Named::Home => {
                self.at = (len > 0).then_some(0);
                return Act::Moved;
            }
            Named::End => {
                self.at = len.checked_sub(1);
                return Act::Moved;
            }
            Named::Enter | Named::Space => {
                return match self.at {
                    Some(i) if i < len => Act::Activate(i),
                    _ => Act::Ignored,
                };
            }
            Named::Escape => return Act::Cancel,
            _ => return Act::Ignored,
        };
        self.step(step, len);
        Act::Moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_wraps_and_activates() {
        let mut r = Ring::default();
        let none = Modifiers::empty();
        let key = |n| Key::Named(n);
        r.key(&key(Named::ArrowUp), none, 3, 1);
        assert_eq!(r.at, Some(2));
        r.key(&key(Named::Tab), none, 3, 1);
        assert_eq!(r.at, Some(0));
        assert_eq!(r.key(&key(Named::Enter), none, 3, 1), Act::Activate(0));
        r.step(1, 0);
        assert_eq!(r.at, None);
    }
}
