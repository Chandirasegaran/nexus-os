//! The window: the places at the side, the sky, then the hours and days.

mod days;
mod facts;
mod finder;
mod hero;
mod hours;

use crate::{
    app::{Forecasts, Msg},
    draw::icon::Inks,
    units,
};
use iced::{
    Element, Length,
    widget::{column, container, row, text},
};
use nexus_app::{Cx, Ui, sidebar};
use nexus_forecast::{CREDIT, Forecast};
use std::time::Duration;

pub const FIELD: &str = "find-place";
pub const HOURS: &str = "hours";
pub const HOUR_WIDTH: f32 = 56.0;
/// Skies fade and charts draw in this long.
pub const FADE: Duration = Duration::from_millis(200);
const SIDE: f32 = 176.0;

/// What every part of a page needs.
#[derive(Clone, Copy)]
pub struct Look<'a> {
    pub ui: Ui,
    pub app: &'a Forecasts,
    /// No movement: reduce motion or battery saver.
    pub still: bool,
    /// Whether the window has the keyboard: the sky only moves then.
    pub focused: bool,
    /// Room for the page, without the list of places.
    pub width: f32,
    pub height: f32,
}

/// The colours of the small drawings on the page.
pub fn inks(ui: Ui) -> Inks {
    let states = ui.states();
    Inks {
        sun: ui.color_of(states.saver),
        moon: ui.color_of(states.performance),
        cloud: ui.mute(),
        water: ui.color_of(states.performance),
    }
}

pub fn title<'a>(ui: Ui, words: impl text::IntoFragment<'a>) -> iced::widget::Text<'a> {
    ui.heading(words).size(16)
}

pub fn page<'a>(app: &'a Forecasts, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
    let places = app.places();
    if app.search.open || places.is_empty() {
        return finder::view(app, cx.ui, inks(cx.ui), !places.is_empty());
    }
    let beside = places.len() > 1 && cx.size.width >= 640.0;
    let look = Look {
        ui: cx.ui,
        app,
        still: cx.reduce_motion || app.saver,
        focused: cx.focused,
        width: cx.size.width - if beside { SIDE } else { 0.0 },
        height: cx.size.height,
    };
    let body = match app.forecast() {
        Some(f) => forecast(look, f),
        None => cx
            .ui
            .muted("No weather yet. It is asked for when this computer is online.")
            .size(13)
            .into(),
    };
    let page = column![
        hero::view(look, places.len() > 1 && !beside),
        container(body).padding([16, 24]),
    ];
    let main = cx.ui.scroll(page).width(Length::Fill).height(Length::Fill);
    if !beside {
        return main.into();
    }
    let labels: Vec<&str> = app
        .settings
        .city
        .iter()
        .chain(app.settings.places.iter())
        .take(places.len())
        .map(|c| units::short(&c.name))
        .collect();
    row![
        sidebar(cx.ui, &labels, app.selected, None, SIDE, Msg::Select),
        main
    ]
    .into()
}

fn forecast<'a>(look: Look<'a>, f: &'a Forecast) -> Element<'a, Msg> {
    let ui = look.ui;
    // Side by side when both fit.
    let lower: Element<'a, Msg> = if look.width >= 720.0 {
        row![
            container(days::view(look, f, look.width - 328.0)).width(Length::Fill),
            container(facts::view(look, f)).width(248),
        ]
        .spacing(32)
        .into()
    } else {
        column![days::view(look, f, look.width - 48.0), facts::view(look, f)]
            .spacing(24)
            .into()
    };
    let age = units::age(nexus_forecast::now().saturating_sub(f.at));
    column![
        hours::view(look, f),
        lower,
        ui.muted(format!("{CREDIT}. Updated {age}.")).size(12)
    ]
    .spacing(24)
    .into()
}
