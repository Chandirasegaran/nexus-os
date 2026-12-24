//! Wind, rain, sun and the rest of today, as a short table.

use super::{Look, title};
use crate::{app::Msg, units};
use iced::{
    Alignment, Element, Length,
    alignment::Horizontal,
    widget::{column, row, text},
};
use nexus_forecast::Forecast;

fn rows(look: Look<'_>, f: &Forecast) -> Vec<(&'static str, String)> {
    let far = look.app.settings.fahrenheit;
    let (_, unit, per) = units::wind_unit(&look.app.settings.wind);
    let today = f.days.first();
    let sun = |s: Option<&String>| match s {
        Some(s) if !s.is_empty() => s.clone(),
        _ => "none today".into(),
    };
    let uv = today.map_or(0.0, |d| d.uv);
    vec![
        ("Wind", format!("{:.0} {unit}", f.wind * per)),
        ("Wind from", units::compass(f.from).into()),
        ("Humidity", format!("{:.0}%", f.humidity)),
        ("Rain now", units::rainfall(f.rain, far)),
        (
            "Rain today",
            units::rainfall(today.map_or(0.0, |d| d.rain), far),
        ),
        ("Sunrise", sun(today.map(|d| &d.sunrise))),
        ("Sunset", sun(today.map(|d| &d.sunset))),
        ("UV index", format!("{uv:.0}, {}", units::uv_words(uv))),
    ]
}

pub fn view<'a>(look: Look<'a>, f: &'a Forecast) -> Element<'a, Msg> {
    let ui = look.ui;
    let mut list = column![title(ui, "Today")].spacing(4);
    for (i, (name, value)) in rows(look, f).into_iter().enumerate() {
        if i > 0 {
            list = list.push(ui.rule());
        }
        list = list.push(
            row![
                ui.muted(name).size(13).width(Length::Fill),
                text(value)
                    .size(13)
                    .color(ui.ink())
                    .align_x(Horizontal::Right),
            ]
            .height(32)
            .align_y(Alignment::Center),
        );
    }
    list.into()
}
