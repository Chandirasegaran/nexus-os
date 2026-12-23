//! Roots, powers, logarithms and angles, in fixed point with 90 digits.

use super::Error;
use super::num::{KEEP, MAX_EXP, Num, div_round, pow10};
use num_bigint::BigInt;
use num_traits::{One, Signed, ToPrimitive, Zero};
use std::sync::OnceLock;

const SCALE: u32 = 90;

fn one() -> &'static BigInt {
    static S: OnceLock<BigInt> = OnceLock::new();
    S.get_or_init(|| pow10(SCALE))
}

fn fix(v: &Num) -> BigInt {
    div_round(&(&v.n * one()), &v.d)
}

fn unfix(v: BigInt) -> Num {
    if v.is_zero() {
        return Num::zero().approximate();
    }
    Num::raw(v, one().clone()).approximate()
}

/// Rounded, and nothing left of what fixed point could not hold.
fn out(v: Num) -> Result<Num, Error> {
    if !v.is_zero() && v.exp10() < -(KEEP + 5) {
        return Ok(Num::zero().approximate());
    }
    v.rounded(KEEP).fit()
}

fn mul(a: &BigInt, b: &BigInt) -> BigInt {
    a * b / one()
}

/// atan(1/x) by its series.
fn atan_inv(x: u32) -> BigInt {
    let x2 = BigInt::from(x * x);
    let mut power = one() / BigInt::from(x);
    let mut sum = power.clone();
    let mut k = 1u32;
    loop {
        power /= &x2;
        if power.is_zero() {
            return sum;
        }
        let term = &power / BigInt::from(2 * k + 1);
        if k % 2 == 1 {
            sum -= term;
        } else {
            sum += term;
        }
        k += 1;
    }
}

fn pi_fixed() -> &'static BigInt {
    static PI: OnceLock<BigInt> = OnceLock::new();
    // Machin.
    PI.get_or_init(|| atan_inv(5) * 16 - atan_inv(239) * 4)
}

pub(super) fn pi() -> Num {
    unfix(pi_fixed().clone()).rounded(KEEP)
}

pub(super) fn e() -> Num {
    exp(&Num::int(1)).unwrap_or_else(|_| Num::int(0))
}

/// 2·atanh(z) for small z.
fn atanh2(z: &BigInt) -> BigInt {
    let z2 = mul(z, z);
    let mut power = z.clone();
    let mut sum = z.clone();
    let mut k = 1u32;
    loop {
        power = mul(&power, &z2);
        if power.is_zero() {
            return sum * 2;
        }
        sum += &power / BigInt::from(2 * k + 1);
        k += 1;
    }
}

fn ln2() -> &'static BigInt {
    static LN2: OnceLock<BigInt> = OnceLock::new();
    LN2.get_or_init(|| atanh2(&(one() / 3)))
}

pub(super) fn exp(x: &Num) -> Result<Num, Error> {
    if x.is_zero() {
        return Ok(Num::int(1));
    }
    // ln(10^MAX_EXP) is a little over 23,000.
    if x.exp10() > 4 {
        return if x.is_negative() {
            Ok(Num::zero().approximate())
        } else {
            Err(Error::TooLarge)
        };
    }
    let x = fix(x);
    let k = div_round(&x, ln2());
    let mut r = (x - &k * ln2()) >> 8u8;
    let mut term = one().clone();
    let mut sum = term.clone();
    let mut i = 1u32;
    while !term.is_zero() {
        term = mul(&term, &r) / BigInt::from(i);
        sum += &term;
        i += 1;
    }
    r = sum;
    for _ in 0..8 {
        r = mul(&r, &r);
    }
    let k = k.to_i64().ok_or(Error::TooLarge)?;
    let two = |n: i64| BigInt::one() << n as usize;
    let v = if k >= 0 {
        Num::raw(r * two(k), one().clone())
    } else {
        Num::raw(r, one() * two(-k))
    };
    let v = v.approximate();
    if v.exp10() > MAX_EXP {
        return Err(Error::TooLarge);
    }
    v.rounded(KEEP).fit()
}

pub(super) fn ln(x: &Num) -> Result<Num, Error> {
    if x.is_negative() || x.is_zero() {
        return Err(Error::Domain("A logarithm needs a number above zero"));
    }
    // x = m · 2^k with m near 1.
    let k = x.n.bits() as i64 - x.d.bits() as i64;
    let m = if k >= 0 {
        Num::raw(x.n.clone(), &x.d << k as usize)
    } else {
        Num::raw(&x.n << (-k) as usize, x.d.clone())
    };
    let z = div_round(&((&m.n - &m.d) * one()), &(&m.n + &m.d));
    out(unfix(atanh2(&z) + ln2() * k))
}

pub(super) fn log(x: &Num, base: u32) -> Result<Num, Error> {
    // Exact powers of the base give exact answers.
    if !x.is_negative() && !x.is_zero() {
        let e = ln(x)?;
        let v = e.div(&ln(&Num::int(base))?)?.rounded(KEEP - 4);
        let whole = Num::int(div_round(&v.n, &v.d));
        if let Some(n) = whole.to_i64()
            && n.unsigned_abs() <= MAX_EXP as u64
            && power(&Num::int(base), &whole).is_ok_and(|p| p.n == x.n && p.d == x.d)
        {
            return Ok(whole);
        }
        return Ok(v);
    }
    ln(x)
}

/// The whole q-th root of a value that is not negative, if it has one.
fn exact_root(v: &Num, q: u32) -> Option<Num> {
    let n = v.n.magnitude().nth_root(q);
    let d = v.d.magnitude().nth_root(q);
    (n.pow(q) == *v.n.magnitude() && d.pow(q) == *v.d.magnitude())
        .then(|| Num::raw(BigInt::from(n), BigInt::from(d)))
}

pub(super) fn sqrt(x: &Num) -> Result<Num, Error> {
    if x.is_negative() {
        return Err(Error::Domain("No square root of a negative number"));
    }
    if x.is_zero() {
        return Ok(x.clone());
    }
    if let Some(mut r) = exact_root(x, 2) {
        r.approx = x.approx;
        return Ok(r);
    }
    // sqrt(x) = sqrt(x · 10^2s) / 10^s, with about KEEP+10 digits.
    let s = KEEP + 10 - x.exp10().div_euclid(2);
    let (n, d) = if s >= 0 {
        (&x.n * pow10(2 * s as u32), x.d.clone())
    } else {
        (x.n.clone(), &x.d * pow10((-2 * s) as u32))
    };
    let root = (n / d).sqrt();
    let v = if s >= 0 {
        Num::raw(root, pow10(s as u32))
    } else {
        Num::int(root * pow10((-s) as u32))
    };
    v.approximate().rounded(KEEP).fit()
}

pub(super) fn cbrt(x: &Num) -> Result<Num, Error> {
    power(x, &Num::raw(1.into(), 3.into()))
}

/// The power of ten of `a^b`, roughly.
fn estimate(a: &Num, b: &Num) -> f64 {
    let (m, e) = a.digits(17);
    let log = m.to_f64().unwrap_or(1e16).log10() - 16.0 + e as f64;
    let b = if b.exp10() > 300 {
        1e300 * if b.is_negative() { -1.0 } else { 1.0 }
    } else {
        let (m, e) = b.digits(17);
        let v = m.to_f64().unwrap_or(0.0) * 10f64.powi((e - 16) as i32);
        if b.is_negative() { -v } else { v }
    };
    log * b
}

pub(super) fn power(a: &Num, b: &Num) -> Result<Num, Error> {
    let approx = a.approx || b.approx;
    if b.is_zero() {
        return Ok(Num::int(1));
    }
    if a.is_zero() {
        return if b.is_negative() {
            Err(Error::DivideByZero)
        } else {
            Ok(a.clone())
        };
    }
    let size = estimate(&a.abs(), b);
    if size > MAX_EXP as f64 + 0.5 {
        return Err(Error::TooLarge);
    }
    if size < -(MAX_EXP as f64) - 0.5 {
        return Ok(Num::zero().approximate());
    }
    if b.is_integer() {
        let odd = b.n.bit(0);
        if a.n.magnitude().is_one() && a.d.is_one() {
            return Ok(if a.is_negative() && odd {
                a.clone()
            } else {
                Num::int(1)
            });
        }
        let n = b.n.abs();
        let bits = a.n.bits().max(a.d.bits());
        let exact = n
            .to_u32()
            .filter(|n| u64::from(*n).saturating_mul(bits) <= 40_000);
        let mut r = if let Some(n) = exact {
            let mut r = Num::raw(a.n.pow(n), a.d.pow(n));
            r.approx = approx;
            r.fit()?
        } else {
            // Square and multiply, rounding on the way. The estimate above
            // bounds the size, so `n` cannot have many bits.
            if n.bits() > 200 {
                return Err(Error::TooLarge);
            }
            let mut base = a.rounded(KEEP + 10);
            let mut r = Num::int(1).approximate();
            for i in 0..n.bits() {
                if n.bit(i) {
                    r = r.mul(&base)?.rounded(KEEP + 10);
                }
                if i + 1 < n.bits() {
                    base = base.mul(&base)?.rounded(KEEP + 10);
                }
            }
            r.rounded(KEEP)
        };
        if b.is_negative() {
            r = Num::int(1).div(&r)?;
        }
        return Ok(r);
    }
    let odd_root = b.d.bit(0);
    if a.is_negative() && !odd_root {
        return Err(Error::Domain("No even root of a negative number"));
    }
    let negative = a.is_negative() && b.n.bit(0);
    let mag = a.abs();
    let mut r = None;
    if let (Some(q), true) = (b.d.to_u32().filter(|q| *q <= 100), b.n.bits() <= 20)
        && let Some(root) = exact_root(&mag, q)
    {
        let mut v = power(&root, &Num::int(b.n.clone()))?;
        v.approx |= approx;
        r = Some(v);
    }
    let r = match r {
        Some(v) => v,
        None => exp(&ln(&mag)?.mul(b)?)?,
    };
    Ok(if negative { r.neg() } else { r })
}

/// sin and cos of `x` radians.
pub(super) fn sin_cos(x: &Num) -> Result<(Num, Num), Error> {
    if !x.is_zero() && x.exp10() > 20 {
        return Err(Error::Domain("Too large for an angle"));
    }
    // An angle that was itself rounded cannot give a smaller true value.
    let noise = x.approx.then(|| x.exp10().max(0) - (KEEP - 6));
    let x = fix(x);
    let turn = pi_fixed() * 2;
    let r = &x - div_round(&x, &turn) * &turn;
    let (mut s, mut c) = (BigInt::zero(), one().clone());
    let mut term = one().clone();
    let mut i = 1u32;
    while !term.is_zero() {
        term = mul(&term, &r) / BigInt::from(i);
        match i % 4 {
            1 => s += &term,
            2 => c -= &term,
            3 => s -= &term,
            _ => c += &term,
        }
        i += 1;
    }
    let clean = |v: BigInt| {
        let v = out(unfix(v))?;
        Ok(match noise {
            Some(e) if !v.is_zero() && v.exp10() < e => Num::zero().approximate(),
            _ => v,
        })
    };
    Ok((clean(s)?, clean(c)?))
}

/// atan in radians.
pub(super) fn atan(x: &Num) -> Result<Num, Error> {
    if x.is_zero() {
        return Ok(x.clone());
    }
    let big = x.abs().sub(&Num::int(1))?;
    let flip = !big.is_negative() && !big.is_zero();
    let mut v = fix(&x.abs());
    if flip {
        v = one() * one() / v;
    }
    // Halve the angle three times so that the series is quick.
    for _ in 0..3 {
        let root = (one() * one() + &v * &v).sqrt();
        v = &v * one() / (one() + root);
    }
    let v2 = mul(&v, &v);
    let mut power = v.clone();
    let mut sum = v.clone();
    let mut k = 1u32;
    while !power.is_zero() {
        power = mul(&power, &v2);
        let term = &power / BigInt::from(2 * k + 1);
        if k % 2 == 1 {
            sum -= term;
        } else {
            sum += term;
        }
        k += 1;
    }
    sum *= 8;
    if flip {
        sum = pi_fixed() / 2 - sum;
    }
    if x.is_negative() {
        sum = -sum;
    }
    out(unfix(sum))
}

pub(super) fn asin(x: &Num) -> Result<Num, Error> {
    let rest = Num::int(1).sub(&x.mul(x)?)?;
    if rest.is_negative() {
        return Err(Error::Domain("That needs a number from -1 to 1"));
    }
    if rest.is_zero() {
        let half = pi().div(&Num::int(2))?;
        return Ok(if x.is_negative() { half.neg() } else { half });
    }
    atan(&x.div(&sqrt(&rest)?)?)
}

pub(super) fn acos(x: &Num) -> Result<Num, Error> {
    let s = asin(x)?;
    out(pi().div(&Num::int(2))?.sub(&s)?)
}
