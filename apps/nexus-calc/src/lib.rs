//! Standard + scientific calculator engine (`nexus-calc`).

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Num(f64),
    Ident(String),
    Op(char),
    LParen,
    RParen,
}

fn tokenize(input: &str) -> Result<Vec<Token>, &'static str> {
    let mut out = Vec::new();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c.is_ascii_digit() || c == '.' {
            let start = i;
            let mut dots = 0;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                if chars[i] == '.' { dots += 1; }
                i += 1;
            }
            if dots > 1 { return Err("invalid number"); }
            let s: String = chars[start..i].iter().collect();
            out.push(Token::Num(s.parse().map_err(|_| "invalid number")?));
        } else if c.is_ascii_alphabetic() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_alphabetic() { i += 1; }
            let s: String = chars[start..i].iter().collect();
            out.push(Token::Ident(s.to_lowercase()));
        } else {
            match c {
                '+' | '-' | '*' | '/' | '^' | '%' => out.push(Token::Op(c)),
                '(' => out.push(Token::LParen),
                ')' => out.push(Token::RParen),
                _ => return Err("unexpected character"),
            }
            i += 1;
        }
    }
    Ok(out)
}

const MAX_DEPTH: usize = 64;
const MAX_INPUT_LEN: usize = 4096;

struct Parser {
    toks: Vec<Token>,
    pos: usize,
    depth: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> { self.toks.get(self.pos) }
    fn next(&mut self) -> Option<Token> {
        let t = self.toks.get(self.pos).cloned();
        if t.is_some() { self.pos += 1; }
        t
    }

    fn enter(&mut self) -> Result<(), &'static str> {
        self.depth += 1;
        if self.depth > MAX_DEPTH { return Err("expression nested too deeply"); }
        Ok(())
    }

    fn parse_add(&mut self) -> Result<f64, &'static str> {
        self.enter()?;
        let mut left = self.parse_mul()?;
        while let Some(Token::Op(op @ ('+' | '-'))) = self.peek().cloned() {
            self.next();
            let right = self.parse_mul()?;
            left = if op == '+' { left + right } else { left - right };
        }
        self.depth -= 1;
        Ok(left)
    }

    fn parse_mul(&mut self) -> Result<f64, &'static str> {
        let mut left = self.parse_pow()?;
        while let Some(Token::Op(op @ ('*' | '/' | '%'))) = self.peek().cloned() {
            self.next();
            let right = self.parse_pow()?;
            left = match op {
                '*' => left * right,
                '/' => {
                    if right == 0.0 { return Err("division by zero"); }
                    left / right
                }
                '%' => {
                    if right == 0.0 { return Err("modulo by zero"); }
                    left % right
                }
                _ => unreachable!(),
            };
        }
        Ok(left)
    }

    fn parse_pow(&mut self) -> Result<f64, &'static str> {
        self.enter()?;
        let base = self.parse_unary()?;
        let res = if let Some(Token::Op('^')) = self.peek() {
            self.next();
            let exp = self.parse_pow()?; // right-associative
            Ok(base.powf(exp))
        } else {
            Ok(base)
        };
        self.depth -= 1;
        res
    }

    fn parse_unary(&mut self) -> Result<f64, &'static str> {
        self.enter()?;
        let res = match self.peek().cloned() {
            Some(Token::Op('-')) => { self.next(); Ok(-self.parse_unary()?) }
            Some(Token::Op('+')) => { self.next(); self.parse_unary() }
            _ => self.parse_primary(),
        };
        self.depth -= 1;
        res
    }

    fn parse_primary(&mut self) -> Result<f64, &'static str> {
        match self.next() {
            Some(Token::Num(n)) => Ok(n),
            Some(Token::LParen) => {
                let v = self.parse_add()?;
                match self.next() {
                    Some(Token::RParen) => Ok(v),
                    _ => Err("unmatched parenthesis"),
                }
            }
            Some(Token::Ident(name)) => {
                if name == "pi" { return Ok(std::f64::consts::PI); }
                if name == "e" { return Ok(std::f64::consts::E); }
                if !matches!(self.next(), Some(Token::LParen)) {
                    return Err("expected '(' after function");
                }
                let arg = self.parse_add()?;
                if !matches!(self.next(), Some(Token::RParen)) {
                    return Err("unmatched parenthesis");
                }
                match name.as_str() {
                    "sqrt" => if arg < 0.0 { Err("negative sqrt") } else { Ok(arg.sqrt()) },
                    "sin" => Ok(arg.sin()),
                    "cos" => Ok(arg.cos()),
                    "tan" => Ok(arg.tan()),
                    "ln" => if arg <= 0.0 { Err("invalid log input") } else { Ok(arg.ln()) },
                    "log" => if arg <= 0.0 { Err("invalid log input") } else { Ok(arg.log10()) },
                    "abs" => Ok(arg.abs()),
                    _ => Err("unknown function"),
                }
            }
            _ => Err("invalid expression"),
        }
    }
}

pub fn eval(expr: &str) -> Result<f64, &'static str> {
    if expr.len() > MAX_INPUT_LEN {
        return Err("expression too long");
    }
    let toks = tokenize(expr)?;
    if toks.is_empty() {
        return Err("empty expression");
    }
    let mut p = Parser { toks, pos: 0, depth: 0 };
    let val = p.parse_add()?;
    if p.pos != p.toks.len() {
        return Err("trailing tokens");
    }
    if !val.is_finite() {
        return Err("overflow or NaN");
    }
    Ok(val)
}

#[derive(Debug, Default)]
pub struct CalcHistory {
    pub tape: Vec<(String, f64)>,
}

impl CalcHistory {
    pub fn evaluate(&mut self, expr: &str) -> Result<f64, &'static str> {
        let val = eval(expr)?;
        self.tape.push((expr.trim().to_string(), val));
        Ok(val)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arithmetic_precedence_and_scientific() {
        assert_eq!(eval("2 + 3 * 4").unwrap(), 14.0);
        assert_eq!(eval("(2 + 3) * 4").unwrap(), 20.0);
        assert_eq!(eval("2^3^2").unwrap(), 512.0); // right associative
        assert_eq!(eval("sqrt(144) + abs(-8)").unwrap(), 20.0);
        assert!((eval("sin(pi / 2)").unwrap() - 1.0).abs() < 1e-12);
        assert_eq!(eval("log(1000)").unwrap(), 3.0);
    }

    #[test]
    fn edge_cases_and_errors() {
        assert_eq!(eval(""), Err("empty expression"));
        assert_eq!(eval("   \t\n  "), Err("empty expression"));
        assert_eq!(eval("1 / 0"), Err("division by zero"));
        assert_eq!(eval("5 % 0"), Err("modulo by zero"));
        assert_eq!(eval("sqrt(-4)"), Err("negative sqrt"));
        assert_eq!(eval("ln(0)"), Err("invalid log input"));
        assert_eq!(eval("ln(-1)"), Err("invalid log input"));
        assert_eq!(eval("log(0)"), Err("invalid log input"));
        assert_eq!(eval("(2 + 3"), Err("unmatched parenthesis"));
        assert_eq!(eval("2 + 3)"), Err("trailing tokens"));
        assert_eq!(eval("2 3"), Err("trailing tokens"));
        assert_eq!(eval("1..2 + 3"), Err("invalid number"));
        assert_eq!(eval("."), Err("invalid number"));
        assert_eq!(eval("foo(1)"), Err("unknown function"));
        assert_eq!(eval("sin 1"), Err("expected '(' after function"));
        assert_eq!(eval("2 + @"), Err("unexpected character"));
        assert_eq!(eval("10^400"), Err("overflow or NaN"));
        let deep = format!("{}1{}", "(".repeat(100), ")".repeat(100));
        assert_eq!(eval(&deep), Err("expression nested too deeply"));
        let deep_unary = format!("{}1", "-".repeat(100));
        assert_eq!(eval(&deep_unary), Err("expression nested too deeply"));
        let deep_pow = format!("{}2", "2^".repeat(100));
        assert_eq!(eval(&deep_pow), Err("expression nested too deeply"));
        let huge = "1+".repeat(3000) + "1";
        assert_eq!(eval(&huge), Err("expression too long"));
    }

    #[test]
    fn history_and_constants() {
        let mut h = CalcHistory::default();
        assert!((h.evaluate("ln(e)").unwrap() - 1.0).abs() < 1e-12);
        assert!((h.evaluate("cos(0) + tan(0)").unwrap() - 1.0).abs() < 1e-12);
        assert!(h.evaluate("1/0").is_err());
        assert_eq!(h.tape.len(), 2);
    }
}
