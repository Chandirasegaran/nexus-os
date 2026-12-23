//! The sum being typed, with a cursor, so it can be changed in the middle.

/// Longest sum that can be typed or pasted.
pub const MAX: usize = 1000;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Entry {
    pub chars: Vec<char>,
    pub cursor: usize,
}

impl Entry {
    pub fn of(text: &str) -> Self {
        let chars: Vec<char> = text.chars().take(MAX).collect();
        let cursor = chars.len();
        Self { chars, cursor }
    }

    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    pub fn insert(&mut self, text: &str) {
        for c in text.chars() {
            if self.chars.len() >= MAX {
                break;
            }
            let c = if c.is_whitespace() { ' ' } else { c };
            if c.is_control() {
                continue;
            }
            self.chars.insert(self.cursor, c);
            self.cursor += 1;
        }
    }

    pub fn back(&mut self) {
        if self.cursor > 0 {
            self.cursor -= 1;
            self.chars.remove(self.cursor);
        }
    }

    pub fn delete(&mut self) {
        if self.cursor < self.chars.len() {
            self.chars.remove(self.cursor);
        }
    }

    pub fn left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    pub fn right(&mut self) {
        self.cursor = (self.cursor + 1).min(self.chars.len());
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    fn in_number(c: char) -> bool {
        c.is_ascii_alphanumeric() || c == '.' || c == ','
    }

    /// Where the number that ends at the cursor begins.
    fn number_start(&self) -> usize {
        let mut i = self.cursor;
        while i > 0 && Self::in_number(self.chars[i - 1]) {
            i -= 1;
        }
        i
    }

    /// CE: take away the last number, or the last sign if there is none.
    pub fn clear_number(&mut self) {
        let start = self.number_start();
        if start == self.cursor {
            self.back();
        } else {
            self.chars.drain(start..self.cursor);
            self.cursor = start;
        }
    }

    /// ±: put a minus before the number at the cursor, or take it away.
    pub fn flip_sign(&mut self) {
        // Over a closing bracket, the whole bracket changes sign.
        let mut start = self.number_start();
        if start == self.cursor && self.cursor > 0 && self.chars[self.cursor - 1] == ')' {
            let mut depth = 0;
            while start > 0 {
                start -= 1;
                match self.chars[start] {
                    ')' => depth += 1,
                    '(' => depth -= 1,
                    _ => {}
                }
                if depth == 0 {
                    break;
                }
            }
        }
        let is_sign = |i: usize| {
            matches!(self.chars[i], '-' | '−')
                && (i == 0 || "+-*/^(×÷−".contains(self.chars[i - 1]))
        };
        if start > 0 && is_sign(start - 1) {
            self.chars.remove(start - 1);
            self.cursor -= 1;
        } else {
            self.chars.insert(start, '−');
            self.cursor += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing_in_the_middle() {
        let mut e = Entry::of("12+34");
        e.left();
        e.left();
        e.left();
        e.insert("9");
        assert_eq!(e.text(), "129+34");
        e.back();
        e.delete();
        assert_eq!(e.text(), "1234");
    }

    #[test]
    fn sign_and_clear_entry() {
        let mut e = Entry::of("5+20");
        e.flip_sign();
        assert_eq!(e.text(), "5+−20");
        e.flip_sign();
        assert_eq!(e.text(), "5+20");
        e.clear_number();
        assert_eq!(e.text(), "5+");
        e.clear_number();
        assert_eq!(e.text(), "5");
        let mut e = Entry::of("2*(1+2)");
        e.flip_sign();
        assert_eq!(e.text(), "2*−(1+2)");
        let mut e = Entry::default();
        e.flip_sign();
        e.insert("3\n\u{7}");
        assert_eq!(e.text(), "−3 ");
    }

    #[test]
    fn length_is_limited() {
        let mut e = Entry::of(&"1".repeat(5000));
        e.insert("2");
        assert_eq!(e.chars.len(), MAX);
    }
}
