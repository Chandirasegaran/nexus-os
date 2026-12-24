//! Convert mode: physical units and European Central Bank daily currency rates.

use crate::app::{Calculator, Msg, WIDE};
use crate::view::clipped;
use iced::{
    Alignment, Element, Length, Padding,
    widget::{Space, column, container, mouse_area, row, text},
};
use nexus_app::{Cx, Kind, Ui, sidebar};
use nexus_calc::currency::{self, FetchStatus};
use shell_core::calc::units;

const SIDE: f32 = 140.0;

pub fn page<'a>(app: &Calculator, cx: &Cx<Msg>, pad: Padding) -> Element<'a, Msg> {
    let ui = cx.ui;
    let wide = cx.size.width >= WIDE;
    let categories = if wide { units::CATEGORIES.len() + 1 } else { 1 };
    let room = if wide { cx.size.width - SIDE } else { cx.size.width };
    let mut left = column![].spacing(8);
    if !wide {
        let name = format!("{}  ▾", app.calc.category_name());
        let face = container(text(name).size(13)).center(Length::Fill);
        left = left.push(
            ui.well(
                ui.tile_button(face, Some(Msg::PickCategory), false, app.ring == Some(0))
                    .width(140)
                    .height(30),
                8.0,
            ),
        );
    }
    let body_part = if app.calc.is_currency() && app.calc.currency.table.is_none() {
        currency_empty(app, ui)
    } else {
        let keys = app.draw_keys(ui, categories + 2, 300.0);
        column![
            convert_body(app, cx, room - 40.0, categories),
            container(keys).height(Length::Fill).align_y(Alignment::End),
        ]
        .spacing(8)
        .into()
    };
    left = left.push(body_part);
    let body = container(left).padding(pad).center_x(Length::Fill);
    if wide {
        let mut names: Vec<&str> = units::CATEGORIES.iter().map(|c| c.name).collect();
        names.push("Currency");
        let focused = app.ring.filter(|r| *r < names.len());
        row![
            sidebar(ui, &names, app.calc.category, focused, SIDE, Msg::Category),
            body
        ]
        .spacing(8)
        .into()
    } else {
        body.into()
    }
}

fn currency_empty<'a>(app: &Calculator, ui: Ui) -> Element<'a, Msg> {
    let cur = &app.calc.currency;
    let content: Element<'a, Msg> = if !cur.enabled {
        column![
            ui.text("Daily exchange rates come from the European Central Bank.")
                .size(14),
            ui.muted("Rates are cached on this computer and work offline once saved.")
                .size(13),
            ui.button("Turn on daily rates", Kind::Solid, Some(Msg::EnableRates), false),
        ]
        .spacing(12)
        .align_x(Alignment::Center)
        .into()
    } else if cur.status == FetchStatus::Loading {
        ui.muted("Getting rates from the European Central Bank…")
            .size(14)
            .into()
    } else if let FetchStatus::Error(err) = &cur.status {
        column![
            text(err.clone()).size(14).color(ui.states().low),
            ui.button("Try again", Kind::Plain, Some(Msg::RefreshRates), false),
        ]
        .spacing(12)
        .align_x(Alignment::Center)
        .into()
    } else {
        ui.button("Get rates", Kind::Solid, Some(Msg::RefreshRates), false)
            .into()
    };
    container(ui.well(container(content).padding(24), 12.0))
        .center(Length::Fill)
        .into()
}

fn convert_body<'a>(
    app: &Calculator,
    cx: &Cx<Msg>,
    width: f32,
    mut index: usize,
) -> Element<'a, Msg> {
    let ui = cx.ui;
    let c = &app.calc;
    let mut ring = || {
        index += 1;
        app.ring == Some(index - 1)
    };
    let (from_label, to_label) = labels(c);
    let picker = |label: String, from: bool, focused: bool| {
        let face = container(text(label).size(13))
            .center_y(Length::Fill)
            .padding([0, 12]);
        ui.well(
            ui.tile_button(face, Some(Msg::PickUnit(from)), false, focused)
                .height(30),
            8.0,
        )
    };
    let from_unit = picker(from_label, true, ring());
    let to_unit = picker(to_label, false, ring());
    let answer = c
        .converted_text()
        .map_or_else(|| "—".into(), |v| v.replace('-', "−"));
    let size = if answer.chars().count() > 16 { 24.0 } else { 36.0 };
    let one = unit_rate_line(c);
    let preview = c.preview().map(|p| format!("= {p}")).unwrap_or_default();
    let mut col = column![
        container(from_unit).align_right(Length::Fill),
        container(app.sum_line(ui, width, false))
            .align_right(Length::Fill)
            .clip(true),
        container(
            text(c.error.clone().unwrap_or(preview))
                .size(13)
                .color(ui.mute()),
        )
        .align_right(Length::Fill),
        ui.rule(),
        container(to_unit).align_right(Length::Fill),
        mouse_area(container(text(answer).size(size).color(ui.ink())).align_right(Length::Fill))
            .on_right_press(Msg::DisplayMenu),
        container(text(one).size(13).color(ui.mute())).align_right(Length::Fill),
    ]
    .spacing(4)
    .padding([0, 4]);
    if c.is_currency() {
        col = col.push(currency_status_bar(app, ui));
    }
    col.into()
}

fn labels(c: &nexus_calc::model::Calc) -> (String, String) {
    if c.is_currency() {
        let from = c.currency.from_rate();
        let to = c.currency.to_rate();
        let fmt = |r: Option<&currency::Rate>| match r {
            Some(r) => format!(
                "{} ({})  ▾",
                clipped(currency::currency_name(&r.code), 20),
                r.code
            ),
            None => "Pick currency  ▾".into(),
        };
        return (fmt(from), fmt(to));
    }
    let set = units::CATEGORIES[c.category].units;
    let f = &set[c.from];
    let t = &set[c.to];
    (
        format!("{} ({})  ▾", f.name, f.symbol),
        format!("{} ({})  ▾", t.name, t.symbol),
    )
}

fn unit_rate_line(c: &nexus_calc::model::Calc) -> String {
    if c.is_currency() {
        let (Some(from), Some(to)) = (c.currency.from_rate(), c.currency.to_rate()) else {
            return String::new();
        };
        return currency::convert(&shell_core::calc::Num::int(1), &from.rate, &to.rate)
            .ok()
            .map(|v| format!("1 {} = {} {}", from.code, v.rounded_to(6).show(&c.style), to.code))
            .unwrap_or_default();
    }
    let set = units::CATEGORIES[c.category].units;
    units::convert(&shell_core::calc::Num::int(1), &set[c.from], &set[c.to])
        .ok()
        .filter(|_| units::CATEGORIES[c.category].name != "Temperature")
        .map(|v| {
            format!(
                "1 {} = {} {}",
                set[c.from].symbol,
                v.rounded_to(8).show(&c.style),
                set[c.to].symbol
            )
        })
        .unwrap_or_default()
}

fn currency_status_bar<'a>(app: &Calculator, ui: Ui) -> Element<'a, Msg> {
    let cur = &app.calc.currency;
    let date = cur.table.as_ref().map_or("", |t| t.date.as_str());
    let note = match &cur.status {
        FetchStatus::Loading => format!("ECB rates · {date} · Updating…"),
        FetchStatus::Error(_) => format!("ECB rates · {date} · Using saved rates"),
        FetchStatus::Idle => format!("ECB rates · {date}"),
    };
    let refresh_label = if cur.status == FetchStatus::Loading {
        "Updating"
    } else {
        "Refresh"
    };
    let refresh = ui.tile_button(
        container(text(refresh_label).size(12).color(ui.mute()))
            .center_y(Length::Fill)
            .padding([0, 8]),
        (cur.status != FetchStatus::Loading).then_some(Msg::RefreshRates),
        false,
        false,
    );
    row![
        ui.muted(note).size(12),
        Space::new().width(Length::Fill),
        ui.well(refresh.height(24), 8.0),
    ]
    .align_y(Alignment::Center)
    .into()
}
