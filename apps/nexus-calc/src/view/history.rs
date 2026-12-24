//! History sidebar / overlay view.

use crate::app::{Calculator, Msg};
use crate::view::clipped;
use iced::{
    Alignment, Element, Length, Padding,
    widget::{column, container, mouse_area, row, text},
};
use nexus_app::Ui;
use shell_core::calc::Angle;
use shell_core::calc::prog::Base;

fn past_result(app: &Calculator, sum: &str, result: &str) -> String {
    let style = app.calc.style;
    if Base::ALL
        .iter()
        .any(|b| sum.starts_with(&format!("{} ", b.name())))
    {
        return result.to_owned();
    }
    shell_core::calc::evaluate(result, Angle::Degrees, &style)
        .map_or_else(|_| result.to_owned(), |v| v.show(&style).replace('-', "−"))
}

pub fn view<'a>(app: &Calculator, ui: Ui) -> Element<'a, Msg> {
    let h = &app.calc.history;
    let mut list = column![].spacing(4);
    for (i, p) in h.list.iter().enumerate() {
        let on = app.past == Some(i);
        let small = if on { ui.on_accent() } else { ui.mute() };
        let big = if on { ui.on_accent() } else { ui.ink() };
        let pin = if p.pinned { "● " } else { "" };
        let lines = column![
            text(format!("{pin}{}", clipped(&p.sum, 30)))
                .size(12)
                .color(small),
            text(clipped(&past_result(app, &p.sum, &p.result), 22))
                .size(16)
                .color(big),
        ]
        .width(Length::Fill)
        .align_x(Alignment::End);
        let face = container(lines).padding([4, 8]);
        let item = ui
            .tile_button(face, Some(Msg::Use(i)), on, false)
            .width(Length::Fill);
        list = list.push(mouse_area(item).on_right_press(Msg::PastMenu(i)));
    }
    let empty = if h.off {
        "History is off"
    } else {
        "Nothing yet"
    };
    let body: Element<'a, Msg> = if h.list.is_empty() {
        container(ui.muted(empty).size(13))
            .center(Length::Fill)
            .into()
    } else {
        ui.scroll(list.padding(Padding::ZERO.right(8)))
            .height(Length::Fill)
            .into()
    };
    let keep = row![
        ui.muted("Keep history").size(12).width(Length::Fill),
        ui.toggle(!h.off, Some(Msg::KeepHistory), false),
    ]
    .align_y(Alignment::Center);
    let mut foot = column![].spacing(8);
    if h.list.iter().any(|p| !p.pinned) {
        let face = container(text("Clear").size(13)).center(Length::Fill);
        foot = foot.push(
            ui.well(
                ui.tile_button(face, Some(Msg::AskClear), false, false)
                    .width(Length::Fill)
                    .height(32),
                8.0,
            ),
        );
    }
    let foot = foot.push(keep);
    container(column![body, foot].spacing(8))
        .padding(12)
        .height(Length::Fill)
        .into()
}
