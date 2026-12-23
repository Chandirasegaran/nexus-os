//! One-line questions for the search bar: `45*12`, `18% of 2500`,
//! `5 km in miles`, `0xff in decimal`.

use super::prog::{Base, Word};
use super::{Angle, Num, Style, evaluate, prog, units};

/// What to show and what to put on the clipboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub shown: String,
    pub copy: String,
}

/// Longest query looked at; search runs this on every key.
const MAX: usize = 200;

fn looks_like_sum(q: &str) -> bool {
    let digit = q.chars().any(|c| c.is_ascii_digit()) || q.contains('π') || q.contains("pi");
    let sign = q.chars().any(|c| "+-*/^%!×÷−()²³√".contains(c))
        || q.contains(" mod ")
        || ["sqrt", "cbrt", "sin ", "cos ", "tan ", "ln ", "log "]
            .iter()
            .any(|f| q.contains(f));
    // 2026-12-24 is a date, not a subtraction.
    digit && sign && super::date::Date::parse(q).is_none()
}

fn answer(v: &Num, style: &Style, unit: Option<&str>) -> Answer {
    // Conversions and sums alike: at most 10 decimals in the search list.
    let big = v.is_zero() || v.exp10() >= -4;
    let v = if big && !v.is_integer() {
        let decimals = if unit.is_some() { 4 } else { 10 };
        v.rounded((v.exp10() + 1 + decimals).clamp(1, 16))
    } else {
        v.clone()
    };
    let suffix = unit.map(|u| format!(" {u}")).unwrap_or_default();
    Answer {
        shown: format!("{}{suffix}", v.show(style)),
        copy: format!("{}{suffix}", v.plain()),
    }
}

fn base_of(word: &str) -> Option<Base> {
    Some(match word {
        "hex" | "hexadecimal" => Base::Hex,
        "dec" | "decimal" => Base::Dec,
        "oct" | "octal" => Base::Oct,
        "bin" | "binary" => Base::Bin,
        _ => return None,
    })
}

/// An answer if the query is a sum or a conversion, else nothing.
pub fn quick(query: &str, style: &Style) -> Option<Answer> {
    let q = query.trim();
    if q.is_empty() || q.len() > MAX {
        return None;
    }
    let low = q.to_lowercase();
    // "<sum> <unit> in <unit>" or "<number> in hex".
    let words: Vec<&str> = q.split_whitespace().collect();
    if let [head @ .., mid, to] = &words[..]
        && !head.is_empty()
        && matches!(mid.to_lowercase().as_str(), "in" | "to" | "as")
    {
        let head = head.join(" ");
        if let Some(base) = base_of(&to.to_lowercase()) {
            let v = prog::evaluate(&head, Base::Dec, Word(64)).ok()?;
            let text = Word(64).write(v.bits, base);
            let prefix = match base {
                Base::Hex => "0x",
                Base::Oct => "0o",
                Base::Bin => "0b",
                Base::Dec => "",
            };
            let text = format!("{prefix}{text}");
            return Some(Answer {
                shown: text.clone(),
                copy: text,
            });
        }
        // The unit is the letters at the end of the head, or its last word.
        let split = head
            .rfind(|c: char| c.is_ascii_digit() || c == ')' || c.is_whitespace())
            .map(|i| i + head[i..].chars().next().map_or(1, char::len_utf8))?;
        let (mut value, mut unit) = head.split_at(split);
        // m2, ft3: the digit belongs to the unit.
        if unit.is_empty() || units::find(unit).is_none() {
            let cut = head.rfind(char::is_whitespace)?;
            (value, unit) = (&head[..cut], head[cut..].trim());
        }
        let (from, to) = (units::find(unit)?, units::find(to)?);
        if from.0 != to.0 {
            return None;
        }
        let v = evaluate(value, Angle::Degrees, style).ok()?;
        let set = units::CATEGORIES[from.0].units;
        let r = units::convert(&v, &set[from.1], &set[to.1]).ok()?;
        return Some(answer(&r, style, Some(set[to.1].symbol)));
    }
    if !looks_like_sum(&low) {
        return None;
    }
    let v = evaluate(q, Angle::Degrees, style).ok()?;
    Some(answer(&v, style, None))
}
