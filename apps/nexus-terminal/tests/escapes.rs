//! Golden checks for common sequences, as vttest would run them, and floods of
//! broken input. They go through the same path as a program's output.

use alacritty_terminal::{
    Term,
    event::VoidListener,
    grid::Dimensions,
    index::{Column, Line, Point},
    term::{Config, TermMode, cell::Flags, test::TermSize},
    vte::ansi::{Color, NamedColor},
};
use nexus_terminal::{
    app::word_breaks,
    config::DEFAULT_WORD_CHARS,
    filter::Mark,
    search::{Query, find_all},
    session::Ingest,
};

fn config() -> Config {
    Config {
        kitty_keyboard: true,
        scrolling_history: 1000,
        semantic_escape_chars: word_breaks(DEFAULT_WORD_CHARS),
        ..Config::default()
    }
}

struct T {
    term: Term<VoidListener>,
    ingest: Ingest,
    marks: Vec<Mark>,
}

impl T {
    fn new(cols: usize, rows: usize) -> Self {
        Self {
            term: Term::new(config(), &TermSize::new(cols, rows), VoidListener),
            ingest: Ingest::new(),
            marks: Vec::new(),
        }
    }

    fn feed(&mut self, bytes: impl AsRef<[u8]>) {
        let marks = &mut self.marks;
        self.ingest
            .feed(&mut self.term, bytes.as_ref(), &mut |m| marks.push(m));
    }

    fn line(&self, row: usize) -> String {
        let l = Line(row as i32);
        self.term
            .bounds_to_string(
                Point::new(l, Column(0)),
                Point::new(l, self.term.last_column()),
            )
            .trim_end()
            .to_string()
    }

    fn screen(&self) -> Vec<String> {
        (0..self.term.screen_lines())
            .map(|r| self.line(r))
            .collect()
    }

    fn cursor(&self) -> (i32, usize) {
        let p = self.term.grid().cursor.point;
        (p.line.0, p.column.0)
    }
}

#[test]
fn cursor_movement_erase_insert_and_delete() {
    let mut t = T::new(10, 4);
    t.feed("abcdefghij\x1b[1;3H\x1b[K");
    assert_eq!(t.screen()[0], "ab");
    t.feed("\x1b[2J\x1b[Habc\x1b[1;2H\x1b[2@");
    assert_eq!(t.screen()[0], "a  bc");
    t.feed("\x1b[2P");
    assert_eq!(t.screen()[0], "abc");
    t.feed("\x1b[2J\x1b[H1\r\n2\r\n3\x1b[1;1H\x1b[L");
    assert_eq!(t.screen(), ["", "1", "2", "3"]);
    t.feed("\x1b[M\x1b[4;10HZ");
    assert_eq!(t.screen(), ["1", "2", "3", "         Z"]);
    t.feed("\x1b[3;4H\x1b[2A\x1b[3D");
    assert_eq!(t.cursor(), (0, 0));
}

#[test]
fn scroll_region_and_alternate_screen() {
    let mut t = T::new(8, 4);
    t.feed("top\r\na\r\nb\r\nend\x1b[2;3r\x1b[3;1H\n");
    assert_eq!(t.screen(), ["top", "b", "", "end"]);
    t.feed("\x1b[r\x1b[?1049h\x1b[Hfull");
    assert!(t.term.mode().contains(TermMode::ALT_SCREEN));
    assert_eq!(t.line(0), "full");
    t.feed("\x1b[?1049l");
    assert_eq!(t.line(0), "top");
}

#[test]
fn text_wraps_and_rewraps_on_resize() {
    let mut t = T::new(10, 4);
    t.feed("abcdefghijklmno");
    assert_eq!(t.screen()[..2], ["abcdefghij", "klmno"]);
    t.term.resize(TermSize::new(20, 4));
    assert_eq!(t.line(0), "abcdefghijklmno");
    t.term.resize(TermSize::new(5, 4));
    let all: String = (-(t.term.history_size() as i32)..4)
        .map(|l| {
            t.term.bounds_to_string(
                Point::new(Line(l), Column(0)),
                Point::new(Line(l), Column(4)),
            )
        })
        .collect::<String>()
        .replace(['\n', ' '], "");
    assert_eq!(all, "abcdefghijklmno");
}

#[test]
fn colours_attributes_underlines_and_hyperlinks() {
    let mut t = T::new(40, 2);
    t.feed("\x1b[38;2;1;2;3;48;5;200mA\x1b[0;4:3;58:2::9:8:7mB\x1b[0;9;7mC\x1b[0m\x1b]8;;https://x.example\x1b\\D\x1b]8;;\x1b\\");
    let cell = |c: usize| t.term.grid()[Line(0)][Column(c)].clone();
    assert_eq!(
        cell(0).fg,
        Color::Spec(alacritty_terminal::vte::ansi::Rgb { r: 1, g: 2, b: 3 })
    );
    assert_eq!(cell(0).bg, Color::Indexed(200));
    assert!(cell(1).flags.contains(Flags::UNDERCURL));
    assert!(cell(1).underline_color().is_some());
    assert!(cell(2).flags.contains(Flags::STRIKEOUT | Flags::INVERSE));
    assert_eq!(cell(3).fg, Color::Named(NamedColor::Foreground));
    assert_eq!(cell(3).hyperlink().unwrap().uri(), "https://x.example");
}

#[test]
fn modes_programs_ask_for() {
    let mut t = T::new(20, 3);
    for (seq, mode) in [
        ("\x1b[?2004h", TermMode::BRACKETED_PASTE),
        ("\x1b[?1004h", TermMode::FOCUS_IN_OUT),
        ("\x1b[?1000h", TermMode::MOUSE_REPORT_CLICK),
        ("\x1b[?1002h", TermMode::MOUSE_DRAG),
        ("\x1b[?1003h", TermMode::MOUSE_MOTION),
        ("\x1b[?1006h", TermMode::SGR_MOUSE),
        ("\x1b[?1h", TermMode::APP_CURSOR),
        ("\x1b[>1u", TermMode::DISAMBIGUATE_ESC_CODES),
    ] {
        t.feed(seq);
        assert!(t.term.mode().contains(mode), "{seq:?}");
    }
}

#[test]
fn synchronized_output_is_held_until_it_ends() {
    let mut t = T::new(20, 3);
    t.feed("\x1b[?2026hheld");
    assert_eq!(t.line(0), "");
    assert!(t.ingest.deadline().is_some());
    t.feed("\x1b[?2026l");
    assert_eq!(t.line(0), "held");
    t.feed("\x1b[?2026h more");
    t.ingest.end_sync(&mut t.term);
    assert_eq!(t.line(0), "held more");
}

#[test]
fn shell_marks_and_working_folder() {
    let mut t = T::new(20, 3);
    t.feed("\x1b]133;A\x07$ \x1b]133;B\x07ls\x1b]133;C\x07\r\nx\x1b]133;D;1\x07\x1b]7;file:///tmp\x1b\\");
    assert_eq!(
        t.marks,
        [
            Mark::PromptStart,
            Mark::CommandLine,
            Mark::OutputStart,
            Mark::CommandEnd(Some(1)),
            Mark::Cwd("/tmp".into())
        ]
    );
    assert_eq!(t.line(0), "$ ls");
}

#[test]
fn word_selection_uses_the_chosen_characters() {
    use alacritty_terminal::{
        index::Side,
        selection::{Selection, SelectionType},
    };
    let mut t = T::new(60, 2);
    t.feed("path/to/a-file_1.txt, (next)");
    let pick = |t: &mut T, chars: &str, col| {
        let mut c = config();
        c.semantic_escape_chars = word_breaks(chars);
        t.term.set_options(c);
        t.term.selection = Some(Selection::new(
            SelectionType::Semantic,
            Point::new(Line(0), Column(col)),
            Side::Left,
        ));
        t.term.selection_to_string().unwrap()
    };
    assert_eq!(pick(&mut t, DEFAULT_WORD_CHARS, 2), "path/to/a-file_1.txt,");
    assert_eq!(pick(&mut t, "_.-", 9), "a-file_1.txt");
    assert_eq!(pick(&mut t, "", 24), "next");
}

#[test]
fn search_options() {
    let mut t = T::new(30, 3);
    // More than a screen, so that history is searched too.
    t.feed("Cat cat\r\nconcat CAT\r\nc.t cot\r\n\r\nlast");
    let count = |text: &str, match_case, whole_word, regex| {
        find_all(
            &t.term,
            &Query {
                text: text.into(),
                match_case,
                whole_word,
                regex,
            },
        )
        .map(|m| m.len())
    };
    assert_eq!(count("cat", false, false, false), Ok(4));
    assert_eq!(count("cat", true, false, false), Ok(2));
    assert_eq!(count("cat", false, true, false), Ok(3));
    assert_eq!(count("c.t", false, false, false), Ok(1));
    assert_eq!(count("c.t", false, false, true), Ok(6));
    assert!(count("(", false, false, true).is_err());
    assert_eq!(count("", false, false, false), Ok(0));
}

/// A small repeatable random generator.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> usize {
        (self.next() % n) as usize
    }
}

#[test]
fn random_bytes_never_panic_or_hang() {
    const PIECES: &[&[u8]] = &[
        b"\x1b[",
        b"\x1b]",
        b"\x1bP",
        b"\x1b_",
        b"\x1b\\",
        b"\x07",
        b";",
        b":",
        b"?",
        b"999999999",
        b"5",
        b"0",
        b"m",
        b"h",
        b"l",
        b"r",
        b"H",
        b"J",
        b"b",
        b"@",
        b"L",
        b"S",
        b"T",
        b"u",
        b"q",
        b"2026",
        b"133",
        b"52;c;",
        b"8;;",
        b"\n",
        b"\r",
        b"\t",
        b"\x18",
        "தமிழ்".as_bytes(),
        "e\u{301}".as_bytes(),
        "👨\u{200d}".as_bytes(),
    ];
    let start = std::time::Instant::now();
    for seed in 1..=300u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut t = T::new(2 + rng.below(100), 1 + rng.below(30));
        for _ in 0..20 {
            let mut chunk = Vec::new();
            for _ in 0..rng.below(120) {
                if rng.below(2) == 0 {
                    chunk.extend_from_slice(PIECES[rng.below(PIECES.len() as u64)]);
                } else {
                    chunk.push(rng.next() as u8);
                }
            }
            t.feed(&chunk);
            if rng.below(10) == 0 {
                t.term
                    .resize(TermSize::new(2 + rng.below(100), 1 + rng.below(30)));
            }
        }
        t.ingest.end_sync(&mut t.term);
        assert!(t.term.history_size() <= 1000);
    }
    assert!(start.elapsed().as_secs() < 120);
}

fn rss_kb() -> usize {
    std::fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .find_map(|l| {
            l.strip_prefix("VmRSS:")?
                .split_whitespace()
                .next()?
                .parse()
                .ok()
        })
        .unwrap()
}

#[test]
fn floods_stay_within_bounded_memory() {
    let mut t = T::new(80, 24);
    let before = rss_kb();
    let block = vec![b'A'; 1 << 16];
    // 128 MB of a title that never ends, then of combining marks.
    t.feed("\x1b]0;");
    for _ in 0..2048 {
        t.feed(&block);
    }
    t.feed("\x07x");
    let marks = "\u{301}".repeat(1 << 15);
    for _ in 0..2048 {
        t.feed(&marks);
    }
    let grown = rss_kb().saturating_sub(before);
    assert!(grown < 64 * 1024, "grew by {grown} KiB");
}
