//! Date calculator page: days between dates, add or subtract, and age.

use crate::app::{Calculator, Field, Msg};
use iced::{
    Alignment, Element, Length,
    widget::{column, container, mouse_area, row, text},
};
use nexus_app::Ui;
use nexus_calc::dates::{DateTask, Dates};

pub fn view<'a>(app: &'a Calculator, ui: Ui) -> Element<'a, Msg> {
    let d = &app.calc.dates;
    let tasks = [DateTask::Between, DateTask::Shift, DateTask::Age];
    let tabs = ui.segmented(
        &["Days between", "Add or subtract", "Age"],
        tasks.iter().position(|t| *t == d.task).unwrap_or(0),
        move |i| Msg::Task(tasks[i]),
        None,
    );
    let inputs = inputs(d, ui);
    let answer: Element<'a, Msg> = match app.calc.date_answer() {
        Some((main, below)) => {
            let size = if main.chars().count() > 24 { 24.0 } else { 36.0 };
            mouse_area(
                column![
                    text(main).size(size).color(ui.ink()),
                    text(below).size(14).color(ui.mute()),
                ]
                .spacing(8)
                .align_x(Alignment::Center),
            )
            .on_right_press(Msg::DisplayMenu)
            .into()
        }
        None => ui.muted("Enter a date as day, month, year").size(14).into(),
    };
    let card = ui.well(
        container(answer).center(Length::Fill).padding(16),
        12.0,
    );
    let page = column![tabs, inputs, container(card).height(Length::Fill).max_height(320)]
        .spacing(16)
        .max_width(520);
    container(page)
        .width(Length::Fill)
        .align_x(Alignment::Center)
        .padding([8, 16])
        .into()
}

fn inputs<'a>(d: &'a Dates, ui: Ui) -> Element<'a, Msg> {
    let field = |label: &'a str, value: &'a str, field: Field, hint: &str| {
        column![
            text(label).size(12).color(ui.mute()),
            ui.text_field(hint, value)
                .on_input(move |t| Msg::Date(field, t)),
        ]
        .spacing(4)
    };
    let date = |label, value, f| field(label, value, f, "DD-MM-YYYY");
    match d.task {
        DateTask::Between => row![
            date("From", &d.from, Field::From),
            date("To", &d.to, Field::To)
        ]
        .spacing(12)
        .into(),
        DateTask::Shift => column![
            date("Start", &d.from, Field::From),
            ui.segmented(
                &["Add", "Subtract"],
                usize::from(d.back),
                |i| Msg::Shift(i == 1),
                None,
            ),
            row![
                field("Years", &d.years, Field::Years, "0"),
                field("Months", &d.months, Field::Months, "0"),
                field("Days", &d.days, Field::Days, "0"),
            ]
            .spacing(12),
        ]
        .spacing(12)
        .into(),
        DateTask::Age => row![
            date("Born on", &d.birth, Field::Birth),
            date("On", &d.to, Field::To)
        ]
        .spacing(12)
        .into(),
    }
}
