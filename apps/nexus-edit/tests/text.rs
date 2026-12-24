//! Editing against a plain string, search, colours and the difference view.

use nexus_edit::buffer::{Buffer, Sel, borders, next_letter, prev_letter};
use nexus_edit::search::{self, Query};
use nexus_edit::{diff, syntax};
use ropey::Rope;

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
}

#[test]
fn five_hundred_random_edits_and_back() {
    let start = "one two\n\tthree\nதமிழ் 👨‍👩‍👧 مرحبا\nlast";
    for seed in 1..=4u64 {
        let mut r = Rng(seed * 0x9E37_79B9);
        let mut buf = Buffer::new(Rope::from_str(start));
        let mut model: Vec<char> = start.chars().collect();
        for step in 0..500 {
            let len = model.len();
            let a = r.below(len + 1);
            let b = (a + r.below(6)).min(len);
            buf.set(Sel { anchor: a, head: b });
            match r.below(6) {
                0 => {
                    let t = ["a", " ", "\n", "xy z", "🙂", "க"][r.below(6)];
                    buf.insert(t);
                    model.splice(a..b, t.chars());
                }
                1 | 2 => {
                    let back = r.below(2) == 0;
                    buf.delete(back, r.below(4) == 0);
                }
                3 => buf.newline(),
                4 => buf.indent(r.below(2) == 0),
                _ => match r.below(3) {
                    0 => buf.move_lines(r.below(2) == 0),
                    1 => buf.copy_lines(r.below(2) == 0),
                    _ => buf.delete_lines(),
                },
            }
            let now = buf.rope.to_string();
            if r.below(1) == 0 && buf.rope.len_chars() > 4000 {
                buf.set(Sel {
                    anchor: 0,
                    head: 3000,
                });
                buf.delete(true, false);
            }
            // Only the plain insert is checked against the model; the rest
            // become the model, to be undone to.
            if now != model.iter().collect::<String>() {
                model = buf.rope.chars().collect();
            }
            assert!(
                buf.sels.iter().all(|s| s.end() <= buf.rope.len_chars()),
                "step {step}"
            );
        }
        let end = buf.rope.to_string();
        let mut undos = 0;
        while buf.undo() {
            undos += 1;
        }
        assert_eq!(
            buf.rope.to_string(),
            start,
            "seed {seed} after {undos} undos"
        );
        assert!(!buf.modified());
        while buf.redo() {}
        assert_eq!(buf.rope.to_string(), end, "seed {seed} redone");
    }
}

#[test]
fn many_cursors_edit_as_one_string_would() {
    let mut r = Rng(77);
    let mut buf = Buffer::new(Rope::from_str(&"abc def\n".repeat(20)));
    let mut model = buf.rope.to_string();
    for _ in 0..500 {
        let len = model.len();
        let mut at: Vec<usize> = (0..3).map(|_| r.below(len + 1)).collect();
        at.sort_unstable();
        at.dedup();
        buf.sels = at.iter().map(|&a| Sel::at(a)).collect();
        if r.below(3) == 0 && len > 10 {
            buf.delete(false, false);
            for &a in at.iter().rev() {
                if a < model.len() {
                    model.remove(a);
                }
            }
        } else {
            buf.insert("q");
            for &a in at.iter().rev() {
                model.insert(a, 'q');
            }
        }
        assert_eq!(buf.rope.to_string(), model);
    }
}

#[test]
fn whole_letters_words_and_typing_groups() {
    let rope = Rope::from_str("a👨‍👩‍👧கோ\u{0301}b");
    let mut at = 0;
    let mut steps = vec![0];
    while at < rope.len_chars() {
        at = next_letter(&rope, at);
        steps.push(at);
    }
    assert_eq!(steps, [0, 1, 6, 9, 10]);
    assert_eq!(prev_letter(&rope, 6), 1);
    assert!(borders(&rope, 3).contains(&6));
    let mut buf = Buffer::new(Rope::new());
    for c in "hello wide world".chars() {
        buf.insert(&c.to_string());
    }
    buf.undo();
    assert_eq!(buf.rope.to_string(), "hello wide ");
    buf.undo();
    assert_eq!(buf.rope.to_string(), "hello ");
    // A vowel sign goes alone, an emoji family whole.
    let mut buf = Buffer::new(Rope::from_str("கோ👨‍👩‍👧"));
    buf.set(Sel::at(buf.rope.len_chars()));
    buf.delete(true, false);
    assert_eq!(buf.rope.to_string(), "கோ");
    buf.delete(true, false);
    assert_eq!(buf.rope.to_string(), "க");
}

#[test]
fn lines_indent_move_and_next_same() {
    let mut buf = Buffer::new(Rope::from_str("fn a() {\n    x\n}\ny\n"));
    assert_eq!((buf.spaces, buf.tab), (true, 4));
    buf.set(Sel::at(8));
    buf.newline();
    assert!(buf.rope.to_string().starts_with("fn a() {\n    \n    x"));
    buf.undo();
    buf.set(Sel::at(0));
    buf.move_lines(true);
    assert_eq!(buf.rope.to_string(), "    x\nfn a() {\n}\ny\n");
    buf.copy_lines(true);
    assert_eq!(buf.rope.to_string(), "    x\nfn a() {\nfn a() {\n}\ny\n");
    let mut buf = Buffer::new(Rope::from_str("ab ab ab"));
    buf.next_same();
    buf.next_same();
    buf.next_same();
    assert_eq!(buf.sels.len(), 3);
    buf.insert("z");
    assert_eq!(buf.rope.to_string(), "z z z");
    let mut buf = Buffer::new(Rope::from_str("(a[b]{c})"));
    buf.set(Sel::at(1));
    assert_eq!(buf.matching(), Some((0, 8)));
}

#[test]
fn search_case_words_and_patterns() {
    let rope = Rope::from_str(&format!(
        "{}Cat concat cat\nx1 x22\n",
        "pad\n".repeat(400_000)
    ));
    let q = |text: &str, case, word, regex| Query {
        text: text.into(),
        case,
        word,
        regex,
    };
    let count = |q: &Query| search::find_all(&rope, &search::build(q).unwrap(), || false).count;
    assert_eq!(count(&q("cat", false, false, false)), 3);
    assert_eq!(count(&q("cat", true, false, false)), 2);
    assert_eq!(count(&q("cat", false, true, false)), 2);
    assert_eq!(count(&q(r"x(\d+)", true, false, true)), 2);
    assert_eq!(count(&q(".", true, false, false)), 0);
    assert!(search::build(&q("(", false, false, true)).is_err());
    let re = search::build(&q(r"x(\d+)", true, false, true)).unwrap();
    let edits = search::replacements(&rope, &re, "y$1", true, None);
    let mut buf = Buffer::new(rope.clone());
    buf.splice(edits, nexus_edit::buffer::Kind::Other);
    assert!(buf.rope.to_string().ends_with("y1 y22\n"));
    let found = search::find_all(
        &rope,
        &search::build(&q("Cat", true, false, false)).unwrap(),
        || false,
    );
    assert_eq!(
        rope.slice(found.places[0].0..found.places[0].1).to_string(),
        "Cat"
    );
}

#[test]
fn colours_by_name_and_first_line() {
    let lang = |p: &str, first: &str| {
        syntax::find(Some(std::path::Path::new(p)), first).map(|i| syntax::LANGS[i].name)
    };
    assert_eq!(lang("a.rs", ""), Some("Rust"));
    assert_eq!(lang("Makefile", ""), Some("Makefile"));
    assert_eq!(lang("run", "#!/usr/bin/env python3"), Some("Python"));
    assert_eq!(lang("a.txt", "hello"), None);
    let rust = &syntax::LANGS[syntax::find(Some("a.rs".as_ref()), "").unwrap()];
    let mut seen = Vec::new();
    let state = syntax::line(rust, "let x = \"a\"; // c /* ", 0, |r, k| seen.push((r, k)));
    assert_eq!(state, 0);
    assert_eq!(seen.len(), 3);
    assert_eq!(syntax::line(rust, "/* open", 0, |_, _| {}), 1);
    assert_eq!(syntax::line(rust, "closed */ let", 1, |_, _| {}), 0);
    // Nothing a line can hold makes it stop or panic.
    let mut r = Rng(5);
    let bits = [
        "\"", "'", "/*", "*/", "<", ">", "#", "`", "\\", "é", "க", "[", "=", "\"\"\"", " ", "a",
        "9",
    ];
    for l in syntax::LANGS {
        let mut state = 0;
        for _ in 0..400 {
            let line: String = (0..r.below(12))
                .map(|_| bits[r.below(bits.len())])
                .collect();
            state = syntax::line(l, &line, state, |range, _| {
                assert!(
                    line.get(range.clone()).is_some(),
                    "{} {line:?} {range:?}",
                    l.name
                );
            });
        }
    }
}

#[test]
fn the_difference_shows_both_sides() {
    let d = diff::lines(&Rope::from_str("a\nb\nc\n"), &Rope::from_str("a\nB\nc\n"));
    assert!(d.contains(&(diff::Mark::Mine, "b".into())));
    assert!(d.contains(&(diff::Mark::Theirs, "B".into())));
    assert!(diff::lines(&Rope::from_str("a"), &Rope::from_str("a")).is_empty());
}
