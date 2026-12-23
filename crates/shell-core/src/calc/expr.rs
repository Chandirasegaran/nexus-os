//! Reading a sum: `100 + 10 %`, `2 (3 + 4)`, `sin 30`, `18% of 2500`.

use super::Error;
use super::math;
use super::num::{Num, Style, pow10};
use num_bigint::BigInt;

/// Longest sum that is read, in characters.
const MAX_LEN: usize = 4096;
const MAX_DEPTH: usize = 64;
/// Factorial steps allowed in one sum.
const MAX_WORK: u64 = 10_000;
/// Operations allowed in one sum.
const MAX_OPS: u32 = 1000;

/// The unit of angles for sin, cos and tan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Angle {
    #[default]
    Degrees,
    Radians,
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(Num),
    Word(String),
    /// + - * / ^ ! % ( ) ² ³ √
    Sign(char),
}

impl Tok {
    fn shown(&self) -> String {
        match self {
            Tok::Num(n) => n.plain(),
            Tok::Word(w) => w.clone(),
            Tok::Sign('*') => "×".into(),
            Tok::Sign('/') => "÷".into(),
            Tok::Sign('-') => "−".into(),
            Tok::Sign(c) => c.to_string(),
        }
    }
}

/// The value of digits with separators, as typed or pasted.
fn number(text: &str, exp: &str, style: &Style) -> Result<Num, Error> {
    let points = text.matches('.').count();
    let commas = text.matches(',').count();
    let decimal = match (points, commas) {
        (0, 0) => None,
        (p, c) if p > 0 && c > 0 => {
            let last = text.rfind(['.', ',']).map(|i| text.as_bytes()[i] as char);
            last.filter(|d| text.matches(*d).count() == 1)
                .map(Some)
                .ok_or(Error::BadNumber)?
        }
        (p, c) => {
            let (sign, count) = if p > 0 { ('.', p) } else { (',', c) };
            let after = text.len() - text.rfind(sign).unwrap_or(0) - 1;
            let first = text.find(sign).unwrap_or(0);
            let grouped = count > 1
                || (sign != style.decimal && after == 3 && first > 0 && !text.starts_with('0'));
            (!grouped).then_some(sign)
        }
    };
    let (int, frac) = match decimal {
        Some(d) => text.rsplit_once(d).unwrap_or((text, "")),
        None => (text, ""),
    };
    // Groups: the last has three digits, the others two or three.
    let groups: Vec<&str> = int.split(['.', ',']).collect();
    if groups.len() > 1 {
        let ok = groups[0].len() <= 3
            && !groups[0].is_empty()
            && groups[groups.len() - 1].len() == 3
            && groups[1..].iter().all(|g| (2..=3).contains(&g.len()));
        if !ok {
            return Err(Error::BadNumber);
        }
    }
    let mut digits: String = groups.concat();
    digits.push_str(frac);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Error::BadNumber);
    }
    let n: BigInt = digits.parse().map_err(|_| Error::BadNumber)?;
    let mut shift = -(frac.len() as i64);
    if !exp.is_empty() {
        let e: i64 = exp.parse().map_err(|_| Error::TooLarge)?;
        if e.unsigned_abs() > 10_000 {
            return Err(Error::TooLarge);
        }
        shift += e;
    }
    let v = if shift >= 0 {
        Num::int(n * pow10(shift as u32))
    } else {
        Num::raw(n, pow10((-shift) as u32))
    };
    v.fit()
}

fn tokens(input: &str, style: &Style) -> Result<Vec<Tok>, Error> {
    let chars: Vec<char> = input.chars().collect();
    if chars.len() > MAX_LEN {
        return Err(Error::TooLong);
    }
    let digit = |i: usize| chars.get(i).is_some_and(char::is_ascii_digit);
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() || c == '=' && i + 1 == chars.len() {
            i += 1;
        } else if digit(i) || (matches!(c, '.' | ',') && digit(i + 1)) {
            let mut text = String::new();
            while digit(i) || matches!(chars.get(i), Some('.' | ',')) {
                text.push(chars[i]);
                i += 1;
                // "12 345" and "1\u{a0}234": a space before exactly three digits.
                if matches!(chars.get(i), Some(' ' | '\u{a0}' | '\u{202f}'))
                    && digit(i + 1)
                    && digit(i + 2)
                    && digit(i + 3)
                    && !digit(i + 4)
                    && !text.contains(style.decimal)
                {
                    i += 1;
                }
            }
            let mut exp = String::new();
            if matches!(chars.get(i), Some('e' | 'E')) {
                let signed = matches!(chars.get(i + 1), Some('+' | '-' | '−'));
                if digit(i + 1 + usize::from(signed)) {
                    i += 1;
                    if signed {
                        if chars[i] != '+' {
                            exp.push('-');
                        }
                        i += 1;
                    }
                    while digit(i) {
                        exp.push(chars[i]);
                        i += 1;
                    }
                }
            }
            out.push(Tok::Num(number(&text, &exp, style)?));
        } else if c == 'π' {
            out.push(Tok::Word("pi".into()));
            i += 1;
        } else if c.is_alphabetic() {
            let mut word = String::new();
            while chars.get(i).is_some_and(|c| c.is_alphabetic() && *c != 'π') {
                word.extend(chars[i].to_lowercase());
                i += 1;
            }
            // log2 and log10.
            if word == "log" {
                for suffix in ["10", "2"] {
                    let n = suffix.len();
                    if chars[i..].iter().take(n).collect::<String>() == suffix && !digit(i + n) {
                        word.push_str(suffix);
                        i += n;
                        break;
                    }
                }
            }
            out.push(if word == "x" {
                Tok::Sign('*')
            } else {
                Tok::Word(word)
            });
        } else {
            let sign = match c {
                '+' | '-' | '*' | '/' | '^' | '!' | '%' | '(' | ')' | '²' | '³' | '√' => c,
                '−' | '–' => '-',
                '×' | '·' => '*',
                '÷' | '∕' => '/',
                _ => return Err(Error::Unknown(c.to_string())),
            };
            out.push(Tok::Sign(sign));
            i += 1;
        }
    }
    Ok(out)
}

const FUNCTIONS: &[&str] = &[
    "sqrt", "cbrt", "sin", "cos", "tan", "asin", "acos", "atan", "ln", "log", "log10", "log2",
    "exp", "abs",
];

struct Parser<'a> {
    toks: &'a [Tok],
    at: usize,
    depth: usize,
    work: u64,
    ops: u32,
    angle: Angle,
    ans: Option<&'a Num>,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.at)
    }

    fn eat(&mut self, c: char) -> bool {
        let hit = self.peek() == Some(&Tok::Sign(c));
        self.at += usize::from(hit);
        hit
    }

    fn op(&mut self) -> Result<(), Error> {
        self.ops += 1;
        if self.ops > MAX_OPS {
            return Err(Error::TooLong);
        }
        Ok(())
    }

    fn missing(&self) -> Error {
        let before = self.at.checked_sub(1).and_then(|i| self.toks.get(i));
        Error::Missing(before.map(Tok::shown).unwrap_or_default())
    }

    fn sum(&mut self) -> Result<Num, Error> {
        let (mut v, _) = self.term()?;
        loop {
            let plus = if self.eat('+') {
                true
            } else if self.eat('-') {
                false
            } else {
                return Ok(v);
            };
            self.op()?;
            let (mut r, percent) = self.term()?;
            // "100 + 10 %" adds a tenth of the 100.
            if percent {
                r = v.mul(&r)?;
            }
            v = if plus { v.add(&r)? } else { v.sub(&r)? };
        }
    }

    /// A product; the flag says it was nothing but one percentage.
    fn term(&mut self) -> Result<(Num, bool), Error> {
        let (mut v, mut percent) = self.unary()?;
        loop {
            enum Op {
                Times,
                Over,
                Mod,
            }
            let op = match self.peek() {
                Some(Tok::Sign('*')) => Op::Times,
                Some(Tok::Sign('/')) => Op::Over,
                Some(Tok::Word(w)) if w == "mod" => Op::Mod,
                Some(Tok::Word(w)) if w == "of" => Op::Times,
                // 2π, 2(3+1), (1+1)(2+2)
                Some(Tok::Sign('(' | '√') | Tok::Word(_)) => {
                    self.op()?;
                    let (r, _) = self.unary()?;
                    v = v.mul(&r)?;
                    percent = false;
                    continue;
                }
                _ => return Ok((v, percent)),
            };
            self.at += 1;
            self.op()?;
            let (r, _) = self.unary()?;
            percent = false;
            v = match op {
                Op::Times => v.mul(&r)?,
                Op::Over => v.div(&r)?,
                Op::Mod => {
                    let q = Num::int(v.div(&r)?.floor());
                    v.sub(&r.mul(&q)?)?
                }
            };
        }
    }

    fn unary(&mut self) -> Result<(Num, bool), Error> {
        let mut negate = false;
        loop {
            if self.eat('-') {
                negate = !negate;
            } else if !self.eat('+') {
                break;
            }
        }
        let (v, percent) = self.power()?;
        Ok((if negate { v.neg() } else { v }, percent))
    }

    /// Bounds recursion through `^`, brackets and functions.
    fn deeper(&mut self) -> Result<(), Error> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(Error::TooLong);
        }
        Ok(())
    }

    fn power(&mut self) -> Result<(Num, bool), Error> {
        let (v, percent) = self.postfix()?;
        if !self.eat('^') {
            return Ok((v, percent));
        }
        self.op()?;
        self.deeper()?;
        let (e, _) = self.unary()?;
        self.depth -= 1;
        Ok((math::power(&v, &e)?, false))
    }

    fn postfix(&mut self) -> Result<(Num, bool), Error> {
        let mut v = self.primary()?;
        let mut percent = false;
        loop {
            if self.eat('!') {
                v = self.factorial(&v)?;
            } else if self.eat('%') {
                v = v.div(&Num::int(100))?;
                percent = true;
                continue;
            } else if self.eat('²') {
                v = v.mul(&v)?;
            } else if self.eat('³') {
                v = v.mul(&v)?.mul(&v)?;
            } else {
                return Ok((v, percent));
            }
            self.op()?;
            percent = false;
        }
    }

    fn factorial(&mut self, v: &Num) -> Result<Num, Error> {
        if !v.is_integer() || v.is_negative() {
            return Err(Error::Domain("A factorial needs a whole number, 0 or more"));
        }
        let n = v.to_i64().filter(|n| *n <= 3248).ok_or(Error::TooLarge)? as u64;
        self.work += n;
        if self.work > MAX_WORK {
            return Err(Error::TooLong);
        }
        let mut r = BigInt::from(1u8);
        for i in 2..=n {
            r *= i;
        }
        let mut r = Num::int(r);
        r.approx = v.approx;
        r.fit()
    }

    fn primary(&mut self) -> Result<Num, Error> {
        match self.peek().cloned() {
            Some(Tok::Num(n)) => {
                self.at += 1;
                Ok(n)
            }
            Some(Tok::Sign('(')) => {
                self.at += 1;
                self.deeper()?;
                let v = self.sum()?;
                self.depth -= 1;
                // Brackets still open at the end close themselves.
                if !self.eat(')') && self.at < self.toks.len() {
                    return Err(self.missing());
                }
                Ok(v)
            }
            Some(Tok::Sign('√')) => {
                self.at += 1;
                self.deeper()?;
                let (v, _) = self.postfix()?;
                self.depth -= 1;
                math::sqrt(&v)
            }
            Some(Tok::Word(w)) => {
                self.at += 1;
                match w.as_str() {
                    "pi" => Ok(math::pi()),
                    "e" => Ok(math::e()),
                    "ans" => self.ans.cloned().ok_or(Error::Unknown(w)),
                    f if FUNCTIONS.contains(&f) => self.function(f),
                    "of" | "mod" => {
                        self.at -= 1;
                        Err(self.missing())
                    }
                    _ => Err(Error::Unknown(w)),
                }
            }
            _ => Err(self.missing()),
        }
    }

    fn function(&mut self, name: &str) -> Result<Num, Error> {
        self.op()?;
        self.deeper()?;
        // sin(30)² squares the sine; sin 30² is the sine of 900.
        let arg = if self.peek() == Some(&Tok::Sign('(')) {
            self.primary()?
        } else {
            self.unary()?.0
        };
        self.depth -= 1;
        let half = Num::int(180);
        let to_radians = |v: &Num| v.mul(&math::pi())?.div(&half);
        let from_radians = |v: Num| match self.angle {
            Angle::Radians => Ok(v),
            Angle::Degrees => v.mul(&half)?.div(&math::pi()).map(|v| v.rounded(56)),
        };
        match name {
            "sqrt" => math::sqrt(&arg),
            "cbrt" => math::cbrt(&arg),
            "ln" => math::ln(&arg),
            "log" | "log10" => math::log(&arg, 10),
            "log2" => math::log(&arg, 2),
            "exp" => math::exp(&arg),
            "abs" => Ok(arg.abs()),
            "asin" => from_radians(math::asin(&arg)?),
            "acos" => from_radians(math::acos(&arg)?),
            "atan" => from_radians(math::atan(&arg)?),
            _ => {
                let x = match self.angle {
                    Angle::Radians => arg,
                    // Whole turns come off exactly, so sin(180) is 0.
                    Angle::Degrees => {
                        let turn = Num::int(360);
                        let turns = Num::int(arg.div(&turn)?.floor());
                        to_radians(&arg.sub(&turn.mul(&turns)?)?)?
                    }
                };
                let (s, c) = math::sin_cos(&x)?;
                match name {
                    "sin" => Ok(s),
                    "cos" => Ok(c),
                    _ if c.is_zero() => Err(Error::Domain("The tangent has no value there")),
                    _ => s.div(&c),
                }
            }
        }
    }
}

/// Work out a sum. Brackets left open at the end are closed.
pub fn evaluate(input: &str, angle: Angle, style: &Style) -> Result<Num, Error> {
    evaluate_with(input, angle, style, None)
}

/// As [`evaluate`], with the last answer known as `ans`.
pub fn evaluate_with(
    input: &str,
    angle: Angle,
    style: &Style,
    ans: Option<&Num>,
) -> Result<Num, Error> {
    let toks = tokens(input, style)?;
    if toks.is_empty() {
        return Err(Error::Empty);
    }
    let mut p = Parser {
        toks: &toks,
        at: 0,
        depth: 0,
        work: 0,
        ops: 0,
        angle,
        ans,
    };
    let v = p.sum()?;
    match p.peek() {
        None => Ok(v),
        Some(Tok::Sign(')')) => Err(Error::Domain("There is a ) without a (")),
        Some(t) => Err(Error::Unknown(t.shown())),
    }
}
