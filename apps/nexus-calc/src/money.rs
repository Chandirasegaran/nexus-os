//! Money calculators: GST, discount, loan EMI with schedule, and bill splitting.

use shell_core::calc::{Angle, Grouping, Num, Style, evaluate, evaluate_with};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MoneyTask {
    #[default]
    Gst,
    Discount,
    Loan,
    Split,
}

impl MoneyTask {
    pub const ALL: [MoneyTask; 4] = [
        MoneyTask::Gst,
        MoneyTask::Discount,
        MoneyTask::Loan,
        MoneyTask::Split,
    ];

    pub fn name(self) -> &'static str {
        match self {
            MoneyTask::Gst => "GST",
            MoneyTask::Discount => "Discount",
            MoneyTask::Loan => "Loan",
            MoneyTask::Split => "Split bill",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoneyError {
    BadAmount,
    Negative,
    BadRate,
    DiscountRange,
    BadTenure,
    BadPeople,
    TooLarge,
}

impl fmt::Display for MoneyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadAmount => f.write_str("Enter an amount"),
            Self::Negative => f.write_str("Amount cannot be negative"),
            Self::BadRate => f.write_str("Enter a valid percentage"),
            Self::DiscountRange => f.write_str("Discount must be from 0 to 100 %"),
            Self::BadTenure => f.write_str("Loan length must be 1 to 600 months"),
            Self::BadPeople => f.write_str("Need at least 1 person"),
            Self::TooLarge => f.write_str("Number is too large"),
        }
    }
}

impl std::error::Error for MoneyError {}

#[derive(Debug, Clone)]
pub struct MoneyState {
    pub task: MoneyTask,
    pub gst_amount: String,
    pub gst_rate: String,
    pub gst_inclusive: bool,
    pub disc_price: String,
    pub disc_rate: String,
    pub loan_principal: String,
    pub loan_rate: String,
    pub loan_tenure: String,
    pub loan_years: bool,
    pub loan_yearly: bool,
    pub split_bill: String,
    pub split_tip: String,
    pub split_people: String,
}

impl Default for MoneyState {
    fn default() -> Self {
        Self {
            task: MoneyTask::Gst,
            gst_amount: String::new(),
            gst_rate: "18".into(),
            gst_inclusive: false,
            disc_price: String::new(),
            disc_rate: "20".into(),
            loan_principal: String::new(),
            loan_rate: "8.5".into(),
            loan_tenure: "5".into(),
            loan_years: true,
            loan_yearly: true,
            split_bill: String::new(),
            split_tip: "0".into(),
            split_people: "2".into(),
        }
    }
}

impl MoneyState {
    /// The main formatted answer of the current money task, for copy and debug.
    pub fn answer_text(&self, style: &Style) -> Option<String> {
        match self.task {
            MoneyTask::Gst => compute_gst(&self.gst_amount, &self.gst_rate, self.gst_inclusive, style)
                .ok()
                .map(|r| {
                    let v = if self.gst_inclusive { &r.base } else { &r.total };
                    format_money(v, style)
                }),
            MoneyTask::Discount => compute_discount(&self.disc_price, &self.disc_rate, style)
                .ok()
                .map(|r| format_money(&r.final_price, style)),
            MoneyTask::Loan => compute_loan(
                &self.loan_principal,
                &self.loan_rate,
                &self.loan_tenure,
                self.loan_years,
                style,
            )
            .ok()
            .map(|r| format_f64(r.emi, style)),
            MoneyTask::Split => compute_split(&self.split_bill, &self.split_tip, &self.split_people, style)
                .ok()
                .map(|r| format_money(&r.per_person, style)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GstResult {
    pub base: Num,
    pub gst: Num,
    pub cgst: Num,
    pub sgst: Num,
    pub total: Num,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscountResult {
    pub final_price: Num,
    pub saved: Num,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LoanRow {
    pub period: u32,
    pub principal: f64,
    pub interest: f64,
    pub balance: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LoanResult {
    pub emi: f64,
    pub total_interest: f64,
    pub total_payment: f64,
    pub months: u32,
    pub schedule: Vec<LoanRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitResult {
    pub per_person: Num,
    pub total: Num,
    pub tip_amount: Num,
    pub people: u32,
}

impl SplitResult {
    /// Paise that the rounded shares miss (positive) or collect too much (negative).
    pub fn rounding_gap(&self) -> i128 {
        let share = paise(&self.per_person).unwrap_or(0);
        let total = paise(&self.total).unwrap_or(0);
        total as i128 - share as i128 * i128::from(self.people)
    }
}

/// The size of `v` in hundredths, halves rounded up, worked on its digits so
/// that 1.005 is 1.01 and not what binary fractions make of it.
fn paise(v: &Num) -> Option<u128> {
    let plain = v.plain();
    let digits = plain.trim_start_matches('-');
    if digits.contains('e') {
        // Only tiny values are written this way below the limit.
        return digits.contains("e-").then_some(0);
    }
    let (whole, frac) = digits.split_once('.').unwrap_or((digits, ""));
    let mut f = frac.bytes().chain(std::iter::repeat(b'0')).map(|b| u128::from(b - b'0'));
    let (tens, ones, next) = (f.next()?, f.next()?, f.next()?);
    let paise = whole.parse::<u128>().ok()?.checked_mul(100)?;
    paise.checked_add(tens * 10 + ones + u128::from(next >= 5))
}

/// Larger amounts and percentages are refused, so that paise stay exact.
const MAX_AMOUNT: f64 = 1e15;
const MAX_PERCENT: f64 = 1000.0;

const PLAIN: Style = Style {
    decimal: '.',
    grouping: Grouping::None,
};

fn parse_non_neg(text: &str, style: &Style, rate: bool) -> Result<Num, MoneyError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(if rate {
            MoneyError::BadRate
        } else {
            MoneyError::BadAmount
        });
    }
    let v = evaluate(trimmed, Angle::Degrees, style).map_err(|_| {
        if rate {
            MoneyError::BadRate
        } else {
            MoneyError::BadAmount
        }
    })?;
    if v.is_negative() {
        return Err(MoneyError::Negative);
    }
    let size: f64 = v.plain().parse().map_err(|_| MoneyError::TooLarge)?;
    if rate && size > MAX_PERCENT {
        return Err(MoneyError::BadRate);
    }
    if size > MAX_AMOUNT {
        return Err(MoneyError::TooLarge);
    }
    Ok(v)
}

fn eval_with_ans(expr: &str, ans: &Num) -> Result<Num, MoneyError> {
    evaluate_with(expr, Angle::Degrees, &PLAIN, Some(ans)).map_err(|_| MoneyError::TooLarge)
}

/// Add or extract GST at `rate` percent.
pub fn compute_gst(
    amount: &str,
    rate: &str,
    inclusive: bool,
    style: &Style,
) -> Result<GstResult, MoneyError> {
    let amt = parse_non_neg(amount, style, false)?;
    let pct = parse_non_neg(rate, style, true)?;
    let r = pct.plain();
    let (base, total) = if inclusive {
        let base = eval_with_ans(&format!("ans * 100 / (100 + ({r}))"), &amt)?;
        (base, amt)
    } else {
        let total = eval_with_ans(&format!("ans * (100 + ({r})) / 100"), &amt)?;
        (amt, total)
    };
    let gst = total.checked_sub(&base).map_err(|_| MoneyError::TooLarge)?;
    let half = eval_with_ans("ans / 2", &gst)?;
    Ok(GstResult {
        base,
        gst,
        cgst: half.clone(),
        sgst: half,
        total,
    })
}

/// Compute discounted price and savings.
pub fn compute_discount(
    price: &str,
    discount: &str,
    style: &Style,
) -> Result<DiscountResult, MoneyError> {
    let p = parse_non_neg(price, style, false)?;
    let d = parse_non_neg(discount, style, true)?;
    let over = evaluate_with("ans - 100", Angle::Degrees, &PLAIN, Some(&d))
        .map_err(|_| MoneyError::TooLarge)?;
    if !over.is_negative() && !over.is_zero() {
        return Err(MoneyError::DiscountRange);
    }
    let d_str = d.plain();
    let saved = eval_with_ans(&format!("ans * ({d_str}) / 100"), &p)?;
    let final_price = eval_with_ans(&format!("ans * (100 - ({d_str})) / 100"), &p)?;
    Ok(DiscountResult { final_price, saved })
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// Compute monthly EMI and full amortization schedule for a loan.
pub fn compute_loan(
    principal: &str,
    annual_rate: &str,
    tenure: &str,
    years: bool,
    style: &Style,
) -> Result<LoanResult, MoneyError> {
    let p_num = parse_non_neg(principal, style, false)?;
    if p_num.is_zero() {
        return Err(MoneyError::BadAmount);
    }
    let p: f64 = p_num.plain().parse().map_err(|_| MoneyError::TooLarge)?;
    if !p.is_finite() || p <= 0.0 || p > 1e14 {
        return Err(MoneyError::TooLarge);
    }
    let r_num = parse_non_neg(annual_rate, style, true)?;
    let annual: f64 = r_num.plain().parse().map_err(|_| MoneyError::TooLarge)?;
    if !annual.is_finite() || annual > 1000.0 {
        return Err(MoneyError::BadRate);
    }
    let raw_t: u32 = tenure.trim().parse().map_err(|_| MoneyError::BadTenure)?;
    let months = if years {
        raw_t.checked_mul(12).ok_or(MoneyError::BadTenure)?
    } else {
        raw_t
    };
    if !(1..=600).contains(&months) {
        return Err(MoneyError::BadTenure);
    }
    let monthly_rate = annual / 1200.0;
    let emi = if r_num.is_zero() {
        p / f64::from(months)
    } else {
        let factor = (1.0 + monthly_rate).powi(months as i32);
        p * monthly_rate * factor / (factor - 1.0)
    };
    if !emi.is_finite() {
        return Err(MoneyError::TooLarge);
    }
    if emi * f64::from(months) > MAX_AMOUNT {
        return Err(MoneyError::TooLarge);
    }
    let schedule = build_schedule(p, monthly_rate, emi, months);
    let total_interest = schedule.iter().map(|r| r.interest).sum();
    Ok(LoanResult {
        emi: round2(emi),
        total_interest: round2(total_interest),
        total_payment: round2(p + total_interest),
        months,
        schedule,
    })
}

fn build_schedule(principal: f64, monthly_rate: f64, emi: f64, months: u32) -> Vec<LoanRow> {
    let mut balance = principal;
    let mut rows = Vec::with_capacity(months as usize);
    for period in 1..=months {
        let interest = round2(balance * monthly_rate);
        let paid_principal = if period == months {
            round2(balance)
        } else {
            round2((emi - interest).max(0.0).min(balance))
        };
        balance = round2((balance - paid_principal).max(0.0));
        rows.push(LoanRow {
            period,
            principal: paid_principal,
            interest,
            balance,
        });
    }
    rows
}

/// Group monthly amortization rows into yearly totals.
pub fn yearly_schedule(monthly: &[LoanRow]) -> Vec<LoanRow> {
    monthly
        .chunks(12)
        .enumerate()
        .map(|(i, chunk)| {
            let principal = round2(chunk.iter().map(|r| r.principal).sum());
            let interest = round2(chunk.iter().map(|r| r.interest).sum());
            let balance = chunk.last().map_or(0.0, |r| r.balance);
            LoanRow {
                period: i as u32 + 1,
                principal,
                interest,
                balance,
            }
        })
        .collect()
}

/// Split a bill with optional tip across `people`.
pub fn compute_split(
    bill: &str,
    tip: &str,
    people: &str,
    style: &Style,
) -> Result<SplitResult, MoneyError> {
    let b = parse_non_neg(bill, style, false)?;
    let tip_pct = if tip.trim().is_empty() {
        Num::zero()
    } else {
        parse_non_neg(tip, style, true)?
    };
    let n: u32 = people.trim().parse().map_err(|_| MoneyError::BadPeople)?;
    if n == 0 || n > 10_000 {
        return Err(MoneyError::BadPeople);
    }
    let t_str = tip_pct.plain();
    let tip_amount = eval_with_ans(&format!("ans * ({t_str}) / 100"), &b)?;
    let total = b.checked_add(&tip_amount).map_err(|_| MoneyError::TooLarge)?;
    let per_person = eval_with_ans(&format!("ans / {n}"), &total)?;
    Ok(SplitResult {
        per_person,
        total,
        tip_amount,
        people: n,
    })
}

/// An exact amount with regional grouping and 2 decimals when fractional.
pub fn format_money(v: &Num, style: &Style) -> String {
    paise(v).map_or_else(|| "—".into(), |p| format_paise(p, v.is_negative(), style))
}

/// A floating-point amount (the loan's figures), written the same way.
pub fn format_f64(v: f64, style: &Style) -> String {
    if !v.is_finite() {
        return "—".into();
    }
    format_paise((v.abs() * 100.0).round() as u128, v < 0.0, style)
}

pub fn format_paise(p: u128, negative: bool, style: &Style) -> String {
    let (whole, frac) = (p / 100, p % 100);
    let sign = if negative && p > 0 { "−" } else { "" };
    let grouped = style.group(&whole.to_string());
    if frac == 0 {
        format!("{sign}{grouped}")
    } else {
        format!("{sign}{grouped}{}{frac:02}", style.decimal)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gst_add_and_remove() {
        let s = Style::default();
        let added = compute_gst("1000", "18", false, &s).unwrap();
        assert_eq!(format_money(&added.base, &s), "1,000");
        assert_eq!(format_money(&added.gst, &s), "180");
        assert_eq!(format_money(&added.cgst, &s), "90");
        assert_eq!(format_money(&added.total, &s), "1,180");

        let removed = compute_gst("1180", "18", true, &s).unwrap();
        assert_eq!(format_money(&removed.base, &s), "1,000");
        assert_eq!(format_money(&removed.gst, &s), "180");
        assert_eq!(format_money(&removed.total, &s), "1,180");

        for slab in ["5", "12", "18", "28"] {
            let a = compute_gst("2000", slab, false, &s).unwrap();
            let b = compute_gst(&a.total.plain(), slab, true, &s).unwrap();
            assert_eq!(format_money(&b.base, &s), "2,000");
        }
    }

    #[test]
    fn discount_checks_bounds_and_math() {
        let s = Style::default();
        let d = compute_discount("2500", "20", &s).unwrap();
        assert_eq!(format_money(&d.final_price, &s), "2,000");
        assert_eq!(format_money(&d.saved, &s), "500");
        assert_eq!(compute_discount("100", "105", &s), Err(MoneyError::DiscountRange));
    }

    #[test]
    fn loan_emi_and_schedule_reconcile() {
        let s = Style::default();
        let loan = compute_loan("100000", "12", "1", true, &s).unwrap();
        assert_eq!(loan.months, 12);
        assert_eq!(format_f64(loan.emi, &s), "8,884.88");
        assert!(loan.schedule.last().unwrap().balance.abs() < 1e-6);
        let sum_p: f64 = loan.schedule.iter().map(|r| r.principal).sum();
        assert!((sum_p - 100_000.0).abs() < 0.05);

        let zero_rate = compute_loan("12000", "0", "12", false, &s).unwrap();
        assert!((zero_rate.emi - 1000.0).abs() < 1e-6);
        assert!(zero_rate.total_interest.abs() < 1e-6);

        let yearly = yearly_schedule(&loan.schedule);
        assert_eq!(yearly.len(), 1);
        assert!(yearly[0].balance.abs() < 1e-6);
    }

    #[test]
    fn split_bill_math() {
        let s = Style::default();
        let res = compute_split("1000", "15", "4", &s).unwrap();
        assert_eq!(format_money(&res.tip_amount, &s), "150");
        assert_eq!(format_money(&res.total, &s), "1,150");
        assert_eq!(format_money(&res.per_person, &s), "287.50");
        assert_eq!(compute_split("100", "0", "0", &s), Err(MoneyError::BadPeople));
    }

    #[test]
    fn rounding_and_limits() {
        let s = Style::default();
        let half = compute_split("2.01", "0", "2", &s).unwrap();
        assert_eq!(format_money(&half.per_person, &s), "1.01");
        assert_eq!(half.rounding_gap(), -1);
        let third = compute_split("100", "0", "3", &s).unwrap();
        assert_eq!(format_money(&third.per_person, &s), "33.33");
        assert_eq!(third.rounding_gap(), 1);
        let gst = compute_gst("100", "18", true, &s).unwrap();
        assert_eq!(format_money(&gst.base, &s), "84.75");
        assert_eq!(format_money(&gst.gst, &s), "15.25");
        assert_eq!(compute_gst("1e16", "18", false, &s), Err(MoneyError::TooLarge));
        assert_eq!(compute_gst("100", "1001", false, &s), Err(MoneyError::BadRate));
        assert_eq!(compute_gst("-1", "18", false, &s), Err(MoneyError::Negative));
    }
}
