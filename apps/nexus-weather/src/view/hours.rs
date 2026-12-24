//! The next 24 hours.

use super::{HOUR_WIDTH, HOURS, Look, title};
use crate::{
    app::Msg,
    draw::chart::{Chart, HEIGHT},
    hours, units,
};
use iced::{
    Alignment, Element, Length, Padding,
    widget::{canvas, column, row, scrollable},
};
use nexus_forecast::Forecast;

pub fn view<'a>(look: Look<'a>, f: &'a Forecast) -> Element<'a, Msg> {
    let (ui, app) = (look.ui, look.app);
    let (_, unit, per) = units::wind_unit(&app.settings.wind);
    let points = hours::points(&f.hours, app.metric, app.settings.fahrenheit, per);
    let count = points.len();
    let chart = canvas(Chart {
        hours: points,
        selected: app.hour.unwrap_or(0),
        since: app.drawn,
        still: look.still,
        inks: look.inks(),
        ink: ui.ink(),
        mute: ui.mute(),
        accent: ui.accent(),
        hover: ui.panel_fill(),
    })
    .width(count as f32 * HOUR_WIDTH)
    .height(HEIGHT);
    let heading = match app.metric {
        0 => "Next 24 hours".to_owned(),
        1 => "Chance of rain".to_owned(),
        _ => format!("Wind in {unit}"),
    };
    column![
        row![
            title(ui, heading).width(Length::Fill),
            ui.segmented(&hours::NAMES, app.metric, Msg::Metric, None),
        ]
        .align_y(Alignment::Center),
        scrollable(iced::widget::container(chart).padding(Padding::ZERO.bottom(12)))
            .id(HOURS)
            .width(Length::Fill)
            .direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::new().width(4).scroller_width(4)
            )),
    ]
    .spacing(12)
    .into()
}
