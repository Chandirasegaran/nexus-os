//! Days between dates, dates some days on, and ages.

/// A day of the Gregorian calendar, years 1 to 9999.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    year: i32,
    month: u32,
    day: u32,
}

pub const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

pub fn leap(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

pub fn month_days(year: i32, month: u32) -> u32 {
    match month {
        2 => 28 + u32::from(leap(year)),
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Years, months and days.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub years: u32,
    pub months: u32,
    pub days: u32,
}

impl std::fmt::Display for Span {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut parts = Vec::new();
        for (n, one) in [
            (self.years, "year"),
            (self.months, "month"),
            (self.days, "day"),
        ] {
            if n > 0 {
                parts.push(format!("{n} {one}{}", if n == 1 { "" } else { "s" }));
            }
        }
        if parts.is_empty() {
            return f.write_str("0 days");
        }
        f.write_str(&parts.join(", "))
    }
}

impl Date {
    pub fn new(year: i32, month: u32, day: u32) -> Option<Self> {
        ((1..=9999).contains(&year)
            && (1..=12).contains(&month)
            && day >= 1
            && day <= month_days(year, month))
        .then_some(Self { year, month, day })
    }

    pub fn year(&self) -> i32 {
        self.year
    }
    pub fn month(&self) -> u32 {
        self.month
    }
    pub fn day(&self) -> u32 {
        self.day
    }

    /// `2026-12-24`, or day first: `24-12-2026`, `24/12/2026`, `24.12.2026`.
    pub fn parse(text: &str) -> Option<Self> {
        let parts: Vec<&str> = text.trim().split(['-', '/', '.', ' ']).collect();
        let [a, b, c] = parts[..] else { return None };
        if [a, b, c]
            .iter()
            .any(|p| p.is_empty() || p.len() > 4 || !p.bytes().all(|b| b.is_ascii_digit()))
        {
            return None;
        }
        let n = |s: &str| s.parse::<u32>().ok();
        let (y, m, d) = if a.len() == 4 {
            (a, b, c)
        } else if c.len() == 4 {
            (c, b, a)
        } else {
            return None;
        };
        Self::new(n(y)? as i32, n(m)?, n(d)?)
    }

    /// Days since 1970-01-01 (after Howard Hinnant's `days_from_civil`).
    pub fn number(&self) -> i64 {
        let y = i64::from(self.year) - i64::from(self.month <= 2);
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let mp = i64::from((self.month + 9) % 12);
        let doy = (153 * mp + 2) / 5 + i64::from(self.day) - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    pub fn from_number(days: i64) -> Option<Self> {
        if !(-800_000..=3_000_000).contains(&days) {
            return None;
        }
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        let year = (yoe + era * 400 + i64::from(month <= 2)) as i32;
        Self::new(year, month, day)
    }

    pub fn weekday(&self) -> &'static str {
        const NAMES: [&str; 7] = [
            "Thursday",
            "Friday",
            "Saturday",
            "Sunday",
            "Monday",
            "Tuesday",
            "Wednesday",
        ];
        NAMES[self.number().rem_euclid(7) as usize]
    }

    /// `24 December 2026`.
    pub fn long(&self) -> String {
        format!(
            "{} {} {}",
            self.day,
            MONTHS[self.month as usize - 1],
            self.year
        )
    }

    /// Whole months on; the 31st becomes the month's last day when it must.
    fn add_months(&self, months: i64) -> Option<Self> {
        let at = (i64::from(self.year) * 12 + i64::from(self.month) - 1).checked_add(months)?;
        let year = i32::try_from(at.div_euclid(12)).ok()?;
        let month = at.rem_euclid(12) as u32 + 1;
        Self::new(year, month, self.day.min(month_days(year, month)))
    }

    /// Years and months first, then days. Negative values go back.
    pub fn add(&self, years: i64, months: i64, days: i64) -> Option<Self> {
        let d = self.add_months(years.checked_mul(12)?.checked_add(months)?)?;
        Self::from_number(d.number().checked_add(days)?)
    }

    /// Days from `self` to `other`; negative if `other` is earlier.
    pub fn days_to(&self, other: &Self) -> i64 {
        other.number() - self.number()
    }

    /// The years, months and days between two dates, in either order.
    pub fn span(&self, other: &Self) -> Span {
        let (a, b) = if self <= other {
            (*self, *other)
        } else {
            (*other, *self)
        };
        let mut months = i64::from(b.year - a.year) * 12 + i64::from(b.month) - i64::from(a.month);
        // A month is complete when the same day, or the month's last, is reached.
        while a.add_months(months).is_none_or(|d| d > b) {
            months -= 1;
        }
        let days = a.add_months(months).map_or(0, |d| d.days_to(&b));
        Span {
            years: (months / 12) as u32,
            months: (months % 12) as u32,
            days: days as u32,
        }
    }
}
