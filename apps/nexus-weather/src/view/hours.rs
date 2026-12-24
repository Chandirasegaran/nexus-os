//! The next 24 hours.

use super::{HOUR_WIDTH, HOURS, Look, inks, title};
use crate::{
    app::Msg,
    draw::chart::{Chart, HEIGHT},
    hours, units,
};
use iced::{
    Alignment, Element, Length, Padding,
    widget::{Space, canvas, column, container, row, scrollable, stack},
};
use nexus_forecast::Forecast;

pub fn view<'a>(look: Look<'a>, f: &'a Forecast) -> Element<'a, Msg> {
    let (ui, app) = (look.ui, look.app);
    let (_, unit, per) = units::wind_unit(&app.settings.wind);
    let points = hours::points(&f.hours, app.metric, app.settings.fahrenheit, per);
    let count = points.len();
    let words = row(points.iter().map(|p| {
        let value = ui.text(p.label.clone()).size(13);
        column![
            container(value).center_x(HOUR_WIDTH).center_y(32),
            Space::new().height(HEIGHT - 60.0),
            container(ui.muted(p.time.clone()).size(12))
                .center_x(HOUR_WIDTH)
                .center_y(28),
        ]
        .into()
    }));
    let chart = canvas(Chart {
        hours: points,
        selected: app.hour.unwrap_or(0),
        since: app.drawn,
        still: look.still,
        inks: inks(ui),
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
        ui.scroll(container(stack![chart, words]).padding(Padding::ZERO.bottom(12)))
            .id(HOURS)
            .width(Length::Fill)
            .direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::new().width(4).scroller_width(4)
            )),
    ]
    .spacing(12)
    .into()
}
