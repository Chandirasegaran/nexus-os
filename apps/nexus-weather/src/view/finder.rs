//! Typing the name of a place and picking it from what is found.

use super::{FIELD, title};
use crate::{
    app::{Forecasts, Msg},
    draw::icon::{Icon, Inks},
};
use iced::{
    Element, Length,
    widget::{canvas, column, container},
};
use nexus_app::{Kind, Ui};

pub fn view<'a>(app: &'a Forecasts, ui: Ui, inks: Inks, can_leave: bool) -> Element<'a, Msg> {
    let search = &app.search;
    let mut list = column![].spacing(12);
    if !can_leave {
        // The first start: a picture and what to do.
        let picture = canvas(Icon {
            code: 2,
            day: true,
            still: true,
            inks,
        })
        .width(96)
        .height(96);
        list = list.push(container(picture).center_x(Length::Fill));
        list = list.push(
            ui.text("Add a city to see its weather.")
                .size(13)
                .width(Length::Fill)
                .center(),
        );
    }
    list = list.extend([
        title(ui, "Add a place").into(),
        ui.search_field("City name, then Enter", &search.query)
            .id(FIELD)
            .on_input(Msg::Typed)
            .on_submit(Msg::Find)
            .into(),
    ]);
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
    let page = container(list.padding(24).max_width(520)).center_x(Length::Fill);
    container(ui.scroll(page)).center_y(Length::Fill).into()
}
