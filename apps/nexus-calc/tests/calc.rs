//! Integration tests for Calc state across Standard, Programmer, Convert, Currency, Money, and Graph.

use nexus_calc::currency::{Rate, RateTable};
use nexus_calc::model::{CURRENCY_CATEGORY, Calc, Mode, Press};
use nexus_calc::money::MoneyTask;
use nexus_calc::store::Store;
use shell_core::calc::date::Date;
use shell_core::calc::prog::Base;
use shell_core::calc::{Angle, Style};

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
fn converting_units_and_currency() {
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

    c.currency.table = Some(RateTable {
        date: "2026-12-23".into(),
        fetched: String::new(),
        rates: vec![
            Rate {
                code: "EUR".into(),
                rate: "1".into(),
            },
            Rate {
                code: "USD".into(),
                rate: "1.05".into(),
            },
        ],
    });
    c.currency.pick_codes("EUR", "USD");
    c.set_category(CURRENCY_CATEGORY);
    assert_eq!(c.converted_text().as_deref(), Some("105"));
    c.swap();
    assert_eq!(c.converted_text().as_deref(), Some("100"));
}

#[test]
fn money_and_graph_modes_keep_standard_entry_safe() {
    let mut c = calc();
    put(&mut c, "42");
    c.set_mode(Mode::Money);
    c.money.task = MoneyTask::Gst;
    c.money.gst_amount = "1000".into();
    c.money.gst_rate = "18".into();
    assert_eq!(c.money_answer_text().as_deref(), Some("1,180"));
    assert_eq!(c.copy(false).as_deref(), Some("1180"));

    c.set_mode(Mode::Graph);
    assert_eq!(c.graph.angle, Angle::Radians);
    c.set_mode(Mode::Standard);
    assert_eq!(c.entry.text(), "42");
}
