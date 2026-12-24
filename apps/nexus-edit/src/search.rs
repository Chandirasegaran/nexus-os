//! Find and replace.

use regex::{Regex, RegexBuilder};
use ropey::Rope;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    pub case: bool,
    pub word: bool,
    pub regex: bool,
}

/// Text is searched in runs of whole lines of about this many bytes.
const BLOCK: usize = 1 << 20;
/// The places kept; more are only counted.
pub const KEPT: usize = 100_000;

pub fn build(q: &Query) -> Result<Regex, String> {
    let mut p = if q.regex {
        q.text.clone()
    } else {
        regex::escape(&q.text)
    };
    if q.word {
        p = format!(r"\b(?:{p})\b");
    }
    RegexBuilder::new(&p)
        .case_insensitive(!q.case)
        .multi_line(true)
        .size_limit(1 << 22)
        .build()
        .map_err(|e| {
            e.to_string()
                .lines()
                .last()
                .unwrap_or("not a pattern")
                .trim_start_matches("error: ")
                .to_owned()
        })
}

/// Call `found` with each block of whole lines and the place it starts at.
fn blocks(rope: &Rope, mut found: impl FnMut(&str, usize) -> bool) {
    let mut block = String::new();
    let mut start = 0;
    for chunk in rope.chunks() {
        block.push_str(chunk);
        if block.len() >= BLOCK
            && let Some(cut) = block.rfind('\n')
        {
            let rest = block.split_off(cut + 1);
            if !found(&block, start) {
                return;
            }
            start += block.chars().count();
            block = rest;
        }
    }
    found(&block, start);
}

#[derive(Debug, Clone, Default)]
pub struct Found {
    /// Places as (start, end) characters, ascending, up to [`KEPT`].
    pub places: Vec<(usize, usize)>,
    pub count: usize,
}

pub fn find_all(rope: &Rope, re: &Regex, mut stop: impl FnMut() -> bool) -> Found {
    let mut out = Found::default();
    blocks(rope, |block, start| {
        let (mut byte, mut chars) = (0, start);
        for m in re.find_iter(block) {
            if m.is_empty() {
                continue;
            }
            out.count += 1;
            if out.places.len() < KEPT {
                chars += block[byte..m.start()].chars().count();
                let len = m.as_str().chars().count();
                out.places.push((chars, chars + len));
                chars += len;
                byte = m.end();
            }
        }
        !stop()
    });
    out
}

/// Every replacement as an edit for `Buffer::splice`. With `regex`, `$1` and
/// the like stand for the groups.
pub fn replacements(
    rope: &Rope,
    re: &Regex,
    with: &str,
    expand: bool,
    within: Option<(usize, usize)>,
) -> Vec<(usize, usize, String)> {
    let mut out = Vec::new();
    blocks(rope, |block, start| {
        let (mut byte, mut chars) = (0, start);
        for c in re.captures_iter(block) {
            let m = c.get(0).map_or(0..0, |m| m.range());
            if m.is_empty() {
                continue;
            }
            chars += block[byte..m.start].chars().count();
            let len = block[m.clone()].chars().count();
            if within.is_none_or(|w| w == (chars, chars + len)) {
                let mut text = String::new();
                if expand {
                    c.expand(with, &mut text);
                } else {
                    text.push_str(with);
                }
                out.push((chars, chars + len, text));
            }
            chars += len;
            byte = m.end;
        }
        true
    });
    out
}
