//! Calculator: Standard, Scientific, Programmer, Convert and Date.
#![forbid(unsafe_code)]

mod view;

use iced::{Size, Task, clipboard, keyboard::Key, keyboard::key::Named, widget::operation};
use nexus_app::{App, BarButton, Cx, Dialog, Info, Item, KeyPress, Tabs};
use nexus_calc::model::{Calc, DateTask, Mode, Press};
use nexus_calc::store::Store;
use serde_json::{Value, json};
use shell_core::calc::date::Date;
use shell_core::calc::prog::Base;
use shell_core::calc::{Angle, Style, units};
use shell_core::icons::IconId;

/// From this width the history stands beside the keys.
pub const WIDE: f32 = 640.0;
const CLOCK: &str = "M12 3a9 9 0 1 0 .01 0zM12 7v5l3.500 2";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    From,
    To,
    Years,
    Months,
    Days,
    Birth,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Press(Press),
    Mode(Mode),
    Base(Base),
    Word(u32),
    Bit(u32),
    Category(usize),
    PickCategory,
    PickUnit(bool),
    Unit(bool, usize),
    Swap,
    ToggleHistory,
    Use(usize),
    PastMenu(usize),
    Pin(usize),
    Delete(usize),
    AskClear,
    ClearHistory,
    KeepHistory,
    Copy(bool),
    CopyText(String),
    Paste,
    Pasted(Option<String>),
    DisplayMenu,
    Task(DateTask),
    Date(Field, String),
    Shift(bool),
    Key(KeyPress),
}

pub struct Calculator {
    pub calc: Calc,
    /// The history in place of the keys, in a narrow window.
    pub history_open: bool,
    /// The button the keyboard is on, after Tab.
    pub ring: Option<usize>,
    /// The past sum the keyboard is on, after F6.
    pub past: Option<usize>,
}

fn today() -> Option<Date> {
    let out = std::process::Command::new("date")
        .arg("+%Y-%m-%d")
        .output()
        .ok()?;
    Date::parse(std::str::from_utf8(&out.stdout).ok()?)
}

impl Calculator {
    /// Whether the history is beside the keys.
    pub fn beside(&self, width: f32) -> bool {
        width >= WIDE && !matches!(self.calc.mode, Mode::Convert | Mode::Date) && !self.history_open
    }

    fn copy(&self, text: Option<String>, cx: &mut Cx<Msg>) -> Task<Msg> {
        match text {
            Some(t) => {
                cx.toast("Copied");
                clipboard::write(t)
            }
            None => Task::none(),
        }
    }

    fn typed(&mut self, k: KeyPress, cx: &mut Cx<Msg>) -> Task<Msg> {
        let named = match k.key {
            Key::Named(n) => Some(n),
            _ => None,
        };
        let date = self.calc.mode == Mode::Date;
        if k.modifiers.control() {
            let c = match &k.key {
                Key::Character(c) => c.as_str(),
                _ => "",
            };
            let msg = match c {
                "1" | "2" | "3" | "4" | "5" => {
                    let i = c.parse::<usize>().unwrap_or(1) - 1;
                    Some(Msg::Mode(Mode::ALL[i]))
                }
                "h" => Some(Msg::ToggleHistory),
                "d" if date => Some(Msg::Shift(!self.calc.dates.back)),
                // A date field copies and pastes its own text.
                "c" if !date => Some(Msg::Copy(false)),
                "c" => (!k.captured).then_some(Msg::Copy(false)),
                "g" => Some(Msg::Copy(true)),
                "v" if !date => Some(Msg::Paste),
                "m" => Some(Msg::Press(Press::MemoryClear)),
                "r" => Some(Msg::Press(Press::MemoryRecall)),
                "p" => Some(Msg::Press(Press::MemoryAdd)),
                "u" => Some(Msg::Press(Press::MemorySubtract)),
                "e" => Some(Msg::Press(Press::ClearEntry)),
                _ => None,
            };
            return match msg {
                Some(m) => self.update(m, cx),
                None => Task::none(),
            };
        }
        if k.modifiers.alt() || k.modifiers.logo() {
            return Task::none();
        }
        if date {
            match named {
                Some(Named::Tab) if k.modifiers.shift() => return operation::focus_previous(),
                Some(Named::Tab) => return operation::focus_next(),
                Some(Named::PageUp | Named::PageDown) => {
                    let all = [DateTask::Between, DateTask::Shift, DateTask::Age];
                    let at = all
                        .iter()
                        .position(|t| *t == self.calc.dates.task)
                        .unwrap_or(0);
                    let step = if named == Some(Named::PageUp) { 2 } else { 1 };
                    return self.update(Msg::Task(all[(at + step) % 3]), cx);
                }
                _ => return Task::none(),
            }
        }
        // The history has the keyboard.
        if let Some(at) = self.past {
            let len = self.calc.history.list.len();
            let msg = match (named, &k.key) {
                (Some(Named::ArrowDown), _) => {
                    self.past = Some((at + 1).min(len.saturating_sub(1)));
                    return Task::none();
                }
                (Some(Named::ArrowUp), _) => {
                    self.past = Some(at.saturating_sub(1));
                    return Task::none();
                }
                (Some(Named::Enter), _) => Some(Msg::Use(at)),
                (Some(Named::Delete), _) => Some(Msg::Delete(at)),
                (Some(Named::Space), _) => Some(Msg::PastMenu(at)),
                (_, Key::Character(c)) if c == "p" => Some(Msg::Pin(at)),
                _ => None,
            };
            if matches!(named, Some(Named::Escape | Named::F6)) {
                self.past = None;
                self.history_open = false;
                return Task::none();
            }
            return match msg {
                Some(m) => self.update(m, cx),
                None => Task::none(),
            };
        }
        let press = match named {
            Some(Named::Tab) => {
                let n = self.controls(cx.size).len();
                let step = if k.modifiers.shift() { n - 1 } else { 1 };
                self.ring = Some(match self.ring {
                    Some(i) => (i + step) % n.max(1),
                    None if step == 1 => 0,
                    None => n.saturating_sub(1),
                });
                return Task::none();
            }
            Some(Named::F6) => {
                if !self.calc.history.list.is_empty() {
                    self.past = Some(0);
                    self.ring = None;
                    if !self.beside(cx.size.width) {
                        self.history_open = true;
                    }
                }
                return Task::none();
            }
            Some(Named::Enter | Named::Space) if self.ring.is_some() => {
                let msg = self
                    .ring
                    .and_then(|i| self.controls(cx.size).into_iter().nth(i));
                return match msg {
                    Some(m) => {
                        let ring = self.ring;
                        let task = self.update(m, cx);
                        self.ring = ring;
                        task
                    }
                    None => Task::none(),
                };
            }
            Some(Named::Enter) => Press::Equals,
            Some(Named::Backspace) => Press::Back,
            Some(Named::Delete) => Press::Delete,
            Some(Named::ArrowLeft) => Press::Left,
            Some(Named::ArrowRight) => Press::Right,
            Some(Named::Home) => Press::Home,
            Some(Named::End) => Press::End,
            Some(Named::Escape) => {
                if self.history_open {
                    self.history_open = false;
                    return Task::none();
                }
                if self.ring.take().is_some() {
                    return Task::none();
                }
                Press::Clear
            }
            Some(Named::F9) => Press::Sign,
            _ => {
                let Some(text) = k
                    .text
                    .as_deref()
                    .filter(|t| !t.chars().any(char::is_control))
                else {
                    return Task::none();
                };
                match text {
                    "=" => Press::Equals,
                    "*" => Press::Put("×".into()),
                    "/" => Press::Put("÷".into()),
                    "-" => Press::Put("−".into()),
                    t => Press::Put(t.into()),
                }
            }
        };
        self.ring = None;
        self.history_open = false;
        self.calc.press(press);
        Task::none()
    }
}

impl App for Calculator {
    type Message = Msg;

    fn new(_args: &[String], _: &mut Cx<Msg>) -> Self {
        Self {
            calc: Calc::new(Store::user(), Style::from_env(), today()),
            history_open: false,
            ring: None,
            past: None,
        }
    }

    fn update(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        match message {
            Msg::Press(p) => {
                self.ring = None;
                self.calc.press(p);
            }
            Msg::Mode(m) => {
                self.ring = None;
                self.past = None;
                self.history_open = false;
                self.calc.set_mode(m);
            }
            Msg::Base(b) => self.calc.set_base(b),
            Msg::Word(bits) => self.calc.set_word(bits),
            Msg::Bit(bit) => self.calc.flip_bit(bit),
            Msg::Category(i) => self.calc.set_category(i),
            Msg::PickCategory => cx.menu(
                units::CATEGORIES
                    .iter()
                    .enumerate()
                    .map(|(i, c)| {
                        Item::new(c.name, Msg::Category(i)).checked(i == self.calc.category)
                    })
                    .collect(),
            ),
            Msg::PickUnit(from) => {
                let now = if from { self.calc.from } else { self.calc.to };
                cx.picker(
                    units::CATEGORIES[self.calc.category]
                        .units
                        .iter()
                        .enumerate()
                        .map(|(i, u)| {
                            Item::new(u.name, Msg::Unit(from, i))
                                .detail(u.symbol)
                                .checked(i == now)
                        })
                        .collect(),
                );
            }
            Msg::Unit(true, i) => self.calc.from = i,
            Msg::Unit(false, i) => self.calc.to = i,
            Msg::Swap => self.calc.swap(),
            Msg::ToggleHistory => {
                if matches!(self.calc.mode, Mode::Convert | Mode::Date) {
                    self.calc.set_mode(Mode::Standard);
                    self.history_open = cx.size.width < WIDE;
                } else {
                    self.history_open = !self.history_open && cx.size.width < WIDE;
                }
                self.past = None;
            }
            Msg::Use(i) => {
                self.calc.use_past(i);
                self.past = None;
                self.history_open = false;
            }
            Msg::PastMenu(i) => {
                if let Some(p) = self.calc.history.list.get(i) {
                    let pin = if p.pinned { "Unpin" } else { "Pin" };
                    cx.menu(vec![
                        Item::new("Use", Msg::Use(i)),
                        Item::new("Copy answer", Msg::CopyText(p.result.replace('−', "-"))),
                        Item::new("Copy sum", Msg::CopyText(p.sum.clone())),
                        Item::new(pin, Msg::Pin(i)),
                        Item::new("Delete", Msg::Delete(i)),
                    ]);
                }
            }
            Msg::Pin(i) => self.calc.edit_history(|h| {
                if let Some(p) = h.list.get_mut(i) {
                    p.pinned = !p.pinned;
                }
            }),
            Msg::Delete(i) => {
                self.calc.edit_history(|h| {
                    if i < h.list.len() {
                        h.list.remove(i);
                    }
                });
                let len = self.calc.history.list.len();
                self.past = self
                    .past
                    .map(|p| p.min(len.saturating_sub(1)))
                    .filter(|_| len > 0);
            }
            Msg::AskClear => cx.dialog(Dialog {
                title: "Clear history?".into(),
                body: "Pinned sums stay.".into(),
                actions: vec![("Cancel", None), ("Clear", Some(Msg::ClearHistory))],
            }),
            Msg::ClearHistory => {
                self.past = None;
                self.calc.edit_history(|h| h.clear());
            }
            Msg::KeepHistory => self.calc.edit_history(|h| h.off = !h.off),
            Msg::Copy(grouped) => return self.copy(self.calc.copy(grouped), cx),
            Msg::CopyText(t) => return self.copy(Some(t), cx),
            Msg::Paste => return clipboard::read().map(Msg::Pasted),
            Msg::Pasted(text) => {
                if let Some(t) = text {
                    self.calc.paste(&t);
                }
            }
            Msg::DisplayMenu => cx.menu(vec![
                Item::new("Copy", Msg::Copy(false)).detail("Ctrl+C"),
                Item::new("Copy with grouping", Msg::Copy(true)).detail("Ctrl+G"),
                Item::new("Paste", Msg::Paste).detail("Ctrl+V"),
            ]),
            Msg::Task(t) => self.calc.dates.task = t,
            Msg::Date(field, text) => {
                let text: String = text.chars().take(12).collect();
                let d = &mut self.calc.dates;
                *match field {
                    Field::From => &mut d.from,
                    Field::To => &mut d.to,
                    Field::Years => &mut d.years,
                    Field::Months => &mut d.months,
                    Field::Days => &mut d.days,
                    Field::Birth => &mut d.birth,
                } = text;
            }
            Msg::Shift(back) => self.calc.dates.back = back,
            Msg::Key(k) => return self.typed(k, cx),
        }
        Task::none()
    }

    fn view<'a>(&'a self, cx: &'a Cx<Msg>) -> iced::Element<'a, Msg> {
        self.page(cx)
    }

    fn tabs(&self) -> Option<Tabs<Msg>> {
        Some(Tabs {
            labels: Mode::ALL
                .iter()
                .map(|m| (m.name().to_owned(), Msg::Mode(*m)))
                .collect(),
            selected: Mode::ALL
                .iter()
                .position(|m| *m == self.calc.mode)
                .unwrap_or(0),
        })
    }

    fn buttons(&self) -> Vec<BarButton<Msg>> {
        vec![BarButton {
            glyph: CLOCK,
            label: "History",
            on: self.history_open,
            message: Msg::ToggleHistory,
        }]
    }

    fn key(&self, press: &KeyPress) -> Option<Msg> {
        Some(Msg::Key(press.clone()))
    }

    fn debug(&self) -> Value {
        let c = &self.calc;
        let converted = (c.mode == Mode::Convert)
            .then(|| c.converted_text())
            .flatten();
        json!({
            "mode": c.mode.name(),
            "entry": c.entry.text(),
            "cursor": c.entry.cursor,
            "result": c.done.as_ref().map(|(_, v)| v.show(&c.style)),
            "preview": c.preview(),
            "error": c.error,
            "memory": c.memory.as_ref().map(|v| v.plain()),
            "radians": c.angle == Angle::Radians,
            "base": c.base.name(),
            "bits": c.word.0,
            "category": units::CATEGORIES[c.category].name,
            "from": units::CATEGORIES[c.category].units[c.from].symbol,
            "to": units::CATEGORIES[c.category].units[c.to].symbol,
            "converted": converted,
            "date": (c.mode == Mode::Date).then(|| c.date_answer()).flatten(),
            "history": c.history.list.iter().map(|p| format!("{}={}", p.sum, p.result)).collect::<Vec<_>>(),
            "history_off": c.history.off,
            "history_open": self.history_open,
            "ring": self.ring,
        })
    }
}

fn main() -> std::process::ExitCode {
    // The software renderer: a calculator has no use for the graphics chip.
    let mut info = Info::new("org.nexusos.Calculator", "calculator", "Calculator");
    info.icon = Some(IconId::Calculator);
    info.size = Size::new(680.0, 600.0);
    info.min_size = Size::new(340.0, 500.0);
    nexus_app::run::<Calculator>(info)
}
