//! Date calculations: days between dates, adding or subtracting, and age.

use shell_core::calc::Style;
use shell_core::calc::date::Date;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DateTask {
    #[default]
    Between,
    Shift,
    Age,
}

#[derive(Debug, Clone, Default)]
pub struct Dates {
    pub task: DateTask,
    pub from: String,
    pub to: String,
    pub years: String,
    pub months: String,
    pub days: String,
    pub back: bool,
    pub birth: String,
    pub today: Option<Date>,
}

impl Dates {
    /// The answer of the date tab, and a line under it.
    pub fn answer(&self, style: &Style) -> Option<(String, String)> {
        match self.task {
            DateTask::Between => between(&self.from, &self.to, style),
            DateTask::Shift => shift(self),
            DateTask::Age => age(&self.birth, &self.to, style),
        }
    }
}

fn between(from: &str, to: &str, style: &Style) -> Option<(String, String)> {
    let (a, b) = (Date::parse(from)?, Date::parse(to)?);
    let days = a.days_to(&b).unsigned_abs();
    let unit = if days == 1 { "day" } else { "days" };
    let weeks = format!("{} weeks and {} days", days / 7, days % 7);
    let span = a.span(&b);
    let span = if span.years == 0 && span.months == 0 {
        String::new()
    } else {
        span.to_string()
    };
    let sub = match (days < 7, span.is_empty()) {
        (true, _) => span,
        (false, true) => weeks,
        (false, false) => format!("{span}\n{weeks}"),
    };
    Some((format!("{} {unit}", style.group(&days.to_string())), sub))
}

fn shift(d: &Dates) -> Option<(String, String)> {
    let start = Date::parse(&d.from)?;
    let n = |s: &str| -> Option<i64> {
        let s = s.trim();
        if s.is_empty() {
            Some(0)
        } else {
            s.parse::<u32>().ok().map(i64::from)
        }
    };
    let k = if d.back { -1 } else { 1 };
    let end = start.add(k * n(&d.years)?, k * n(&d.months)?, k * n(&d.days)?)?;
    Some((end.long(), end.weekday().into()))
}

fn age(birth: &str, on: &str, style: &Style) -> Option<(String, String)> {
    let (birth, on) = (Date::parse(birth)?, Date::parse(on)?);
    if birth > on {
        return None;
    }
    let span = birth.span(&on);
    let next = (span.years..=span.years + 1)
        .filter_map(|y| birth.add(i64::from(y), 0, 0))
        .find(|b| *b >= on)?;
    let wait = match on.days_to(&next) {
        0 => "today".into(),
        1 => "tomorrow".into(),
        n => format!("in {n} days"),
    };
    let lived = style.group(&birth.days_to(&on).to_string());
    Some((
        span.to_string(),
        format!("{lived} days\nNext birthday {wait}, a {}", next.weekday()),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_answers() {
        let style = Style::default();
        let today = Date::new(2026, 12, 24).unwrap();
        let mut d = Dates {
            from: "01-01-2026".into(),
            to: "24-12-2026".into(),
            today: Some(today),
            ..Dates::default()
        };
        assert_eq!(d.answer(&style).unwrap().0, "357 days");
        d.task = DateTask::Shift;
        d.days = "31".into();
        assert_eq!(
            d.answer(&style).unwrap(),
            ("1 February 2026".into(), "Sunday".into())
        );
        d.back = true;
        assert_eq!(d.answer(&style).unwrap().0, "1 December 2025");
        d.days = "x".into();
        assert_eq!(d.answer(&style), None);
        d.task = DateTask::Age;
        d.birth = "25-12-1990".into();
        let (span, line) = d.answer(&style).unwrap();
        assert_eq!(span, "35 years, 11 months, 29 days");
        assert!(line.contains("tomorrow"), "{line}");
    }
}
