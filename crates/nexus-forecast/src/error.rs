//! Why the weather could not be had, in words for people.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    NoHome,
    Curl(String),
    TooLarge,
    Unreachable,
    Unexpected,
    Incomplete,
    Store(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoHome => f.write_str("There is no home folder to keep the weather in."),
            Self::Curl(e) => write!(f, "curl could not be started: {e}"),
            Self::TooLarge => f.write_str("The answer from Open-Meteo was too large."),
            Self::Unreachable => f.write_str("Open-Meteo could not be reached."),
            Self::Unexpected => f.write_str("Open-Meteo sent something unexpected."),
            Self::Incomplete => f.write_str("Open-Meteo sent an incomplete forecast."),
            Self::Store(e) => write!(f, "The weather could not be saved: {e}"),
        }
    }
}

impl std::error::Error for Error {}
