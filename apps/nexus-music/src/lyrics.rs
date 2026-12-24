//! Song words from a `.lrc` file beside the song, or from its tags.

use std::io::Read;
use std::path::Path;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Lyrics {
    pub lines: Vec<(u32, String)>,
    /// The lines carry times.
    pub timed: bool,
}

fn time(tag: &str) -> Option<u32> {
    let (m, s) = tag.split_once(':')?;
    let m: u32 = m.parse().ok()?;
    let s: f32 = s.parse().ok()?;
    (m < 1000 && (0.0..60.0).contains(&s)).then(|| m * 60_000 + (s * 1000.0).round() as u32)
}

pub fn parse(text: &str) -> Lyrics {
    let mut timed = Vec::new();
    let mut plain = Vec::new();
    for line in text.trim_start_matches('\u{feff}').lines().take(5000) {
        let mut rest = line.trim();
        let mut times = Vec::new();
        let mut tagged = false;
        while let Some((tag, after)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            tagged = true;
            times.extend(time(tag));
            rest = after.trim_start();
        }
        let words: String = rest.chars().filter(|c| !c.is_control()).take(500).collect();
        if times.is_empty() {
            // `[ar:...]` and the like say nothing to sing.
            if !tagged || !words.is_empty() {
                plain.push((0, words));
            }
        } else {
            timed.extend(times.into_iter().map(|t| (t, words.clone())));
        }
    }
    if timed.is_empty() {
        while plain.last().is_some_and(|l| l.1.is_empty()) {
            plain.pop();
        }
        Lyrics { lines: plain, timed: false }
    } else {
        timed.sort_by_key(|l| l.0);
        Lyrics { lines: timed, timed: true }
    }
}

impl Lyrics {
    /// The line being sung at `ms`.
    pub fn at(&self, ms: u32) -> Option<usize> {
        self.timed
            .then(|| self.lines.partition_point(|l| l.0 <= ms).checked_sub(1))
            .flatten()
    }
}

pub fn load(song: &Path) -> Lyrics {
    let mut text = Vec::new();
    let beside = song.with_extension("lrc");
    if beside.is_file()
        && let Ok(f) = std::fs::File::open(beside)
        && f.take(256 << 10).read_to_end(&mut text).is_ok()
    {
        return parse(&String::from_utf8_lossy(&text));
    }
    crate::tags::words(song).map(|t| parse(&t)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timed_and_plain() {
        let l = parse("[ar:Someone]\n[00:02.50]two\n[00:01]one\n[00:05][00:07]again");
        assert_eq!(l.lines.len(), 4);
        assert_eq!((l.at(0), l.at(1000), l.at(2600), l.at(99_000)), (None, Some(0), Some(1), Some(3)));
        let p = parse("first\n\nsecond\n\n");
        assert_eq!((p.lines.len(), p.timed, p.at(5)), (3, false, None));
    }
}
