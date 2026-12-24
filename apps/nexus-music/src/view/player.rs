//! The bar that plays, and the small window.

use super::{BODY, HEAD, PLAYER_H, SMALL, cover, glyphs, line, tool};
use crate::app::{Msg, MusicApp, Screen};
use iced::widget::{column, container, row, space, text};
use iced::{Alignment, Element, Length};
use nexus_music::model::format_ms;
use nexus_music::queue::Repeat;
use nexus_ui::{Ui, glyph};

fn transport<'a>(app: &MusicApp, ui: Ui) -> Element<'a, Msg> {
    let any = !app.now.queue.items.is_empty();
    let when = |m: Msg| any.then_some(m);
    let (sign, label) = if app.now.playing {
        (glyph::PAUSE, "Pause (Space)")
    } else {
        (glyph::PLAY, "Play (Space)")
    };
    let (repeat, on) = match app.now.queue.repeat {
        Repeat::Off => ("Repeat (R)", false),
        Repeat::All => ("Repeating all (R)", true),
        Repeat::One => ("Repeating this song (R)", true),
    };
    let mut all = row![
        tool(ui, glyph::SHUFFLE, "Shuffle (S)", app.now.queue.shuffle, Some(Msg::ToggleShuffle)),
        tool(ui, glyph::PREVIOUS, "Previous (P)", false, when(Msg::Prev)),
        tool(ui, sign, label, any, when(Msg::Toggle)),
        tool(ui, glyph::NEXT, "Next (N)", false, when(Msg::Next)),
        tool(ui, glyph::REPEAT, repeat, on, Some(Msg::CycleRepeat)),
    ]
    .spacing(4)
    .align_y(Alignment::Center);
    if app.now.queue.repeat == Repeat::One {
        all = all.push(ui.muted("1").size(SMALL));
    }
    all.into()
}

fn seek<'a>(app: &MusicApp, ui: Ui) -> Element<'a, Msg> {
    let length = app.now.length_ms;
    let at = app.seek_drag.unwrap_or(app.now.position_ms).min(length);
    let time = |ms| {
        container(ui.muted(format_ms(ms)).size(SMALL))
            .width(40)
            .align_x(Alignment::Center)
    };
    let bar = ui
        .slider(0..=length.max(1), at, Msg::SeekPreview)
        .on_release(Msg::SeekCommit)
        .step(100u32);
    row![time(at), bar, time(length)]
        .spacing(8)
        .align_y(Alignment::Center)
        .into()
}

fn names<'a>(app: &MusicApp, ui: Ui, width: f32, size: f32) -> Element<'a, Msg> {
    let (title, artist) = match &app.now.track {
        Some(t) => (t.title.as_str(), t.artist_name()),
        None => ("Nothing playing", ""),
    };
    let all = column![
        line(title, width, size, ui.ink()).font(nexus_ui::bold()),
        line(artist, width, SMALL, ui.mute()),
    ]
    .spacing(4);
    container(all).width(Length::Fill).clip(true).into()
}

fn favourite<'a>(app: &MusicApp, ui: Ui) -> Element<'a, Msg> {
    let on = app.now.track.as_ref().is_some_and(|t| app.favourites.contains(&t.path));
    let message = app.now.track.is_some().then_some(Msg::ToggleFavouriteCurrent);
    let label = if on { "Remove from favourites (F)" } else { "Add to favourites (F)" };
    tool(ui, glyphs::HEART, label, on, message)
}

fn volume<'a>(app: &MusicApp, ui: Ui) -> Element<'a, Msg> {
    row![
        ui.symbol(glyph::SPEAKER, 18.0),
        ui.slider(0..=100, app.now.volume, Msg::Volume).width(96),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .into()
}

pub fn bar<'a>(app: &'a MusicApp, ui: Ui, width: f32) -> Element<'a, Msg> {
    let wide = width >= 820.0;
    let side = if wide { width * 0.28 } else if width >= 600.0 { width * 0.3 } else { 48.0 };
    let art = iced::widget::mouse_area(cover(ui, app.current_cover(), 48.0))
        .on_press(Msg::Screen(Screen::NowPlaying));
    let mut left = row![art].spacing(12).align_y(Alignment::Center);
    if width >= 600.0 {
        left = left.push(names(app, ui, side - 100.0, BODY)).push(favourite(app, ui));
    }
    let middle = column![transport(app, ui), seek(app, ui)]
        .align_x(Alignment::Center)
        .width(Length::Fill);
    let mut all = row![container(left).width(side), middle]
        .spacing(16)
        .align_y(Alignment::Center);
    if wide {
        let end = row![space::horizontal(), volume(app, ui)].align_y(Alignment::Center);
        all = all.push(container(end).width(side * 0.6));
    }
    container(all)
        .padding([4, 16])
        .height(PLAYER_H)
        .center_y(PLAYER_H)
        .into()
}

pub fn mini<'a>(app: &'a MusicApp, ui: Ui, width: f32) -> Element<'a, Msg> {
    let top = row![
        cover(ui, app.current_cover(), 56.0),
        names(app, ui, width - 140.0, HEAD),
        favourite(app, ui),
    ]
    .spacing(12)
    .align_y(Alignment::Center);
    let empty: Element<'a, Msg> = text("").into();
    let all = column![top, transport(app, ui), seek(app, ui), empty]
        .spacing(4)
        .align_x(Alignment::Center);
    container(all).padding([8, 16]).into()
}
