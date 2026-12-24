//! Typing the name of a place and picking it from what is found.

use super::{FIELD, title};
use crate::app::{Forecasts, Msg};
use iced::{
    Element, Length,
    widget::{column, container},
};
use nexus_app::{Kind, Ui};

pub fn view<'a>(app: &'a Forecasts, ui: Ui, can_leave: bool) -> Element<'a, Msg> {
    let search = &app.search;
    let mut list = column![
        title(ui, "Add a place"),
        ui.search_field("City name, then Enter", &search.query)
            .id(FIELD)
            .on_input(Msg::Typed)
            .on_submit(Msg::Find),
    ]
    .spacing(12);
    if !search.message.is_empty() {
        list = list.push(ui.muted(search.message.as_str()).size(13));
    }
    for (i, city) in search.found.iter().enumerate() {
        let row = ui.row_button(
            ui.text(city.name.as_str()).size(13),
            Some(Msg::Pick(i)),
            false,
            i == search.ring,
        );
        list = list.push(row.width(Length::Fill).height(40));
    }
    list = list.push(
        ui.muted(
            "open-meteo.com receives the name you type, the position of the place \
             rounded to about a kilometre, and your IP address. Your own location \
             is never detected.",
        )
        .size(12),
    );
    if can_leave {
        list = list.push(ui.button("Cancel", Kind::Plain, Some(Msg::Cancel), false));
    }
    container(ui.scroll(list.padding(24).max_width(520)))
        .center_x(Length::Fill)
        .into()
}
