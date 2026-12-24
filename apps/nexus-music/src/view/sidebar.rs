//! The places of the library and the playlists, with the search above.

use super::{BODY, SIDEBAR_W, fit, tool};
use crate::app::{Msg, MusicApp, Section};
use crate::keys::SEARCH_ID;
use iced::widget::{column, container, row, space};
use iced::{Alignment, Element, Length};
use nexus_ui::{Ui, glyph};

pub fn search<'a>(app: &'a MusicApp, ui: Ui) -> Element<'a, Msg> {
    nexus_app::search(ui, SEARCH_ID, "Search music", &app.query, Msg::Query)
        .size(BODY)
        .padding([8, 12])
        .into()
}

fn place<'a>(app: &MusicApp, ui: Ui, section: Section) -> Element<'a, Msg> {
    let on = app.query.is_empty() && app.section == section;
    let ink = if on { ui.on_accent() } else { ui.ink() };
    let name = super::line(&fit(&section.name(), 150.0, BODY), 160.0, BODY, ink);
    ui.row_button(name, Some(Msg::Section(section)), on, false)
        .height(32)
        .into()
}

pub fn view<'a>(app: &'a MusicApp, ui: Ui) -> Element<'a, Msg> {
    let mut list = column![].spacing(4);
    for s in Section::FIXED {
        list = list.push(place(app, ui, s));
    }
    let head = row![
        container(ui.muted("Playlists").size(BODY)).padding([0, 12]),
        space::horizontal(),
        tool(ui, glyph::PLUS, "New playlist (Ctrl+N)", false, Some(Msg::NewPlaylist(None))),
    ]
    .align_y(Alignment::Center);
    list = list.push(head);
    for p in &app.lib.playlists {
        list = list.push(place(app, ui, Section::Playlist(p.clone())));
    }
    let all = column![search(app, ui), ui.scroll(list).height(Length::Fill)]
        .spacing(8)
        .padding(8);
    container(all)
        .width(SIDEBAR_W)
        .height(Length::Fill)
        .style(move |_| container::Style {
            background: Some(ui.panel_fill().into()),
            ..container::Style::default()
        })
        .into()
}
