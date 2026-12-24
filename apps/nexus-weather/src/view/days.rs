//! The coming days, each with its range on a common scale.

use super::{Look, inks, title};
use crate::{app::Msg, draw::icon::Icon, units};
use iced::{
    Alignment, Element, Length,
    alignment::Horizontal,
    widget::{Space, canvas, column, container, row, text},
};
use nexus_forecast::{Day, Forecast, degrees, words};

const BAR: f32 = 112.0;

/// The lowest and highest temperature of all days, apart by at least one.
fn scale(days: &[Day]) -> (f64, f64) {
    let coldest = days.iter().map(|d| d.low).fold(f64::MAX, f64::min);
    let warmest = days.iter().map(|d| d.high).fold(f64::MIN, f64::max);
    (coldest, (warmest - coldest).max(1.0))
}

fn range<'a>(look: Look<'a>, d: &Day, (coldest, span): (f64, f64)) -> Element<'a, Msg> {
    let before = BAR * ((d.low - coldest) / span) as f32;
    let long = (BAR * ((d.high - d.low) / span) as f32).max(6.0);
    let accent = look.ui.accent();
    let bar = container(Space::new().width(long).height(6)).style(move |_| container::Style {
        background: Some(accent.into()),
        border: iced::border::rounded(3),
        ..container::Style::default()
    });
    row![Space::new().width(before), bar]
        .width(BAR + 6.0)
        .into()
}

fn line<'a>(look: Look<'a>, i: usize, d: &'a Day, on: (f64, f64), room: f32) -> Element<'a, Msg> {
    let ui = look.ui;
    let far = look.app.settings.fahrenheit;
    let number = |words: String| text(words).size(13).width(40).align_x(Horizontal::Right);
    let drawing = canvas(Icon {
        code: d.code,
        day: true,
        still: look.still,
        inks: inks(look.ui),
    })
    .width(28)
    .height(28);
    let chance = if d.chance >= 5.0 {
        format!("{:.0}%", d.chance)
    } else {
        String::new()
    };
    let mut line = row![
        ui.text(units::day_name(i, &d.date)).size(13).width(56),
        drawing,
        number(chance).color(ui.color_of(ui.states().performance)),
    ]
    .spacing(8)
    .height(32)
    .align_y(Alignment::Center);
    let said = if room >= 480.0 { words(d.code) } else { "" };
    line = line.push(ui.muted(said).size(13).width(Length::Fill));
    line = line.push(number(degrees(d.low, far)).color(ui.mute()));
    if room >= 360.0 {
        line = line.push(range(look, d, on));
    }
    line.push(number(degrees(d.high, far)).color(ui.ink()))
        .into()
}

pub fn view<'a>(look: Look<'a>, f: &'a Forecast, room: f32) -> Element<'a, Msg> {
    let on = scale(&f.days);
    let mut list = column![title(look.ui, format!("{} days", f.days.len()))].spacing(4);
    for (i, d) in f.days.iter().enumerate() {
        list = list.push(line(look, i, d, on, room));
    }
    list.into()
}
