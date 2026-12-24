//! Albums as their covers.

use super::{BODY, SMALL, cover, line};
use crate::app::{Msg, MusicApp, Screen, Section};
use iced::widget::{Space, column, container, row};
use iced::{Element, Length};
use nexus_music::model;
use nexus_ui::Ui;
use std::ops::Range;

const CELL: f32 = 144.0;
const PAD: f32 = 8.0;
const GAP: f32 = 8.0;
/// A cover, two lines and the space below.
pub const ROW_H: f32 = CELL + 2.0 * PAD + 40.0 + GAP;

pub fn is_grid(app: &MusicApp) -> bool {
    app.screen == Screen::Library && app.section == Section::Albums && app.groups().is_some()
}

pub fn columns(width: f32) -> usize {
    (((width - 2.0 * GAP + GAP) / (CELL + 2.0 * PAD + GAP)) as usize).max(1)
}

/// The albums whose covers are on screen.
pub fn visible(scroll: f32, width: f32, height: f32, count: usize) -> Range<usize> {
    let across = columns(width);
    let first = (scroll.max(0.0) / ROW_H) as usize;
    let last = ((scroll.max(0.0) + height) / ROW_H).ceil() as usize;
    (first * across).min(count)..(last * across).min(count)
}

fn tile<'a>(app: &'a MusicApp, ui: Ui, at: usize) -> Element<'a, Msg> {
    let g = &app.lib.albums[at];
    let content = column![
        cover(ui, app.group_cover(g), CELL),
        column![
            container(line(&g.name, CELL, BODY, ui.ink())).clip(true),
            container(line(&g.sub, CELL, SMALL, ui.mute())).clip(true),
        ]
        .height(32),
    ]
    .spacing(8)
    .width(CELL);
    let open = Msg::OpenDetail(app.detail_of(g.key.clone()));
    ui.tile_button(content, Some(open), false, app.list_focus == Some(at))
        .padding(PAD)
        .into()
}

pub fn albums<'a>(app: &'a MusicApp, ui: Ui) -> Element<'a, Msg> {
    let count = app.lib.albums.len();
    let across = columns(app.view_w);
    let (seen, above, below) =
        model::visible_rows(app.scroll_y, app.view_h, ROW_H, count.div_ceil(across));
    let mut all = column![Space::new().height(above)];
    for r in seen {
        let mut cells = row![].spacing(GAP);
        for at in r * across..((r + 1) * across).min(count) {
            cells = cells.push(tile(app, ui, at));
        }
        all = all.push(container(cells).height(ROW_H));
    }
    container(all.push(Space::new().height(below)))
        .padding([0.0, GAP])
        .width(Length::Fill)
        .into()
}
