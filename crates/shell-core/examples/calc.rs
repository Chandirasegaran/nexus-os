//! One sum per line in, one answer per line out, for checking the engine
//! against another one (`tools/dev/calc_check.py`).

use shell_core::calc::{Angle, Style, evaluate};
use std::io::{BufRead, Write};

fn main() {
    let style = Style::default();
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let answer = match evaluate(&line, Angle::Degrees, &style) {
            Ok(v) => v.plain(),
            Err(e) => format!("error: {e}"),
        };
        if writeln!(out, "{answer}").is_err() {
            break;
        }
    }
}
