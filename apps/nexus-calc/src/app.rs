//! Calculator window state, message routing, and debug inspection.

use crate::view;
use crate::worker::RateWorker;
use iced::{Size, Task, clipboard, futures::channel::oneshot};
use nexus_app::{App, BarButton, Cx, Dialog, Item, KeyPress};
use nexus_calc::currency::{self, CurrencyError, FetchStatus, RateTable};
use nexus_calc::dates::DateTask;
use nexus_calc::graph::Equation;
use nexus_calc::model::{CURRENCY_CATEGORY, Calc, Mode, Press};
use nexus_calc::money::MoneyTask;
use nexus_calc::store::Store;
use nexus_motion::motion;
use nexus_ui::motion::{Appear, policy};
use serde_json::{Value, json};
use shell_core::calc::date::Date;
use shell_core::calc::prog::Base;
use shell_core::calc::{Angle, Style, units};
use std::time::Duration;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoneyField {
    GstAmount,
    GstRate,
    DiscPrice,
    DiscRate,
    LoanPrincipal,
    LoanRate,
    LoanTenure,
    SplitBill,
    SplitTip,
    SplitPeople,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Press(Press),
    Mode(Mode),
    ModeMenu,
    MoreModeMenu,
    Base(Base),
    Word(u32),
    Bit(u32),
    Category(usize),
    PickCategory,
    PickUnit(bool),
    Unit(bool, usize),
    Swap,
    EnableRates,
    RefreshRates,
    RatesFetched(u64, Result<RateTable, CurrencyError>),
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
    MoneyTask(MoneyTask),
    MoneyText(MoneyField, String),
    GstInclusive(bool),
    LoanYears(bool),
    LoanYearly(bool),
    GraphEq(usize, String),
    GraphAdd,
    GraphRemove(usize),
    GraphExample(&'static str),
    GraphAngle,
    GraphZoom(f64, f64, f64),
    GraphPan(f64, f64),
    GraphReset,
    TickAppear(u64, u8),
    Key(KeyPress),
}

pub struct Calculator {
    pub calc: Calc,
    pub history_open: bool,
    pub ring: Option<usize>,
    pub past: Option<usize>,
    pub appear: Option<Appear>,
    appear_gen: u64,
    worker: RateWorker,
}

fn today() -> Option<Date> {
    let out = std::process::Command::new("date")
        .arg("+%Y-%m-%d")
        .output()
        .ok()?;
    Date::parse(std::str::from_utf8(&out.stdout).ok()?)
}

fn tick_after(seq: u64, step: u8) -> Task<Msg> {
    let (tx, rx) = oneshot::channel();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(16));
        // Harmless if the window closed before the tick completed.
        let _ = tx.send(());
    });
    Task::perform(rx, move |_| Msg::TickAppear(seq, step))
}

impl Calculator {
    pub fn beside(&self, width: f32) -> bool {
        width >= WIDE
            && !matches!(
                self.calc.mode,
                Mode::Convert | Mode::Date | Mode::Money | Mode::Graph
            )
            && !self.history_open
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

    fn trigger_appear(&mut self, cx: &Cx<Msg>) -> Task<Msg> {
        let a = Appear::new(motion::MENU, policy(cx.reduce_motion));
        if a.done() {
            self.appear = None;
            return Task::none();
        }
        self.appear_gen += 1;
        self.appear = Some(a);
        tick_after(self.appear_gen, 0)
    }

    fn maybe_fetch_rates(&mut self) -> Task<Msg> {
        if !self.calc.is_currency() {
            return Task::none();
        }
        self.calc.reload_rates();
        if !self.calc.currency.enabled || self.calc.currency.status == FetchStatus::Loading {
            return Task::none();
        }
        let today_str = self
            .calc
            .dates
            .today
            .map(|d| format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day()));
        let stale = match (&self.calc.currency.table, today_str) {
            (None, _) => true,
            (Some(t), Some(d)) => t.date != d,
            _ => false,
        };
        if stale {
            self.start_fetch()
        } else {
            Task::none()
        }
    }

    fn start_fetch(&mut self) -> Task<Msg> {
        self.calc.currency.seq += 1;
        self.calc.currency.status = FetchStatus::Loading;
        self.worker.fetch(self.calc.currency.seq)
    }

    fn update_mode(&mut self, msg: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        match msg {
            Msg::Mode(m) => {
                self.ring = None;
                self.past = None;
                self.history_open = false;
                self.calc.set_mode(m);
                if m == Mode::Convert {
                    return self.maybe_fetch_rates();
                }
            }
            Msg::ModeMenu => cx.menu(
                Mode::ALL
                    .iter()
                    .enumerate()
                    .map(|(i, m)| {
                        Item::new(m.name(), Msg::Mode(*m))
                            .detail(format!("Ctrl+{}", i + 1))
                            .checked(*m == self.calc.mode)
                    })
                    .collect(),
            ),
            Msg::MoreModeMenu => cx.menu(vec![
                Item::new("Money", Msg::Mode(Mode::Money))
                    .detail("Ctrl+6")
                    .checked(self.calc.mode == Mode::Money),
                Item::new("Graph", Msg::Mode(Mode::Graph))
                    .detail("Ctrl+7")
                    .checked(self.calc.mode == Mode::Graph),
            ]),
            Msg::Base(b) => self.calc.set_base(b),
            Msg::Word(bits) => self.calc.set_word(bits),
            Msg::Bit(bit) => self.calc.flip_bit(bit),
            Msg::Category(i) => {
                self.calc.set_category(i);
                return self.maybe_fetch_rates();
            }
            Msg::PickCategory => self.pick_category(cx),
            Msg::PickUnit(from) => self.pick_unit(from, cx),
            Msg::Unit(from, i) => self.pick_unit_result(from, i),
            Msg::Swap => self.calc.swap(),
            _ => {}
        }
        Task::none()
    }

    fn pick_unit_result(&mut self, from: bool, i: usize) {
        if self.calc.is_currency() {
            if from {
                self.calc.currency.from = i;
            } else {
                self.calc.currency.to = i;
            }
            self.calc.save_choices();
        } else if from {
            self.calc.from = i;
        } else {
            self.calc.to = i;
        }
    }

    fn update_history(&mut self, msg: Msg, cx: &mut Cx<Msg>) {
        match msg {
            Msg::ToggleHistory => {
                if matches!(
                    self.calc.mode,
                    Mode::Convert | Mode::Date | Mode::Money | Mode::Graph
                ) {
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
            _ => {}
        }
    }

    fn update_clipboard(&mut self, msg: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        match msg {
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
            _ => {}
        }
        Task::none()
    }

    fn update_date(&mut self, msg: Msg) {
        match msg {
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
            _ => {}
        }
    }

    fn update_currency(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::EnableRates => {
                self.calc.currency.enabled = true;
                self.calc.save_choices();
                self.start_fetch()
            }
            Msg::RefreshRates => {
                if !self.calc.currency.enabled {
                    self.calc.currency.enabled = true;
                    self.calc.save_choices();
                }
                self.start_fetch()
            }
            Msg::RatesFetched(seq, res) => {
                if seq != self.calc.currency.seq {
                    return Task::none();
                }
                match res {
                    Ok(table) => {
                        let from = self
                            .calc
                            .currency
                            .from_rate()
                            .map_or_else(|| "EUR".into(), |r| r.code.clone());
                        let to = self
                            .calc
                            .currency
                            .to_rate()
                            .map_or_else(|| "USD".into(), |r| r.code.clone());
                        self.calc.save_rates(&table);
                        self.calc.currency.table = Some(table);
                        self.calc.currency.pick_codes(&from, &to);
                        self.calc.currency.status = FetchStatus::Idle;
                        self.calc.save_choices();
                    }
                    Err(e) => self.calc.currency.status = FetchStatus::Error(e.to_string()),
                }
                Task::none()
            }
            _ => Task::none(),
        }
    }

    fn update_money(&mut self, msg: Msg) {
        let m = &mut self.calc.money;
        match msg {
            Msg::MoneyTask(t) => m.task = t,
            Msg::GstInclusive(v) => m.gst_inclusive = v,
            Msg::LoanYears(v) => m.loan_years = v,
            Msg::LoanYearly(v) => m.loan_yearly = v,
            Msg::MoneyText(field, text) => {
                let cap = if field == MoneyField::LoanTenure { 4 } else { 18 };
                let text: String = text.chars().take(cap).collect();
                *match field {
                    MoneyField::GstAmount => &mut m.gst_amount,
                    MoneyField::GstRate => &mut m.gst_rate,
                    MoneyField::DiscPrice => &mut m.disc_price,
                    MoneyField::DiscRate => &mut m.disc_rate,
                    MoneyField::LoanPrincipal => &mut m.loan_principal,
                    MoneyField::LoanRate => &mut m.loan_rate,
                    MoneyField::LoanTenure => &mut m.loan_tenure,
                    MoneyField::SplitBill => &mut m.split_bill,
                    MoneyField::SplitTip => &mut m.split_tip,
                    MoneyField::SplitPeople => &mut m.split_people,
                } = text;
            }
            _ => {}
        }
    }

    fn update_graph(&mut self, msg: Msg) {
        let g = &mut self.calc.graph;
        match msg {
            Msg::GraphEq(i, text) => {
                let text: String = text.chars().take(512).collect();
                if let Some(eq) = g.equations.get_mut(i) {
                    *eq = Equation::new(text);
                }
            }
            Msg::GraphAdd => {
                if g.equations.len() < nexus_calc::graph::MAX_EQS {
                    g.equations.push(Equation::new(""));
                }
            }
            Msg::GraphRemove(i) => {
                if g.equations.len() > 1 && i < g.equations.len() {
                    g.equations.remove(i);
                } else if let Some(eq) = g.equations.get_mut(0) {
                    *eq = Equation::new("");
                }
            }
            Msg::GraphExample(expr) => {
                if let Some(eq) = g.equations.get_mut(0) {
                    *eq = Equation::new(expr);
                }
            }
            Msg::GraphAngle => {
                g.angle = match g.angle {
                    Angle::Radians => Angle::Degrees,
                    Angle::Degrees => Angle::Radians,
                };
                self.calc.save_choices();
            }
            Msg::GraphZoom(f, fx, fy) => g.viewport.zoom_at(f, fx, fy),
            Msg::GraphPan(dx, dy) => g.viewport.pan(dx, dy),
            Msg::GraphReset => g.viewport.reset_default(),
            _ => {}
        }
    }

    fn pick_category(&self, cx: &mut Cx<Msg>) {
        let mut items: Vec<Item<Msg>> = units::CATEGORIES
            .iter()
            .enumerate()
            .map(|(i, c)| Item::new(c.name, Msg::Category(i)).checked(i == self.calc.category))
            .collect();
        items.push(
            Item::new("Currency", Msg::Category(CURRENCY_CATEGORY))
                .checked(self.calc.is_currency()),
        );
        cx.menu(items);
    }

    fn pick_unit(&self, from: bool, cx: &mut Cx<Msg>) {
        if self.calc.is_currency() {
            let Some(table) = &self.calc.currency.table else {
                return;
            };
            let now = if from {
                self.calc.currency.from
            } else {
                self.calc.currency.to
            };
            cx.picker(
                table
                    .rates
                    .iter()
                    .enumerate()
                    .map(|(i, r)| {
                        Item::new(currency::currency_name(&r.code), Msg::Unit(from, i))
                            .detail(r.code.as_str())
                            .checked(i == now)
                    })
                    .collect(),
            );
            return;
        }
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
}

impl App for Calculator {
    type Message = Msg;

    fn new(_args: &[String], _: &mut Cx<Msg>) -> Self {
        Self {
            calc: Calc::new(Store::user(), Style::from_env(), today()),
            history_open: false,
            ring: None,
            past: None,
            appear: None,
            appear_gen: 0,
            worker: RateWorker::new(),
        }
    }

    fn opened(&mut self, _: &mut Cx<Msg>) -> Task<Msg> {
        self.maybe_fetch_rates()
    }

    fn update(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        match message {
            Msg::Press(p) => {
                self.ring = None;
                let was_done = self.calc.done.is_some();
                let is_equals = p == Press::Equals;
                self.calc.press(p);
                if is_equals && !was_done && self.calc.done.is_some() {
                    return self.trigger_appear(cx);
                }
            }
            Msg::TickAppear(seq, step) => {
                if seq != self.appear_gen || step >= 16 || self.appear.is_none_or(|a| a.done()) {
                    self.appear = None;
                } else {
                    return tick_after(seq, step + 1);
                }
            }
            Msg::Mode(_)
            | Msg::ModeMenu
            | Msg::MoreModeMenu
            | Msg::Base(_)
            | Msg::Word(_)
            | Msg::Bit(_)
            | Msg::Category(_)
            | Msg::PickCategory
            | Msg::PickUnit(_)
            | Msg::Unit(_, _)
            | Msg::Swap => return self.update_mode(message, cx),
            Msg::EnableRates | Msg::RefreshRates | Msg::RatesFetched(_, _) => {
                return self.update_currency(message);
            }
            Msg::ToggleHistory
            | Msg::Use(_)
            | Msg::PastMenu(_)
            | Msg::Pin(_)
            | Msg::Delete(_)
            | Msg::AskClear
            | Msg::ClearHistory
            | Msg::KeepHistory => self.update_history(message, cx),
            Msg::Copy(_)
            | Msg::CopyText(_)
            | Msg::Paste
            | Msg::Pasted(_)
            | Msg::DisplayMenu => return self.update_clipboard(message, cx),
            Msg::Task(_) | Msg::Date(_, _) | Msg::Shift(_) => self.update_date(message),
            Msg::MoneyTask(_)
            | Msg::MoneyText(_, _)
            | Msg::GstInclusive(_)
            | Msg::LoanYears(_)
            | Msg::LoanYearly(_) => self.update_money(message),
            Msg::GraphEq(_, _)
            | Msg::GraphAdd
            | Msg::GraphRemove(_)
            | Msg::GraphExample(_)
            | Msg::GraphAngle
            | Msg::GraphZoom(_, _, _)
            | Msg::GraphPan(_, _)
            | Msg::GraphReset => self.update_graph(message),
            Msg::Key(k) => return self.typed(k, cx),
        }
        Task::none()
    }

    fn title_content<'a>(&'a self, cx: &'a Cx<Msg>) -> Option<iced::Element<'a, Msg>> {
        Some(view::title_bar(self, cx))
    }

    fn view<'a>(&'a self, cx: &'a Cx<Msg>) -> iced::Element<'a, Msg> {
        self.page(cx)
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
        let (from, to) = if c.is_currency() {
            (
                c.currency.from_rate().map_or("", |r| r.code.as_str()),
                c.currency.to_rate().map_or("", |r| r.code.as_str()),
            )
        } else {
            (
                units::CATEGORIES[c.category].units[c.from].symbol,
                units::CATEGORIES[c.category].units[c.to].symbol,
            )
        };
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
            "category": c.category_name(),
            "from": from,
            "to": to,
            "converted": (c.mode == Mode::Convert).then(|| c.converted_text()).flatten(),
            "currency_enabled": c.currency.enabled,
            "currency_date": c.currency.table.as_ref().map(|t| t.date.clone()),
            "date": (c.mode == Mode::Date).then(|| c.date_answer()).flatten(),
            "money_task": c.money.task.name(),
            "money_answer": (c.mode == Mode::Money).then(|| c.money_answer_text()).flatten(),
            "graph_equations": c.graph.equations.iter().map(|e| e.text.clone()).collect::<Vec<_>>(),
            "graph_ok": c.graph.equations.iter().filter(|e| e.expr.is_ok()).count(),
            "graph_viewport": [c.graph.viewport.x_min, c.graph.viewport.x_max, c.graph.viewport.y_min, c.graph.viewport.y_max],
            "history": c.history.list.iter().map(|p| format!("{}={}", p.sum, p.result)).collect::<Vec<_>>(),
            "history_off": c.history.off,
            "history_open": self.history_open,
            "ring": self.ring,
        })
    }
}
