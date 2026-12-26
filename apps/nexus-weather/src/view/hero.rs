//! The sky, and on it the place and the weather now or at the chosen hour.

use super::Look;
use crate::{
    app::Msg,
    draw::{
        color, icon,
        sky::{Picture, Sky},
    },
    look, units,
};
use iced::{
    Alignment, Element, Length, Padding,
    widget::{Space, column, container, row, stack, text},
};
use nexus_app::Kind;
use nexus_forecast::{degrees, words};

pub fn view<'a>(look: Look<'a>, places_button: bool) -> Element<'a, Msg> {
    let (ui, app) = (look.ui, look.app);
    let tall = (look.height * 0.44).clamp(208.0, 320.0).floor();
    let sky = Element::new(Sky {
        to: app.to,
        since: app.changed,
        still: look.still,
        floor: ui.surface(),
        scale: app.scale,
        height: tall,
    });
    let ink = color(look::INK, 1.0);
    let name = app.place().map(|c| c.name).unwrap_or_default();
    let (town, region) = name.split_once(", ").unwrap_or((name.as_str(), ""));
    let place = column![
        text(town.to_owned())
            .size(16)
            .font(nexus_ui::bold())
            .color(ink)
            .wrapping(text::Wrapping::None),
        text(region.to_owned())
            .size(12)
            .color(ink)
            .wrapping(text::Wrapping::None),
    ]
    .spacing(4);
    let mut head = row![container(place).width(Length::Fill).clip(true)]
        .spacing(8)
        .align_y(Alignment::Center);
    if app.hour.is_some() {
        head = head.push(ui.button("Back to now", Kind::Plain, Some(Msg::Hour(None)), false));
    }
    if places_button {
        head = head.push(ui.button("Places", Kind::Plain, Some(Msg::PickPlace), false));
    }
    head = head.push(ui.button("Edit", Kind::Plain, Some(Msg::PlaceMenu), false));
    let words = column![head, Space::new().height(Length::Fill), reading(look)].padding(Padding {
        top: 16.0,
        right: 24.0,
        bottom: 40.0,
        left: 24.0,
    });
    let mut layers = stack![sky];
    // Beside the words where there is room, else before them.
    if wide(look) {
        let picture = picture(look, (tall * 0.74).round());
        layers = layers.push(
            container(picture)
                .align_right(Length::Fill)
                .center_y(tall)
                .padding(Padding {
                    top: 24.0,
                    right: (look.width * 0.08).round(),
                    ..Padding::ZERO
                }),
        );
    }
    layers.push(container(words).height(tall)).into()
}

fn wide(look: Look<'_>) -> bool {
    look.width >= 620.0
}

fn picture<'a>(look: Look<'a>, side: f32) -> Option<Element<'a, Msg>> {
    let app = look.app;
    let f = app.forecast()?;
    let hour = app.hour.and_then(|i| f.hours.get(i));
    let picture = Picture {
        kind: icon::kind(hour.map_or(f.code, |h| h.code)),
        day: hour.map_or(f.day, |h| h.day),
        still: look.still,
        focused: look.focused,
        scale: app.scale,
        side,
    };
    Some(picture.into())
}

/// The large temperature and what goes with it.
fn reading<'a>(look: Look<'a>) -> Element<'a, Msg> {
    let app = look.app;
    let ink = color(look::INK, 1.0);
    let Some(f) = app.forecast() else {
        return text("No weather yet").size(16).color(ink).into();
    };
    let far = app.settings.fahrenheit;
    let hour = app.hour.and_then(|i| f.hours.get(i));
    let code = hour.map_or(f.code, |h| h.code);
    let detail = match (hour, f.days.first()) {
        (Some(h), _) => format!(
            "At {}, {:.0}% chance of rain",
            h.time.get(11..).unwrap_or_default(),
            h.chance
        ),
        (None, Some(d)) => format!(
            "Feels like {} · H {} · L {}",
            degrees(f.feels, far),
            degrees(d.high, far),
            degrees(d.low, far)
        ),
        (None, None) => format!("Feels like {}", degrees(f.feels, far)),
    };
    let here = nexus_forecast::now();
    let clock = format!("Local time {}", units::clock(here, f.offset));
    let temperature = hour.map_or(f.temperature, |h| h.temperature);
    let small = if wide(look) { None } else { picture(look, 84.0) };
    row![
        small,
        text(degrees(temperature, far)).size(52).color(ink),
        column![
            text(words(code)).size(16).color(ink),
            text(detail).size(13).color(ink),
            text(clock).size(12).color(ink),
        ]
        .spacing(4),
    ]
    .spacing(16)
    .align_y(Alignment::Center)
    .into()
}
