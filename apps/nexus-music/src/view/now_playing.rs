//! Now playing page: large cover with cover-derived colours and synced lyrics.

use super::{
    HEART, S4, S8, S12, S16, S24, S32, T_BODY, T_SMALL, T_SUB, T_TITLE, cover_box, ellipsize,
    empty_state, shaping,
};
use crate::app::{Detail, Msg, MusicApp, Screen};
use crate::worker::LoadedCover;
use iced::widget::{Space, column, container, row, text};
use iced::{Alignment, Color, Element, Length};
use nexus_app::Cx;
use nexus_music::model;
use nexus_ui::{Ui, bold, glyph, ui_font};

/// Derive a subtle backdrop colour from the album cover while staying readable.
pub fn tinted_surface(ui: Ui, cov: Option<&LoadedCover>) -> Color {
    let base = ui.surface();
    let Some(c) = cov else {
        return base;
    };
    let [r, g, b] = model::tint_rgb([base.r, base.g, base.b], c.colour, ui.dark);
    Color::from_rgb(r, g, b)
}

pub fn page<'a>(app: &'a MusicApp, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
    let ui = cx.ui;
    let Some(track) = &app.now.track else {
        return empty_state(
            ui,
            "Nothing playing right now.",
            "Browse songs",
            Msg::Screen(Screen::Library),
        );
    };
    let cov = app.current_cover();
    let bg = tinted_surface(ui, cov);
    let compact = cx.size.width < 720.0;
    let body: Element<'a, Msg> = if compact {
        let cover_side = 136.0;
        let room = (cx.size.width - cover_side - S16 * 3.0).max(120.0);
        let top = row![
            cover_box(ui, cov, cover_side, S12),
            track_details(app, ui, track, room),
        ]
        .spacing(S16)
        .align_y(Alignment::Center);
        column![top, lyrics_panel(app, ui)]
            .spacing(S16)
            .padding(S16)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    } else {
        let cover_side = (cx.size.height - 260.0).clamp(180.0, 260.0);
        let left_w = cover_side.max(240.0);
        let left = column![
            cover_box(ui, cov, cover_side, S12),
            track_details(app, ui, track, left_w),
        ]
        .spacing(S16)
        .width(left_w);
        row![left, lyrics_panel(app, ui)]
            .spacing(S32)
            .padding(S24)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    };
    container(body)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| container::Style {
            background: Some(bg.into()),
            ..container::Style::default()
        })
        .into()
}

fn track_details<'a>(
    app: &'a MusicApp,
    ui: Ui,
    track: &'a nexus_music::library::Track,
    room: f32,
) -> Element<'a, Msg> {
    let title = ellipsize(&track.title, T_TITLE, bold(), room);
    let artist = ellipsize(track.artist_name(), T_SUB, ui_font(), room);
    let album = ellipsize(track.album_name(), T_BODY, ui_font(), room);
    let liked = app.favourites.contains(&track.path);

    let mut actions = row![
        ui.icon_button(
            glyph::line(HEART, 18.0, if liked { ui.accent() } else { ui.ink() }),
            Some(Msg::ToggleFavourite(track.path.clone())),
            liked,
            false,
        ),
    ]
    .spacing(S8)
    .align_y(Alignment::Center);
    if !track.album.is_empty() {
        actions = actions.push(ui.button(
            "Album",
            nexus_ui::Kind::Plain,
            Some(Msg::Screen(Screen::Library)),
            false,
        ));
    }
    if !track.artist.is_empty() {
        let key = track.artist_name().to_lowercase();
        actions = actions.push(ui.button(
            "Artist",
            nexus_ui::Kind::Plain,
            Some(Msg::OpenDetail(Detail::Artist(key))),
            false,
        ));
    }
    column![
        text(title.clone())
            .size(T_TITLE)
            .font(bold())
            .color(ui.ink())
            .shaping(shaping(&title))
            .wrapping(text::Wrapping::None),
        text(artist.clone())
            .size(T_SUB)
            .color(ui.ink())
            .shaping(shaping(&artist))
            .wrapping(text::Wrapping::None),
        text(album.clone())
            .size(T_BODY)
            .color(ui.mute())
            .shaping(shaping(&album))
            .wrapping(text::Wrapping::None),
        actions,
    ]
    .spacing(S4)
    .into()
}

fn lyrics_panel<'a>(app: &'a MusicApp, ui: Ui) -> Element<'a, Msg> {
    if app.lyrics.lines.is_empty() {
        return container(
            column![
                ui.heading("Lyrics"),
                ui.muted("No lyrics for this song.").size(T_BODY),
            ]
            .spacing(S8),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .into();
    }
    let active = app.lyrics.at(app.now.position_ms);
    let mut list = column![ui.heading("Lyrics"), Space::new().height(S4)].spacing(S8);
    for (i, (ms, line)) in app.lyrics.lines.iter().enumerate() {
        let is_now = active == Some(i);
        let words = if line.is_empty() { " " } else { line.as_str() };
        let label = text(words.to_owned())
            .size(if is_now { T_SUB } else { T_BODY })
            .font(if is_now { bold() } else { ui_font() })
            .color(if is_now { ui.ink() } else { ui.mute() })
            .shaping(shaping(words));
        if app.lyrics.timed {
            list = list.push(
                ui.tile_button(
                    container(label).padding([S4, S8]).width(Length::Fill),
                    Some(Msg::SeekAt(*ms)),
                    false,
                    false,
                )
                .width(Length::Fill),
            );
        } else {
            list = list.push(container(label).padding([S4, 0]));
        }
    }
    ui.scroll(list.padding([0.0, S8]))
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}
