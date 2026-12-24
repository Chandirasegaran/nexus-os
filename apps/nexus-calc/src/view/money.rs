//! Money calculator page: GST, discount, loan EMI with schedule, and split bill.

use crate::app::{Calculator, MoneyField, Msg};
use iced::{
    Alignment, Element, Length,
    widget::{Space, column, container, mouse_area, row, text},
};
use nexus_app::Ui;
use nexus_calc::money::{self, LoanRow, MoneyTask};
use shell_core::calc::Style;

pub fn view<'a>(app: &'a Calculator, ui: Ui) -> Element<'a, Msg> {
    let m = &app.calc.money;
    let tasks = MoneyTask::ALL;
    let labels = ["GST", "Discount", "Loan", "Split bill"];
    let tabs = ui.segmented(
        &labels,
        tasks.iter().position(|t| *t == m.task).unwrap_or(0),
        move |i| Msg::MoneyTask(tasks[i]),
        None,
    );
    let body: Element<'a, Msg> = match m.task {
        MoneyTask::Gst => gst_view(app, ui),
        MoneyTask::Discount => discount_view(app, ui),
        MoneyTask::Loan => loan_view(app, ui),
        MoneyTask::Split => split_view(app, ui),
    };
    let page = column![tabs, body].spacing(16).max_width(560);
    container(ui.scroll(page))
        .width(Length::Fill)
        .align_x(Alignment::Center)
        .padding([8, 16])
        .into()
}

fn input_field<'a>(
    ui: Ui,
    label: &'a str,
    hint: &str,
    value: &'a str,
    field: MoneyField,
) -> Element<'a, Msg> {
    column![
        text(label).size(12).color(ui.mute()),
        ui.text_field(hint, value)
            .on_input(move |t| Msg::MoneyText(field, t)),
    ]
    .spacing(4)
    .into()
}

fn chip_row<'a>(
    ui: Ui,
    options: &[(&'static str, &'static str)],
    current: &str,
    field: MoneyField,
) -> Element<'a, Msg> {
    let mut line = row![].spacing(8);
    for (label, val) in options {
        let on = current.trim() == *val;
        let face = container(
            text(*label)
                .size(12)
                .color(if on { ui.on_accent() } else { ui.ink() }),
        )
        .center(Length::Fill);
        let btn = ui
            .tile_button(face, Some(Msg::MoneyText(field, (*val).into())), on, false)
            .width(Length::Fill)
            .height(32);
        line = line.push(if on { Element::from(btn) } else { ui.well(btn, 8.0).into() });
    }
    line.into()
}

fn kv_row<'a>(ui: Ui, label: &'a str, value: String) -> Element<'a, Msg> {
    row![
        text(label).size(14).color(ui.mute()).width(Length::Fill),
        text(value).size(14).color(ui.ink()),
    ]
    .align_y(Alignment::Center)
    .into()
}

fn answer_card<'a>(
    ui: Ui,
    title: &'a str,
    main: String,
    rows: Vec<(&'a str, String)>,
) -> Element<'a, Msg> {
    let size = if main.chars().count() > 18 { 22.0 } else { 28.0 };
    let mut col = column![
        text(title).size(12).color(ui.mute()),
        text(main).size(size).color(ui.ink()),
    ]
    .spacing(4);
    if !rows.is_empty() {
        col = col.push(Space::new().height(4)).push(ui.rule()).push(Space::new().height(4));
        for (k, v) in rows {
            col = col.push(kv_row(ui, k, v));
        }
    }
    mouse_area(ui.well(container(col).width(Length::Fill).padding(16), 12.0))
        .on_right_press(Msg::DisplayMenu)
        .into()
}

fn gst_view<'a>(app: &'a Calculator, ui: Ui) -> Element<'a, Msg> {
    let m = &app.calc.money;
    let style = &app.calc.style;
    let dir = ui.segmented(
        &["Add GST", "Remove GST"],
        usize::from(m.gst_inclusive),
        |i| Msg::GstInclusive(i == 1),
        None,
    );
    let inputs = row![
        input_field(ui, "Amount", "0", &m.gst_amount, MoneyField::GstAmount),
        input_field(ui, "GST (%)", "18", &m.gst_rate, MoneyField::GstRate),
    ]
    .spacing(12);
    let presets = chip_row(
        ui,
        &[("5 %", "5"), ("12 %", "12"), ("18 %", "18"), ("28 %", "28")],
        &m.gst_rate,
        MoneyField::GstRate,
    );
    let out: Element<'a, Msg> =
        match money::compute_gst(&m.gst_amount, &m.gst_rate, m.gst_inclusive, style) {
            Ok(r) => {
                let (title, main) = if m.gst_inclusive {
                    ("Amount before GST", money::format_money(&r.base, style))
                } else {
                    ("Total with GST", money::format_money(&r.total, style))
                };
                answer_card(
                    ui,
                    title,
                    main,
                    vec![
                        ("Base amount", money::format_money(&r.base, style)),
                        ("GST total", money::format_money(&r.gst, style)),
                        ("CGST", money::format_money(&r.cgst, style)),
                        ("SGST", money::format_money(&r.sgst, style)),
                        ("Final amount", money::format_money(&r.total, style)),
                    ],
                )
            }
            Err(_) if m.gst_amount.trim().is_empty() => {
                ui.well(container(ui.muted("Enter an amount to work out GST").size(14)).width(Length::Fill).padding(16), 12.0).into()
            }
            Err(e) => ui.well(container(text(e.to_string()).size(14).color(ui.states().low)).width(Length::Fill).padding(16), 12.0).into(),
        };
    column![dir, inputs, presets, out].spacing(12).into()
}

fn discount_view<'a>(app: &'a Calculator, ui: Ui) -> Element<'a, Msg> {
    let m = &app.calc.money;
    let style = &app.calc.style;
    let inputs = row![
        input_field(ui, "Original price", "0", &m.disc_price, MoneyField::DiscPrice),
        input_field(ui, "Discount (%)", "20", &m.disc_rate, MoneyField::DiscRate),
    ]
    .spacing(12);
    let presets = chip_row(
        ui,
        &[("10 %", "10"), ("20 %", "20"), ("25 %", "25"), ("50 %", "50")],
        &m.disc_rate,
        MoneyField::DiscRate,
    );
    let out: Element<'a, Msg> =
        match money::compute_discount(&m.disc_price, &m.disc_rate, style) {
            Ok(r) => answer_card(
                ui,
                "Price after discount",
                money::format_money(&r.final_price, style),
                vec![("You save", money::format_money(&r.saved, style))],
            ),
            Err(_) if m.disc_price.trim().is_empty() => {
                ui.well(container(ui.muted("Enter a price and discount percentage").size(14)).width(Length::Fill).padding(16), 12.0).into()
            }
            Err(e) => ui.well(container(text(e.to_string()).size(14).color(ui.states().low)).width(Length::Fill).padding(16), 12.0).into(),
        };
    column![inputs, presets, out].spacing(12).into()
}

fn loan_view<'a>(app: &'a Calculator, ui: Ui) -> Element<'a, Msg> {
    let m = &app.calc.money;
    let style = &app.calc.style;
    let inputs = column![
        row![
            input_field(ui, "Loan amount", "100000", &m.loan_principal, MoneyField::LoanPrincipal),
            input_field(ui, "Interest (% a year)", "8.5", &m.loan_rate, MoneyField::LoanRate),
        ]
        .spacing(12),
        row![
            input_field(ui, "Length", "5", &m.loan_tenure, MoneyField::LoanTenure),
            column![
                text("Unit").size(12).color(ui.mute()),
                ui.segmented(&["Years", "Months"], usize::from(!m.loan_years), |i| Msg::LoanYears(i == 0), None),
            ]
            .spacing(4),
        ]
        .spacing(12)
        .align_y(Alignment::End),
    ]
    .spacing(12);
    let out: Element<'a, Msg> = match money::compute_loan(
        &m.loan_principal,
        &m.loan_rate,
        &m.loan_tenure,
        m.loan_years,
        style,
    ) {
        Ok(res) => {
            let summary = answer_card(
                ui,
                "Monthly payment (EMI)",
                money::format_f64(res.emi, style),
                vec![
                    ("Total interest", money::format_f64(res.total_interest, style)),
                    ("Total payment", money::format_f64(res.total_payment, style)),
                ],
            );
            let rows = if m.loan_yearly {
                money::yearly_schedule(&res.schedule)
            } else {
                res.schedule
            };
            let table = loan_table(ui, &rows, m.loan_yearly, style);
            column![summary, table].spacing(12).into()
        }
        Err(_) if m.loan_principal.trim().is_empty() => {
            ui.well(container(ui.muted("Enter loan amount, rate and length").size(14)).width(Length::Fill).padding(16), 12.0).into()
        }
        Err(e) => ui.well(container(text(e.to_string()).size(14).color(ui.states().low)).width(Length::Fill).padding(16), 12.0).into(),
    };
    column![inputs, out].spacing(12).into()
}

fn loan_table<'a>(ui: Ui, rows: &[LoanRow], yearly: bool, style: &Style) -> Element<'a, Msg> {
    let toggle = row![
        text("Payment schedule").size(14).color(ui.ink()).width(Length::Fill),
        ui.segmented(&["Yearly", "Monthly"], usize::from(!yearly), |i| Msg::LoanYearly(i == 0), None),
    ]
    .align_y(Alignment::Center);
    let period_label = if yearly { "Year" } else { "Month" };
    let header = row![
        container(text(period_label).size(12).color(ui.mute())).width(Length::FillPortion(1)).align_x(Alignment::End),
        container(text("Principal").size(12).color(ui.mute())).width(Length::FillPortion(2)).align_x(Alignment::End),
        container(text("Interest").size(12).color(ui.mute())).width(Length::FillPortion(2)).align_x(Alignment::End),
        container(text("Balance").size(12).color(ui.mute())).width(Length::FillPortion(2)).align_x(Alignment::End),
    ]
    .spacing(8)
    .height(24)
    .align_y(Alignment::Center);
    let mut list = column![].spacing(4);
    for r in rows.iter().take(120) {
        list = list.push(
            row![
                container(text(r.period.to_string()).size(12).color(ui.mute())).width(Length::FillPortion(1)).align_x(Alignment::End),
                container(text(money::format_f64(r.principal, style)).size(12).color(ui.ink())).width(Length::FillPortion(2)).align_x(Alignment::End),
                container(text(money::format_f64(r.interest, style)).size(12).color(ui.mute())).width(Length::FillPortion(2)).align_x(Alignment::End),
                container(text(money::format_f64(r.balance, style)).size(12).color(ui.ink())).width(Length::FillPortion(2)).align_x(Alignment::End),
            ]
            .spacing(8)
            .height(24)
            .align_y(Alignment::Center),
        );
    }
    ui.well(
        container(column![toggle, header, ui.rule(), list].spacing(8)).padding(16),
        12.0,
    )
    .into()
}

fn split_view<'a>(app: &'a Calculator, ui: Ui) -> Element<'a, Msg> {
    let m = &app.calc.money;
    let style = &app.calc.style;
    let inputs = row![
        input_field(ui, "Bill", "0", &m.split_bill, MoneyField::SplitBill),
        input_field(ui, "Tip (%)", "0", &m.split_tip, MoneyField::SplitTip),
        input_field(ui, "People", "2", &m.split_people, MoneyField::SplitPeople),
    ]
    .spacing(12);
    let presets = chip_row(
        ui,
        &[("No tip", "0"), ("10 %", "10"), ("15 %", "15"), ("20 %", "20")],
        &m.split_tip,
        MoneyField::SplitTip,
    );
    let out: Element<'a, Msg> =
        match money::compute_split(&m.split_bill, &m.split_tip, &m.split_people, style) {
            Ok(r) => {
                let mut rows = vec![
                    ("Tip", money::format_money(&r.tip_amount, style)),
                    ("Total bill", money::format_money(&r.total, style)),
                ];
                let gap = r.rounding_gap();
                if gap != 0 {
                    let label = if gap > 0 { "Still to pay after rounding" } else { "Extra after rounding" };
                    rows.push((label, money::format_paise(gap.unsigned_abs(), false, style)));
                }
                answer_card(ui, "Each person pays", money::format_money(&r.per_person, style), rows)
            }
            Err(_) if m.split_bill.trim().is_empty() => {
                ui.well(container(ui.muted("Enter a bill amount and number of people").size(14)).width(Length::Fill).padding(16), 12.0).into()
            }
            Err(e) => ui.well(container(text(e.to_string()).size(14).color(ui.states().low)).width(Length::Fill).padding(16), 12.0).into(),
        };
    column![inputs, presets, out].spacing(12).into()
}
