//! Whole numbers of 8 to 64 bits, as a programmer's calculator treats them.

use super::Error;

const MAX_LEN: usize = 1024;
const MAX_DEPTH: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Base {
    Hex,
    Dec,
    Oct,
    Bin,
}

impl Base {
    pub const ALL: [Base; 4] = [Base::Hex, Base::Dec, Base::Oct, Base::Bin];

    pub fn radix(self) -> u32 {
        match self {
            Base::Hex => 16,
            Base::Dec => 10,
            Base::Oct => 8,
            Base::Bin => 2,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Base::Hex => "HEX",
            Base::Dec => "DEC",
            Base::Oct => "OCT",
            Base::Bin => "BIN",
        }
    }
}

/// A word of `bits` bits (8, 16, 32 or 64).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Word(pub u32);

impl Word {
    pub fn mask(self) -> u64 {
        u64::MAX >> (64 - self.0)
    }

    /// The bits read as a signed number.
    pub fn signed(self, v: u64) -> i64 {
        let shift = 64 - self.0;
        ((v << shift) as i64) >> shift
    }

    /// `v` written in `base`; decimal is signed, the others show the bits.
    pub fn write(self, v: u64, base: Base) -> String {
        let v = v & self.mask();
        match base {
            Base::Hex => format!("{v:X}"),
            Base::Dec => self.signed(v).to_string(),
            Base::Oct => format!("{v:o}"),
            Base::Bin => format!("{v:b}"),
        }
    }
}

/// The bits of the answer, and whether something did not fit the word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Value {
    pub bits: u64,
    pub overflow: bool,
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(u64),
    Op(&'static str),
}

fn tokens(input: &str, base: Base, word: Word) -> Result<Vec<Tok>, Error> {
    if input.chars().count() > MAX_LEN {
        return Err(Error::TooLong);
    }
    const WORDS: &[&str] = &[
        "and", "or", "xor", "not", "nand", "nor", "mod", "lsh", "rsh",
    ];
    let mut out = Vec::new();
    let mut rest = input;
    while let Some(c) = rest.chars().next() {
        if c.is_whitespace() || c == '_' || c == ',' {
            rest = &rest[c.len_utf8()..];
            continue;
        }
        if c.is_ascii_alphanumeric() {
            let end = rest
                .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .unwrap_or(rest.len());
            let (w, tail) = rest.split_at(end);
            rest = tail;
            let low = w.to_ascii_lowercase().replace('_', "");
            if let Some(op) = WORDS.iter().find(|o| **o == low) {
                out.push(Tok::Op(match *op {
                    "lsh" => "<<",
                    "rsh" => ">>",
                    op => op,
                }));
                continue;
            }
            // "0b1" is binary, unless B is a digit here.
            let (radix, digits) = match low.get(..2) {
                Some("0x") => (16, &low[2..]),
                Some("0o") => (8, &low[2..]),
                Some("0b") if base != Base::Hex => (2, &low[2..]),
                _ => (base.radix(), low.as_str()),
            };
            if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
                return Err(Error::Unknown(w.to_owned()));
            }
            let limit = if radix == 10 {
                1u64 << (word.0 - 1)
            } else {
                word.mask()
            };
            let v = u64::from_str_radix(digits, radix)
                .ok()
                .filter(|v| *v <= limit)
                .ok_or(Error::Domain(match word.0 {
                    8 => "Too large for 8 bits",
                    16 => "Too large for 16 bits",
                    32 => "Too large for 32 bits",
                    _ => "Too large for 64 bits",
                }))?;
            out.push(Tok::Num(v));
            continue;
        }
        const SIGNS: &[(&str, &str)] = &[
            (">>>", ">>>"),
            ("<<", "<<"),
            (">>", ">>"),
            ("+", "+"),
            ("-", "-"),
            ("−", "-"),
            ("*", "*"),
            ("×", "*"),
            ("/", "/"),
            ("÷", "/"),
            ("%", "mod"),
            ("&", "and"),
            ("|", "or"),
            ("^", "xor"),
            ("~", "not"),
            ("(", "("),
            (")", ")"),
        ];
        let Some((text, op)) = SIGNS.iter().find(|s| rest.starts_with(s.0)) else {
            return Err(Error::Unknown(c.to_string()));
        };
        rest = &rest[text.len()..];
        out.push(Tok::Op(op));
    }
    Ok(out)
}

/// Binary operators from the loosest to the tightest.
const LEVELS: &[&[&str]] = &[
    &["or", "nor"],
    &["xor"],
    &["and", "nand"],
    &["<<", ">>", ">>>"],
    &["+", "-"],
    &["*", "/", "mod"],
];

struct Parser<'a> {
    toks: &'a [Tok],
    at: usize,
    depth: usize,
    word: Word,
    overflow: bool,
}

impl Parser<'_> {
    fn missing(&self) -> Error {
        let before = match self.at.checked_sub(1).and_then(|i| self.toks.get(i)) {
            Some(Tok::Op(o)) => o.to_uppercase(),
            Some(Tok::Num(n)) => self.word.write(*n, Base::Dec),
            None => String::new(),
        };
        Error::Missing(before)
    }

    fn keep(&mut self, v: i128) -> u64 {
        let bits = v as u64 & self.word.mask();
        self.overflow |= i128::from(self.word.signed(bits)) != v;
        bits
    }

    fn level(&mut self, n: usize) -> Result<u64, Error> {
        if n == LEVELS.len() {
            return self.unary();
        }
        let mut a = self.level(n + 1)?;
        loop {
            let op = match self.toks.get(self.at) {
                Some(Tok::Op(o)) if LEVELS[n].contains(o) => *o,
                _ => return Ok(a),
            };
            self.at += 1;
            let b = self.level(n + 1)?;
            a = self.apply(op, a, b)?;
        }
    }

    fn apply(&mut self, op: &str, a: u64, b: u64) -> Result<u64, Error> {
        let w = self.word;
        let (x, y) = (i128::from(w.signed(a)), i128::from(w.signed(b)));
        let shift = (b < u64::from(w.0)).then_some(b as u32);
        Ok(match op {
            "or" => a | b,
            "nor" => !(a | b) & w.mask(),
            "xor" => a ^ b,
            "and" => a & b,
            "nand" => !(a & b) & w.mask(),
            "<<" => shift.map_or(0, |s| (a << s) & w.mask()),
            ">>" => (w.signed(a) >> shift.unwrap_or(63)) as u64 & w.mask(),
            ">>>" => shift.map_or(0, |s| a >> s),
            "+" => self.keep(x + y),
            "-" => self.keep(x - y),
            "*" => self.keep(x * y),
            "/" | "mod" if y == 0 => return Err(Error::DivideByZero),
            "/" => self.keep(x / y),
            _ => self.keep(x % y),
        })
    }

    fn unary(&mut self) -> Result<u64, Error> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(Error::TooLong);
        }
        let v = match self.toks.get(self.at).cloned() {
            Some(Tok::Num(n)) => {
                self.at += 1;
                n
            }
            Some(Tok::Op("-")) => {
                self.at += 1;
                // -128 is a fine 8-bit number although 128 is not.
                let plain = matches!(self.toks.get(self.at), Some(Tok::Num(_)));
                let v = self.unary()?;
                if plain && v == 1 << (self.word.0 - 1) {
                    v
                } else {
                    let x = -i128::from(self.word.signed(v));
                    self.keep(x)
                }
            }
            Some(Tok::Op("+")) => {
                self.at += 1;
                self.unary()?
            }
            Some(Tok::Op("not")) => {
                self.at += 1;
                !self.unary()? & self.word.mask()
            }
            Some(Tok::Op("(")) => {
                self.at += 1;
                let v = self.level(0)?;
                match self.toks.get(self.at) {
                    Some(Tok::Op(")")) => self.at += 1,
                    None => {}
                    _ => return Err(self.missing()),
                }
                v
            }
            _ => return Err(self.missing()),
        };
        self.depth -= 1;
        Ok(v)
    }
}

/// Work out a sum of whole numbers; bare digits are read in `base`.
pub fn evaluate(input: &str, base: Base, word: Word) -> Result<Value, Error> {
    let toks = tokens(input, base, word)?;
    if toks.is_empty() {
        return Err(Error::Empty);
    }
    let mut p = Parser {
        toks: &toks,
        at: 0,
        depth: 0,
        word,
        overflow: false,
    };
    let bits = p.level(0)?;
    if p.at < toks.len() {
        return Err(match toks[p.at] {
            Tok::Op(")") => Error::Domain("There is a ) without a ("),
            _ => p.missing(),
        });
    }
    Ok(Value {
        bits,
        overflow: p.overflow,
    })
}
