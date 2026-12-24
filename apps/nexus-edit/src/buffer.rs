//! The text being edited: cursors, edits, undo without a limit, and the
//! editing commands. Places are counted in characters of the rope.

use ropey::Rope;
use unicode_segmentation::UnicodeSegmentation;

/// A cursor, with what it has selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sel {
    pub anchor: usize,
    pub head: usize,
}

impl Sel {
    pub fn at(i: usize) -> Self {
        Self { anchor: i, head: i }
    }
    pub fn start(self) -> usize {
        self.anchor.min(self.head)
    }
    pub fn end(self) -> usize {
        self.anchor.max(self.head)
    }
    pub fn is_empty(self) -> bool {
        self.anchor == self.head
    }
}

#[derive(Debug, Clone)]
pub struct Change {
    pub at: usize,
    pub removed: String,
    pub inserted: String,
}

/// What an edit is, to know which belong together in one undo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Typing,
    Backspace,
    Delete,
    Other,
}

#[derive(Debug, Clone)]
struct Group {
    changes: Vec<Change>,
    before: Vec<Sel>,
    after: Vec<Sel>,
    kind: Kind,
    id: u64,
}

pub struct Buffer {
    pub rope: Rope,
    /// Never empty, sorted, and not overlapping.
    pub sels: Vec<Sel>,
    undo: Vec<Group>,
    redo: Vec<Group>,
    next: u64,
    saved: Option<u64>,
    /// Counts every change of the text, for caches.
    pub version: u64,
    /// The first line touched since it was last taken.
    dirty_from: Option<usize>,
    pub tab: usize,
    pub spaces: bool,
}

pub fn word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || is_mark(c)
}

/// Combining marks, such as Tamil vowel signs, belong to their letter.
fn is_mark(c: char) -> bool {
    matches!(u32::from(c),
        0x0300..=0x036F | 0x0591..=0x05C7 | 0x064B..=0x065F | 0x0900..=0x0903 | 0x093A..=0x094F
        | 0x0B82 | 0x0BBE..=0x0BD7 | 0x0C00..=0x0C04 | 0x0C3E..=0x0C56 | 0x0D00..=0x0D03
        | 0x0D3B..=0x0D57 | 0x200C | 0x200D | 0xFE00..=0xFE0F)
}

/// How far around a place letters are looked at to find their borders.
const AROUND: usize = 64;

/// The borders of whole letters near `at`, as rope places.
pub fn borders(rope: &Rope, at: usize) -> Vec<usize> {
    let from = at.saturating_sub(AROUND);
    let to = (at + AROUND).min(rope.len_chars());
    let text = rope.slice(from..to).to_string();
    let mut chars = from;
    let mut out: Vec<usize> = text
        .graphemes(true)
        .map(|g| {
            let here = chars;
            chars += g.chars().count();
            here
        })
        .collect();
    out.push(to);
    out
}

pub fn next_letter(rope: &Rope, at: usize) -> usize {
    borders(rope, at)
        .into_iter()
        .find(|&b| b > at)
        .unwrap_or(rope.len_chars())
}

pub fn prev_letter(rope: &Rope, at: usize) -> usize {
    borders(rope, at)
        .into_iter()
        .rev()
        .find(|&b| b < at)
        .unwrap_or(0)
}

fn class(c: char) -> u8 {
    if c == '\n' {
        3
    } else if c.is_whitespace() {
        0
    } else if word_char(c) {
        1
    } else {
        2
    }
}

pub fn next_word(rope: &Rope, at: usize) -> usize {
    let mut chars = rope.chars_at(at);
    let mut i = at;
    let mut c = chars.next();
    while c.is_some_and(|c| class(c) == 0) {
        i += 1;
        c = chars.next();
    }
    let Some(first) = c else {
        return i;
    };
    i += 1;
    if class(first) == 3 {
        return i;
    }
    for c in chars {
        if class(c) != class(first) {
            break;
        }
        i += 1;
    }
    i
}

pub fn prev_word(rope: &Rope, at: usize) -> usize {
    let mut chars = rope.chars_at(at);
    let mut i = at;
    let mut c = chars.prev();
    while c.is_some_and(|c| class(c) == 0) {
        i -= 1;
        c = chars.prev();
    }
    let Some(first) = c else {
        return i;
    };
    i -= 1;
    if class(first) == 3 {
        return i;
    }
    while let Some(c) = chars.prev() {
        if class(c) != class(first) {
            break;
        }
        i -= 1;
    }
    i
}

/// The indent most lines use: (spaces, width).
pub fn find_indent(rope: &Rope) -> Option<(bool, usize)> {
    let (mut tabs, mut spaced) = (0, 0);
    let mut steps = [0usize; 9];
    let mut last = 0;
    for line in rope.lines().take(2000) {
        let mut chars = line.chars();
        match chars.next() {
            Some('\t') => tabs += 1,
            Some(' ') => {
                let n = 1 + chars.by_ref().take(64).take_while(|&c| c == ' ').count();
                spaced += 1;
                if n > last && n - last <= 8 {
                    steps[n - last] += 1;
                }
                last = n;
            }
            Some('\n') | None => {}
            _ => last = 0,
        }
    }
    if tabs == 0 && spaced == 0 {
        return None;
    }
    if tabs >= spaced {
        return Some((false, 4));
    }
    let width = (2..=8)
        .max_by_key(|&w| (steps[w], usize::from(w == 4)))
        .unwrap_or(4);
    Some((true, if steps[width] == 0 { 4 } else { width }))
}

impl Buffer {
    pub fn new(rope: Rope) -> Self {
        let (spaces, tab) = find_indent(&rope).unwrap_or((true, 4));
        Self {
            rope,
            sels: vec![Sel::at(0)],
            undo: Vec::new(),
            redo: Vec::new(),
            next: 1,
            saved: Some(0),
            version: 0,
            dirty_from: None,
            tab,
            spaces,
        }
    }

    fn state(&self) -> u64 {
        self.undo.last().map_or(0, |g| g.id)
    }

    pub fn modified(&self) -> bool {
        self.saved != Some(self.state())
    }

    /// What identifies the text as it is now, to mark it saved later.
    pub fn mark(&mut self) -> u64 {
        // Typing after this must not change what the mark stands for.
        if let Some(g) = self.undo.last_mut() {
            g.kind = Kind::Other;
        }
        self.state()
    }

    pub fn saved_at(&mut self, mark: u64) {
        self.saved = Some(mark);
    }

    /// The text is not what any file holds.
    pub fn never_saved(&mut self) {
        self.saved = None;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn take_dirty_from(&mut self) -> Option<usize> {
        self.dirty_from.take()
    }

    fn touched(&mut self, at: usize) {
        let line = self.rope.char_to_line(at.min(self.rope.len_chars()));
        self.dirty_from = Some(self.dirty_from.map_or(line, |d| d.min(line)));
        self.version += 1;
    }

    fn apply(&mut self, at: usize, remove: usize, insert: &str) -> Change {
        let removed = self.rope.slice(at..at + remove).to_string();
        self.rope.remove(at..at + remove);
        self.rope.insert(at, insert);
        self.touched(at);
        Change {
            at,
            removed,
            inserted: insert.to_owned(),
        }
    }

    fn record(&mut self, changes: Vec<Change>, before: Vec<Sel>, kind: Kind) {
        if changes
            .iter()
            .all(|c| c.removed.is_empty() && c.inserted.is_empty())
        {
            return;
        }
        self.redo.clear();
        let id = self.next;
        self.next += 1;
        let after = self.sels.clone();
        if kind != Kind::Other
            && let Some(last) = self.undo.last_mut()
            && last.kind == kind
            && last.after == before
            && !(kind == Kind::Typing && breaks(last, &changes))
        {
            last.changes.extend(changes);
            last.after = after;
            last.id = id;
            return;
        }
        self.undo.push(Group {
            changes,
            before,
            after,
            kind,
            id,
        });
    }

    /// Replace ranges, given in ascending order and not overlapping, with one
    /// undo step. The cursors end behind what was put in.
    pub fn splice(&mut self, edits: Vec<(usize, usize, String)>, kind: Kind) {
        let before = self.sels.clone();
        let mut delta = 0isize;
        let mut changes = Vec::with_capacity(edits.len());
        let mut sels = Vec::with_capacity(edits.len());
        for (from, to, text) in edits {
            let at = from.saturating_add_signed(delta);
            let n = text.chars().count();
            changes.push(self.apply(at, to - from, &text));
            sels.push(Sel::at(at + n));
            delta += n as isize - (to - from) as isize;
        }
        if !sels.is_empty() {
            self.sels = sels;
        }
        self.tidy();
        self.record(changes, before, kind);
    }

    /// Put `text` at every cursor, over what each has selected.
    pub fn insert(&mut self, text: &str) {
        let kind = if text.chars().count() == 1 && text != "\n" {
            Kind::Typing
        } else {
            Kind::Other
        };
        let kind = if self.sels.iter().any(|s| !s.is_empty()) {
            Kind::Other
        } else {
            kind
        };
        self.splice(
            self.sels
                .iter()
                .map(|s| (s.start(), s.end(), text.to_owned()))
                .collect(),
            kind,
        );
    }

    /// One line of the clipboard for each cursor, when they match.
    pub fn paste(&mut self, text: &str) {
        let lines: Vec<&str> = text
            .strip_suffix('\n')
            .unwrap_or(text)
            .split('\n')
            .collect();
        if self.sels.len() > 1 && lines.len() == self.sels.len() {
            let edits = self
                .sels
                .iter()
                .zip(lines)
                .map(|(s, l)| (s.start(), s.end(), l.to_owned()))
                .collect();
            self.splice(edits, Kind::Other);
        } else {
            self.splice(
                self.sels
                    .iter()
                    .map(|s| (s.start(), s.end(), text.to_owned()))
                    .collect(),
                Kind::Other,
            );
        }
    }

    /// Backspace, Delete, or with a word: cut away from every cursor.
    pub fn delete(&mut self, back: bool, word: bool) {
        let mut edits: Vec<(usize, usize, String)> = Vec::new();
        let mut selected = false;
        for s in &self.sels {
            let (mut from, mut to) = (s.start(), s.end());
            if s.is_empty() {
                if back {
                    from = if word {
                        prev_word(&self.rope, from)
                    } else {
                        self.back_from(from)
                    };
                } else {
                    to = if word {
                        next_word(&self.rope, to)
                    } else {
                        next_letter(&self.rope, to)
                    };
                }
            } else {
                selected = true;
            }
            if let Some(last) = edits.last_mut()
                && from < last.1
            {
                last.1 = last.1.max(to);
            } else {
                edits.push((from, to, String::new()));
            }
        }
        let kind = match (selected || word, back) {
            (true, _) => Kind::Other,
            (false, true) => Kind::Backspace,
            (false, false) => Kind::Delete,
        };
        self.splice(edits, kind);
    }

    /// Backspace takes one typed character, so a vowel sign can be retyped,
    /// but a whole emoji; in indentation it goes back to the last stop.
    fn back_from(&self, at: usize) -> usize {
        if at == 0 {
            return 0;
        }
        let line = self.rope.char_to_line(at);
        let start = self.rope.line_to_char(line);
        let column = at - start;
        if self.spaces
            && column > 0
            && column <= 256
            && self.rope.slice(start..at).chars().all(|c| c == ' ')
        {
            return start + (column - 1) / self.tab * self.tab;
        }
        let letter = prev_letter(&self.rope, at);
        let text = self.rope.slice(letter..at).to_string();
        let emoji = text
            .chars()
            .any(|c| u32::from(c) >= 0x1F000 || matches!(u32::from(c), 0x200D | 0xFE0F | 0x20E3));
        if emoji || text == "\r\n" {
            letter
        } else {
            at - 1
        }
    }

    pub fn undo(&mut self) -> bool {
        let Some(g) = self.undo.pop() else {
            return false;
        };
        for c in g.changes.iter().rev() {
            let n = c.inserted.chars().count();
            self.rope.remove(c.at..c.at + n);
            self.rope.insert(c.at, &c.removed);
            self.touched(c.at);
        }
        self.sels = g.before.clone();
        self.redo.push(g);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(g) = self.redo.pop() else {
            return false;
        };
        for c in &g.changes {
            let n = c.removed.chars().count();
            self.rope.remove(c.at..c.at + n);
            self.rope.insert(c.at, &c.inserted);
            self.touched(c.at);
        }
        self.sels = g.after.clone();
        self.undo.push(g);
        true
    }

    /// Another program's content, as one step that can be undone.
    pub fn replace_all_text(&mut self, new: &Rope) {
        let before = self.sels.clone();
        let old_len = self.rope.len_chars();
        // Only the part that differs is kept for undo.
        let same_start = self
            .rope
            .chars()
            .zip(new.chars())
            .take_while(|(a, b)| a == b)
            .count();
        let mut a = self.rope.chars_at(old_len);
        let mut b = new.chars_at(new.len_chars());
        let limit = old_len.min(new.len_chars()) - same_start;
        let mut same_end = 0;
        while same_end < limit && a.prev() == b.prev() {
            same_end += 1;
        }
        let inserted = new
            .slice(same_start..new.len_chars() - same_end)
            .to_string();
        let change = self.apply(same_start, old_len - same_start - same_end, &inserted);
        for s in &mut self.sels {
            s.anchor = s.anchor.min(self.rope.len_chars());
            s.head = s.head.min(self.rope.len_chars());
        }
        self.tidy();
        self.record(vec![change], before, Kind::Other);
    }

    /// Sort the cursors and join those that overlap.
    pub fn tidy(&mut self) {
        let len = self.rope.len_chars();
        for s in &mut self.sels {
            s.anchor = s.anchor.min(len);
            s.head = s.head.min(len);
        }
        self.sels.sort_by_key(|s| (s.start(), s.end()));
        let mut out: Vec<Sel> = Vec::with_capacity(self.sels.len());
        for &s in &self.sels {
            if let Some(last) = out.last_mut()
                && (s.start() < last.end()
                    || (s.start() == last.end() && (s.is_empty() || last.is_empty())))
            {
                let (start, end) = (last.start(), last.end().max(s.end()));
                let forward = last.head >= last.anchor;
                *last = if forward {
                    Sel {
                        anchor: start,
                        head: end,
                    }
                } else {
                    Sel {
                        anchor: end,
                        head: start,
                    }
                };
                continue;
            }
            out.push(s);
        }
        self.sels = out;
    }

    pub fn set(&mut self, s: Sel) {
        self.sels = vec![s];
        self.tidy();
    }

    pub fn primary(&self) -> Sel {
        *self.sels.last().unwrap_or(&Sel::at(0))
    }

    /// Move every cursor; `keep` leaves the anchors where they are.
    pub fn each(&mut self, keep: bool, mut to: impl FnMut(&Rope, Sel) -> usize) {
        for s in &mut self.sels {
            s.head = to(&self.rope, *s);
            if !keep {
                s.anchor = s.head;
            }
        }
        self.tidy();
    }

    pub fn line_col(&self, at: usize) -> (usize, usize) {
        let line = self.rope.char_to_line(at);
        (line, at - self.rope.line_to_char(line))
    }

    /// Where the text of a line ends, before its end of line.
    pub fn line_end(&self, line: usize) -> usize {
        line_end(&self.rope, line)
    }

    /// Home: to the first letter, or to the very start when there already.
    pub fn home(rope: &Rope, at: usize) -> usize {
        let start = rope.line_to_char(rope.char_to_line(at));
        let first = start
            + rope
                .chars_at(start)
                .take_while(|&c| c == ' ' || c == '\t')
                .count();
        if at == first { start } else { first }
    }

    pub fn selected(&self) -> usize {
        self.sels.iter().map(|s| s.end() - s.start()).sum()
    }

    /// The selected text; without a selection, the whole line.
    pub fn copy(&self) -> String {
        let parts: Vec<String> = if self.sels.iter().all(|s| s.is_empty()) {
            self.blocks()
                .into_iter()
                .map(|(a, b)| {
                    let mut t = self
                        .rope
                        .slice(self.rope.line_to_char(a)..self.line_end(b))
                        .to_string();
                    t.push('\n');
                    t
                })
                .collect()
        } else {
            self.sels
                .iter()
                .filter(|s| !s.is_empty())
                .map(|s| self.rope.slice(s.start()..s.end()).to_string())
                .collect()
        };
        if self.sels.iter().all(|s| s.is_empty()) {
            parts.concat()
        } else {
            parts.join("\n")
        }
    }

    pub fn cut(&mut self) -> String {
        let text = self.copy();
        if self.sels.iter().all(|s| s.is_empty()) {
            self.delete_lines();
        } else {
            self.delete(true, false);
        }
        text
    }

    /// The runs of lines the cursors touch, as (first, last), joined.
    fn blocks(&self) -> Vec<(usize, usize)> {
        let mut out: Vec<(usize, usize)> = Vec::new();
        for s in &self.sels {
            let a = self.rope.char_to_line(s.start());
            let mut b = self.rope.char_to_line(s.end());
            // A selection that stops at the start of a line leaves it be.
            if b > a && self.rope.line_to_char(b) == s.end() {
                b -= 1;
            }
            match out.last_mut() {
                Some(last) if a <= last.1 + 1 => last.1 = last.1.max(b),
                _ => out.push((a, b)),
            }
        }
        out
    }

    pub fn delete_lines(&mut self) {
        let edits = self
            .blocks()
            .into_iter()
            .map(|(a, b)| {
                let mut from = self.rope.line_to_char(a);
                let to = if b + 1 < self.rope.len_lines() {
                    self.rope.line_to_char(b + 1)
                } else {
                    // The last line goes with the break before it.
                    if a > 0 {
                        from = self.line_end(a - 1);
                    }
                    self.rope.len_chars()
                };
                (from, to, String::new())
            })
            .collect();
        self.splice(edits, Kind::Other);
    }

    /// Enter: a new line indented like this one.
    pub fn newline(&mut self) {
        let edits = self
            .sels
            .iter()
            .map(|s| {
                let start = self.rope.line_to_char(self.rope.char_to_line(s.start()));
                let indent: String = self
                    .rope
                    .chars_at(start)
                    .take(s.start() - start)
                    .take_while(|&c| c == ' ' || c == '\t')
                    .collect();
                let before = (s.start() > start).then(|| self.rope.char(s.start() - 1));
                let deeper = matches!(before, Some('{' | '(' | '[' | ':'));
                let mut text = format!("\n{indent}");
                if deeper {
                    text.push_str(&self.unit());
                }
                (s.start(), s.end(), text)
            })
            .collect();
        self.splice(edits, Kind::Other);
    }

    fn unit(&self) -> String {
        if self.spaces {
            " ".repeat(self.tab)
        } else {
            "\t".into()
        }
    }

    /// Tab: indent the selected lines, or put space up to the next stop.
    pub fn tab_key(&mut self) {
        let many = self
            .sels
            .iter()
            .any(|s| self.rope.char_to_line(s.start()) != self.rope.char_to_line(s.end()));
        if many {
            self.indent(true);
            return;
        }
        let edits = self
            .sels
            .iter()
            .map(|s| {
                let text = if self.spaces {
                    let (_, column) = self.line_col(s.start());
                    " ".repeat(self.tab - column % self.tab)
                } else {
                    "\t".into()
                };
                (s.start(), s.end(), text)
            })
            .collect();
        self.splice(edits, Kind::Other);
    }

    pub fn indent(&mut self, deeper: bool) {
        let before = self.sels.clone();
        let mut changes = Vec::new();
        let unit = self.unit();
        // From the end, so places before stay true.
        for (a, b) in self.blocks().into_iter().rev() {
            for line in (a..=b).rev() {
                let start = self.rope.line_to_char(line);
                let (remove, add) = if deeper {
                    if self.line_end(line) == start {
                        continue;
                    }
                    (0, unit.as_str())
                } else {
                    let mut n = 0;
                    for c in self.rope.chars_at(start).take(self.tab) {
                        match c {
                            ' ' => n += 1,
                            '\t' if n == 0 => {
                                n = 1;
                                break;
                            }
                            _ => break,
                        }
                    }
                    if n == 0 {
                        continue;
                    }
                    (n, "")
                };
                let added = add.chars().count();
                let shift = |p: &mut usize| {
                    if *p > start || (*p == start && remove == 0 && added > 0) {
                        *p = (*p + added).saturating_sub(remove).max(start);
                    }
                };
                changes.push(self.apply(start, remove, add));
                for s in &mut self.sels {
                    shift(&mut s.anchor);
                    shift(&mut s.head);
                }
            }
        }
        self.tidy();
        self.record(changes, before, Kind::Other);
    }

    /// Move the lines the cursors are on up or down by one.
    pub fn move_lines(&mut self, down: bool) {
        let blocks = self.blocks();
        let last = self.rope.len_lines() - 1;
        if blocks
            .iter()
            .any(|&(a, b)| if down { b >= last } else { a == 0 })
        {
            return;
        }
        let before = self.sels.clone();
        let mut changes = Vec::new();
        let order: Vec<(usize, usize)> = if down {
            blocks.into_iter().rev().collect()
        } else {
            blocks
        };
        for (a, b) in order {
            // The pair of lines that trade places.
            let (top, mid, end) = if down {
                (a, b + 1, b + 1)
            } else {
                (a - 1, a, b)
            };
            let start = self.rope.line_to_char(top);
            let stop = self.line_end(end);
            let split = self.rope.line_to_char(mid);
            let first = self.rope.slice(start..split - 1).to_string();
            let second = self.rope.slice(split..stop).to_string();
            let joined = format!("{second}\n{first}");
            let (n1, n2) = (first.chars().count() + 1, second.chars().count() + 1);
            changes.push(self.apply(start, stop - start, &joined));
            for s in &mut self.sels {
                for p in [&mut s.anchor, &mut s.head] {
                    if *p >= start && *p <= stop {
                        if *p < split {
                            *p += n2;
                        } else {
                            *p -= n1;
                        }
                        // A selection to the start of the next line stays.
                        *p = (*p).min(start + joined.chars().count());
                    }
                }
            }
        }
        self.tidy();
        self.record(changes, before, Kind::Other);
    }

    /// Copy the lines the cursors are on, below them.
    pub fn copy_lines(&mut self, down: bool) {
        let before = self.sels.clone();
        let mut changes = Vec::new();
        for (a, b) in self.blocks().into_iter().rev() {
            let start = self.rope.line_to_char(a);
            let stop = self.line_end(b);
            let text = self.rope.slice(start..stop).to_string();
            let add = format!("\n{text}");
            let n = add.chars().count();
            changes.push(self.apply(stop, 0, &add));
            for s in &mut self.sels {
                for p in [&mut s.anchor, &mut s.head] {
                    if *p > stop || (down && *p >= start) {
                        *p += n;
                    }
                }
            }
        }
        self.tidy();
        self.record(changes, before, Kind::Other);
    }

    /// Add a cursor on the line above or below, in the same column.
    pub fn add_cursor(&mut self, down: bool) {
        let s = if down { self.primary() } else { self.sels[0] };
        let (line, column) = self.line_col(s.head);
        let to = if down { line + 1 } else { line.wrapping_sub(1) };
        if to >= self.rope.len_lines() {
            return;
        }
        let at = (self.rope.line_to_char(to) + column).min(self.line_end(to));
        self.sels.push(Sel::at(at));
        self.tidy();
    }

    pub fn word_at(&self, at: usize) -> Sel {
        let len = self.rope.len_chars();
        let on = |i: usize| i < len && word_char(self.rope.char(i));
        let mut a = at.min(len);
        let mut b = a;
        while a > 0 && on(a - 1) {
            a -= 1;
        }
        while on(b) {
            b += 1;
        }
        if a == b && b < len && self.rope.char(b) != '\n' {
            b += 1;
        }
        Sel { anchor: a, head: b }
    }

    pub fn line_at(&self, at: usize) -> Sel {
        let line = self.rope.char_to_line(at);
        let end = if line + 1 < self.rope.len_lines() {
            self.rope.line_to_char(line + 1)
        } else {
            self.rope.len_chars()
        };
        Sel {
            anchor: self.rope.line_to_char(line),
            head: end,
        }
    }

    /// Ctrl+D: take the word, then each next place with the same text.
    pub fn next_same(&mut self) {
        let last = self.primary();
        if last.is_empty() {
            let w = self.word_at(last.head);
            if let Some(s) = self.sels.last_mut() {
                *s = w;
            }
            self.tidy();
            return;
        }
        let want = self.rope.slice(last.start()..last.end()).to_string();
        let found =
            find_from(&self.rope, &want, last.end()).or_else(|| find_from(&self.rope, &want, 0));
        if let Some(at) = found {
            let s = Sel {
                anchor: at,
                head: at + want.chars().count(),
            };
            if !self
                .sels
                .iter()
                .any(|o| o.start() < s.end() && s.start() < o.end())
            {
                self.sels.push(s);
                // The newest stays the primary one.
                self.sels.sort_by_key(|o| o.start());
                if let Some(i) = self.sels.iter().position(|&o| o == s) {
                    self.sels[i..].rotate_left(1);
                }
            }
        }
    }

    /// The bracket that pairs with the one beside the cursor.
    pub fn matching(&self) -> Option<(usize, usize)> {
        let at = self.primary().head;
        let len = self.rope.len_chars();
        [at.checked_sub(1), Some(at)]
            .into_iter()
            .flatten()
            .filter(|&i| i < len)
            .find_map(|i| {
                let c = self.rope.char(i);
                let (other, forward) = match c {
                    '(' => (')', true),
                    '[' => (']', true),
                    '{' => ('}', true),
                    ')' => ('(', false),
                    ']' => ('[', false),
                    '}' => ('{', false),
                    _ => return None,
                };
                let mut depth = 0;
                let mut chars = self.rope.chars_at(if forward { i + 1 } else { i });
                for n in 1..200_000 {
                    let (d, j) = if forward {
                        (chars.next()?, i + n)
                    } else {
                        (chars.prev()?, i.checked_sub(n)?)
                    };
                    if d == c {
                        depth += 1;
                    } else if d == other {
                        if depth == 0 {
                            return Some((i, j));
                        }
                        depth -= 1;
                    }
                }
                None
            })
    }
}

pub fn line_end(rope: &Rope, line: usize) -> usize {
    if line + 1 >= rope.len_lines() {
        return rope.len_chars();
    }
    let next = rope.line_to_char(line + 1);
    let mut end = next - 1;
    // A return kept in a file with mixed ends belongs to the end of line.
    if end > rope.line_to_char(line) && rope.char(end - 1) == '\r' {
        end -= 1;
    }
    end
}

/// Whether the new typing starts a new word, and so a new undo step.
fn breaks(last: &Group, new: &[Change]) -> bool {
    let space = |c: &Change| c.inserted.chars().all(char::is_whitespace);
    match (last.changes.last(), new.first()) {
        (Some(a), Some(b)) => space(a) && !space(b),
        _ => false,
    }
}

/// The next place of `want`, looked for block by block.
fn find_from(rope: &Rope, want: &str, from: usize) -> Option<usize> {
    let mut start = from;
    let len = rope.len_chars();
    let n = want.chars().count();
    while start < len {
        let end = (start + (1 << 16) + n).min(len);
        let block = rope.slice(start..end).to_string();
        if let Some(byte) = block.find(want) {
            return Some(start + block[..byte].chars().count());
        }
        if end == len {
            break;
        }
        start = end - n + 1;
    }
    None
}
