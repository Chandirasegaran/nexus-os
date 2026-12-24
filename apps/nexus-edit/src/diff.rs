//! The difference between two texts, line by line, for the question asked when
//! another program changed a file with unsaved text.

use ropey::Rope;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Same,
    /// Only in the text here.
    Mine,
    /// Only in the file.
    Theirs,
    Skipped,
}

const CONTEXT: usize = 2;
const SHOWN: usize = 300;
const TABLE: usize = 4_000_000;

fn line(rope: &Rope, i: usize) -> String {
    rope.line(i)
        .chars()
        .take(200)
        .filter(|&c| c != '\n' && c != '\r')
        .collect()
}

pub fn lines(mine: &Rope, theirs: &Rope) -> Vec<(Mark, String)> {
    let (n, m) = (mine.len_lines(), theirs.len_lines());
    let mut start = 0;
    while start < n.min(m) && mine.line(start) == theirs.line(start) {
        start += 1;
    }
    let mut end = 0;
    while end < n.min(m) - start && mine.line(n - 1 - end) == theirs.line(m - 1 - end) {
        end += 1;
    }
    let (a, b) = (n - start - end, m - start - end);
    let mut out = Vec::new();
    if a + b == 0 {
        return out;
    }
    for i in start.saturating_sub(CONTEXT)..start {
        out.push((Mark::Same, line(mine, i)));
    }
    if a.saturating_mul(b) <= TABLE {
        // The longest run of lines both sides keep, in order.
        let left: Vec<String> = (start..start + a).map(|i| line(mine, i)).collect();
        let right: Vec<String> = (start..start + b).map(|i| line(theirs, i)).collect();
        let mut keep = vec![0u32; (a + 1) * (b + 1)];
        for i in (0..a).rev() {
            for j in (0..b).rev() {
                keep[i * (b + 1) + j] = if left[i] == right[j] {
                    keep[(i + 1) * (b + 1) + j + 1] + 1
                } else {
                    keep[(i + 1) * (b + 1) + j].max(keep[i * (b + 1) + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < a || j < b {
            if i < a && j < b && left[i] == right[j] {
                out.push((Mark::Same, left[i].clone()));
                i += 1;
                j += 1;
            } else if j >= b || (i < a && keep[(i + 1) * (b + 1) + j] >= keep[i * (b + 1) + j + 1])
            {
                out.push((Mark::Mine, left[i].clone()));
                i += 1;
            } else {
                out.push((Mark::Theirs, right[j].clone()));
                j += 1;
            }
        }
    } else {
        out.extend((start..start + a.min(SHOWN)).map(|i| (Mark::Mine, line(mine, i))));
        out.extend((start..start + b.min(SHOWN)).map(|i| (Mark::Theirs, line(theirs, i))));
    }
    for i in n - end..(n - end + CONTEXT).min(n) {
        out.push((Mark::Same, line(mine, i)));
    }
    if out.len() > SHOWN {
        out.truncate(SHOWN);
        out.push((Mark::Skipped, "… more".into()));
    }
    out
}
