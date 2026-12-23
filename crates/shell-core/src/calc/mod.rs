//! The calculator engine, shared by the Calculator app and the desktop search
//! so that both always agree.
//!
//! ```
//! use shell_core::calc::{self, Angle, Style};
//! let style = Style::default();
//! let v = calc::evaluate("0.1 + 0.2", Angle::Degrees, &style).unwrap();
//! assert_eq!(v.show(&style), "0.3");
//! ```
//!
//! Numbers are exact fractions for + − × ÷ and whole powers. Roots, sines and
//! logarithms are worked out to about 60 digits and shown to 16. Sizes and
//! work are limited, so no input can hang the caller.

pub mod date;
mod expr;
mod math;
mod num;
pub mod prog;
mod quick;
pub mod units;

pub use expr::{Angle, evaluate, evaluate_with};
pub use num::{Grouping, Num, Style};
pub use quick::{Answer, quick};

/// What went wrong, in words for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    DivideByZero,
    TooLarge,
    TooLong,
    /// Something is missing after this.
    Missing(String),
    Unknown(String),
    BadNumber,
    Domain(&'static str),
    Empty,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DivideByZero => f.write_str("Can't divide by zero"),
            Self::TooLarge => f.write_str("Too large"),
            Self::TooLong => f.write_str("Too long to work out"),
            Self::Missing(after) if after.is_empty() => f.write_str("Something is missing"),
            Self::Missing(after) => write!(f, "Something is missing after {after}"),
            Self::Unknown(w) => write!(f, "\u{201c}{w}\u{201d} is not understood"),
            Self::BadNumber => f.write_str("That number is not written correctly"),
            Self::Domain(why) => f.write_str(why),
            Self::Empty => f.write_str("Nothing to work out"),
        }
    }
}

impl std::error::Error for Error {}

#[cfg(test)]
mod tests;
