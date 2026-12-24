//! Function grapher logic: parsing f(x), sampling curves, and viewport ticks.

use shell_core::calc::Angle;
use std::fmt;

pub const MAX_EQS: usize = 4;
const MAX_LEN: usize = 512;
const MAX_DEPTH: usize = 48;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraphError {
    Empty,
    TooLong,
    TooDeep,
    Missing(String),
    Unknown(String),
    UnmatchedParen,
    BadNumber,
}

impl fmt::Display for GraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("Type an equation such as sin(x) or x^2 - 2"),
            Self::TooLong => f.write_str("Equation is too long"),
            Self::TooDeep => f.write_str("Too many nested brackets"),
            Self::Missing(s) if s.is_empty() => f.write_str("Something is missing"),
            Self::Missing(s) => write!(f, "Something is missing after {s}"),
            Self::Unknown(w) => write!(f, "\u{201c}{w}\u{201d} is not understood"),
            Self::UnmatchedParen => f.write_str("There is a ) without a ("),
            Self::BadNumber => f.write_str("Number is not written correctly"),
        }
    }
}

impl std::error::Error for GraphError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Func {
    Sin,
    Cos,
    Tan,
    Asin,
    Acos,
    Atan,
    Sinh,
    Cosh,
    Tanh,
    Ln,
    Log10,
    Log2,
    Exp,
    Sqrt,
    Cbrt,
    Abs,
    Floor,
    Ceil,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Num(f64),
    VarX,
    Neg(Box<Expr>),
    Bin(BinOp, Box<Expr>, Box<Expr>),
    Call(Func, Box<Expr>),
}

impl Expr {
    pub fn eval(&self, x: f64, angle: Angle) -> Option<f64> {
        let v = self.eval_raw(x, angle);
        v.is_finite().then_some(v)
    }

    fn eval_raw(&self, x: f64, angle: Angle) -> f64 {
        match self {
            Self::Num(n) => *n,
            Self::VarX => x,
            Self::Neg(a) => -a.eval_raw(x, angle),
            Self::Bin(op, a, b) => {
                let (a, b) = (a.eval_raw(x, angle), b.eval_raw(x, angle));
                match op {
                    BinOp::Add => a + b,
                    BinOp::Sub => a - b,
                    BinOp::Mul => a * b,
                    BinOp::Div => a / b,
                    BinOp::Mod => a.rem_euclid(b),
                    BinOp::Pow => a.powf(b),
                }
            }
            Self::Call(f, a) => {
                let v = a.eval_raw(x, angle);
                let to_rad = |v: f64| match angle {
                    Angle::Radians => v,
                    Angle::Degrees => v.to_radians(),
                };
                let from_rad = |v: f64| match angle {
                    Angle::Radians => v,
                    Angle::Degrees => v.to_degrees(),
                };
                match f {
                    Func::Sin => to_rad(v).sin(),
                    Func::Cos => to_rad(v).cos(),
                    Func::Tan => to_rad(v).tan(),
                    Func::Asin => from_rad(v.asin()),
                    Func::Acos => from_rad(v.acos()),
                    Func::Atan => from_rad(v.atan()),
                    Func::Sinh => v.sinh(),
                    Func::Cosh => v.cosh(),
                    Func::Tanh => v.tanh(),
                    Func::Ln => v.ln(),
                    Func::Log10 => v.log10(),
                    Func::Log2 => v.log2(),
                    Func::Exp => v.exp(),
                    Func::Sqrt => v.sqrt(),
                    Func::Cbrt => v.cbrt(),
                    Func::Abs => v.abs(),
                    Func::Floor => v.floor(),
                    Func::Ceil => v.ceil(),
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Word(String),
    Sign(char),
}

impl Tok {
    fn shown(&self) -> String {
        match self {
            Tok::Num(n) => format_num(*n),
            Tok::Word(w) => w.clone(),
            Tok::Sign('*') => "×".into(),
            Tok::Sign('/') => "÷".into(),
            Tok::Sign('-') => "−".into(),
            Tok::Sign(c) => c.to_string(),
        }
    }
}

fn tokenize(input: &str) -> Result<Vec<Tok>, GraphError> {
    let chars: Vec<char> = input.chars().collect();
    if chars.len() > MAX_LEN {
        return Err(GraphError::TooLong);
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() || (c == '.' && chars.get(i + 1).is_some_and(char::is_ascii_digit)) {
            let start = i;
            while chars.get(i).is_some_and(|ch| ch.is_ascii_digit() || *ch == '.') {
                i += 1;
            }
            let num: f64 = chars[start..i].iter().collect::<String>().parse().map_err(|_| GraphError::BadNumber)?;
            if !num.is_finite() {
                return Err(GraphError::BadNumber);
            }
            out.push(Tok::Num(num));
        } else if c == 'π' {
            out.push(Tok::Word("pi".into()));
            i += 1;
        } else if c.is_alphabetic() {
            let start = i;
            while chars.get(i).is_some_and(|ch| ch.is_alphabetic() && *ch != 'π') {
                i += 1;
            }
            let mut word: String = chars[start..i].iter().flat_map(|ch| ch.to_lowercase()).collect();
            if word == "log" {
                for suffix in ["10", "2"] {
                    let n = suffix.len();
                    if chars[i..].iter().take(n).collect::<String>() == suffix
                        && !chars.get(i + n).is_some_and(char::is_ascii_digit)
                    {
                        word.push_str(suffix);
                        i += n;
                        break;
                    }
                }
            }
            out.push(Tok::Word(word));
        } else {
            let sign = match c {
                '+' | '-' | '*' | '/' | '^' | '(' | ')' | '²' | '³' | '√' => c,
                '−' | '–' => '-',
                '×' | '·' => '*',
                '÷' | '∕' => '/',
                _ => return Err(GraphError::Unknown(c.to_string())),
            };
            out.push(Tok::Sign(sign));
            i += 1;
        }
    }
    Ok(out)
}

fn func_of(name: &str) -> Option<Func> {
    Some(match name {
        "sin" => Func::Sin,
        "cos" => Func::Cos,
        "tan" => Func::Tan,
        "asin" => Func::Asin,
        "acos" => Func::Acos,
        "atan" => Func::Atan,
        "sinh" => Func::Sinh,
        "cosh" => Func::Cosh,
        "tanh" => Func::Tanh,
        "ln" => Func::Ln,
        "log" | "log10" => Func::Log10,
        "log2" => Func::Log2,
        "exp" => Func::Exp,
        "sqrt" => Func::Sqrt,
        "cbrt" => Func::Cbrt,
        "abs" => Func::Abs,
        "floor" => Func::Floor,
        "ceil" => Func::Ceil,
        _ => return None,
    })
}

struct Parser<'a> {
    toks: &'a [Tok],
    at: usize,
    depth: usize,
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

    fn deeper(&mut self) -> Result<(), GraphError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(GraphError::TooDeep);
        }
        Ok(())
    }

    fn missing(&self) -> GraphError {
        let before = self.at.checked_sub(1).and_then(|i| self.toks.get(i));
        GraphError::Missing(before.map(Tok::shown).unwrap_or_default())
    }

    fn sum(&mut self) -> Result<Expr, GraphError> {
        let mut lhs = self.term()?;
        loop {
            let op = if self.eat('+') {
                BinOp::Add
            } else if self.eat('-') {
                BinOp::Sub
            } else {
                return Ok(lhs);
            };
            let rhs = self.term()?;
            lhs = Expr::Bin(op, Box::new(lhs), Box::new(rhs));
        }
    }

    fn term(&mut self) -> Result<Expr, GraphError> {
        let mut lhs = self.unary()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Sign('*')) => {
                    self.at += 1;
                    BinOp::Mul
                }
                Some(Tok::Sign('/')) => {
                    self.at += 1;
                    BinOp::Div
                }
                Some(Tok::Word(w)) if w == "mod" => {
                    self.at += 1;
                    BinOp::Mod
                }
                Some(Tok::Sign('(' | '√') | Tok::Word(_)) => BinOp::Mul,
                _ => return Ok(lhs),
            };
            let rhs = self.unary()?;
            lhs = Expr::Bin(op, Box::new(lhs), Box::new(rhs));
        }
    }

    fn unary(&mut self) -> Result<Expr, GraphError> {
        let mut neg = false;
        loop {
            if self.eat('-') {
                neg = !neg;
            } else if !self.eat('+') {
                break;
            }
        }
        let inner = self.power()?;
        Ok(if neg { Expr::Neg(Box::new(inner)) } else { inner })
    }

    fn power(&mut self) -> Result<Expr, GraphError> {
        let base = self.postfix()?;
        if !self.eat('^') {
            return Ok(base);
        }
        self.deeper()?;
        let exp = self.unary()?;
        self.depth -= 1;
        Ok(Expr::Bin(BinOp::Pow, Box::new(base), Box::new(exp)))
    }

    fn postfix(&mut self) -> Result<Expr, GraphError> {
        let mut v = self.primary()?;
        loop {
            if self.eat('²') {
                v = Expr::Bin(BinOp::Pow, Box::new(v), Box::new(Expr::Num(2.0)));
            } else if self.eat('³') {
                v = Expr::Bin(BinOp::Pow, Box::new(v), Box::new(Expr::Num(3.0)));
            } else {
                return Ok(v);
            }
        }
    }

    fn primary(&mut self) -> Result<Expr, GraphError> {
        match self.peek().cloned() {
            Some(Tok::Num(n)) => {
                self.at += 1;
                Ok(Expr::Num(n))
            }
            Some(Tok::Sign('(')) => {
                self.at += 1;
                self.deeper()?;
                let v = self.sum()?;
                self.depth -= 1;
                if !self.eat(')') && self.at < self.toks.len() {
                    return Err(self.missing());
                }
                Ok(v)
            }
            Some(Tok::Sign('√')) => {
                self.at += 1;
                self.deeper()?;
                let arg = self.postfix()?;
                self.depth -= 1;
                Ok(Expr::Call(Func::Sqrt, Box::new(arg)))
            }
            Some(Tok::Word(w)) => {
                self.at += 1;
                match w.as_str() {
                    "x" => Ok(Expr::VarX),
                    "pi" => Ok(Expr::Num(std::f64::consts::PI)),
                    "e" => Ok(Expr::Num(std::f64::consts::E)),
                    _ if func_of(&w).is_some() => {
                        let f = func_of(&w).ok_or_else(|| GraphError::Unknown(w.clone()))?;
                        self.deeper()?;
                        let arg = if self.peek() == Some(&Tok::Sign('(')) {
                            self.primary()?
                        } else {
                            self.unary()?
                        };
                        self.depth -= 1;
                        Ok(Expr::Call(f, Box::new(arg)))
                    }
                    "mod" => {
                        self.at -= 1;
                        Err(self.missing())
                    }
                    _ => Err(GraphError::Unknown(w)),
                }
            }
            _ => Err(self.missing()),
        }
    }
}

/// Parse an equation of `x` (optional leading `y =`).
pub fn parse(input: &str) -> Result<Expr, GraphError> {
    let trimmed = input.trim();
    let body = trimmed
        .strip_prefix("y=")
        .or_else(|| trimmed.strip_prefix("y ="))
        .or_else(|| trimmed.strip_prefix("f(x)="))
        .or_else(|| trimmed.strip_prefix("f(x) ="))
        .unwrap_or(trimmed);
    let toks = tokenize(body)?;
    if toks.is_empty() {
        return Err(GraphError::Empty);
    }
    let mut p = Parser {
        toks: &toks,
        at: 0,
        depth: 0,
    };
    let expr = p.sum()?;
    match p.peek() {
        None => Ok(expr),
        Some(Tok::Sign(')')) => Err(GraphError::UnmatchedParen),
        Some(t) => Err(GraphError::Unknown(t.shown())),
    }
}

#[derive(Debug, Clone)]
pub struct Equation {
    pub text: String,
    pub expr: Result<Expr, GraphError>,
}

impl Equation {
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        let expr = parse(&text);
        Self { text, expr }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    pub x_min: f64,
    pub x_max: f64,
    pub y_min: f64,
    pub y_max: f64,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            x_min: -10.0,
            x_max: 10.0,
            y_min: -6.0,
            y_max: 6.0,
        }
    }
}

impl Viewport {
    pub fn pan(&mut self, dx_frac: f64, dy_frac: f64) {
        let dx = (self.x_max - self.x_min) * dx_frac;
        let dy = (self.y_max - self.y_min) * dy_frac;
        if (self.x_min + dx).abs() > 1e7 || (self.y_min + dy).abs() > 1e7 {
            return;
        }
        self.x_min += dx;
        self.x_max += dx;
        self.y_min += dy;
        self.y_max += dy;
    }

    pub fn zoom_at(&mut self, factor: f64, fx: f64, fy: f64) {
        let w = self.x_max - self.x_min;
        let h = self.y_max - self.y_min;
        let new_w = (w * factor).clamp(1e-4, 1e6);
        let new_h = (h * factor).clamp(1e-4, 1e6);
        let cx = self.x_min + w * fx.clamp(0.0, 1.0);
        let cy = self.y_min + h * fy.clamp(0.0, 1.0);
        self.x_min = cx - new_w * fx.clamp(0.0, 1.0);
        self.x_max = self.x_min + new_w;
        self.y_min = cy - new_h * fy.clamp(0.0, 1.0);
        self.y_max = self.y_min + new_h;
    }

    pub fn reset_default(&mut self) {
        *self = Self::default();
    }
}

#[derive(Debug, Clone)]
pub struct GraphState {
    pub equations: Vec<Equation>,
    pub viewport: Viewport,
    pub angle: Angle,
}

impl Default for GraphState {
    fn default() -> Self {
        Self {
            equations: vec![Equation::new("")],
            viewport: Viewport::default(),
            angle: Angle::Radians,
        }
    }
}

/// Sample `expr` across `vp`, breaking segments at holes and vertical asymptotes.
pub fn sample_curve(
    expr: &Expr,
    vp: &Viewport,
    steps: usize,
    angle: Angle,
) -> Vec<Vec<(f64, f64)>> {
    let steps = steps.clamp(32, 1200);
    let x_span = vp.x_max - vp.x_min;
    let y_span = (vp.y_max - vp.y_min).max(1e-9);
    let mut segments = Vec::new();
    let mut current: Vec<(f64, f64)> = Vec::new();
    let mut prev: Option<(f64, f64)> = None;

    for i in 0..=steps {
        let x = vp.x_min + x_span * (i as f64 / steps as f64);
        let Some(y) = expr.eval(x, angle) else {
            if current.len() >= 2 {
                segments.push(std::mem::take(&mut current));
            } else {
                current.clear();
            }
            prev = None;
            continue;
        };
        if let Some((px, py)) = prev {
            let jump = (y - py).abs() > y_span * 1.5;
            let across = (py > vp.y_max && y < vp.y_min) || (py < vp.y_min && y > vp.y_max);
            if jump && (across || expr.eval((px + x) * 0.5, angle).is_none_or(|ym| (ym - py).abs() > y_span)) {
                if current.len() >= 2 {
                    segments.push(std::mem::take(&mut current));
                } else {
                    current.clear();
                }
            }
        }
        current.push((x, y));
        prev = Some((x, y));
    }
    if current.len() >= 2 {
        segments.push(current);
    }
    segments
}

/// Nice 1-2-5 grid tick positions and labels inside `[min, max]`.
pub fn ticks(min: f64, max: f64, approx: usize) -> Vec<(f64, String)> {
    let span = max - min;
    if !span.is_finite() || span <= 0.0 || approx == 0 {
        return Vec::new();
    }
    let raw = span / approx as f64;
    let mag = 10f64.powf(raw.log10().floor());
    let norm = raw / mag;
    let step = mag * if norm < 1.5 { 1.0 } else if norm < 3.5 { 2.0 } else if norm < 7.5 { 5.0 } else { 10.0 };
    let first = (min / step).ceil() as i64;
    let last = (max / step).floor() as i64;
    (first..=last)
        .take(40)
        .map(|k| {
            let v = k as f64 * step;
            let clean = if v.abs() < step * 1e-6 { 0.0 } else { v };
            (clean, format_num(clean))
        })
        .collect()
}

pub fn format_num(v: f64) -> String {
    if !v.is_finite() {
        return String::new();
    }
    if v.abs() < 1e-9 {
        return "0".into();
    }
    let s = if v.abs() >= 1e5 || v.abs() < 1e-3 {
        format!("{v:.2e}")
    } else {
        let raw = format!("{v:.4}");
        let trimmed = raw.trim_end_matches('0').trim_end_matches('.');
        trimmed.to_owned()
    };
    s.replace('-', "−")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_evaluates_functions() {
        let e = parse("2x + 1").unwrap();
        assert_eq!(e.eval(3.0, Angle::Radians), Some(7.0));
        let e = parse("y = x^2 - 2").unwrap();
        assert_eq!(e.eval(3.0, Angle::Radians), Some(7.0));
        let e = parse("2(x+1)(x-1)").unwrap();
        assert_eq!(e.eval(2.0, Angle::Radians), Some(6.0));
        let trig = parse("sin(x)^2 + cos(x)^2").unwrap();
        assert!((trig.eval(0.7, Angle::Radians).unwrap() - 1.0).abs() < 1e-12);
        let deg = parse("sin(30)").unwrap();
        assert!((deg.eval(0.0, Angle::Degrees).unwrap() - 0.5).abs() < 1e-12);
    }

    #[test]
    fn asymptotes_split_into_separate_segments() {
        let vp = Viewport::default();
        let inv = parse("1/x").unwrap();
        let segs = sample_curve(&inv, &vp, 200, Angle::Radians);
        assert!(segs.len() >= 2, "expected split at x=0, got {}", segs.len());

        let tan = parse("tan(x)").unwrap();
        let tsegs = sample_curve(&tan, &vp, 400, Angle::Radians);
        assert!(tsegs.len() >= 5, "expected tan splits, got {}", tsegs.len());
    }

    #[test]
    fn ticks_and_viewport_clamping() {
        let ts = ticks(-10.0, 10.0, 6);
        assert!(ts.iter().any(|(_, l)| l == "0"));
        assert!(ts.iter().any(|(_, l)| l == "5"));
        let mut vp = Viewport::default();
        vp.zoom_at(0.5, 0.5, 0.5);
        assert!((vp.x_max - vp.x_min - 10.0).abs() < 1e-9);
        vp.pan(0.1, 0.0);
        assert!((vp.x_min - (-4.0)).abs() < 1e-9);
    }

    #[test]
    fn bad_equations_give_clear_errors() {
        assert_eq!(parse(""), Err(GraphError::Empty));
        assert!(matches!(parse("2+"), Err(GraphError::Missing(_))));
        assert!(matches!(parse("foo(x)"), Err(GraphError::Unknown(_))));
        assert_eq!(parse("x)"), Err(GraphError::UnmatchedParen));
    }
}
