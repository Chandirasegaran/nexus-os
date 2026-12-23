//! A fraction of two big numbers, and how it is written for people.

use super::Error;
use num_bigint::{BigInt, Sign};
use num_integer::Integer;
use num_traits::{One, Signed, ToPrimitive, Zero};

/// Digits kept for values that are not exact.
pub(super) const KEEP: i64 = 60;
/// Past this many bits an exact fraction is rounded to [`KEEP`] digits.
const MAX_BITS: u64 = 10_000;
/// Largest power of ten either way.
pub(super) const MAX_EXP: i64 = 10_000;

/// A number: always a fraction in lowest terms with a positive denominator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Num {
    pub(super) n: BigInt,
    pub(super) d: BigInt,
    /// Not exact: the result of a root, sine, logarithm or rounding.
    pub(super) approx: bool,
}

pub(super) fn pow10(e: u32) -> BigInt {
    BigInt::from(10u8).pow(e)
}

/// Round `a / b` (b positive) to the nearest whole number, halves away from 0.
pub(super) fn div_round(a: &BigInt, b: &BigInt) -> BigInt {
    let (q, r) = a.div_rem(b);
    if (r.abs() << 1u8) >= *b {
        if a.sign() == Sign::Minus {
            q - 1
        } else {
            q + 1
        }
    } else {
        q
    }
}

impl Num {
    pub(super) fn raw(n: BigInt, d: BigInt) -> Self {
        debug_assert!(!d.is_zero());
        let g = n.gcd(&d);
        let (mut n, mut d) = if g.is_one() { (n, d) } else { (n / &g, d / &g) };
        if d.sign() == Sign::Minus {
            n = -n;
            d = -d;
        }
        Self {
            n,
            d,
            approx: false,
        }
    }

    pub fn int(v: impl Into<BigInt>) -> Self {
        Self {
            n: v.into(),
            d: BigInt::one(),
            approx: false,
        }
    }

    pub fn zero() -> Self {
        Self::int(0)
    }

    pub fn is_zero(&self) -> bool {
        self.n.is_zero()
    }

    pub fn is_negative(&self) -> bool {
        self.n.is_negative()
    }

    pub fn is_integer(&self) -> bool {
        self.d.is_one()
    }

    pub fn is_exact(&self) -> bool {
        !self.approx
    }

    pub(super) fn to_i64(&self) -> Option<i64> {
        self.is_integer().then(|| self.n.to_i64()).flatten()
    }

    pub(super) fn approximate(mut self) -> Self {
        self.approx = true;
        self
    }

    /// `e` with 10^e <= |self| < 10^(e+1); 0 for zero.
    pub(super) fn exp10(&self) -> i64 {
        if self.is_zero() {
            return 0;
        }
        let bits = self.n.bits() as i64 - self.d.bits() as i64;
        let mut e = ((bits as f64) * std::f64::consts::LOG10_2).floor() as i64;
        let n = self.n.abs();
        // Is 10^e <= n/d?
        let at_least = |e: i64| {
            if e >= 0 {
                n >= &self.d * pow10(e as u32)
            } else {
                &n * pow10((-e) as u32) >= self.d
            }
        };
        while !at_least(e) {
            e -= 1;
        }
        while at_least(e + 1) {
            e += 1;
        }
        e
    }

    /// The first `digits` significant digits, and the power of ten of the first.
    pub(super) fn digits(&self, digits: i64) -> (BigInt, i64) {
        let mut e = self.exp10();
        let shift = digits - 1 - e;
        let n = self.n.abs();
        let mut m = if shift >= 0 {
            div_round(&(n * pow10(shift as u32)), &self.d)
        } else {
            div_round(&n, &(&self.d * pow10((-shift) as u32)))
        };
        if m >= pow10(digits as u32) {
            m /= 10;
            e += 1;
        }
        (m, e)
    }

    pub(super) fn rounded(&self, digits: i64) -> Self {
        if self.is_zero() {
            return self.clone();
        }
        let (mut m, e) = self.digits(digits);
        if self.is_negative() {
            m = -m;
        }
        let shift = e - digits + 1;
        let mut v = if shift >= 0 {
            Self::int(m * pow10(shift as u32))
        } else {
            Self::raw(m, pow10((-shift) as u32))
        };
        v.approx = true;
        v
    }

    /// Keep a result within the limits.
    pub(super) fn fit(self) -> Result<Self, Error> {
        if self.is_zero() {
            return Ok(self);
        }
        let bits = self.n.bits() + self.d.bits();
        // Far outside: no need to count digits.
        let rough = self.n.bits() as i64 - self.d.bits() as i64;
        if rough > (MAX_EXP + 2) * 4 {
            return Err(Error::TooLarge);
        }
        if rough < -(MAX_EXP + 2) * 4 {
            return Ok(Self::zero().approximate());
        }
        if bits > 64 {
            let e = self.exp10();
            if e > MAX_EXP {
                return Err(Error::TooLarge);
            }
            if e < -MAX_EXP {
                return Ok(Self::zero().approximate());
            }
        }
        // 3248! is exact and longer than this; a fraction never needs to be.
        let limit = if self.is_integer() { 4 } else { 1 } * MAX_BITS;
        Ok(if bits > limit || (self.approx && bits > 512) {
            self.rounded(KEEP)
        } else {
            self
        })
    }

    pub(super) fn neg(&self) -> Self {
        Self {
            n: -&self.n,
            d: self.d.clone(),
            approx: self.approx,
        }
    }

    pub(super) fn abs(&self) -> Self {
        Self {
            n: self.n.abs(),
            d: self.d.clone(),
            approx: self.approx,
        }
    }

    pub(super) fn add(&self, o: &Self) -> Result<Self, Error> {
        let mut r = Self::raw(&self.n * &o.d + &o.n * &self.d, &self.d * &o.d);
        r.approx = self.approx || o.approx;
        // What is left when two nearly equal inexact values cancel is noise.
        if r.approx && !r.is_zero() {
            let big = self.exp10().max(o.exp10());
            if r.exp10() < big - (KEEP - 12) {
                return Ok(Self::zero().approximate());
            }
        }
        r.fit()
    }

    pub(super) fn sub(&self, o: &Self) -> Result<Self, Error> {
        self.add(&o.neg())
    }

    pub(super) fn mul(&self, o: &Self) -> Result<Self, Error> {
        let mut r = Self::raw(&self.n * &o.n, &self.d * &o.d);
        r.approx = self.approx || o.approx;
        r.fit()
    }

    pub(super) fn div(&self, o: &Self) -> Result<Self, Error> {
        if o.is_zero() {
            return Err(Error::DivideByZero);
        }
        let mut r = Self::raw(&self.n * &o.d, &self.d * &o.n);
        r.approx = self.approx || o.approx;
        r.fit()
    }

    pub fn checked_add(&self, o: &Self) -> Result<Self, Error> {
        self.add(o)
    }

    pub fn checked_sub(&self, o: &Self) -> Result<Self, Error> {
        self.sub(o)
    }

    /// Rounded to `digits` significant digits.
    pub fn rounded_to(&self, digits: i64) -> Self {
        self.rounded(digits.clamp(1, KEEP))
    }

    pub(super) fn floor(&self) -> BigInt {
        self.n.div_floor(&self.d)
    }

    /// Copy form: no grouping, point for decimals, as many digits as are true.
    pub fn plain(&self) -> String {
        let style = Style {
            decimal: '.',
            grouping: Grouping::None,
        };
        self.write(&style, if self.approx { 16 } else { 50 }, 1000)
    }

    /// For the screen: 16 significant digits, grouped as the region does.
    pub fn show(&self, style: &Style) -> String {
        self.write(style, 16, 32)
    }

    /// `sig` significant digits; whole numbers up to `whole` digits in full.
    pub fn write(&self, style: &Style, sig: i64, whole: i64) -> String {
        if self.is_zero() {
            return "0".into();
        }
        let e0 = self.exp10();
        let sign = if self.is_negative() { "-" } else { "" };
        let sig = if self.is_exact() && self.is_integer() && e0 < whole {
            e0 + 1
        } else {
            sig
        };
        let (m, e) = self.digits(sig);
        let mut digits = m.to_string();
        while digits.ends_with('0') && digits.len() > 1 {
            digits.pop();
        }
        let exact_whole = self.is_exact() && self.is_integer() && e0 < whole;
        if !exact_whole && (e >= sig || e < -9) {
            let (first, rest) = digits.split_at(1);
            let dot = if rest.is_empty() {
                String::new()
            } else {
                format!("{}{rest}", style.decimal)
            };
            return format!("{sign}{first}{dot}e{}{}", if e < 0 { "" } else { "+" }, e);
        }
        let (int, frac) = if e >= 0 {
            let len = e as usize + 1;
            if digits.len() <= len {
                (
                    format!("{digits}{}", "0".repeat(len - digits.len())),
                    String::new(),
                )
            } else {
                (digits[..len].to_owned(), digits[len..].to_owned())
            }
        } else {
            (
                "0".into(),
                format!("{}{digits}", "0".repeat((-e) as usize - 1)),
            )
        };
        let mut out = format!("{sign}{}", style.group(&int));
        if !frac.is_empty() {
            out.push(style.decimal);
            out.push_str(&frac);
        }
        out
    }
}

/// How digits before the decimal sign are set apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Grouping {
    None,
    /// 1,234,567
    #[default]
    Thousands,
    /// 12,34,567
    Indian,
}

/// How numbers are written in the user's region.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Style {
    /// `.` or `,`.
    pub decimal: char,
    pub grouping: Grouping,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            decimal: '.',
            grouping: Grouping::Thousands,
        }
    }
}

impl Style {
    /// From a locale name such as `en_IN.UTF-8`.
    pub fn of_locale(locale: &str) -> Self {
        let name = locale.split(['.', '@']).next().unwrap_or_default();
        let (lang, country) = name.split_once('_').unwrap_or((name, ""));
        let comma = matches!(
            lang,
            "de" | "fr"
                | "es"
                | "it"
                | "pt"
                | "nl"
                | "ru"
                | "pl"
                | "sv"
                | "da"
                | "nb"
                | "fi"
                | "cs"
                | "tr"
                | "id"
                | "el"
                | "ro"
                | "hu"
                | "uk"
                | "vi"
        ) && !matches!(country, "CH" | "MX" | "IN" | "US");
        Self {
            decimal: if comma { ',' } else { '.' },
            grouping: if matches!(country, "IN" | "PK" | "BD" | "NP") {
                Grouping::Indian
            } else {
                Grouping::Thousands
            },
        }
    }

    /// From `LC_ALL`, `LC_NUMERIC` or `LANG`, as the C library picks.
    pub fn from_env() -> Self {
        ["LC_ALL", "LC_NUMERIC", "LANG"]
            .iter()
            .find_map(|v| std::env::var(v).ok().filter(|s| !s.is_empty()))
            .map(|l| Self::of_locale(&l))
            .unwrap_or_default()
    }

    /// The sign that sets groups apart.
    pub fn separator(&self) -> char {
        if self.decimal == ',' { '.' } else { ',' }
    }

    /// Set the digits of a whole number apart.
    pub fn group(&self, digits: &str) -> String {
        if self.grouping == Grouping::None || digits.len() <= 3 {
            return digits.to_owned();
        }
        let (head, tail) = digits.split_at(digits.len() - 3);
        let size = if self.grouping == Grouping::Indian {
            2
        } else {
            3
        };
        let mut parts = Vec::new();
        let mut at = head.len();
        while at > size {
            parts.push(&head[at - size..at]);
            at -= size;
        }
        parts.push(&head[..at]);
        parts.reverse();
        parts.push(tail);
        parts.join(&self.separator().to_string())
    }
}
