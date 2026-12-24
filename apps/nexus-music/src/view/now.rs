//! The song that plays, large, with its words.

use super::{BIG, BODY, HEAD, SMALL, cover, empty, line};
use crate::app::{Msg, MusicApp, Screen};
use iced::widget::{button, column, container, row, text};
use iced::{Alignment, Color, Element, Length};
use nexus_music::library::Track;
use nexus_music::model;
use nexus_ui::Ui;

/// The surface with a little of the cover's colour.
fn ground(ui: Ui, colour: Option<[u8; 3]>) -> Color {
    let s = ui.surface();
    match colour {
        Some(c) => {
            let [r, g, b] = model::tint_rgb([s.r, s.g, s.b], c, ui.dark);
            Color { r, g, b, a: s.a }
        }
        None => s,
    }
}

fn about<'a>(app: &'a MusicApp, ui: Ui, t: &Track, side: f32, room: f32) -> Element<'a, Msg> {
    let album = if t.year > 0 {
        format!("{}, {}", t.album_name(), t.year)
    } else {
        t.album_name().to_owned()
    };
    column![
        cover(ui, app.current_cover(), side),
        column![
            line(&t.title, room, BIG, ui.ink()).font(nexus_ui::bold()),
            line(t.artist_name(), room, HEAD, ui.ink()),
            line(&album, room, BODY, ui.mute()),
        ]
        .spacing(4)
        .align_x(Alignment::Center),
    ]
    .spacing(16)
    .align_x(Alignment::Center)
    .into()
}

fn sung<'a>(ui: Ui, words: &str, at: u32, on: bool) -> Element<'a, Msg> {
    let (color, font) = if on {
        (ui.ink(), nexus_ui::bold())
    } else {
        (ui.mute(), nexus_ui::ui_font())
    };
    let words = if words.is_empty() { "·" } else { words };
    button(text(words.to_owned()).size(HEAD).color(color).font(font))
        .padding(4)
        .on_press(Msg::SeekAt(at))
        .style(move |_, status| button::Style {
            background: (status == button::Status::Hovered).then(|| ui.hover().into()),
            border: iced::border::rounded(8),
            ..button::Style::default()
        })
        .into()
}

/// Timed words show the lines around the one being sung; a click jumps there.
fn words<'a>(app: &'a MusicApp, ui: Ui, height: f32) -> Element<'a, Msg> {
    let l = &app.lyrics;
    if l.lines.is_empty() {
        let none = "No words for this song. A .lrc file beside it shows them here.";
        return empty(ui, none.into(), None);
    }
    let mut all = column![].spacing(4);
    if !l.timed {
        for (_, w) in l.lines.iter().take(600) {
            all = all.push(ui.text(w.clone()).size(HEAD));
        }
        return ui.scroll(all.padding(16).width(Length::Fill)).height(Length::Fill).into();
    }
    let now = l.at(app.now.position_ms);
    let shown = ((height / 32.0) as usize).max(3);
    let first = now.unwrap_or(0).saturating_sub(shown / 3);
    for (i, (at, w)) in l.lines.iter().enumerate().skip(first).take(shown) {
        all = all.push(sung(ui, w, *at, now == Some(i)));
    }
    container(all.padding(16)).width(Length::Fill).center_y(Length::Fill).clip(true).into()
}

pub fn page<'a>(app: &'a MusicApp, ui: Ui, width: f32, height: f32) -> Element<'a, Msg> {
    let Some(t) = &app.now.track else {
        let go = Some(("Go to the library", Msg::Screen(Screen::Library)));
        return empty(ui, "Nothing is playing. Choose a song in the library.".into(), go);
    };
    let wide = width >= 620.0;
    let room = if wide { width * 0.45 } else { width - 32.0 };
    let has_words = !app.lyrics.lines.is_empty();
    let tall = if wide || !has_words { height - 128.0 } else { height * 0.5 - 96.0 };
    let side = tall.min(room - 32.0).clamp(64.0, 400.0);
    let left = about(app, ui, t, side, room - 32.0);
    let body: Element<'a, Msg> = if wide {
        row![
            container(left).center_x(room).center_y(Length::Fill),
            words(app, ui, height),
        ]
        .into()
    } else if has_words {
        let top = container(left).center_x(Length::Fill).padding([8, 0]);
        column![top, words(app, ui, height - side - 96.0)].into()
    } else {
        column![
            container(left).center(Length::Fill),
            container(ui.muted("No words for this song.").size(SMALL))
                .center_x(Length::Fill)
                .padding(8),
        ]
        .into()
    };
    let fill = ground(ui, app.current_cover().map(|c| c.colour));
    container(body)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| container::Style {
            background: Some(fill.into()),
            ..container::Style::default()
        })
        .into()
}
