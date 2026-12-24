//! How the window is drawn: sizes, shared pieces and the frame around pages.

pub mod glyphs;
pub mod grid;
pub mod library;
mod now;
mod player;
pub mod sheet;
mod side;
mod sidebar;

use crate::app::{Msg, MusicApp, Screen};
use crate::worker::LoadedCover;
use iced::widget::{Text, column, container, image, row, text};
use iced::{Color, ContentFit, Element, Length};
use nexus_app::{Cx, Kind};
use nexus_ui::{Ui, glyph};

pub const ROW_H: f32 = 40.0;
const PLAYER_H: f32 = 72.0;
const SIDEBAR_W: f32 = 200.0;
const SIDE_W: f32 = 280.0;

/// The four sizes of text.
pub const SMALL: f32 = 12.0;
pub const BODY: f32 = 13.0;
pub const HEAD: f32 = 15.0;
pub const BIG: f32 = 24.0;

/// `s` cut so that it fits about `width` pixels, with an ellipsis. Marks that
/// sit on a letter, as in Tamil, stay with their letter.
pub fn fit(s: &str, width: f32, size: f32) -> String {
    let wide = |c: char| if c.is_ascii() { size * 0.55 } else { size * 0.85 };
    let mark = |c: char| matches!(c, '\u{300}'..='\u{36f}' | '\u{bbe}'..='\u{bcd}' | '\u{bd7}' | '\u{200c}' | '\u{200d}');
    if s.chars().map(wide).sum::<f32>() <= width {
        return s.to_owned();
    }
    let mut used = size;
    let mut out = String::new();
    for c in s.chars() {
        used += wide(c);
        if used > width && !mark(c) {
            break;
        }
        out.push(c);
    }
    out.truncate(out.trim_end().len());
    out.push('…');
    out
}

/// One line of text that never wraps.
pub fn line<'a>(s: &str, width: f32, size: f32, color: Color) -> Text<'a> {
    text(fit(s, width, size))
        .size(size)
        .color(color)
        .wrapping(text::Wrapping::None)
}

/// An icon button with its name shown on hover; `None` draws it disabled.
pub fn tool<'a>(ui: Ui, path: &'static str, label: &'a str, on: bool, message: Option<Msg>) -> Element<'a, Msg> {
    let ink = if message.is_some() { ui } else { ui.faded(0.4) };
    let button = ui.icon_button(ink.symbol(path, 18.0), message, on, false);
    ui.tooltip(button, label)
}

/// A song's picture, or a quiet note sign where it has none.
pub fn cover<'a>(ui: Ui, loaded: Option<&LoadedCover>, side: f32) -> Element<'a, Msg> {
    let radius = if side > 96.0 { 12.0 } else { 8.0 };
    match loaded {
        Some(c) => image(c.handle.clone())
            .width(side)
            .height(side)
            .content_fit(ContentFit::Cover)
            .border_radius(radius)
            .into(),
        None => container(glyph::line(glyph::AUDIO, (side * 0.4).max(16.0), ui.mute()))
            .center(Length::Fixed(side))
            .style(move |_| container::Style {
                background: Some(ui.panel_fill().into()),
                border: iced::border::rounded(radius),
                ..container::Style::default()
            })
            .into(),
    }
}

/// What an empty page says, with the button for the next step.
pub fn empty<'a>(ui: Ui, words: String, action: Option<(&'a str, Msg)>) -> Element<'a, Msg> {
    let mut all = column![ui.muted(words).size(BODY).center()]
        .spacing(16)
        .align_x(iced::Alignment::Center);
    if let Some((label, message)) = action {
        all = all.push(ui.button(label, Kind::Raised, Some(message), false));
    }
    container(all).center(Length::Fill).padding(24).into()
}

pub fn root<'a>(app: &'a MusicApp, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
    if app.mini {
        return player::mini(app, cx.ui, cx.size.width);
    }
    column![body(app, cx), cx.ui.rule(), player::bar(app, cx.ui, cx.size.width)].into()
}

fn body<'a>(app: &'a MusicApp, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
    let ui = cx.ui;
    let width = cx.size.width;
    let height = (cx.size.height - nexus_app::BAR - PLAYER_H).max(0.0);
    // A narrow window shows the panel in place of the page.
    if let Some(panel) = app.side
        && width < 640.0
    {
        return side::panel(app, ui, panel, width);
    }
    let taken = if app.side.is_some() { SIDE_W } else { 0.0 };
    let places = app.screen == Screen::Library && width - taken >= 700.0;
    let room = width - taken - if places { SIDEBAR_W } else { 0.0 };
    let page = match app.screen {
        Screen::Library => library::page(app, ui, room, places),
        Screen::NowPlaying => now::page(app, ui, room, height),
    };
    let mut all = row![].height(Length::Fill);
    if places {
        all = all.push(sidebar::view(app, ui));
    }
    all = all.push(container(page).width(Length::Fill).height(Length::Fill));
    if let Some(panel) = app.side {
        all = all.push(side::panel(app, ui, panel, SIDE_W));
    }
    all.into()
}

#[cfg(test)]
mod tests {
    use super::fit;

    #[test]
    fn long_names_end_with_an_ellipsis() {
        assert_eq!(fit("Short", 200.0, 13.0), "Short");
        let cut = fit("A very long name of a song indeed", 80.0, 13.0);
        assert!(cut.ends_with('…') && cut.len() < 20, "{cut}");
        // The vowel sign stays on its letter.
        let tamil = fit("தமிழ் பாடல் ஒன்று மிக நீளமானது", 60.0, 13.0);
        assert!(tamil.ends_with('…'), "{tamil}");
    }
}
