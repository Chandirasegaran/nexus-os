//! The state of one calculator window and what each action does to it.

use crate::currency::{self, CurrencyState};
use crate::dates::Dates;
use crate::entry::Entry;
use crate::graph::GraphState;
use crate::money::MoneyState;
use crate::store::{Choices, History, Store};
use shell_core::calc::date::Date;
use shell_core::calc::prog::{self, Base, Word};
use shell_core::calc::{Angle, Error, Grouping, Num, Style, evaluate_with, units};

pub const CURRENCY_CATEGORY: usize = units::CATEGORIES.len();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Standard,
    Scientific,
    Programmer,
    Convert,
    Date,
    Money,
    Graph,
}

impl Mode {
    pub const ALL: [Mode; 7] = [
        Mode::Standard,
        Mode::Scientific,
        Mode::Programmer,
        Mode::Convert,
        Mode::Date,
        Mode::Money,
        Mode::Graph,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Mode::Standard => "Standard",
            Mode::Scientific => "Scientific",
            Mode::Programmer => "Programmer",
            Mode::Convert => "Convert",
            Mode::Date => "Date",
            Mode::Money => "Money",
            Mode::Graph => "Graph",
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
    pub currency: CurrencyState,
    pub dates: Dates,
    pub money: MoneyState,
    pub graph: GraphState,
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
        let category = c.category.min(CURRENCY_CATEGORY);
        let (from, to) = if category == CURRENCY_CATEGORY {
            (0, 0)
        } else {
            units::CATEGORIES[category].start
        };
        let text = today.map(|d| format!("{:02}-{:02}-{}", d.day(), d.month(), d.year()));
        let mut currency = CurrencyState {
            enabled: c.rates_enabled,
            table: store.rates(),
            ..CurrencyState::default()
        };
        currency.pick_codes(&c.currency_from, &c.currency_to);
        let graph = GraphState {
            angle: if c.graph_radians {
                Angle::Radians
            } else {
                Angle::Degrees
            },
            ..GraphState::default()
        };
        Self {
            mode: *Mode::ALL.get(c.mode).unwrap_or(&Mode::Standard),
            entry: Entry::default(),
            done: None,
            error: None,
            memory: None,
            angle: if c.radians { Angle::Radians } else { Angle::Degrees },
            inverse: false,
            base: *Base::ALL.get(c.base).unwrap_or(&Base::Dec),
            word: Word(if matches!(c.bits, 8 | 16 | 32 | 64) { c.bits } else { 64 }),
            category,
            from,
            to,
            currency,
            dates: Dates {
                from: text.clone().unwrap_or_default(),
                to: text.unwrap_or_default(),
                today,
                ..Dates::default()
            },
            money: MoneyState::default(),
            graph,
            style,
            history: store.history(),
            store,
            carry: None,
        }
    }

    pub fn save_choices(&self) {
        let currency_from = self
            .currency
            .from_rate()
            .map_or_else(|| "EUR".into(), |r| r.code.clone());
        let currency_to = self
            .currency
            .to_rate()
            .map_or_else(|| "USD".into(), |r| r.code.clone());
        self.store.save_choices(&Choices {
            mode: Mode::ALL.iter().position(|m| *m == self.mode).unwrap_or(0),
            radians: self.angle == Angle::Radians,
            bits: self.word.0,
            base: Base::ALL.iter().position(|b| *b == self.base).unwrap_or(1),
            category: self.category,
            rates_enabled: self.currency.enabled,
            currency_from,
            currency_to,
            graph_radians: self.graph.angle == Angle::Radians,
        });
    }

    pub fn reload_rates(&mut self) {
        let from_code = self
            .currency
            .from_rate()
            .map(|r| r.code.clone())
            .unwrap_or_else(|| "EUR".into());
        let to_code = self
            .currency
            .to_rate()
            .map(|r| r.code.clone())
            .unwrap_or_else(|| "USD".into());
        if let Some(table) = self.store.rates() {
            self.currency.table = Some(table);
            self.currency.pick_codes(&from_code, &to_code);
        }
    }

    pub fn save_rates(&self, table: &currency::RateTable) {
        self.store.save_rates(table);
    }

    pub fn is_currency(&self) -> bool {
        self.category == CURRENCY_CATEGORY
    }

    pub fn category_name(&self) -> &'static str {
        if self.is_currency() {
            "Currency"
        } else {
            units::CATEGORIES[self.category].name
        }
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
            Mode::Money => {
                let shown = self.money_answer_text()?;
                return Some(match self.style.grouping {
                    Grouping::None => shown,
                    _ if grouped => shown,
                    _ => shown.replace(self.style.separator(), ""),
                });
            }
            Mode::Graph => return None,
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

    pub fn money_answer_text(&self) -> Option<String> {
        self.money.answer_text(&self.style)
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
                self.move_cursor(press);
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
            Press::MemoryClear | Press::MemoryRecall | Press::MemoryAdd | Press::MemorySubtract => {
                self.press_memory(press);
            }
            Press::ToggleAngle => {
                self.angle = match self.angle {
                    Angle::Degrees => Angle::Radians,
                    Angle::Radians => Angle::Degrees,
                };
                self.done = None;
                self.save_choices();
            }
            Press::Inverse => self.inverse = !self.inverse,
        }
    }

    fn move_cursor(&mut self, press: Press) {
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

    fn press_memory(&mut self, press: Press) {
        match press {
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
            _ => {}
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
        let off = self.history.off;
        self.history = self.store.history();
        self.history.off = off;
        self.history.add(sum, result);
        self.store.save_history(&self.history);
    }

    pub fn edit_history(&mut self, change: impl FnOnce(&mut History)) {
        change(&mut self.history);
        self.store.save_history(&self.history);
    }

    pub fn use_past(&mut self, i: usize) {
        let Some(past) = self.history.list.get(i).cloned() else {
            return;
        };
        let programmer = Base::ALL
            .iter()
            .any(|b| past.sum.starts_with(&format!("{} ", b.name())));
        if programmer != (self.mode == Mode::Programmer) {
            self.set_mode(if programmer { Mode::Programmer } else { Mode::Standard });
        }
        self.start_over_unless_sign("1");
        let text = past.result.replace('-', "−");
        self.entry.insert(&text);
    }

    pub fn set_mode(&mut self, mode: Mode) {
        if mode == self.mode {
            return;
        }
        let has_entry = |m: Mode| !matches!(m, Mode::Date | Mode::Money | Mode::Graph);
        let kept = match (self.mode, mode) {
            (Mode::Programmer, m) if has_entry(m) => (!self.entry.is_empty())
                .then(|| self.bits().ok())
                .flatten()
                .map(|v| self.word.signed(v.bits).to_string()),
            (m, Mode::Programmer) if has_entry(m) => self
                .current()
                .filter(Num::is_integer)
                .map(|v| v.plain())
                .filter(|p| p.parse::<i64>().is_ok())
                .filter(|_| !self.entry.is_empty())
                .and_then(|p| {
                    let v = prog::evaluate(&p, Base::Dec, Word(64)).ok()?;
                    Some(self.word.write(v.bits, self.base))
                }),
            (from, to) if has_entry(from) && has_entry(to) => {
                (!self.entry.is_empty()).then(|| self.entry.text())
            }
            _ => None,
        };
        let preserve_entry = has_entry(self.mode) && has_entry(mode);
        self.mode = mode;
        if preserve_entry {
            self.entry = Entry::of(&kept.unwrap_or_default().replace('-', "−"));
            self.done = None;
        }
        self.error = None;
        self.save_choices();
    }

    pub fn set_base(&mut self, base: Base) {
        if let Ok(v) = self.bits()
            && !self.entry.is_empty()
        {
            self.entry = Entry::of(&self.word.write(v.bits, base).replace('-', "−"));
        }
        self.base = base;
        self.error = None;
        self.save_choices();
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
        self.save_choices();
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
        if category <= CURRENCY_CATEGORY && category != self.category {
            self.category = category;
            if category != CURRENCY_CATEGORY {
                (self.from, self.to) = units::CATEGORIES[category].start;
            }
            self.save_choices();
        }
    }

    pub fn swap(&mut self) {
        if let Some(v) = self.converted().filter(|_| !self.entry.is_empty()) {
            let shown = v.write(&self.typed_style(), 12, 32).replace('-', "−");
            self.entry = Entry::of(&shown);
            self.carry = Some((shown, v));
            self.done = None;
        }
        if self.is_currency() {
            std::mem::swap(&mut self.currency.from, &mut self.currency.to);
            self.save_choices();
        } else {
            std::mem::swap(&mut self.from, &mut self.to);
        }
    }

    pub fn converted(&self) -> Option<Num> {
        let v = if self.entry.is_empty() {
            Num::zero()
        } else {
            self.current()?
        };
        if self.is_currency() {
            let from = self.currency.from_rate()?;
            let to = self.currency.to_rate()?;
            return currency::convert(&v, &from.rate, &to.rate).ok();
        }
        let set = units::CATEGORIES[self.category].units;
        units::convert(&v, &set[self.from], &set[self.to]).ok()
    }

    pub fn converted_text(&self) -> Option<String> {
        Some(self.converted()?.write(&self.style, 12, 32))
    }

    pub fn date_answer(&self) -> Option<(String, String)> {
        self.dates.answer(&self.style)
    }
}
