//! Colours for common languages, one line at a time. The language comes from
//! the file name or the first line.

use std::ops::Range;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Comment,
    Text,
    Keyword,
    Number,
    /// Names of types, tags, keys and headings.
    Name,
}

pub struct Lang {
    pub name: &'static str,
    /// File name endings, without the dot, and whole names.
    files: &'static str,
    line: &'static [&'static str],
    block: Option<(&'static str, &'static str)>,
    quotes: &'static str,
    /// Quotes whose strings run over lines.
    long: &'static [&'static str],
    words: &'static str,
    /// Letters that may be part of a word besides `_`.
    also: &'static str,
    mode: Mode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Code,
    /// `key: value` and `[section]` files.
    Keys,
    Markup,
    Markdown,
}

macro_rules! lang {
    ($name:literal, $files:literal, $line:expr, $block:expr, $quotes:literal, $long:expr, $also:literal, $mode:ident, $words:literal) => {
        Lang {
            name: $name,
            files: $files,
            line: $line,
            block: $block,
            quotes: $quotes,
            long: $long,
            words: $words,
            also: $also,
            mode: Mode::$mode,
        }
    };
}

const C: Option<(&str, &str)> = Some(("/*", "*/"));

pub static LANGS: &[Lang] = &[
    lang!(
        "Rust",
        "rs",
        &["//"],
        C,
        "\"",
        &["\""],
        "",
        Code,
        "as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while"
    ),
    lang!(
        "C",
        "c h cpp cc cxx hpp hh ino",
        &["//"],
        C,
        "\"'",
        &[],
        "#",
        Code,
        "#include #define #if #ifdef #ifndef #else #elif #endif #pragma auto bool break case catch char class const constexpr continue default delete do double else enum explicit extern false float for friend goto if inline int long namespace new noexcept nullptr operator private protected public register return short signed sizeof static struct switch template this throw true try typedef typename union unsigned using virtual void volatile while"
    ),
    lang!(
        "Java",
        "java kt kts cs scala dart swift",
        &["//"],
        C,
        "\"'",
        &["\"\"\""],
        "",
        Code,
        "abstract as async await boolean break byte case catch char class const continue data default do double else enum extends false final finally float for fun func if implements import in int interface internal is let long namespace new null object override package private protected public return short static super switch this throw throws true try using val var void volatile when while"
    ),
    lang!(
        "JavaScript",
        "js mjs cjs jsx ts tsx",
        &["//"],
        C,
        "\"'",
        &["`"],
        "$",
        Code,
        "as async await break case catch class const continue debugger default delete do else enum export extends false finally for from function if implements import in instanceof interface let new null of private protected public readonly return static super switch this throw true try type typeof undefined var void while with yield"
    ),
    lang!(
        "Go",
        "go",
        &["//"],
        C,
        "\"'",
        &["`"],
        "",
        Code,
        "break case chan const continue default defer else fallthrough false for func go goto if import interface map nil package range return select struct switch true type var"
    ),
    lang!(
        "Python",
        "py pyw pyi",
        &["#"],
        None,
        "\"'",
        &["\"\"\"", "'''"],
        "",
        Code,
        "False None True and as assert async await break class continue def del elif else except finally for from global if import in is lambda nonlocal not or pass raise return self try while with yield match case"
    ),
    lang!(
        "Shell",
        "sh bash zsh .bashrc .zshrc .profile PKGBUILD",
        &["#"],
        None,
        "\"'",
        &["\"", "'"],
        "",
        Code,
        "if then else elif fi for while until do done case esac in function return local export readonly set unset shift exit source echo printf cd test"
    ),
    lang!(
        "Ruby",
        "rb Gemfile Rakefile",
        &["#"],
        None,
        "\"'",
        &[],
        "",
        Code,
        "BEGIN END alias and begin break case class def do else elsif end ensure false for if in module next nil not or redo require rescue retry return self super then true undef unless until when while yield"
    ),
    lang!(
        "Lua",
        "lua",
        &["--"],
        Some(("--[[", "]]")),
        "\"'",
        &[],
        "",
        Code,
        "and break do else elseif end false for function goto if in local nil not or repeat return then true until while"
    ),
    lang!(
        "SQL",
        "sql",
        &["--"],
        C,
        "'\"",
        &[],
        "",
        Code,
        "add all alter and as asc between by case check column constraint create database default delete desc distinct drop else end exists foreign from full group having in index inner insert into is join key left like limit not null on or order outer primary references right select set table then union unique update values view when where ADD ALL ALTER AND AS ASC BETWEEN BY CASE CHECK COLUMN CONSTRAINT CREATE DATABASE DEFAULT DELETE DESC DISTINCT DROP ELSE END EXISTS FOREIGN FROM FULL GROUP HAVING IN INDEX INNER INSERT INTO IS JOIN KEY LEFT LIKE LIMIT NOT NULL ON OR ORDER OUTER PRIMARY REFERENCES RIGHT SELECT SET TABLE THEN UNION UNIQUE UPDATE VALUES VIEW WHEN WHERE"
    ),
    lang!(
        "CSS",
        "css scss less",
        &[],
        C,
        "\"'",
        &[],
        "-@",
        Code,
        "@media @import @font-face @keyframes @supports important from to"
    ),
    lang!(
        "JSON",
        "json jsonc json5 lock",
        &["//"],
        C,
        "\"",
        &[],
        "",
        Keys,
        "true false null"
    ),
    lang!(
        "Settings file",
        "toml ini conf cfg service desktop timer socket mount properties env list rules .gitconfig",
        &["#", ";"],
        None,
        "\"'",
        &["\"\"\"", "'''"],
        "-",
        Keys,
        "true false yes no on off"
    ),
    lang!(
        "YAML",
        "yaml yml",
        &["#"],
        None,
        "\"'",
        &[],
        "-",
        Keys,
        "true false null yes no on off"
    ),
    lang!(
        "Makefile",
        "mk Makefile makefile Dockerfile cmake CMakeLists.txt",
        &["#"],
        None,
        "\"'",
        &[],
        "",
        Code,
        "FROM RUN COPY ADD ENV ARG CMD ENTRYPOINT WORKDIR EXPOSE VOLUME USER LABEL include ifeq ifneq ifdef endif else define endef export"
    ),
    lang!(
        "HTML or XML",
        "html htm xhtml xml svg xsl plist ui",
        &[],
        Some(("<!--", "-->")),
        "\"'",
        &[],
        "-:",
        Markup,
        ""
    ),
    lang!(
        "Markdown",
        "md markdown mkd",
        &[],
        None,
        "",
        &[],
        "",
        Markdown,
        ""
    ),
];

pub fn find(path: Option<&Path>, first: &str) -> Option<usize> {
    let name = path.and_then(|p| p.file_name()).and_then(|n| n.to_str());
    let by = |want: &str| {
        LANGS
            .iter()
            .position(|l| l.files.split(' ').any(|f| f == want))
    };
    if let Some(n) = name {
        let ending = n.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
        if let Some(i) = by(n).or_else(|| ending.and_then(|e| by(&e))) {
            return Some(i);
        }
    }
    let first = first.trim_end();
    if let Some(shebang) = first.strip_prefix("#!") {
        let lang = if shebang.contains("python") {
            "py"
        } else if shebang.contains("node") {
            "js"
        } else if shebang.contains("ruby") {
            "rb"
        } else {
            "sh"
        };
        return by(lang);
    }
    if first.starts_with("<?xml") || first.starts_with("<!DOCTYPE") {
        return by("xml");
    }
    None
}

/// What a line leaves open for the next: 0 nothing, 1 a block comment,
/// 2 and up a long string.
pub type State = u8;

/// Colour one line. Returns what stays open.
pub fn line(
    lang: &Lang,
    text: &str,
    state: State,
    mut paint: impl FnMut(Range<usize>, Kind),
) -> State {
    match lang.mode {
        Mode::Markdown => return markdown(text, state, paint),
        _ if text.len() > 5000 => return state,
        _ => {}
    }
    let b = text.as_bytes();
    let mut i = 0;
    let mut state = state;
    let mut tag = false;
    // Finish what an earlier line began.
    if state > 0 {
        let (close, kind) = if state == 1 {
            (lang.block.map_or("", |b| b.1), Kind::Comment)
        } else {
            (
                lang.long.get(usize::from(state - 2)).copied().unwrap_or(""),
                Kind::Text,
            )
        };
        match closing(text, 0, close, kind == Kind::Text) {
            Some(end) => {
                paint(0..end, kind);
                i = end;
                state = 0;
            }
            None => {
                paint(0..text.len(), kind);
                return state;
            }
        }
    }
    let word = |c: char| c.is_alphanumeric() || c == '_' || lang.also.contains(c);
    'next: while i < b.len() {
        let rest = &text[i..];
        if let Some((open, close)) = lang.block
            && rest.starts_with(open)
        {
            match closing(text, i + open.len(), close, false) {
                Some(end) => {
                    paint(i..end, Kind::Comment);
                    i = end;
                    continue;
                }
                None => {
                    paint(i..b.len(), Kind::Comment);
                    return 1;
                }
            }
        }
        if lang
            .line
            .iter()
            .any(|c| rest.starts_with(c) && (*c != "#" || i == 0 || b[i - 1].is_ascii_whitespace()))
        {
            paint(i..b.len(), Kind::Comment);
            return 0;
        }
        for (n, q) in lang.long.iter().enumerate() {
            if rest.starts_with(q) {
                match closing(text, i + q.len(), q, true) {
                    Some(end) => {
                        paint(i..end, Kind::Text);
                        i = end;
                        continue 'next;
                    }
                    None => {
                        paint(i..b.len(), Kind::Text);
                        return 2 + n as u8;
                    }
                }
            }
        }
        let Some(c) = rest.chars().next() else {
            break;
        };
        if lang.quotes.contains(c) && (lang.mode != Mode::Markup || tag) {
            let end = closing(text, i + 1, &rest[..1], true).unwrap_or(b.len());
            let key = lang.mode == Mode::Keys && text[end..].trim_start().starts_with(':');
            paint(i..end, if key { Kind::Name } else { Kind::Text });
            i = end;
            continue;
        }
        if lang.mode == Mode::Markup {
            if c == '<' {
                tag = true;
                let n = rest[1..]
                    .find(|c: char| !(word(c) || c == '/' || c == '!' || c == '?'))
                    .map_or(rest.len(), |n| n + 1);
                paint(i..i + n, Kind::Keyword);
                i += n;
                continue;
            }
            if c == '>' {
                tag = false;
                paint(i..i + 1, Kind::Keyword);
            } else if tag && word(c) {
                let n = rest.find(|c: char| !word(c)).unwrap_or(rest.len());
                paint(i..i + n, Kind::Name);
                i += n;
                continue;
            }
            i += c.len_utf8();
            continue;
        }
        if c.is_ascii_digit() {
            let n = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '_'))
                .unwrap_or(rest.len());
            paint(i..i + n, Kind::Number);
            i += n;
            continue;
        }
        if word(c) {
            let n = rest.find(|c: char| !word(c)).unwrap_or(rest.len());
            let w = &rest[..n];
            let after = rest[n..].trim_start();
            if lang.words.split(' ').any(|k| k == w) {
                paint(i..i + n, Kind::Keyword);
            } else if (lang.mode == Mode::Keys
                && text[..i].trim().is_empty()
                && (after.starts_with('=') || after.starts_with(':')))
                || (lang.mode == Mode::Code
                    && c.is_uppercase()
                    && w.chars().any(char::is_lowercase))
            {
                paint(i..i + n, Kind::Name);
            }
            i += n;
            continue;
        }
        if lang.mode == Mode::Keys && c == '[' && text[..i].trim().is_empty() && lang.name != "JSON"
        {
            paint(i..b.len(), Kind::Name);
            return 0;
        }
        i += c.len_utf8();
    }
    state
}

/// The place behind `close`, looking from `from`; in strings `\` hides it.
fn closing(text: &str, from: usize, close: &str, escapes: bool) -> Option<usize> {
    let b = text.as_bytes();
    let mut i = from;
    while i + close.len() <= b.len() {
        if escapes && b[i] == b'\\' {
            i += 2;
            continue;
        }
        if b[i..].starts_with(close.as_bytes()) {
            return Some(i + close.len());
        }
        i += 1;
    }
    None
}

fn markdown(text: &str, state: State, mut paint: impl FnMut(Range<usize>, Kind)) -> State {
    let t = text.trim_start();
    if t.starts_with("```") {
        paint(0..text.len(), Kind::Text);
        return if state == 0 { 1 } else { 0 };
    }
    if state == 1 {
        paint(0..text.len(), Kind::Text);
    } else if t.starts_with('#') {
        paint(0..text.len(), Kind::Name);
    } else if t.starts_with('>') {
        paint(0..text.len(), Kind::Comment);
    } else {
        if t.starts_with("- ") || t.starts_with("* ") || t.starts_with("+ ") {
            let at = text.len() - t.len();
            paint(at..at + 1, Kind::Keyword);
        }
        let mut open = None;
        for (i, c) in text.char_indices() {
            if c == '`' {
                match open.take() {
                    Some(a) => paint(a..i + 1, Kind::Text),
                    None => open = Some(i),
                }
            }
        }
    }
    state
}
