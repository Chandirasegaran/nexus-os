//! Daily exchange rates from the European Central Bank and exact currency conversion.

use serde::{Deserialize, Serialize};
use shell_core::calc::date::Date;
use shell_core::calc::{Angle, Grouping, Num, Style, evaluate_with};
use std::fmt;
use std::io::Read;
use std::process::{Command, Stdio};

/// European Central Bank's daily euro foreign exchange reference rates.
pub const ECB_URL: &str = "https://www.ecb.europa.eu/stats/eurofxref/eurofxref-daily.xml";
/// Hard cap on downloaded XML size (256 KiB).
pub const MAX_XML_BYTES: usize = 256 * 1024;
/// Maximum number of currencies accepted from one rate list.
pub const MAX_RATES: usize = 128;

const PLAIN: Style = Style {
    decimal: '.',
    grouping: Grouping::None,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CurrencyError {
    FetchFailed(String),
    TooLarge,
    BadFormat,
    InvalidRate,
    Unavailable,
}

impl fmt::Display for CurrencyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FetchFailed(msg) => f.write_str(msg),
            Self::TooLarge => f.write_str("The rate list was larger than allowed"),
            Self::BadFormat => f.write_str("The rate list could not be read"),
            Self::InvalidRate => f.write_str("The rate list had an invalid number"),
            Self::Unavailable => f.write_str("No saved exchange rates yet"),
        }
    }
}

impl std::error::Error for CurrencyError {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rate {
    pub code: String,
    pub rate: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RateTable {
    pub date: String,
    /// The day this computer asked, so that weekends do not ask again and again.
    #[serde(default)]
    pub fetched: String,
    pub rates: Vec<Rate>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum FetchStatus {
    #[default]
    Idle,
    Loading,
    Error(String),
}

#[derive(Debug, Clone, Default)]
pub struct CurrencyState {
    pub enabled: bool,
    pub table: Option<RateTable>,
    pub from: usize,
    pub to: usize,
    pub status: FetchStatus,
    pub seq: u64,
}

impl CurrencyState {
    pub fn pick_codes(&mut self, from_code: &str, to_code: &str) {
        let Some(table) = &self.table else {
            self.from = 0;
            self.to = 0;
            return;
        };
        let find = |code: &str| table.rates.iter().position(|r| r.code == code);
        self.from = find(from_code).unwrap_or(0);
        self.to = find(to_code).unwrap_or_else(|| usize::from(table.rates.len() > 1));
    }

    pub fn from_rate(&self) -> Option<&Rate> {
        self.table.as_ref()?.rates.get(self.from)
    }

    pub fn to_rate(&self) -> Option<&Rate> {
        self.table.as_ref()?.rates.get(self.to)
    }
}

fn valid_code(code: &str) -> bool {
    code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase())
}

fn valid_rate(rate: &str) -> bool {
    let trimmed = rate.trim();
    let Ok(f) = trimmed.parse::<f64>() else {
        return false;
    };
    if !f.is_finite() || f <= 0.0 || f > 1e12 {
        return false;
    }
    evaluate_with(trimmed, Angle::Degrees, &PLAIN, None)
        .is_ok_and(|n| !n.is_zero() && !n.is_negative())
}

impl RateTable {
    /// Check every date, code and number before trusting cached or downloaded data.
    pub fn validated(mut self) -> Result<Self, CurrencyError> {
        if Date::parse(&self.date).is_none() || self.rates.is_empty() || self.rates.len() > MAX_RATES {
            return Err(CurrencyError::BadFormat);
        }
        let mut seen = Vec::with_capacity(self.rates.len());
        for r in &self.rates {
            if !valid_code(&r.code) || seen.contains(&r.code) {
                return Err(CurrencyError::BadFormat);
            }
            if !valid_rate(&r.rate) {
                return Err(CurrencyError::InvalidRate);
            }
            seen.push(r.code.clone());
        }
        if !self.rates.iter().any(|r| r.code == "EUR") {
            self.rates.insert(
                0,
                Rate {
                    code: "EUR".into(),
                    rate: "1".into(),
                },
            );
        }
        Ok(self)
    }
}

/// Extract an XML attribute value (single or double quoted) inside one tag slice.
fn attr<'a>(tag: &'a str, key: &str) -> Option<&'a str> {
    let bytes = tag.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let rest = &tag[i..];
        if let Some(after) = rest.strip_prefix(key)
            && let Some(after) = after.trim_start().strip_prefix('=')
        {
            let after = after.trim_start();
            let q = after.chars().next().filter(|c| *c == '\'' || *c == '"')?;
            let inner = &after[1..];
            let end = inner.find(q)?;
            return Some(&inner[..end]);
        }
        i += 1;
    }
    None
}

/// Parse the European Central Bank's daily `eurofxref-daily.xml` payload.
pub fn parse_ecb_xml(bytes: &[u8]) -> Result<RateTable, CurrencyError> {
    if bytes.len() > MAX_XML_BYTES {
        return Err(CurrencyError::TooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| CurrencyError::BadFormat)?;
    let mut date: Option<String> = None;
    let mut rates = vec![Rate {
        code: "EUR".into(),
        rate: "1".into(),
    }];
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        rest = &rest[open + 1..];
        let Some(close) = rest.find('>') else {
            return Err(CurrencyError::BadFormat);
        };
        let tag = rest[..close].trim();
        rest = &rest[close + 1..];
        if !(tag.starts_with("Cube") && tag.as_bytes().get(4).is_some_and(u8::is_ascii_whitespace)) {
            continue;
        }
        if date.is_none()
            && let Some(t) = attr(tag, "time")
        {
            Date::parse(t).ok_or(CurrencyError::BadFormat)?;
            date = Some(t.to_owned());
        }
        if let (Some(c), Some(r)) = (attr(tag, "currency"), attr(tag, "rate")) {
            if rates.len() >= MAX_RATES {
                return Err(CurrencyError::TooLarge);
            }
            if !valid_code(c) {
                return Err(CurrencyError::BadFormat);
            }
            if !valid_rate(r) {
                return Err(CurrencyError::InvalidRate);
            }
            if c != "EUR" {
                rates.push(Rate {
                    code: c.to_owned(),
                    rate: r.trim().to_owned(),
                });
            }
        }
    }
    let date = date.ok_or(CurrencyError::BadFormat)?;
    if rates.len() < 2 {
        return Err(CurrencyError::BadFormat);
    }
    RateTable {
        date,
        fetched: String::new(),
        rates,
    }
    .validated()
}

/// Convert `amount` using exact fractions from ECB reference rates against EUR.
pub fn convert(amount: &Num, from_rate: &str, to_rate: &str) -> Result<Num, CurrencyError> {
    if !valid_rate(from_rate) || !valid_rate(to_rate) {
        return Err(CurrencyError::InvalidRate);
    }
    let expr = format!("ans * ({to_rate}) / ({from_rate})");
    evaluate_with(&expr, Angle::Degrees, &PLAIN, Some(amount))
        .map_err(|_| CurrencyError::InvalidRate)
}

fn failed(why: &str) -> CurrencyError {
    CurrencyError::FetchFailed(why.into())
}

/// Fetch and parse today's ECB reference rates over HTTPS with a hard size cap.
pub fn fetch_ecb() -> Result<RateTable, CurrencyError> {
    let mut child = Command::new("curl")
        .args(["-q", "--silent", "--fail", "--proto", "=https", "--max-time", "10"])
        .arg(ECB_URL)
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| failed("Could not run curl to fetch rates"))?;
    let mut body = Vec::new();
    let read = child
        .stdout
        .take()
        .map(|out| out.take(MAX_XML_BYTES as u64 + 1).read_to_end(&mut body));
    if body.len() > MAX_XML_BYTES {
        // Harmless if it has already ended.
        let _ = child.kill();
    }
    let status = child.wait();
    if body.len() > MAX_XML_BYTES {
        return Err(CurrencyError::TooLarge);
    }
    if !matches!(read, Some(Ok(_))) || !status.is_ok_and(|s| s.success()) {
        return Err(failed("Could not reach the European Central Bank"));
    }
    parse_ecb_xml(&body)
}

/// Human-readable name for standard ECB ISO 4217 currency codes.
pub fn currency_name(code: &str) -> &str {
    match code {
        "EUR" => "Euro",
        "USD" => "US Dollar",
        "JPY" => "Japanese Yen",
        "BGN" => "Bulgarian Lev",
        "CZK" => "Czech Koruna",
        "DKK" => "Danish Krone",
        "GBP" => "British Pound",
        "HUF" => "Hungarian Forint",
        "PLN" => "Polish Zloty",
        "RON" => "Romanian Leu",
        "SEK" => "Swedish Krona",
        "CHF" => "Swiss Franc",
        "ISK" => "Icelandic Krona",
        "NOK" => "Norwegian Krone",
        "TRY" => "Turkish Lira",
        "AUD" => "Australian Dollar",
        "BRL" => "Brazilian Real",
        "CAD" => "Canadian Dollar",
        "CNY" => "Chinese Yuan",
        "HKD" => "Hong Kong Dollar",
        "IDR" => "Indonesian Rupiah",
        "ILS" => "Israeli Shekel",
        "INR" => "Indian Rupee",
        "KRW" => "South Korean Won",
        "MXN" => "Mexican Peso",
        "MYR" => "Malaysian Ringgit",
        "NZD" => "New Zealand Dollar",
        "PHP" => "Philippine Peso",
        "SGD" => "Singapore Dollar",
        "THB" => "Thai Baht",
        "ZAR" => "South African Rand",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<gesmes:Envelope xmlns:gesmes="http://www.gesmes.org/xml/2002-08-01">
  <Cube>
    <Cube time='2026-12-23'>
      <Cube currency='USD' rate='1.0500'/>
      <Cube currency="INR" rate="90.30"/>
      <Cube rate='0.8400' currency='GBP'/>
    </Cube>
  </Cube>
</gesmes:Envelope>"#;

    #[test]
    fn parses_ecb_and_converts_exactly() {
        let table = parse_ecb_xml(SAMPLE).unwrap();
        assert_eq!(table.date, "2026-12-23");
        assert_eq!(table.rates[0].code, "EUR");
        assert_eq!(table.rates[1].code, "USD");
        assert_eq!(table.rates[2].code, "INR");
        assert_eq!(table.rates[3].code, "GBP");

        let s = Style::default();
        let eur = Num::int(100);
        let usd = convert(&eur, "1", "1.0500").unwrap();
        assert_eq!(usd.show(&s), "105");
        let inr = convert(&usd, "1.0500", "90.30").unwrap();
        assert_eq!(inr.show(&s), "9,030");
        let back = convert(&inr, "90.30", "1").unwrap();
        assert_eq!(back.show(&s), "100");
    }

    #[test]
    fn rejects_oversized_and_invalid_xml() {
        let big = vec![b' '; MAX_XML_BYTES + 1];
        assert_eq!(parse_ecb_xml(&big), Err(CurrencyError::TooLarge));
        assert_eq!(parse_ecb_xml(b"<Cube/>"), Err(CurrencyError::BadFormat));
        let bad_rate = br#"<Cube><Cube time='2026-12-23'><Cube currency='USD' rate='NaN'/></Cube></Cube>"#;
        assert_eq!(parse_ecb_xml(bad_rate), Err(CurrencyError::InvalidRate));
        let zero = br#"<Cube><Cube time='2026-12-23'><Cube currency='USD' rate='0'/></Cube></Cube>"#;
        assert_eq!(parse_ecb_xml(zero), Err(CurrencyError::InvalidRate));
        let neg = br#"<Cube><Cube time='2026-12-23'><Cube currency='USD' rate='-1.2'/></Cube></Cube>"#;
        assert_eq!(parse_ecb_xml(neg), Err(CurrencyError::InvalidRate));
        let bad_code = br#"<Cube><Cube time='2026-12-23'><Cube currency='usd' rate='1.2'/></Cube></Cube>"#;
        assert_eq!(parse_ecb_xml(bad_code), Err(CurrencyError::BadFormat));
    }
}
