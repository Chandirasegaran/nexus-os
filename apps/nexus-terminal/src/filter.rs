//! The byte stream on its way from the program to the emulator.
//!
//! `alacritty_terminal` does the emulation. This pass in front of it adds what
//! it lacks (OSC 7, 9, 777 and 133, and SGR 5 "blink") and caps the two things
//! that would otherwise grow without limit: the length of an OSC string and the
//! number of combining marks stacked on one cell.

use unicode_width::UnicodeWidthChar;

/// Longest OSC string handed on. Enough for a large OSC 52 clipboard.
pub const MAX_OSC: usize = 1 << 20;
/// Longest OSC this filter reads itself.
const MAX_OWN: usize = 4096;
/// Combining marks kept per printed character.
pub const MAX_MARKS: u32 = 16;
/// Underline colour that stands for "blinking". It is only looked at on cells
/// without an underline, where the colour has no other use.
pub const BLINK_RGB: (u8, u8, u8) = (1, 2, 3);
const BLINK_ON: &[u8] = b"\x1b[58:2::1:2:3m";
const BLINK_OFF: &[u8] = b"\x1b[59m";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mark {
    /// OSC 7: the shell's working folder.
    Cwd(String),
    /// OSC 9 and OSC 777.
    Notify {
        title: String,
        body: String,
    },
    PromptStart,
    CommandLine,
    OutputStart,
    CommandEnd(Option<i32>),
}

#[derive(Debug)]
pub enum Out<'a> {
    Bytes(&'a [u8]),
    Mark(Mark),
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
enum State {
    #[default]
    Ground,
    Esc,
    Csi,
    Osc,
    OscEsc,
}

#[derive(Debug, Default)]
pub struct Filter {
    state: State,
    params: Vec<u8>,
    osc: Vec<u8>,
    osc_len: usize,
    marks: u32,
    /// The first bytes of a character split between two reads.
    partial: Vec<u8>,
}

impl Filter {
    pub fn feed(&mut self, input: &[u8], out: &mut dyn FnMut(Out<'_>)) {
        let joined;
        let input = if self.partial.is_empty() {
            input
        } else {
            self.partial.extend_from_slice(input);
            joined = std::mem::take(&mut self.partial);
            &joined[..]
        };
        // `from..i` is waiting to be handed on.
        let mut from = 0;
        let mut i = 0;
        macro_rules! flush {
            ($to:expr) => {
                if $to > from {
                    out(Out::Bytes(&input[from..$to]));
                }
            };
        }
        while i < input.len() {
            let b = input[i];
            match self.state {
                State::Ground => {
                    if b == 0x1b {
                        self.state = State::Esc;
                    } else if (0x20..0x7f).contains(&b) {
                        self.marks = 0;
                    } else if b >= 0x80 {
                        let need = match b {
                            0xc2..=0xdf => 2,
                            0xe0..=0xef => 3,
                            0xf0..=0xf4 => 4,
                            _ => 1,
                        };
                        if i + need > input.len() {
                            if input[i + 1..].iter().all(|c| c & 0xc0 == 0x80) {
                                flush!(i);
                                self.partial = input[i..].to_vec();
                                return;
                            }
                        } else if let Some(c) = std::str::from_utf8(&input[i..i + need])
                            .ok()
                            .and_then(|s| s.chars().next())
                        {
                            if c.width() == Some(0) {
                                self.marks = self.marks.saturating_add(1);
                                if self.marks > MAX_MARKS {
                                    flush!(i);
                                    from = i + need;
                                }
                            } else {
                                self.marks = 0;
                            }
                            i += need;
                            continue;
                        }
                    }
                }
                State::Esc => match b {
                    b'[' => {
                        self.state = State::Csi;
                        self.params.clear();
                    }
                    b']' => {
                        self.state = State::Osc;
                        self.osc.clear();
                        self.osc_len = 0;
                    }
                    0x1b => {}
                    _ => self.state = State::Ground,
                },
                State::Csi => match b {
                    0x30..=0x3f => {
                        if self.params.len() < 256 {
                            self.params.push(b);
                        }
                    }
                    0x40..=0x7e => {
                        self.state = State::Ground;
                        if b == b'm'
                            && let Some(on) = blink_change(&self.params)
                        {
                            flush!(i + 1);
                            from = i + 1;
                            out(Out::Bytes(if on { BLINK_ON } else { BLINK_OFF }));
                        }
                        // REP repeats the last character, marks included.
                        if b == b'b' {
                            self.marks = 0;
                        }
                    }
                    0x1b => self.state = State::Esc,
                    0x18 | 0x1a => self.state = State::Ground,
                    _ => {}
                },
                State::Osc => match b {
                    0x07 | 0x18 | 0x1a => {
                        if self.osc_len > MAX_OSC {
                            from = i;
                        }
                        flush!(i + 1);
                        from = i + 1;
                        self.finish_osc(b == 0x07, out);
                    }
                    0x1b => {
                        if self.osc_len > MAX_OSC {
                            from = i;
                        }
                        self.state = State::OscEsc;
                    }
                    _ => {
                        self.osc_len += 1;
                        if self.osc.len() < MAX_OWN {
                            self.osc.push(b);
                        }
                        if self.osc_len == MAX_OSC + 1 {
                            flush!(i);
                        }
                        if self.osc_len > MAX_OSC {
                            from = i + 1;
                        }
                    }
                },
                State::OscEsc => {
                    if b == b'\\' {
                        flush!(i + 1);
                        from = i + 1;
                        self.finish_osc(true, out);
                    } else {
                        // Any other escape also ends the string.
                        self.finish_osc(false, out);
                        self.state = State::Esc;
                        continue;
                    }
                }
            }
            i += 1;
        }
        // Inside an over-long OSC the rest is dropped.
        if !(self.state == State::Osc && self.osc_len > MAX_OSC) {
            flush!(input.len());
        }
    }

    fn finish_osc(&mut self, complete: bool, out: &mut dyn FnMut(Out<'_>)) {
        self.state = State::Ground;
        if complete
            && self.osc_len <= MAX_OWN
            && let Some(mark) = parse_osc(&self.osc)
        {
            out(Out::Mark(mark));
        }
    }
}

/// What an SGR sequence does to blinking: `Some(true)` turns it on.
fn blink_change(params: &[u8]) -> Option<bool> {
    let mut change = None;
    let mut skip = 0;
    let mut parts = params.split(|&b| b == b';').peekable();
    while let Some(p) = parts.next() {
        if skip > 0 {
            skip -= 1;
            continue;
        }
        match p {
            // A reset also resets the underline colour in the emulator.
            b"" | b"0" => change = None,
            b"5" | b"6" => change = Some(true),
            b"25" => change = Some(false),
            // 38;5;n and 38;2;r;g;b carry numbers that are not attributes.
            b"38" | b"48" | b"58" => match parts.peek() {
                Some(&b"5") => skip = 2,
                Some(&b"2") => skip = 4,
                _ => {}
            },
            _ => {}
        }
    }
    change
}

fn parse_osc(osc: &[u8]) -> Option<Mark> {
    let s = std::str::from_utf8(osc).ok()?;
    let (code, rest) = s.split_once(';').unwrap_or((s, ""));
    match code {
        "7" => {
            let path = rest.strip_prefix("file://")?;
            let path = &path[path.find('/')?..];
            Some(Mark::Cwd(percent_decode(path)?))
        }
        // "9;4;…" is a progress report, not a message.
        "9" if !rest.is_empty() && !rest.starts_with("4;") => Some(Mark::Notify {
            title: String::new(),
            body: clean(rest),
        }),
        "777" => {
            let rest = rest.strip_prefix("notify;")?;
            let (title, body) = rest.split_once(';').unwrap_or((rest, ""));
            Some(Mark::Notify {
                title: clean(title),
                body: clean(body),
            })
        }
        "133" => match rest.split(';').next()? {
            "A" => Some(Mark::PromptStart),
            "B" => Some(Mark::CommandLine),
            "C" => Some(Mark::OutputStart),
            "D" => Some(Mark::CommandEnd(
                rest.split(';').nth(1).and_then(|n| n.parse().ok()),
            )),
            _ => None,
        },
        _ => None,
    }
}

fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(hex) = b.get(i + 1..i + 3)
            && let Ok(v) = u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    let s = String::from_utf8(out).ok()?;
    (!s.contains('\0')).then_some(s)
}

/// Text from a program, made safe to show: no control or direction-override
/// characters, and no longer than 256 characters.
pub fn clean(s: &str) -> String {
    s.chars()
        .filter(|&c| {
            !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take(256)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(chunks: &[&[u8]]) -> (Vec<u8>, Vec<Mark>) {
        let mut f = Filter::default();
        let (mut bytes, mut marks) = (Vec::new(), Vec::new());
        for c in chunks {
            f.feed(c, &mut |o| match o {
                Out::Bytes(b) => bytes.extend_from_slice(b),
                Out::Mark(m) => marks.push(m),
            });
        }
        (bytes, marks)
    }

    #[test]
    fn plain_text_passes_unchanged() {
        let s = "hello தமிழ் 😀 \x1b[31mred\x1b[0m".as_bytes();
        assert_eq!(run(&[s]).0, s);
        // Split at every byte: nothing lost, nothing changed.
        let parts: Vec<&[u8]> = s.chunks(1).collect();
        assert_eq!(run(&parts).0, s);
    }

    #[test]
    fn marks_are_read_with_both_terminators() {
        let (_, m) = run(&[
            b"\x1b]7;file://host/home/a%20b\x07\x1b]133;A\x1b\\\x1b]133;D;2\x07",
            b"\x1b]777;notify;Build;done\x07\x1b]9;hi\x07\x1b]9;4;1;50\x07",
        ]);
        assert_eq!(
            m,
            [
                Mark::Cwd("/home/a b".into()),
                Mark::PromptStart,
                Mark::CommandEnd(Some(2)),
                Mark::Notify {
                    title: "Build".into(),
                    body: "done".into()
                },
                Mark::Notify {
                    title: String::new(),
                    body: "hi".into()
                },
            ]
        );
    }

    #[test]
    fn long_osc_and_stacked_marks_are_capped() {
        let mut s = b"\x1b]0;".to_vec();
        s.extend(std::iter::repeat_n(b'x', MAX_OSC * 3));
        s.extend_from_slice(b"\x07after");
        let out = run(&[&s]).0;
        assert!(out.len() < MAX_OSC + 100, "{}", out.len());
        assert!(out.ends_with(b"\x07after"));
        // The same in small reads.
        let parts: Vec<&[u8]> = s.chunks(4096).collect();
        assert!(run(&parts).0.len() < MAX_OSC + 100);

        let s = format!("a{}b", "\u{301}".repeat(100_000));
        let out = String::from_utf8(run(&[s.as_bytes()]).0).unwrap();
        assert_eq!(out.chars().count(), 2 + MAX_MARKS as usize);
    }

    #[test]
    fn blink_is_added_after_sgr_and_colour_numbers_are_not_blink() {
        assert_eq!(blink_change(b"5"), Some(true));
        assert_eq!(blink_change(b"1;5;31"), Some(true));
        assert_eq!(blink_change(b"25"), Some(false));
        assert_eq!(blink_change(b"38;5;5"), None);
        assert_eq!(blink_change(b"48;2;5;5;5"), None);
        assert_eq!(blink_change(b"5;0"), None);
        let out = run(&[b"\x1b[5mX"]).0;
        assert_eq!(out, b"\x1b[5m\x1b[58:2::1:2:3mX");
    }

    #[test]
    fn titles_lose_controls() {
        assert_eq!(clean("a\x1bb\u{202e}c\nd"), "abcd");
        assert_eq!(clean(&"x".repeat(1000)).len(), 256);
    }
}
