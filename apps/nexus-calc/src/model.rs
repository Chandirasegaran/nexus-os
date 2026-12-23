//! The state of one calculator window and what each action does to it.

use crate::entry::Entry;
use crate::store::{Choices, History, Store};
use shell_core::calc::date::Date;
use shell_core::calc::prog::{self, Base, Word};
use shell_core::calc::{Angle, Error, Grouping, Num, Style, evaluate_with, units};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Standard,
    Scientific,
    Programmer,
    Convert,
    Date,
}

impl Mode {
    pub const ALL: [Mode; 5] = [
        Mode::Standard,
        Mode::Scientific,
        Mode::Programmer,
        Mode::Convert,
        Mode::Date,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Mode::Standard => "Standard",
            Mode::Scientific => "Scientific",
            Mode::Programmer => "Programmer",
            Mode::Convert => "Convert",
            Mode::Date => "Date",
        }
    }
}

/// What a key does, by mouse or keyboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Press {
    Put(String),
    Equals,
    Back,
    Delete,
    Left,
    Right,
    Home,
    End,
    Cursor(usize),
    Clear,
    ClearEntry,
    Sign,
    MemoryClear,
    MemoryRecall,
    MemoryAdd,
    MemorySubtract,
    ToggleAngle,
    Inverse,
}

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

pub struct Calc {
    pub mode: Mode,
    pub entry: Entry,
    /// The sum that was made final with Enter, and its answer.
    pub done: Option<(String, Num)>,
    pub error: Option<String>,
    pub memory: Option<Num>,
    pub angle: Angle,
    pub inverse: bool,
    pub base: Base,
    pub word: Word,
    pub category: usize,
    pub from: usize,
    pub to: usize,
    pub dates: Dates,
    pub style: Style,
    pub history: History,
    store: Store,
    /// The last answer as it stands in the entry, so that carrying on with it
    /// loses nothing.
    carry: Option<(String, Num)>,
}

impl Calc {
    pub fn new(store: Store, style: Style, today: Option<Date>) -> Self {
        let c = store.choices();
        let category = c.category.min(units::CATEGORIES.len() - 1);
        let (from, to) = units::CATEGORIES[category].start;
        let text = today.map(|d| format!("{:02}-{:02}-{}", d.day(), d.month(), d.year()));
        Self {
            mode: *Mode::ALL.get(c.mode).unwrap_or(&Mode::Standard),
            entry: Entry::default(),
            done: None,
            error: None,
            memory: None,
            angle: if c.radians {
                Angle::Radians
            } else {
                Angle::Degrees
            },
            inverse: false,
            base: *Base::ALL.get(c.base).unwrap_or(&Base::Dec),
            word: Word(if matches!(c.bits, 8 | 16 | 32 | 64) {
                c.bits
            } else {
                64
            }),
            category,
            from,
            to,
            dates: Dates {
                from: text.clone().unwrap_or_default(),
                to: text.unwrap_or_default(),
                today,
                ..Dates::default()
            },
            style,
            history: store.history(),
            store,
            carry: None,
        }
    }

    fn choose(&self) {
        self.store.save_choices(&Choices {
            mode: Mode::ALL.iter().position(|m| *m == self.mode).unwrap_or(0),
            radians: self.angle == Angle::Radians,
            bits: self.word.0,
            base: Base::ALL.iter().position(|b| *b == self.base).unwrap_or(1),
            category: self.category,
        });
    }

    /// The style numbers are put into the entry with.
    fn typed_style(&self) -> Style {
        Style {
            grouping: Grouping::None,
            ..self.style
        }
    }

    fn typed(&self, v: &Num) -> String {
        let sig = if v.is_exact() { 34 } else { 16 };
        v.write(&self.typed_style(), sig, 1000).replace('-', "−")
    }

    fn value(&self) -> Result<Num, Error> {
        let text = self.entry.text();
        if let Some((shown, v)) = &self.carry
            && let Some(rest) = text.strip_prefix(shown.as_str())
            && !rest.starts_with(|c: char| c.is_alphanumeric() || c == '.' || c == ',')
        {
            return evaluate_with(&format!("ans{rest}"), self.angle, &self.style, Some(v));
        }
        evaluate_with(&text, self.angle, &self.style, None)
    }

    /// What the entry comes to now, in Standard, Scientific and Convert.
    pub fn current(&self) -> Option<Num> {
        if let Some((_, v)) = &self.done {
            return Some(v.clone());
        }
        self.value().ok()
    }

    /// The bits the programmer entry comes to.
    pub fn bits(&self) -> Result<prog::Value, Error> {
        if self.entry.is_empty() {
            return Ok(prog::Value {
                bits: 0,
                overflow: false,
            });
        }
        prog::evaluate(&self.entry.text(), self.base, self.word)
    }

    /// The grey answer while typing, when there is a sum to answer.
    pub fn preview(&self) -> Option<String> {
        if self.done.is_some() {
            return None;
        }
        let text = self.entry.text();
        let sum = text
            .chars()
            .skip(1)
            .any(|c| !(c.is_ascii_digit() || c == '.' || c == ','));
        if !sum {
            return None;
        }
        if self.mode == Mode::Programmer {
            let v = self.bits().ok()?;
            return Some(self.word.write(v.bits, self.base));
        }
        Some(self.value().ok()?.show(&self.style))
    }

    /// The answer in full, for the clipboard.
    pub fn copy(&self, grouped: bool) -> Option<String> {
        let v = match self.mode {
            Mode::Programmer => {
                return self.bits().ok().map(|v| self.word.write(v.bits, self.base));
            }
            Mode::Convert => self.converted()?,
            Mode::Date => return self.date_answer().map(|a| a.0),
            _ => self.current()?,
        };
        Some(if grouped {
            v.write(&self.style, 34, 1000)
        } else {
            let plain = v.plain();
            if self.style.decimal == ',' {
                plain.replace('.', ",")
            } else {
                plain
            }
        })
    }

    pub fn paste(&mut self, text: &str) {
        let text: String = text.trim().chars().take(crate::entry::MAX).collect();
        self.start_over_unless_sign(&text);
        self.entry.insert(&text);
    }

    /// After Enter, a sign carries on with the answer; anything else starts anew.
    fn start_over_unless_sign(&mut self, next: &str) {
        self.error = None;
        let Some((_, v)) = self.done.take() else {
            return;
        };
        let carries = next
            .chars()
            .next()
            .is_some_and(|c| "+-*/^%!×÷−²³".contains(c))
            || next == "mod"
            || (self.mode == Mode::Programmer
                && matches!(
                    next.trim(),
                    "AND" | "OR" | "XOR" | "NAND" | "NOR" | "<<" | ">>"
                ));
        if !carries {
            self.entry.clear();
            self.carry = None;
        } else if self.mode != Mode::Programmer {
            let shown = self.typed(&v);
            self.entry = Entry::of(&shown);
            self.carry = Some((shown, v));
        }
    }

    fn put_value(&mut self, v: Num) {
        let shown = self.typed(&v);
        self.start_over_unless_sign("1");
        self.entry.insert(&shown);
        if self.entry.text() == shown {
            self.carry = Some((shown, v));
        }
    }

    pub fn press(&mut self, press: Press) {
        match press {
            Press::Put(text) => {
                self.start_over_unless_sign(&text);
                self.entry.insert(&text);
            }
            Press::Equals => self.equals(),
            Press::Back => {
                if self.done.take().is_some() {
                    self.entry.clear();
                } else {
                    self.entry.back();
                }
                self.error = None;
            }
            Press::Delete => {
                self.entry.delete();
                self.done = None;
                self.error = None;
            }
            Press::Left | Press::Right | Press::Home | Press::End | Press::Cursor(_) => {
                self.done = None;
                match press {
                    Press::Left => self.entry.left(),
                    Press::Right => self.entry.right(),
                    Press::Home => self.entry.cursor = 0,
                    Press::End => self.entry.cursor = self.entry.chars.len(),
                    Press::Cursor(i) => self.entry.cursor = i.min(self.entry.chars.len()),
                    _ => {}
                }
            }
            Press::Clear => {
                self.entry.clear();
                self.done = None;
                self.error = None;
                self.carry = None;
            }
            Press::ClearEntry => {
                if self.done.take().is_some() {
                    self.entry.clear();
                } else {
                    self.entry.clear_number();
                }
                self.error = None;
            }
            Press::Sign => {
                if let Some((_, v)) = self.done.take() {
                    self.entry.clear();
                    let shown = self.typed(&v);
                    self.entry.insert(&shown);
                }
                self.entry.flip_sign();
            }
            Press::MemoryClear => self.memory = None,
            Press::MemoryRecall => {
                if let Some(v) = self.memory.clone() {
                    self.put_value(v);
                }
            }
            Press::MemoryAdd | Press::MemorySubtract => {
                if let Some(v) = self.current() {
                    let old = self.memory.clone().unwrap_or_else(Num::zero);
                    let new = if press == Press::MemoryAdd {
                        old.checked_add(&v)
                    } else {
                        old.checked_sub(&v)
                    };
                    match new {
                        Ok(n) => self.memory = Some(n),
                        Err(e) => self.error = Some(e.to_string()),
                    }
                }
            }
            Press::ToggleAngle => {
                self.angle = match self.angle {
                    Angle::Degrees => Angle::Radians,
                    Angle::Radians => Angle::Degrees,
                };
                self.done = None;
                self.choose();
            }
            Press::Inverse => self.inverse = !self.inverse,
        }
    }

    fn equals(&mut self) {
        if self.done.is_some() || self.entry.is_empty() {
            return;
        }
        let sum = self.entry.text();
        if self.mode == Mode::Programmer {
            match self.bits() {
                Ok(v) => {
                    let result = self.word.write(v.bits, self.base);
                    self.remember(format!("{} {sum}", self.base.name()), result.clone());
                    self.entry = Entry::of(&result.replace('-', "−"));
                    self.error = v.overflow.then(|| self.overflowed());
                }
                Err(e) => self.error = Some(e.to_string()),
            }
            return;
        }
        match self.value() {
            Ok(v) => {
                self.remember(sum.clone(), self.typed(&v));
                self.done = Some((sum, v));
                self.error = None;
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    pub fn overflowed(&self) -> String {
        format!("Did not fit: cut to {} bits", self.word.0)
    }

    fn remember(&mut self, sum: String, result: String) {
        // Another window may have written since.
        let off = self.history.off;
        self.history = self.store.history();
        self.history.off = off;
        self.history.add(sum, result);
        self.store.save_history(&self.history);
    }

    /// Change the history and keep it.
    pub fn edit_history(&mut self, change: impl FnOnce(&mut History)) {
        change(&mut self.history);
        self.store.save_history(&self.history);
    }

    /// Put a past answer (or its sum) back into the entry.
    pub fn use_past(&mut self, i: usize) {
        let Some(past) = self.history.list.get(i).cloned() else {
            return;
        };
        let programmer = Base::ALL
            .iter()
            .any(|b| past.sum.starts_with(&format!("{} ", b.name())));
        if programmer != (self.mode == Mode::Programmer) {
            self.set_mode(if programmer {
                Mode::Programmer
            } else {
                Mode::Standard
            });
        }
        self.start_over_unless_sign("1");
        let text = past.result.replace('-', "−");
        self.entry.insert(&text);
    }

    pub fn set_mode(&mut self, mode: Mode) {
        if mode == self.mode {
            return;
        }
        // The answer on screen goes along to the next mode.
        let kept = match (self.mode, mode) {
            (Mode::Programmer, _) => (!self.entry.is_empty())
                .then(|| self.bits().ok())
                .flatten()
                .map(|v| self.word.signed(v.bits).to_string()),
            (_, Mode::Programmer) => self
                .current()
                .filter(Num::is_integer)
                .map(|v| v.plain())
                .filter(|p| p.parse::<i64>().is_ok())
                .filter(|_| !self.entry.is_empty())
                .and_then(|p| {
                    let v = prog::evaluate(&p, Base::Dec, Word(64)).ok()?;
                    Some(self.word.write(v.bits, self.base))
                }),
            (Mode::Date, _) | (_, Mode::Date) => None,
            _ => (!self.entry.is_empty()).then(|| self.entry.text()),
        };
        let was_date = self.mode == Mode::Date || mode == Mode::Date;
        self.mode = mode;
        if !was_date {
            self.entry = Entry::of(&kept.unwrap_or_default().replace('-', "−"));
            self.done = None;
        }
        self.error = None;
        self.choose();
    }

    /// Show the programmer value in another base.
    pub fn set_base(&mut self, base: Base) {
        if let Ok(v) = self.bits()
            && !self.entry.is_empty()
        {
            self.entry = Entry::of(&self.word.write(v.bits, base).replace('-', "−"));
        }
        self.base = base;
        self.error = None;
        self.choose();
    }

    fn set_bits_value(&mut self, bits: u64) {
        self.entry = Entry::of(&self.word.write(bits, self.base).replace('-', "−"));
        self.error = None;
    }

    pub fn set_word(&mut self, bits: u32) {
        let old = self.bits().ok().filter(|_| !self.entry.is_empty());
        let signed = old.map(|v| self.word.signed(v.bits));
        self.word = Word(bits);
        if let Some(v) = signed {
            self.set_bits_value(v as u64 & self.word.mask());
            if self.word.signed(v as u64 & self.word.mask()) != v {
                self.error = Some(self.overflowed());
            }
        }
        self.choose();
    }

    pub fn flip_bit(&mut self, bit: u32) {
        if bit < self.word.0 {
            match self.bits() {
                Ok(v) => self.set_bits_value(v.bits ^ (1 << bit)),
                Err(e) => self.error = Some(e.to_string()),
            }
        }
    }

    pub fn set_category(&mut self, category: usize) {
        if category < units::CATEGORIES.len() && category != self.category {
            self.category = category;
            (self.from, self.to) = units::CATEGORIES[category].start;
            self.choose();
        }
    }

    pub fn swap(&mut self) {
        if let Some(v) = self.converted().filter(|_| !self.entry.is_empty()) {
            // Twelve digits are typed; the whole value is carried, so that
            // swapping back gives what was there.
            let shown = v.write(&self.typed_style(), 12, 32).replace('-', "−");
            self.entry = Entry::of(&shown);
            self.carry = Some((shown, v));
            self.done = None;
        }
        std::mem::swap(&mut self.from, &mut self.to);
    }

    pub fn converted(&self) -> Option<Num> {
        let set = units::CATEGORIES[self.category].units;
        let v = if self.entry.is_empty() {
            Num::zero()
        } else {
            self.current()?
        };
        units::convert(&v, &set[self.from], &set[self.to]).ok()
    }

    /// The converted value as it is shown: twelve digits are plenty for a
    /// measurement, and hide what rounding left after a swap.
    pub fn converted_text(&self) -> Option<String> {
        Some(self.converted()?.write(&self.style, 12, 32))
    }

    /// The answer of the date tab, and a line under it.
    pub fn date_answer(&self) -> Option<(String, String)> {
        let d = &self.dates;
        match d.task {
            DateTask::Between => {
                let (a, b) = (Date::parse(&d.from)?, Date::parse(&d.to)?);
                let days = a.days_to(&b).unsigned_abs();
                let unit = if days == 1 { "day" } else { "days" };
                let weeks = format!("{} weeks and {} days", days / 7, days % 7);
                // Under a month the span only says the days again.
                let span = a.span(&b);
                let span = if span.years == 0 && span.months == 0 {
                    String::new()
                } else {
                    span.to_string()
                };
                Some((
                    format!("{} {unit}", self.style.group(&days.to_string())),
                    match (days < 7, span.is_empty()) {
                        (true, _) => span,
                        (false, true) => weeks,
                        (false, false) => format!("{span}\n{weeks}"),
                    },
                ))
            }
            DateTask::Shift => {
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
            DateTask::Age => {
                let (birth, on) = (Date::parse(&d.birth)?, Date::parse(&d.to)?);
                if birth > on {
                    return None;
                }
                let span = birth.span(&on);
                // The next birthday on or after that day.
                let next = (span.years..=span.years + 1)
                    .filter_map(|y| birth.add(i64::from(y), 0, 0))
                    .find(|b| *b >= on)?;
                let wait = match on.days_to(&next) {
                    0 => "today".into(),
                    1 => "tomorrow".into(),
                    n => format!("in {n} days"),
                };
                let lived = self.style.group(&birth.days_to(&on).to_string());
                Some((
                    span.to_string(),
                    format!("{lived} days\nNext birthday {wait}, a {}", next.weekday()),
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn calc() -> Calc {
        Calc::new(Store::default(), Style::default(), Date::new(2026, 12, 24))
    }

    fn put(c: &mut Calc, text: &str) {
        for ch in text.chars() {
            match ch {
                '=' => c.press(Press::Equals),
                _ => c.press(Press::Put(ch.to_string())),
            }
        }
    }

    fn shown(c: &Calc) -> String {
        match &c.done {
            Some((_, v)) => v.show(&c.style),
            None => c.entry.text(),
        }
    }

    #[test]
    fn answers_carry_on_exactly() {
        let mut c = calc();
        put(&mut c, "1÷3=");
        assert_eq!(shown(&c), "0.3333333333333333");
        put(&mut c, "×3=");
        assert_eq!(shown(&c), "1");
        put(&mut c, "7");
        assert_eq!(shown(&c), "7");
        put(&mut c, "+1=");
        put(&mut c, "+1=");
        assert_eq!(shown(&c), "9");
        assert_eq!(c.history.list[0].sum, "8+1");
        assert_eq!(c.history.list[0].result, "9");
    }

    #[test]
    fn errors_stay_until_edited() {
        let mut c = calc();
        put(&mut c, "5÷0=");
        assert_eq!(c.error.as_deref(), Some("Can't divide by zero"));
        assert_eq!(c.entry.text(), "5÷0");
        c.press(Press::Back);
        put(&mut c, "2=");
        assert_eq!(shown(&c), "2.5");
        assert_eq!(c.error, None);
    }

    #[test]
    fn memory() {
        let mut c = calc();
        put(&mut c, "10");
        c.press(Press::MemoryAdd);
        c.press(Press::Clear);
        put(&mut c, "3");
        c.press(Press::MemorySubtract);
        c.press(Press::Clear);
        put(&mut c, "2×");
        c.press(Press::MemoryRecall);
        put(&mut c, "=");
        assert_eq!(shown(&c), "14");
        c.press(Press::MemoryClear);
        assert!(c.memory.is_none());
    }

    #[test]
    fn programmer_bases_bits_and_words() {
        let mut c = calc();
        put(&mut c, "255");
        c.set_mode(Mode::Programmer);
        assert_eq!(c.entry.text(), "255");
        c.set_base(Base::Hex);
        assert_eq!(c.entry.text(), "FF");
        c.flip_bit(8);
        assert_eq!(c.entry.text(), "1FF");
        c.set_word(8);
        assert_eq!(c.entry.text(), "FF");
        assert!(c.error.is_some());
        c.set_base(Base::Dec);
        assert_eq!(c.entry.text(), "−1");
        put(&mut c, "+2=");
        assert_eq!(c.entry.text(), "1");
        c.set_mode(Mode::Standard);
        assert_eq!(c.entry.text(), "1");
    }

    #[test]
    fn converting_and_swapping() {
        let mut c = calc();
        c.set_mode(Mode::Convert);
        c.set_category(0);
        put(&mut c, "5");
        assert_eq!(c.converted_text().as_deref(), Some("3.10685596119"));
        c.swap();
        assert_eq!(c.converted_text().as_deref(), Some("5"));
        c.set_category(2);
        c.press(Press::Clear);
        put(&mut c, "100");
        assert_eq!(c.copy(false).as_deref(), Some("212"));
    }

    #[test]
    fn date_answers() {
        let mut c = calc();
        c.dates.from = "01-01-2026".into();
        assert_eq!(c.date_answer().unwrap().0, "357 days");
        c.dates.task = DateTask::Shift;
        c.dates.days = "31".into();
        assert_eq!(
            c.date_answer().unwrap(),
            ("1 February 2026".into(), "Sunday".into())
        );
        c.dates.back = true;
        assert_eq!(c.date_answer().unwrap().0, "1 December 2025");
        c.dates.days = "x".into();
        assert_eq!(c.date_answer(), None);
        c.dates.task = DateTask::Age;
        c.dates.birth = "25-12-1990".into();
        let (age, line) = c.date_answer().unwrap();
        assert_eq!(age, "35 years, 11 months, 29 days");
        assert!(line.contains("tomorrow"), "{line}");
    }
}
